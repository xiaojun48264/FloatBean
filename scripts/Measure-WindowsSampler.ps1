#Requires -Version 7.2
param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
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
    for ($i=0; $i -lt 240; $i++) {
        $wait = [Math]::Max(0L,40000L + $i * 120000L - $clock.ElapsedMilliseconds)
        if ($process.WaitForExit([int]$wait)) { throw "Early exit at slot $i" }
        $memory = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($process.Id)" -Property WorkingSetPrivate -ErrorAction SilentlyContinue
        $process.Refresh()
        [pscustomobject]@{
            cycle=$i+1
            pid=$process.Id
            elapsed_ms=$clock.ElapsedMilliseconds
            private_ws_bytes=$memory.WorkingSetPrivate
            private_bytes=$process.PrivateMemorySize64
            working_set_bytes=$process.WorkingSet64
            handles=$process.HandleCount
            cpu_ms=[long]$process.TotalProcessorTime.TotalMilliseconds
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
