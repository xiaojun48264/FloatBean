#Requires -Version 7.2
param([Parameter(Mandatory)][string]$Worker,[Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
$workerPath = (Resolve-Path -LiteralPath $Worker).Path
$build = cargo test --locked --offline -p floatbean --test language_process --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'language_process' -and $_.executable }
if ($LASTEXITCODE -or !$build) { throw 'Benchmark build failed' }
$out = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Path $out | Out-Null
$csv = Join-Path $out 'language.csv'
$info = [Diagnostics.ProcessStartInfo]::new($build.executable)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.Environment['FLOATBEAN_TEST_WORKER'] = $workerPath
$info.Environment['FB_BENCH_CSV'] = $csv
foreach ($arg in '--ignored','--exact','language_baseline') { $info.ArgumentList.Add($arg) }
$process = [Diagnostics.Process]::Start($info)
$clock = [Diagnostics.Stopwatch]::StartNew()
$resources = Join-Path $out 'worker.csv'
try {
    while (!$process.WaitForExit(200)) {
        foreach ($workerProcess in Get-Process -Name fb-language -ErrorAction SilentlyContinue) {
            if ($workerProcess.Path -ne $workerPath -or $workerProcess.StartTime -lt $process.StartTime) { continue }
            [pscustomobject]@{
                ms=$clock.ElapsedMilliseconds
                pid=$workerProcess.Id
                private_bytes=$workerProcess.PrivateMemorySize64
                working_set_bytes=$workerProcess.WorkingSet64
                handles=$workerProcess.HandleCount
            } | Export-Csv -Append -LiteralPath $resources
        }
    }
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
} finally { $process.Dispose() }
