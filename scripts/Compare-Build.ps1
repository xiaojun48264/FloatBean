#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Sample,
    [string]$Recheck,
    [switch]$FailOnSlowdown,
    [string]$ReportPath = ''
)
$ErrorActionPreference = 'Stop'
$thresholdMs = 100.0
$thresholdPct = 20.0
$timed = @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')
$single = @('cold_core_test','cold_check','cold_dev','tests_after_dev','restore_ui','restored_tests')
$known = $timed + $single + @('cold_release')
$report = [ordered]@{
    format = 1
    threshold_ms = $thresholdMs
    threshold_pct = $thresholdPct
    consecutive_rounds_required = 2
    baseline = [IO.Path]::GetFullPath($Baseline)
    sample = [IO.Path]::GetFullPath($Sample)
    recheck = if ($Recheck) { [IO.Path]::GetFullPath($Recheck) } else { $null }
    scenarios = @()
    blocked = $false
    passed = $false
}
$failed = $false
function Read-FloatBeanStamp {
    param([string]$Path)
    $metadataPath = [IO.Path]::ChangeExtension($Path, '.json')
    if (-not (Test-Path -LiteralPath $metadataPath -PathType Leaf)) { throw "缺少计时记录的同名元数据 $metadataPath" }
    $stamp = Get-Content -LiteralPath $metadataPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($stamp.format -ne 1 -or $stamp.preset -notin @('default','desktop-subset') -or
        $stamp.jobs -notin (1..64) -or $stamp.rounds -notin (5..30) -or
        -not $stamp.toolchain -or $stamp.lock_sha256 -notmatch '^[0-9a-f]{64}$' -or
        $stamp.manifest_sha256 -notmatch '^[0-9a-f]{64}$') { throw "计时元数据不完整 $metadataPath" }
    return $stamp
}
function Read-FloatBeanRows {
    param([string]$Path, [object]$Stamp)
    $rows = @(Import-Csv -LiteralPath $Path -Encoding utf8)
    if ($rows.Count -eq 0) { throw "空计时集 $Path" }
    if (@($rows | Where-Object scenario -eq 'cold_release').Count -gt 1) { throw "发布构建样本重复 $Path" }
    foreach ($scene in $single) {
        if (@($rows | Where-Object scenario -eq $scene).Count -ne 1) { throw "缺少或重复 $scene" }
    }
    foreach ($scene in $timed) {
        $trials = @($rows | Where-Object scenario -eq $scene | ForEach-Object { [int]$_.trial } | Sort-Object)
        if (($trials -join ',') -ne ((1..$Stamp.rounds) -join ',')) { throw "试次与元数据不一致 $scene" }
    }
    foreach ($row in $rows) {
        if ($row.scenario -cnotin $known -or $row.trial -notmatch '^[1-9][0-9]*$' -or
            ($row.scenario -notin $timed -and $row.trial -ne '1')) { throw "未知场景或无效序号 $($row.scenario)" }
        if ([int]$row.jobs -ne $Stamp.jobs -or $row.command -notmatch (' -j ' + $row.jobs + '$')) { throw "命令或并行度不一致 $($row.scenario)" }
        if ($row.exit -ne '0' -or $row.units -notmatch '^\d+$' -or $row.rune_units -notmatch '^\d+$' -or
            $row.wall_ms -notmatch '^\d+(\.\d+)?$' -or [double]$row.wall_ms -le 0) { throw "失败或无效数据 $($row.scenario)" }
        if ($row.scenario -like 'edit_*' -and [int]$row.units -lt 1) { throw "源码变更未触发编译 $($row.scenario)" }
    }
    return $rows
}
function Get-FloatBeanMedian {
    param([object[]]$Rows)
    [double[]]$numbers = @($Rows | ForEach-Object { [double]::Parse($_.wall_ms, [Globalization.CultureInfo]::InvariantCulture) } | Sort-Object)
    $m = [int][math]::Floor($numbers.Count / 2)
    if ($numbers.Count % 2 -eq 1) { return $numbers[$m] }
    return ($numbers[$m - 1] + $numbers[$m]) / 2
}
try {
    $basePath = [IO.Path]::GetFullPath($Baseline)
    $samplePath = [IO.Path]::GetFullPath($Sample)
    if (-not (Test-Path -LiteralPath $basePath -PathType Leaf) -or -not (Test-Path -LiteralPath $samplePath -PathType Leaf)) { throw '基线或样本 CSV 不存在' }
    $baseStamp = Read-FloatBeanStamp $basePath
    $sampleStamp = Read-FloatBeanStamp $samplePath
    $baseRows = Read-FloatBeanRows $basePath $baseStamp
    $sampleRows = Read-FloatBeanRows $samplePath $sampleStamp
    $sets = @(@{ label = 'sample'; stamp = $sampleStamp; rows = $sampleRows })
    if ($baseStamp.jobs -ne $sampleStamp.jobs -or $baseStamp.preset -cne $sampleStamp.preset -or
        $baseStamp.lock_sha256 -ne $sampleStamp.lock_sha256 -or $baseStamp.manifest_sha256 -ne $sampleStamp.manifest_sha256 -or
        ($baseStamp.toolchain -join ' ') -cne ($sampleStamp.toolchain -join ' ')) { throw '并行度、特性、清单、锁文件或工具链不一致，请单独建立基线' }
    if ($Recheck) {
        $recheckPath = [IO.Path]::GetFullPath($Recheck)
        if (-not (Test-Path -LiteralPath $recheckPath -PathType Leaf)) { throw '复测 CSV 不存在' }
        $recheckStamp = Read-FloatBeanStamp $recheckPath
        $recheckRows = Read-FloatBeanRows $recheckPath $recheckStamp
        if ($baseStamp.jobs -ne $recheckStamp.jobs -or $baseStamp.preset -cne $recheckStamp.preset -or
            $baseStamp.lock_sha256 -ne $recheckStamp.lock_sha256 -or $baseStamp.manifest_sha256 -ne $recheckStamp.manifest_sha256 -or
            ($baseStamp.toolchain -join ' ') -cne ($recheckStamp.toolchain -join ' ')) { throw '复测的工具链、清单、锁文件或并行度不一致' }
        $sets += @{ label = 'recheck'; stamp = $recheckStamp; rows = $recheckRows }
    }
    foreach ($scene in $timed) {
        $baseMedian = Get-FloatBeanMedian @($baseRows | Where-Object scenario -eq $scene)
        $sampleMedian = Get-FloatBeanMedian @($sampleRows | Where-Object scenario -eq $scene)
        $sampleDelta = $sampleMedian - $baseMedian
        $samplePct = if ($baseMedian -eq 0) { 0 } else { 100.0 * $sampleDelta / $baseMedian }
        $sampleSlow = $sampleDelta -gt $thresholdMs -and $samplePct -gt $thresholdPct
        $recheckSlow = $false
        $recheckMedian = $null
        $recheckDelta = $null
        $recheckPct = $null
        if ($Recheck) {
            $recheckMedian = Get-FloatBeanMedian @($recheckRows | Where-Object scenario -eq $scene)
            $recheckDelta = $recheckMedian - $baseMedian
            $recheckPct = if ($baseMedian -eq 0) { 0 } else { 100.0 * $recheckDelta / $baseMedian }
            $recheckSlow = $recheckDelta -gt $thresholdMs -and $recheckPct -gt $thresholdPct
        }
        $blocked = $sampleSlow -and $recheckSlow
        $result = if ($blocked) { 'blocked' } elseif ($sampleSlow) { 'remeasure' } else { 'pass' }
        $report.scenarios += [ordered]@{ scenario=$scene; baseline_ms=$baseMedian; sample_ms=$sampleMedian; sample_delta_ms=$sampleDelta; sample_change_pct=[math]::Round($samplePct,1); recheck_ms=$recheckMedian; recheck_delta_ms=$recheckDelta; recheck_change_pct=if($null -eq $recheckPct){$null}else{[math]::Round($recheckPct,1)}; result=$result }
        if ($blocked) { $report.blocked = $true }
    }
    if ($report.blocked -and $FailOnSlowdown) { throw 'Q6 双阈值在连续两轮中均超线' }
    $report.passed = $true
    if ($report.blocked) { Write-Warning 'Q6 双阈值在连续两轮中均超线' } elseif (@($report.scenarios | Where-Object result -eq 'remeasure').Count) { Write-Warning 'Q6 首轮超线，需要独立复测' }
    $report.scenarios | ForEach-Object { [pscustomobject]$_ }
} catch {
    $failed = $true
    $report.error = $_.Exception.Message
    Write-Error $_
} finally {
    if (-not $ReportPath) { $ReportPath = [IO.Path]::ChangeExtension([IO.Path]::GetFullPath($Sample), '.q6.json') }
    $report | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $ReportPath -Encoding utf8
    Write-Output "Q6 report $ReportPath"
}
if ($failed) { exit 1 }
