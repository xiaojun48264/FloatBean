#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$results = Join-Path $root 'docs/architecture/verification/results'
$baseline = Join-Path $results 'default-j3.csv'
$baselineStamp = Join-Path $results 'default-j3.json'
$judge = Join-Path $root 'scripts/Compare-Build.ps1'
$case = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-q6-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $case | Out-Null
function New-Case {
    param([string]$Name, [scriptblock]$Mutate)
    $rows = @(Import-Csv -LiteralPath $baseline)
    if ($Mutate) { & $Mutate $rows }
    $csv = Join-Path $case "$Name.csv"
    $rows | Export-Csv -LiteralPath $csv -NoTypeInformation -Encoding utf8
    Copy-Item -LiteralPath $baselineStamp -Destination (Join-Path $case "$Name.json")
    return $csv
}
function Assert-Failure {
    param([string]$Name, [string]$Sample, [string]$Pattern)
    $report = Join-Path $case "$Name-report.json"
    $output = @(& pwsh -NoProfile -File $judge -Baseline $baseline -Sample $Sample -ReportPath $report 2>&1)
    $status = $LASTEXITCODE
    if ($status -eq 0) { throw "$Name 应拒绝错误输入" }
    if (($output -join "`n") -notmatch $Pattern) { throw "$Name 错误不符合预期: $($output -join ' ')" }
    if (-not (Test-Path -LiteralPath $report -PathType Leaf)) { throw "$Name 失败时未保留报告" }
    Write-Output "PASS $Name"
}
try {
    Assert-Failure 'rune-hot' (New-Case 'rune-hot' { param($rows) ($rows | Where-Object scenario -eq 'warm_core_test' | Select-Object -First 1).rune_units = 1 }) 'Rune'
    Assert-Failure 'rune-edit' (New-Case 'rune-edit' { param($rows) ($rows | Where-Object scenario -eq 'edit_core_test' | Select-Object -First 1).rune_units = 1 }) 'Rune'
    Assert-Failure 'cold-rune-missing' (New-Case 'cold-rune-missing' { param($rows) ($rows | Where-Object scenario -eq 'cold_check' | Select-Object -First 1).rune_units = 0 }) 'Rune'
    Assert-Failure 'invalid-units' (New-Case 'invalid-units' { param($rows) ($rows | Where-Object scenario -eq 'cold_core_test' | Select-Object -First 1).units = '-1' }) '无效数据'
    Assert-Failure 'invalid-rune-units' (New-Case 'invalid-rune-units' { param($rows) ($rows | Where-Object scenario -eq 'cold_core_test' | Select-Object -First 1).rune_units = 'x' }) '无效数据'
    Assert-Failure 'rune-exceeds-units' (New-Case 'rune-exceeds-units' { param($rows) $row = $rows | Where-Object scenario -eq 'cold_check' | Select-Object -First 1; $row.units = '1'; $row.rune_units = '2' }) '编译记录'
    Assert-Failure 'edit-without-compilation' (New-Case 'edit-without-compilation' { param($rows) ($rows | Where-Object scenario -eq 'edit_core_test' | Select-Object -First 1).units = '0' }) '源码变更'
    Assert-Failure 'command-identity' (New-Case 'command-identity' { param($rows) ($rows | Where-Object scenario -eq 'warm_core_test' | Select-Object -First 1).command = 'cargo check --workspace --offline --locked -j 3' }) '命令'
    $metadata = New-Case 'metadata-mismatch' { param($rows) }
    $metaPath = [IO.Path]::ChangeExtension($metadata, '.json')
    $meta = Get-Content -LiteralPath $metaPath -Raw | ConvertFrom-Json
    $meta.lock_sha256 = ('0' * 64)
    $meta | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $metaPath -Encoding utf8
    Assert-Failure 'metadata-mismatch' $metadata '锁文件'

    $slow = New-Case 'slow' { param($rows) foreach ($row in $rows) { if ($row.scenario -in @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')) { $row.wall_ms = ([double]$row.wall_ms + 500).ToString([Globalization.CultureInfo]::InvariantCulture) } } }
    $normal = New-Case 'normal' { param($rows) }
    $firstReport = Join-Path $case 'first-report.json'
    & pwsh -NoProfile -File $judge -Baseline $baseline -Sample $slow -Recheck $normal -FailOnSlowdown -ReportPath $firstReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw '首轮超线、复测恢复时错误阻断' }
    if (-not (Test-Path -LiteralPath $firstReport -PathType Leaf)) { throw '首轮 Q6 报告缺失' }
    $repeatReport = Join-Path $case 'repeat-report.json'
    & pwsh -NoProfile -File $judge -Baseline $baseline -Sample $slow -Recheck $slow -FailOnSlowdown -ReportPath $repeatReport 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'Q6 连续两轮超线却未阻断' }
    if (-not (Test-Path -LiteralPath $repeatReport -PathType Leaf)) { throw '阻断时未保留 Q6 报告' }
    Write-Output 'PASS q6 dual threshold and report preservation'
} finally {
    if (Test-Path -LiteralPath $case) { Remove-Item -LiteralPath $case -Recurse -Force }
}
exit 0
