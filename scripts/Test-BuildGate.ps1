#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$case = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-q6-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $case | Out-Null
try {
    $scenes = @('cold_core_test','cold_check','cold_dev','tests_after_dev','restore_ui','restored_tests','warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')
    function Write-Sample {
        param([string]$Name, [double]$SlowMs)
        $csv = Join-Path $case "$Name.csv"
        $rows = [Collections.Generic.List[object]]::new()
        foreach ($scene in $scenes) {
            $trials = if ($scene -in @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')) { 1..5 } else { 1 }
            foreach ($trial in $trials) {
                $ms = if ($scene -in @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')) { $SlowMs } else { 10 }
                $rows.Add([pscustomobject]@{ scenario=$scene; trial=$trial; wall_ms=$ms; exit=0; units=1; rune_units=0; jobs=3; command='cargo test --locked -j 3' })
            }
        }
        $rows | Export-Csv -LiteralPath $csv -NoTypeInformation -Encoding utf8
        $stamp = [ordered]@{ format=1; preset='default'; jobs=3; rounds=5; toolchain=@('rustc 1.99.1','cargo 1.99.1'); lock_sha256=('a'*64); manifest_sha256=('b'*64) }
        $stamp | ConvertTo-Json | Set-Content -LiteralPath ([IO.Path]::ChangeExtension($csv,'.json')) -Encoding utf8
        return $csv
    }
    $baseline = Write-Sample 'baseline' 1000
    $first = Write-Sample 'first' 1301
    $repeat = Write-Sample 'repeat' 1302
    $normal = Write-Sample 'normal' 1010
    & pwsh -NoProfile -File (Join-Path $root 'scripts/Compare-Build.ps1') -Baseline $baseline -Sample $first -Recheck $normal -FailOnSlowdown -ReportPath (Join-Path $case 'first-report.json') | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Q6 在首轮超线、复测恢复时错误阻断' }
    $report = Join-Path $case 'first-report.json'
    if (-not (Test-Path -LiteralPath $report)) { throw '首轮 Q6 报告缺失' }
    & pwsh -NoProfile -File (Join-Path $root 'scripts/Compare-Build.ps1') -Baseline $baseline -Sample $first -Recheck $repeat -FailOnSlowdown -ReportPath (Join-Path $case 'repeat-report.json') 2>$null | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'Q6 连续两轮超线却未阻断' }
    if (-not (Test-Path -LiteralPath (Join-Path $case 'repeat-report.json'))) { throw '阻断时未保留 Q6 报告' }
    Write-Output 'PASS q6 dual threshold and report preservation'
} finally {
    if (Test-Path -LiteralPath $case) { Remove-Item -LiteralPath $case -Recurse -Force }
}

exit 0
