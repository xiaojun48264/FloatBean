#Requires -Version 7.2
# 仅使用随附样本制作临时副本，验证对比脚本能拒绝错误输入。无需执行 Cargo。
$ErrorActionPreference='Stop'
$caseRoot = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-guard-' + [guid]::NewGuid().ToString('N'))
$results = Join-Path $PSScriptRoot 'results'
$judge = Join-Path $PSScriptRoot 'Compare-Build.ps1'
New-Item -ItemType Directory -Path $caseRoot | Out-Null
try {
$baseline=Join-Path $results 'default-j3.csv'
function Confirm-FloatBeanRefusal {
    param([string]$CaseName, [string]$Path, [string]$ErrorPattern)
    $fail=''
    try { & $judge -Baseline $baseline -Sample $Path -FailOnSlowdown | Out-Null }catch{ $fail=$_.Exception.Message }
    if (-not $fail -or $fail -notmatch $ErrorPattern){throw "错误不符合预期 $CaseName $fail"}
    Write-Output "PASS $CaseName"
}
foreach($name in @('empty','miss','exit','unused','rune','zero','slow','jobs','repeated','check','command','metadata','toolchain','rounds')){
    $x=@(Import-Csv -LiteralPath $baseline)
    $m=Get-Content -LiteralPath "$results/default-j3.json" -Raw | ConvertFrom-Json
    $errorPattern = switch($name) {
        'empty' {$x[1].wall_ms = ''; '无效数据'}
        'miss' {$x=@($x|Where-Object scenario -ne 'edit_core_test');'试次'}
        'exit' {$x[1].exit='1';'无效数据'}
        'unused' {$x[6].units='0';'变更没有触发编译'}
        'rune' {$x[7].rune_units='1';'Rune 重编'}
        'zero' {$x[2].wall_ms='0';'无效数据'}
        'slow' {foreach($r in $x){if($r.scenario -eq 'edit_core_test'){$r.wall_ms='5000'}}; '超过复测阈值'}
        'jobs' {$x[2].jobs='14';'并行度'}
        'repeated' {$x[2].trial='1';'试次'}
        'check' {$x=@($x|Where-Object scenario -ne 'cold_dev');'缺少或重复'}
        'command' {$x[3].command=$x[3].command.Replace('test','check');'命令或并行度'}
        'metadata' {$m.lock_sha256='0'*64;'锁文件'}
        'toolchain' {$m.toolchain[0]='rustc modified';'工具链'}
        'rounds' {$m.rounds=4;'元数据不完整'}
    }
    $x|Export-Csv -LiteralPath "$caseRoot/guard-$name.csv" -Encoding utf8
    $m|ConvertTo-Json -Depth 5|Set-Content -LiteralPath "$caseRoot/guard-$name.json" -Encoding utf8
    Confirm-FloatBeanRefusal -CaseName $name -Path "$caseRoot/guard-$name.csv" -ErrorPattern $errorPattern
}
Confirm-FloatBeanRefusal 'wrong preset' "$results/subset-j3.csv" '特性'
Confirm-FloatBeanRefusal 'wrong jobs' "$results/repeat-j8.csv" '并行度'

# Format 2 production comparison must retain the Language hot scenario in the Full scope.
$productionJudge = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../scripts/Compare-Build.ps1'))
$productionBaseline = Join-Path $results 'production-baseline.csv'
$productionReport = Join-Path $caseRoot 'production-language-report.json'
@(& $productionJudge -Baseline $productionBaseline -Sample $productionBaseline -ReportPath $productionReport 2>&1) | Out-Null
$productionData = Get-Content -LiteralPath $productionReport -Raw | ConvertFrom-Json
if (-not $productionData.passed) { throw "生产格式 2 基线比较失败: $($productionData.error)" }
if (@($productionData.scenarios | Where-Object scenario -eq 'warm_language_binary').Count -ne 1) {
    throw '生产格式 2 比较未包含 Language 热场景'
}
Write-Output 'PASS production Language comparison scene'

} finally {
    if ([IO.Path]::GetFileName($caseRoot) -match '^FloatBean-guard-[0-9a-f]{32}$' -and
        [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($caseRoot)) -eq [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar)) {
        Get-ChildItem -LiteralPath $caseRoot -File | Where-Object { $_.Name -match '^guard-[a-z]+\.(csv|json)$' } | ForEach-Object { Remove-Item -LiteralPath $_.FullName }
        if (-not (Get-ChildItem -LiteralPath $caseRoot -Force)) { Remove-Item -LiteralPath $caseRoot }
    }
}
