#Requires -Version 7.2
# 两份 CSV 必须来自相同主机、工具链、功能集和并行数。冷构建按原始记录展示。
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Sample,
    [string]$Baseline = (Join-Path $PSScriptRoot 'results/default-j3.csv'),
    [switch]$FailOnSlowdown
)
$ErrorActionPreference = 'Stop'
$old = @(Import-Csv -LiteralPath $Baseline -Encoding utf8)
$new = @(Import-Csv -LiteralPath $Sample -Encoding utf8)
function Read-FloatBeanStamp {
    param([string]$Path)
    $name = [System.IO.Path]::ChangeExtension($Path, '.json')
    if (-not (Test-Path -LiteralPath $name -PathType Leaf)) { throw "缺少计时记录的同名元数据 $name" }
    $stamp = Get-Content -LiteralPath $name -Raw -Encoding utf8 | ConvertFrom-Json
    if ($stamp.format -ne 1 -or $stamp.preset -notin @('default','desktop-subset') -or
        $stamp.jobs -notin (1..64) -or $stamp.rounds -notin (5..30) -or
        -not $stamp.toolchain -or $stamp.lock_sha256 -notmatch '^[0-9a-f]{64}$' -or
        $stamp.manifest_sha256 -notmatch '^[0-9a-f]{64}$') { throw "计时元数据不完整 $name" }
    return $stamp
}
$left = Read-FloatBeanStamp -Path $Baseline
$right = Read-FloatBeanStamp -Path $Sample
if ($left.jobs -ne $right.jobs -or $left.preset -cne $right.preset -or
    $left.lock_sha256 -ne $right.lock_sha256 -or $left.manifest_sha256 -ne $right.manifest_sha256 -or
    ($left.toolchain -join ' ') -cne ($right.toolchain -join ' ')) { throw '并行度、特性、清单、锁文件或工具链不一致，请单独建立基线' }

$timed = @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')
function Get-FloatBeanMedian {
    param([object[]]$Rows)
    [double[]]$numbers = @($Rows | ForEach-Object { [double]::Parse($_.wall_ms, [Globalization.CultureInfo]::InvariantCulture) } | Sort-Object)
    $m = [int][math]::Floor($numbers.Count / 2)
    if ($numbers.Count % 2 -eq 1) { return $numbers[$m] }
    return ($numbers[$m - 1] + $numbers[$m]) / 2
}

foreach ($dataset in @(@{rows=$new; meta=$right},@{rows=$old; meta=$left})) {
    $rows = $dataset.rows
    if ($rows.Count -eq 0) { throw '空计时集' }
    $single = @('cold_core_test','cold_check','cold_dev','tests_after_dev','restore_ui','restored_tests')
    $known = $timed + $single + @('cold_release')
    if (@($rows | Where-Object scenario -eq 'cold_release').Count -gt 1) { throw '发布构建样本重复' }
    foreach ($scene in $single) {
        if (@($rows | Where-Object scenario -eq $scene).Count -ne 1) { throw "缺少或重复 $scene" }
    }
    foreach ($scene in $timed) {
        $trials = @($rows | Where-Object scenario -eq $scene | ForEach-Object { [int]$_.trial } | Sort-Object)
        if (($trials -join ',') -ne ((1..$dataset.meta.rounds) -join ',')) { throw "试次与元数据不一致 $scene" }
    }
    foreach ($row in $rows) {
        if ($row.scenario -cnotin $known -or $row.trial -notmatch '^[1-9][0-9]*$' -or
            ($row.scenario -notin $timed -and $row.trial -ne '1')) { throw "未知场景或无效序号 $($row.scenario)" }
        if ([int]$row.jobs -ne $dataset.meta.jobs -or $row.command -notmatch (' -j ' + $row.jobs + '$')) { throw '命令与声明的并行度不一致' }
        if ($row.exit -ne '0' -or $row.units -notmatch '^\d+$' -or $row.rune_units -notmatch '^\d+$' -or $row.wall_ms -notmatch '^\d+(\.\d+)?$' -or [double]$row.wall_ms -le 0) { throw "失败或无效数据 $($row.scenario)" }
        if ($row.scenario -notin @('cold_check','cold_dev','cold_release') -and [int]$row.rune_units -gt 0) {
            throw "出现不应发生的 Rune 重编 $($row.scenario)"
        }
        if ([int]$row.rune_units -gt [int]$row.units -or
            ($row.scenario -in @('cold_check','cold_dev','cold_release') -and [int]$row.rune_units -eq 0)) {
            throw "编译记录不一致 $($row.scenario)"
        }
        if ($row.scenario -like 'edit_*' -and [int]$row.units -lt 1) { throw "变更没有触发编译 $($row.scenario)" }
    }
}
$slow = @()
foreach ($name in $timed) {
    $a = @($old | Where-Object scenario -eq $name)
    $b = @($new | Where-Object scenario -eq $name)
    foreach ($set in @(@{rows=$a},@{rows=$b})) {
        $rows = $set.rows
        if ($rows.Count -lt 5 -or @($rows.trial | Sort-Object -Unique).Count -ne $rows.Count) { throw "需至少五条唯一记录 $name" }
        if (@($rows | Where-Object { $_.jobs -ne $a[0].jobs -or $_.command -ne $a[0].command }).Count) { throw "命令或并行度不一致 $name" }
    }
    $baseMs = Get-FloatBeanMedian -Rows $a
    $nowMs = Get-FloatBeanMedian -Rows $b
    $delta = $nowMs - $baseMs
    $status = if ($delta -gt [math]::Max(100.0, $baseMs * 0.20)) { $slow += $name; '复测' } else { '通过' }
    [pscustomobject]@{ scenario=$name; baseline_ms=$baseMs; sample_ms=$nowMs; change_pct=[math]::Round(100*$delta/$baseMs,1); result=$status }
}
if ($slow.Count -gt 0) {
    $message = '超过复测阈值 ' + ($slow -join ', ')
    if ($FailOnSlowdown) { throw $message }
    Write-Warning $message
}
