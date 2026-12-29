#Requires -Version 7.2
param([Parameter(Mandatory)][string]$Worker,[Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
$path = (Resolve-Path -LiteralPath $Worker).Path
$build = cargo test --locked --offline -p floatbean --test language_process --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'language_process' -and $_.executable }
if ($LASTEXITCODE -or !$build) { throw 'Benchmark build failed' }
$out = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
$info = [Diagnostics.ProcessStartInfo]::new($build.executable)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.Environment['FLOATBEAN_TEST_WORKER'] = $path
$info.Environment['FB_BENCH_CSV'] = Join-Path $out 'ocr.csv'
foreach ($arg in '--ignored','--exact','ocr_resources') { $info.ArgumentList.Add($arg) }
Get-FileHash $path,(Join-Path (Split-Path $path) 'fb_win.dll') |
    Select-Object @{n='file';e={Split-Path $_.Path -Leaf}},Hash | Export-Csv (Join-Path $out 'build.csv')
$process = [Diagnostics.Process]::Start($info)
$seen = @{}
try {
    while (!$process.WaitForExit(50)) {
        foreach ($p in Get-Process -Name fb-language -ErrorAction SilentlyContinue) {
            try {
                if ($p.Path -ne $path -or $p.StartTime -lt $process.StartTime -or $p.HasExited) { continue }
                $seen[$p.Id] = [pscustomobject]@{
                    pid=$p.Id
                    start=$p.StartTime.ToUniversalTime().ToString('o')
                    peak_ws_bytes=$p.PeakWorkingSet64
                    cpu_ms=$p.TotalProcessorTime.TotalMilliseconds
                    handles=$p.HandleCount
                }
            } catch { if (!$p.HasExited) { throw } } finally { $p.Dispose() }
        }
    }
    $seen.Values | Sort-Object start | Export-Csv (Join-Path $out 'worker.csv')
    $rows = Import-Csv $info.Environment['FB_BENCH_CSV']
    if ($process.ExitCode -or $seen.Count -ne 2 -or $rows.Count -ne 42) { throw 'Invalid OCR series' }
    foreach ($width in 1280,3840) {
        $group = @($rows | Where-Object width -eq $width)
        if (($group.trial -join ',') -ne (0..20 -join ',') -or
            @($group.output_hash | Sort-Object -Unique).Count -ne 1 -or
            @($group | Where-Object ok -ne 'true').Count) { throw "Invalid OCR output at width $width" }
    }
} finally { $process.Dispose() }
