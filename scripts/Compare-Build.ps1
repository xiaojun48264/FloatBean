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
$reportPathWasExplicit = $PSBoundParameters.ContainsKey('ReportPath')
$thresholdMs = 100.0
$thresholdPct = 20.0
$timed = @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')
$single = @('cold_core_test','cold_check','cold_dev','tests_after_dev','restore_ui','restored_tests')
$slowdownAllowsRune = @('cold_check','cold_dev','cold_release')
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
function Save-FloatBeanReport {
    param([string]$Path, [object]$Data)
    $resolved = [IO.Path]::GetFullPath($Path)
    $parent = Split-Path -Parent $resolved
    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    if (Test-Path -LiteralPath $resolved) {
        throw "ReportPath already exists and will not be overwritten: $resolved"
    }
    $json = $Data | ConvertTo-Json -Depth 20
    [IO.File]::WriteAllText($resolved, $json, [Text.UTF8Encoding]::new($false))
}
function Read-FloatBeanStamp {
    param([string]$Path)
    $metadataPath = [IO.Path]::ChangeExtension($Path, '.json')
    if (-not (Test-Path -LiteralPath $metadataPath -PathType Leaf)) { throw "缺少计时记录的同名元数据 $metadataPath" }
    $stamp = Get-Content -LiteralPath $metadataPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($stamp.format -ne 1 -or $stamp.preset -notin @('default','desktop-subset') -or
        $stamp.jobs -notin (1..64) -or $stamp.rounds -notin (5..30) -or
        -not $stamp.toolchain -or $stamp.lock_sha256 -notmatch '^[0-9a-fA-F]{64}$' -or
        $stamp.manifest_sha256 -notmatch '^[0-9a-fA-F]{64}$' -or
        @($stamp.toolchain | Where-Object { $_ -match '^rustc 1\.99\.1' }).Count -eq 0 -or
        @($stamp.toolchain | Where-Object { $_ -match '^cargo 1\.99\.1' }).Count -eq 0 -or
        @($stamp.toolchain | Where-Object { $_ -match '^host: x86_64-pc-windows-msvc$' }).Count -eq 0) {
        throw "计时元数据不完整或工具链不符合 Rust 1.99.1 MSVC 基线 $metadataPath"
    }
    return $stamp
}
function Assert-SameStamp {
    param([object]$Expected, [object]$Actual, [string]$Label)
    if ($Expected.format -ne $Actual.format -or $Expected.preset -cne $Actual.preset -or
        $Expected.jobs -ne $Actual.jobs -or $Expected.rounds -ne $Actual.rounds -or
        ($Expected.toolchain -join "`n") -cne ($Actual.toolchain -join "`n") -or
        [string]$Expected.lock_sha256 -ine [string]$Actual.lock_sha256 -or
        [string]$Expected.manifest_sha256 -ine [string]$Actual.manifest_sha256) {
        throw "$Label 的并行度、轮次、特性、清单、锁文件或工具链不一致"
    }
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
        if ($row.command -notmatch '^cargo .+ -j [1-9][0-9]*$' -or [int]$row.jobs -ne $Stamp.jobs -or
            $row.command -notmatch (' -j ' + $row.jobs + '$')) { throw "命令或并行度不一致 $($row.scenario)" }
        if ($row.exit -ne '0' -or $row.units -notmatch '^\d+$' -or $row.rune_units -notmatch '^\d+$' -or
            $row.wall_ms -notmatch '^\d+(\.\d+)?$' -or [double]$row.wall_ms -le 0) { throw "失败或无效数据 $($row.scenario)" }
        $units = [long]$row.units
        $runeUnits = [long]$row.rune_units
        if ($runeUnits -gt $units) { throw "编译记录不一致 $($row.scenario)" }
        if ($row.scenario -notin $slowdownAllowsRune -and $runeUnits -gt 0) { throw "出现不应发生的 Rune 重编 $($row.scenario)" }
        if ($row.scenario -in $slowdownAllowsRune -and $runeUnits -eq 0) { throw "缺少 Rune 编译记录 $($row.scenario)" }
        if ($row.scenario -like 'edit_*' -and $units -lt 1) { throw "源码变更未触发编译 $($row.scenario)" }
    }
    foreach ($scene in $timed) {
        $sceneRows = @($rows | Where-Object scenario -eq $scene)
        $command = [string]$sceneRows[0].command
        if (@($sceneRows | Where-Object { [string]$_.command -cne $command }).Count -gt 0) {
            throw "同一场景的命令身份不一致 $scene"
        }
    }
    return $rows
}
function Assert-SameCommands {
    param([object[]]$Expected, [object[]]$Actual, [string]$Label)
    $expectedByKey = @{}
    foreach ($row in $Expected) { $expectedByKey["$($row.scenario)|$($row.trial)"] = [string]$row.command }
    $actualKeys = @{}
    foreach ($row in $Actual) {
        $key = "$($row.scenario)|$($row.trial)"
        $actualKeys[$key] = $true
        if (-not $expectedByKey.ContainsKey($key) -or $expectedByKey[$key] -cne [string]$row.command) {
            throw "$Label 命令身份与基线不一致 $key"
        }
    }
    if ($expectedByKey.Count -ne $actualKeys.Count -or @($expectedByKey.Keys | Where-Object { -not $actualKeys.ContainsKey($_) }).Count -gt 0) {
        throw "$Label 场景集合与基线不一致"
    }
}
function Get-FloatBeanMedian {
    param([object[]]$Rows)
    [double[]]$numbers = @($Rows | ForEach-Object { [double]::Parse($_.wall_ms, [Globalization.CultureInfo]::InvariantCulture) } | Sort-Object)
    $m = [int][math]::Floor($numbers.Count / 2)
    if ($numbers.Count % 2 -eq 1) { return $numbers[$m] }
    return ($numbers[$m - 1] + $numbers[$m]) / 2
}
try {
    if ($reportPathWasExplicit) {
        $explicitReportPath = [IO.Path]::GetFullPath($ReportPath)
        if (Test-Path -LiteralPath $explicitReportPath) {
            throw "ReportPath already exists and will not be overwritten: $explicitReportPath"
        }
    }
    $basePath = [IO.Path]::GetFullPath($Baseline)
    $samplePath = [IO.Path]::GetFullPath($Sample)
    if (-not (Test-Path -LiteralPath $basePath -PathType Leaf) -or -not (Test-Path -LiteralPath $samplePath -PathType Leaf)) { throw '基线或样本 CSV 不存在' }
    $baseStamp = Read-FloatBeanStamp $basePath
    $sampleStamp = Read-FloatBeanStamp $samplePath
    $baseRows = Read-FloatBeanRows $basePath $baseStamp
    $sampleRows = Read-FloatBeanRows $samplePath $sampleStamp
    Assert-SameStamp $baseStamp $sampleStamp '样本'
    Assert-SameCommands $baseRows $sampleRows '样本'
    $recheckRows = $null
    $recheckStamp = $null
    if ($Recheck) {
        $recheckPath = [IO.Path]::GetFullPath($Recheck)
        if (-not (Test-Path -LiteralPath $recheckPath -PathType Leaf)) { throw '复测 CSV 不存在' }
        $recheckStamp = Read-FloatBeanStamp $recheckPath
        $recheckRows = Read-FloatBeanRows $recheckPath $recheckStamp
        Assert-SameStamp $baseStamp $recheckStamp '复测'
        Assert-SameCommands $baseRows $recheckRows '复测'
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
        if ($null -ne $recheckRows) {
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
    if (-not $ReportPath) {
        $samplePathForReport = [IO.Path]::GetFullPath($Sample)
        $sampleParent = Split-Path -Parent $samplePathForReport
        $sampleStem = [IO.Path]::GetFileNameWithoutExtension($samplePathForReport)
        $stamp = Get-Date -Format 'yyyyMMdd-HHmmssfff'
        $ReportPath = Join-Path $sampleParent ("$sampleStem.q6-$stamp-$([guid]::NewGuid().ToString('N')).json")
    }
    Save-FloatBeanReport -Path $ReportPath -Data $report
    Write-Output "Q6 report $([IO.Path]::GetFullPath($ReportPath))"
}
if ($failed) { exit 1 }
