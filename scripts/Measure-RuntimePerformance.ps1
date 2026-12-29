#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [string[]]$ArgumentList = @(),
    [ValidateRange(1,1000)][int]$Iterations = 5,
    [ValidateRange(1,60000)][int]$SampleIntervalMs = 250,
    [ValidateRange(1,86400)][int]$TimeoutSeconds = 120,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$exe = [IO.Path]::GetFullPath($Executable)
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Executable does not exist: $exe" }
$out = [IO.Path]::GetFullPath($OutputDirectory); New-Item -ItemType Directory -Force -Path $out | Out-Null
$rows = [Collections.Generic.List[object]]::new()
for ($iteration = 1; $iteration -le $Iterations; $iteration++) {
    $psi = [Diagnostics.ProcessStartInfo]::new(); $psi.FileName = $exe; $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    foreach ($arg in $ArgumentList) { [void]$psi.ArgumentList.Add([string]$arg) }
    $clock = [Diagnostics.Stopwatch]::StartNew(); $process = [Diagnostics.Process]::new(); $process.StartInfo = $psi
    $started = $process.Start(); $createMs = [math]::Round($clock.Elapsed.TotalMilliseconds,1); $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $peakPrivate = 0L; $peakWorking = 0L; $peakHandles = 0L; $sampleCount = 0; $timedOut = $false; $exitCode = $null
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        try { $process.Refresh(); $peakPrivate = [math]::Max($peakPrivate,[int64]$process.PrivateMemorySize64); $peakWorking = [math]::Max($peakWorking,[int64]$process.WorkingSet64); $peakHandles = [math]::Max($peakHandles,[int64]$process.HandleCount); $sampleCount++ } catch { }
        Start-Sleep -Milliseconds $SampleIntervalMs
    }
    if (-not $process.HasExited) { $timedOut = $true; try { $process.Kill($true); $process.WaitForExit(5000) | Out-Null } catch { } }
    try { $exitCode = $process.ExitCode } catch { $exitCode = -1 }
    try { $process.Refresh(); $peakPrivate = [math]::Max($peakPrivate,[int64]$process.PrivateMemorySize64); $peakWorking = [math]::Max($peakWorking,[int64]$process.WorkingSet64); $peakHandles = [math]::Max($peakHandles,[int64]$process.HandleCount) } catch { }
    $failed = $timedOut -or $exitCode -ne 0
    $rows.Add([pscustomobject][ordered]@{ iteration=$iteration; process_create_ms=$createMs.ToString([Globalization.CultureInfo]::InvariantCulture); exit_code=$exitCode; timed_out=$timedOut; failed=$failed; sample_count=$sampleCount; peak_private_bytes=$peakPrivate; peak_working_set_bytes=$peakWorking; peak_handles=$peakHandles })
    $process.Dispose()
}
function Get-P95([object[]]$items,[string]$property) { $values = @($items | ForEach-Object { [double]$_.$property } | Sort-Object); if ($values.Count -eq 0) { return 0 }; $index = [math]::Ceiling($values.Count * 0.95) - 1; return [math]::Round($values[[int]$index],1) }
$failureCount = @($rows | Where-Object failed).Count
$report = [ordered]@{ format=2; measurement_kind='host-process-sample'; executable=$exe; arguments=@($ArgumentList); samples=$rows.Count; failure_count=$failureCount; p95_process_create_ms=(Get-P95 $rows 'process_create_ms'); peak_private_bytes=[int64](($rows | Measure-Object -Property peak_private_bytes -Maximum).Maximum); peak_working_set_bytes=[int64](($rows | Measure-Object -Property peak_working_set_bytes -Maximum).Maximum); peak_handles=[int64](($rows | Measure-Object -Property peak_handles -Maximum).Maximum); environment=[ordered]@{ os=[Environment]::OSVersion.VersionString; powershell=$PSVersionTable.PSVersion.ToString(); processor_count=[Environment]::ProcessorCount; is_windows=($IsWindows -eq $true) }; rows=@($rows) }
$rows | Export-Csv -LiteralPath (Join-Path $out 'runtime-samples.csv') -Encoding utf8
$report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $out 'runtime-report.json') -Encoding utf8
if ($failureCount -gt 0) { Write-Error "Runtime performance harness recorded $failureCount failed samples"; exit 1 }
Write-Output "Runtime samples recorded: $($rows.Count)"
