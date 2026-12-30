#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Sample','Stability')][string]$Mode = 'Sample',
    [Parameter(Mandatory)][string]$Executable,
    [string[]]$ArgumentList = @(),
    [ValidateRange(0,100000)][int]$Iterations = 0,
    [ValidateRange(1,86400)][int]$DurationSeconds = 28800,
    [ValidateRange(1,60000)][int]$SampleIntervalMs = 250,
    [ValidateRange(1,86400)][int]$TimeoutSeconds = 120,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$exe = [IO.Path]::GetFullPath($Executable)
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Executable does not exist: $exe" }
$out = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Force -Path $out | Out-Null

$effectiveIterations = if ($Mode -eq 'Sample') { if ($Iterations -gt 0) { $Iterations } else { 5 } } else { $Iterations }
$rows = [Collections.Generic.List[object]]::new()
$startedAt = [DateTime]::UtcNow
$loopDeadline = $startedAt.AddSeconds($DurationSeconds)
$iteration = 0

while (($effectiveIterations -gt 0 -and $iteration -lt $effectiveIterations) -or
       ($Mode -eq 'Stability' -and $effectiveIterations -le 0 -and [DateTime]::UtcNow -lt $loopDeadline)) {
    $iteration++
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $exe
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    foreach ($arg in $ArgumentList) { [void]$psi.ArgumentList.Add([string]$arg) }

    $clock = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $psi
    [void]$process.Start()
    $createMs = [math]::Round($clock.Elapsed.TotalMilliseconds, 1)
    $runStarted = [DateTime]::UtcNow
    $runDeadline = $runStarted.AddSeconds($TimeoutSeconds)

    $peakPrivate = 0L; $peakWorking = 0L; $peakHandles = 0L; $sampleCount = 0; $timedOut = $false
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $runDeadline) {
        try {
            $process.Refresh()
            $peakPrivate = [Math]::Max($peakPrivate, [int64]$process.PrivateMemorySize64)
            $peakWorking = [Math]::Max($peakWorking, [int64]$process.WorkingSet64)
            $peakHandles = [Math]::Max($peakHandles, [int64]$process.HandleCount)
            $sampleCount++
        } catch { }
        Start-Sleep -Milliseconds $SampleIntervalMs
    }
    if (-not $process.HasExited) {
        $timedOut = $true
        try { $process.Kill($true); $process.WaitForExit(5000) | Out-Null } catch { }
    }
    try { $exitCode = $process.ExitCode } catch { $exitCode = -1 }
    try {
        $process.Refresh()
        $peakPrivate = [Math]::Max($peakPrivate, [int64]$process.PrivateMemorySize64)
        $peakWorking = [Math]::Max($peakWorking, [int64]$process.WorkingSet64)
        $peakHandles = [Math]::Max($peakHandles, [int64]$process.HandleCount)
    } catch { }
    $failed = $timedOut -or $exitCode -ne 0
    if ($Mode -eq 'Sample') {
        $rows.Add([pscustomobject][ordered]@{
            iteration = $iteration
            process_create_ms = $createMs.ToString([Globalization.CultureInfo]::InvariantCulture)
            exit_code = $exitCode
            timed_out = $timedOut
            failed = $failed
            sample_count = $sampleCount
            peak_private_bytes = $peakPrivate
            peak_working_set_bytes = $peakWorking
            peak_handles = $peakHandles
        })
    } else {
        $rows.Add([pscustomobject][ordered]@{
            iteration = $iteration
            started_at = $runStarted.ToString('o')
            duration_ms = [Math]::Round(([DateTime]::UtcNow - $runStarted).TotalMilliseconds, 1)
            exit_code = $exitCode
            timed_out = $timedOut
            failed = $failed
            sample_count = $sampleCount
            peak_private_bytes = $peakPrivate
            peak_working_set_bytes = $peakWorking
            peak_handles = $peakHandles
        })
    }
    $process.Dispose()
}

$failureCount = @($rows | Where-Object failed).Count
$envInfo = [ordered]@{
    os = [Environment]::OSVersion.VersionString
    powershell = $PSVersionTable.PSVersion.ToString()
    processor_count = [Environment]::ProcessorCount
    is_windows = ($IsWindows -eq $true)
}
$maxPrivate = [int64](($rows | Measure-Object -Property peak_private_bytes -Maximum).Maximum)
$maxWorking = [int64](($rows | Measure-Object -Property peak_working_set_bytes -Maximum).Maximum)
$maxHandles = [int64](($rows | Measure-Object -Property peak_handles -Maximum).Maximum)

if ($Mode -eq 'Sample') {
    $values = @($rows | ForEach-Object { [double]$_.process_create_ms } | Sort-Object)
    $p95 = if ($values.Count -eq 0) { 0 } else { [math]::Round($values[[int]([math]::Ceiling($values.Count * 0.95) - 1)], 1) }
    $report = [ordered]@{
        format = 2; measurement_kind = 'host-process-sample'; executable = $exe; arguments = @($ArgumentList)
        samples = $rows.Count; failure_count = $failureCount; p95_process_create_ms = $p95
        peak_private_bytes = $maxPrivate; peak_working_set_bytes = $maxWorking; peak_handles = $maxHandles
        environment = $envInfo; rows = @($rows)
    }
    $rows | Export-Csv -LiteralPath (Join-Path $out 'runtime-samples.csv') -Encoding utf8
    $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $out 'runtime-report.json') -Encoding utf8
    if ($failureCount -gt 0) { Write-Error "Runtime performance harness recorded $failureCount failed samples"; exit 1 }
    Write-Output "Runtime samples recorded: $($rows.Count)"
} else {
    $report = [ordered]@{
        format = 2; measurement_kind = 'host-process-restart-loop'; executable = $exe; arguments = @($ArgumentList)
        iterations = $rows.Count; requested_iterations = $Iterations; requested_duration_seconds = $DurationSeconds
        failure_count = $failureCount; elapsed_seconds = [Math]::Round(([DateTime]::UtcNow - $startedAt).TotalSeconds, 1)
        peak_private_bytes = $maxPrivate; peak_working_set_bytes = $maxWorking; peak_handles = $maxHandles
        environment = $envInfo; rows = @($rows)
    }
    $rows | Export-Csv -LiteralPath (Join-Path $out 'stability-samples.csv') -Encoding utf8
    $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $out 'stability-report.json') -Encoding utf8
    if ($failureCount -gt 0) { Write-Error "Stability loop recorded $failureCount failed iterations"; exit 1 }
    Write-Output "Stability iterations recorded: $($rows.Count)"
}
