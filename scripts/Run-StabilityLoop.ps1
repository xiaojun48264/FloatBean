#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [string[]]$ArgumentList = @(),
    [ValidateRange(1,100000)][int]$Iterations = 0,
    [ValidateRange(1,86400)][int]$DurationSeconds = 28800,
    [ValidateRange(1,60000)][int]$SampleIntervalMs = 1000,
    [ValidateRange(1,600)][int]$TimeoutSeconds = 120,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$exe = [IO.Path]::GetFullPath($Executable)
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Executable does not exist: $exe" }
$out = [IO.Path]::GetFullPath($OutputDirectory); New-Item -ItemType Directory -Force -Path $out | Out-Null
$rows = [Collections.Generic.List[object]]::new(); $startedAt = [DateTime]::UtcNow; $deadline = $startedAt.AddSeconds($DurationSeconds); $iteration = 0
while (($Iterations -le 0 -or $iteration -lt $Iterations) -and ($Iterations -gt 0 -or [DateTime]::UtcNow -lt $deadline)) {
    $iteration++
    $psi = [Diagnostics.ProcessStartInfo]::new(); $psi.FileName = $exe; $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    foreach ($arg in $ArgumentList) { [void]$psi.ArgumentList.Add([string]$arg) }
    $process = [Diagnostics.Process]::new(); $process.StartInfo = $psi; $process.Start(); $runStarted = [DateTime]::UtcNow; $runDeadline = $runStarted.AddSeconds($TimeoutSeconds); $peakPrivate=0L; $peakWorking=0L; $peakHandles=0L; $samples=0; $timedOut=$false
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $runDeadline) {
        try { $process.Refresh(); $peakPrivate=[Math]::Max($peakPrivate,[int64]$process.PrivateMemorySize64); $peakWorking=[Math]::Max($peakWorking,[int64]$process.WorkingSet64); $peakHandles=[Math]::Max($peakHandles,[int64]$process.HandleCount); $samples++ } catch { }
        Start-Sleep -Milliseconds $SampleIntervalMs
    }
    if (-not $process.HasExited) { $timedOut=$true; try { $process.Kill($true); $process.WaitForExit(5000) | Out-Null } catch { } }
    try { $exitCode=$process.ExitCode } catch { $exitCode=-1 }
    try { $process.Refresh(); $peakPrivate=[Math]::Max($peakPrivate,[int64]$process.PrivateMemorySize64); $peakWorking=[Math]::Max($peakWorking,[int64]$process.WorkingSet64); $peakHandles=[Math]::Max($peakHandles,[int64]$process.HandleCount) } catch { }
    $rows.Add([pscustomobject][ordered]@{ iteration=$iteration; started_at=$runStarted.ToString('o'); duration_ms=[Math]::Round(([DateTime]::UtcNow-$runStarted).TotalMilliseconds,1); exit_code=$exitCode; timed_out=$timedOut; failed=($timedOut -or $exitCode -ne 0); sample_count=$samples; peak_private_bytes=$peakPrivate; peak_working_set_bytes=$peakWorking; peak_handles=$peakHandles }); $process.Dispose()
}
$failureCount=@($rows | Where-Object failed).Count; $report=[ordered]@{ format=1; measurement_kind='host-process-stability-loop'; executable=$exe; arguments=@($ArgumentList); iterations=$rows.Count; requested_iterations=$Iterations; requested_duration_seconds=$DurationSeconds; failure_count=$failureCount; elapsed_seconds=[Math]::Round(([DateTime]::UtcNow-$startedAt).TotalSeconds,1); peak_private_bytes=[int64](($rows | Measure-Object -Property peak_private_bytes -Maximum).Maximum); peak_working_set_bytes=[int64](($rows | Measure-Object -Property peak_working_set_bytes -Maximum).Maximum); peak_handles=[int64](($rows | Measure-Object -Property peak_handles -Maximum).Maximum); environment=[ordered]@{ os=[Environment]::OSVersion.VersionString; powershell=$PSVersionTable.PSVersion.ToString(); processor_count=[Environment]::ProcessorCount; is_windows=($IsWindows -eq $true) }; rows=@($rows) }
$rows | Export-Csv -LiteralPath (Join-Path $out 'stability-samples.csv') -NoTypeInformation -Encoding utf8
$report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $out 'stability-report.json') -Encoding utf8
if ($failureCount -gt 0) { Write-Error "Stability loop recorded $failureCount failed iterations"; exit 1 }
Write-Output "Stability iterations recorded: $($rows.Count)"
