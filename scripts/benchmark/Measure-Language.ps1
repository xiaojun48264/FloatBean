#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Baseline','OcrResources')][string]$Target = 'Baseline',
    [Parameter(Mandatory)][string]$Worker,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$workerPath = (Resolve-Path -LiteralPath $Worker).Path
$build = cargo test --locked --offline -p floatbean --test language_process --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'language_process' -and $_.executable }
if ($LASTEXITCODE -or !$build) { throw 'Benchmark build failed' }

$out = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Path $out | Out-Null

$testName = if ($Target -eq 'Baseline') { 'language_baseline' } else { 'ocr_resources' }
$csvName = if ($Target -eq 'Baseline') { 'language.csv' } else { 'ocr.csv' }
$csv = Join-Path $out $csvName

$info = [Diagnostics.ProcessStartInfo]::new($build.executable)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.Environment['FLOATBEAN_TEST_WORKER'] = $workerPath
$info.Environment['FB_BENCH_CSV'] = $csv
foreach ($arg in '--ignored','--exact',$testName) { $info.ArgumentList.Add($arg) }

if ($Target -eq 'OcrResources') {
    Get-FileHash $workerPath,(Join-Path (Split-Path $workerPath) 'fb_win.dll') |
        Select-Object @{n='file';e={Split-Path $_.Path -Leaf}},Hash | Export-Csv (Join-Path $out 'build.csv')
}

$process = [Diagnostics.Process]::Start($info)
$clock = [Diagnostics.Stopwatch]::StartNew()
$resources = Join-Path $out 'worker.csv'
$seen = @{}
$pollMs = if ($Target -eq 'Baseline') { 200 } else { 50 }
try {
    while (!$process.WaitForExit($pollMs)) {
        foreach ($p in Get-Process -Name fb-language -ErrorAction SilentlyContinue) {
            try {
                if ($p.Path -ne $workerPath -or $p.StartTime -lt $process.StartTime -or $p.HasExited) { continue }
                if ($Target -eq 'Baseline') {
                    [pscustomobject]@{
                        ms = $clock.ElapsedMilliseconds
                        pid = $p.Id
                        private_bytes = $p.PrivateMemorySize64
                        working_set_bytes = $p.WorkingSet64
                        handles = $p.HandleCount
                    } | Export-Csv -Append -LiteralPath $resources
                } else {
                    $seen[$p.Id] = [pscustomobject]@{
                        pid = $p.Id
                        start = $p.StartTime.ToUniversalTime().ToString('o')
                        peak_ws_bytes = $p.PeakWorkingSet64
                        cpu_ms = $p.TotalProcessorTime.TotalMilliseconds
                        handles = $p.HandleCount
                    }
                }
            } catch { if (!$p.HasExited) { throw } } finally { $p.Dispose() }
        }
    }
    if ($Target -eq 'Baseline') {
        if ($process.ExitCode -or !(Test-Path $resources)) { throw 'Worker benchmark failed or unsampled' }
        $rows = Import-Csv $csv
        foreach ($stage in 'ocr','translation') {
            $samples = @($rows | Where-Object stage -eq $stage)
            if ($samples.Count -ne 51 -or @($samples.epoch | Sort-Object -Unique).Count -ne 1 -or 'false' -in $samples.ok) {
                throw "Invalid or interrupted series for $stage"
            }
            $errors = @($samples | Where-Object content_check -eq 'false').Count
            if ($errors) { Write-Warning "$stage content checks failed $errors of 51" }
            $warm = @($samples | Where-Object trial -ne '0' | ForEach-Object { [long]$_.elapsed_us } | Sort-Object)
            Write-Output "$stage cold_us=$($samples[0].elapsed_us) warm_p95_us=$($warm[47])"
        }
    } else {
        $seen.Values | Sort-Object start | Export-Csv $resources
        $rows = Import-Csv $csv
        if ($process.ExitCode -or $seen.Count -ne 2 -or $rows.Count -ne 42) { throw 'Invalid OCR series' }
        foreach ($width in 1280,3840) {
            $group = @($rows | Where-Object width -eq $width)
            if (($group.trial -join ',') -ne (0..20 -join ',') -or
                @($group.pid | Sort-Object -Unique).Count -ne 1 -or 'false' -in $group.ok) {
                throw "Invalid OCR group for width $width"
            }
            $warm = @($group | Where-Object trial -ne '0' | ForEach-Object { [long]$_.elapsed_us } | Sort-Object)
            $workerRow = $seen[[int]$group[0].pid]
            Write-Output "width=$width cold_us=$($group[0].elapsed_us) warm_p95_us=$($warm[18]) peak_ws_mb=$([Math]::Round($workerRow.peak_ws_bytes/1MB,1)) cpu_ms=$([Math]::Round($workerRow.cpu_ms,1))"
        }
    }
} finally { $process.Dispose() }
