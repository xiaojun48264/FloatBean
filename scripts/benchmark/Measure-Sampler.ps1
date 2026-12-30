#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Soak','Window')][string]$Mode = 'Soak',
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'

if ($Mode -eq 'Window') {
    $root = (Resolve-Path -LiteralPath $OutputDirectory).Path
    $csv = Join-Path $root 'ten-minutes.csv'
    if (Test-Path -LiteralPath $csv) { throw 'Choose an unused window' }
    $first = Import-Csv (Join-Path $root 'idle.csv') | Select-Object -First 1
    $probe = Get-Process -Id $first.pid
    if ($probe.Path -ne (Join-Path $root 'sampler.exe') -or ((Get-Date) - $probe.StartTime).TotalSeconds -lt 120) {
        throw 'Expected the warmed isolated sampler'
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $initialCpu = $probe.TotalProcessorTime.TotalMilliseconds
    for ($i = 1; $i -le 600; $i++) {
        $delay = 1000 * $i - $timer.ElapsedMilliseconds
        if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
        $at = $timer.ElapsedMilliseconds
        $probe.Refresh()
        if ($probe.HasExited) { throw 'Sampler stopped' }
        $cpu = $probe.TotalProcessorTime.TotalMilliseconds - $initialCpu
        $ws = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($probe.Id)" -Property WorkingSetPrivate
        [pscustomobject]@{
            second = $i
            elapsed_ms = $at
            received_ms = $timer.ElapsedMilliseconds
            cpu_ms = $cpu
            logical_processors = [Environment]::ProcessorCount
            private_ws_bytes = $ws.WorkingSetPrivate
            working_set_bytes = $probe.WorkingSet64
            handles = $probe.HandleCount
        } | Export-Csv -Append -LiteralPath $csv
    }
    return
}

$out = [IO.Path]::GetFullPath($OutputDirectory)
$build = cargo test --locked --offline -p floatbean --lib --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'floatbean' -and $_.executable }
if ($LASTEXITCODE -or !$build) { throw 'Sampler build failed' }
New-Item -ItemType Directory -Path $out | Out-Null
$exe = Join-Path $out sampler.exe
Copy-Item -LiteralPath $build.executable -Destination $exe
$info = [Diagnostics.ProcessStartInfo]::new($exe)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.Environment['FB_SAMPLER_CSV'] = Join-Path $out ticks.csv
foreach ($arg in '--ignored','sampler_soak','--nocapture') { $info.ArgumentList.Add($arg) }
$clock = [Diagnostics.Stopwatch]::StartNew()
$process = [Diagnostics.Process]::Start($info)
try {
    for ($i = 0; $i -lt 240; $i++) {
        $wait = [Math]::Max(0L, 40000L + $i * 120000L - $clock.ElapsedMilliseconds)
        if ($process.WaitForExit([int]$wait)) { throw "Early exit at slot $i" }
        $memory = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($process.Id)" -Property WorkingSetPrivate -ErrorAction SilentlyContinue
        $process.Refresh()
        [pscustomobject]@{
            cycle = $i + 1
            pid = $process.Id
            elapsed_ms = $clock.ElapsedMilliseconds
            private_ws_bytes = $memory.WorkingSetPrivate
            private_bytes = $process.PrivateMemorySize64
            working_set_bytes = $process.WorkingSet64
            handles = $process.HandleCount
            cpu_ms = [long]$process.TotalProcessorTime.TotalMilliseconds
        } | Export-Csv -Append -LiteralPath (Join-Path $out idle.csv)
    }
    if (!$process.WaitForExit(150000) -or $process.ExitCode) { throw 'Sampler failed or timed out' }
    if ((Import-Csv (Join-Path $out ticks.csv)).Count -ne 28800) { throw 'Incomplete sampler series' }
    Write-Output "PASS elapsed_ms=$($clock.ElapsedMilliseconds)"
} finally {
    if (!$process.HasExited) { $process.Kill() }
    $process.Dispose()
    Remove-Item -LiteralPath $exe
}
