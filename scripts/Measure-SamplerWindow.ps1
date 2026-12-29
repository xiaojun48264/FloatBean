#Requires -Version 7.2
# Read only the isolated sampler launched by Measure-WindowsSampler.
param([Parameter(Mandatory)][string]$SamplerDirectory)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $SamplerDirectory).Path
$csv = Join-Path $root 'ten-minutes.csv'
if (Test-Path -LiteralPath $csv) { throw 'Choose an unused window' }
$first = Import-Csv (Join-Path $root 'idle.csv') | Select-Object -First 1
$probe = Get-Process -Id $first.pid
if ($probe.Path -ne (Join-Path $root 'sampler.exe') -or ((Get-Date) - $probe.StartTime).TotalSeconds -lt 120) {
    throw 'Expected the warmed isolated sampler'
}
$timer = [Diagnostics.Stopwatch]::StartNew()
$initialCpu = $probe.TotalProcessorTime.TotalMilliseconds
for ($i=1; $i -le 600; $i++) {
    $delay = 1000 * $i - $timer.ElapsedMilliseconds
    if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
    $at = $timer.ElapsedMilliseconds
    $probe.Refresh()
    if ($probe.HasExited) { throw 'Sampler stopped' }
    $cpu = $probe.TotalProcessorTime.TotalMilliseconds - $initialCpu
    $ws = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($probe.Id)" -Property WorkingSetPrivate
    [pscustomobject]@{
        second=$i
        elapsed_ms=$at
        received_ms=$timer.ElapsedMilliseconds
        cpu_ms=$cpu
        logical_processors=[Environment]::ProcessorCount
        private_ws_bytes=$ws.WorkingSetPrivate
        working_set_bytes=$probe.WorkingSet64
        handles=$probe.HandleCount
    } | Export-Csv -Append -LiteralPath $csv
}
