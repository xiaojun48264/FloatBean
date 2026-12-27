#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Sample,
    [string]$Recheck,
    [switch]$FailOnSlowdown,
    [switch]$AllowBuildInputMismatch,
    [string]$ReportPath = ''
)
$ErrorActionPreference = 'Stop'
$reportPathWasExplicit = $PSBoundParameters.ContainsKey('ReportPath')
$thresholdMs = 100.0
$thresholdPct = 20.0
$timed = @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev')
$single = @('cold_core_test','cold_check','cold_dev','tests_after_dev','restore_ui','restored_tests')
$affectedTimed = @('warm_affected')
$affectedSingle = @('cold_affected')
$languageTimed = @('warm_language_binary')
$languageSingle = @('language_binary')
$slowdownAllowsRune = @('cold_check','cold_dev','cold_affected','cold_release')
$known = $timed + $single + $affectedTimed + $affectedSingle + $languageTimed + $languageSingle + @('cold_release')
$phaseColumns = @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms','cache_hit','phase_status','phase_reason','affected_packages')
$report = [ordered]@{
    format = 1
    threshold_ms = $thresholdMs
    threshold_pct = $thresholdPct
    consecutive_rounds_required = 2
    baseline = [IO.Path]::GetFullPath($Baseline)
    sample = [IO.Path]::GetFullPath($Sample)
    recheck = if ($Recheck) { [IO.Path]::GetFullPath($Recheck) } else { $null }
    phase_columns = $phaseColumns
    cold_builds_descriptive_only = $true
    affected_packages = @()
    cache_key = $null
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
    if ($stamp.format -notin @(1,2) -or $stamp.preset -notin @('default','desktop-subset') -or
        $stamp.jobs -notin (1..64) -or $stamp.rounds -notin (5..30) -or
        -not $stamp.toolchain -or $stamp.lock_sha256 -notmatch '^[0-9a-fA-F]{64}$' -or
        $stamp.manifest_sha256 -notmatch '^[0-9a-fA-F]{64}$' -or
        @($stamp.toolchain | Where-Object { $_ -match '^rustc 1\.99\.1' }).Count -eq 0 -or
        @($stamp.toolchain | Where-Object { $_ -match '^cargo 1\.99\.1' }).Count -eq 0 -or
        @($stamp.toolchain | Where-Object { $_ -match '^host: x86_64-pc-windows-msvc$' }).Count -eq 0) {
        throw "计时元数据不完整或工具链不符合 Rust 1.99.1 MSVC 基线 $metadataPath"
    }
    if ($stamp.format -eq 2 -and ([string]$stamp.scope -notin @('Core','UI','Windows','Language','Full') -or
        [string]::IsNullOrWhiteSpace([string]$stamp.cache_key) -or @($stamp.scope_packages).Count -eq 0 -or
        @($stamp.affected_packages).Count -eq 0 -or
        $stamp.build_input_sha256 -notmatch '^[0-9a-fA-F]{64}$' -or @($stamp.input_files).Count -eq 0)) {
        throw "分阶段计时元数据缺少范围、缓存键或受影响包 $metadataPath"
    }
    return $stamp
}
function Assert-SameStamp {
    param([object]$Expected, [object]$Actual, [string]$Label, [switch]$StrictBuildInput)
    $sameStrictFormat2Stamp = $true
    if ($Expected.format -eq 2) {
        $expectedPackages = @($Expected.affected_packages | ForEach-Object { [string]$_ } | Sort-Object)
        $actualPackages = @($Actual.affected_packages | ForEach-Object { [string]$_ } | Sort-Object)
        $expectedScopePackages = @($Expected.scope_packages | ForEach-Object { [string]$_ } | Sort-Object)
        $actualScopePackages = @($Actual.scope_packages | ForEach-Object { [string]$_ } | Sort-Object)
        $sameStrictFormat2Stamp = [string]$Expected.scope -ceq [string]$Actual.scope -and
            (($expectedPackages -join ',') -ceq ($actualPackages -join ',')) -and
            (($expectedScopePackages -join ',') -ceq ($actualScopePackages -join ','))
    }
    if ($Expected.format -ne $Actual.format -or $Expected.preset -cne $Actual.preset -or
        $Expected.jobs -ne $Actual.jobs -or $Expected.rounds -ne $Actual.rounds -or
        ($Expected.toolchain -join "`n") -cne ($Actual.toolchain -join "`n") -or
        [string]$Expected.lock_sha256 -ine [string]$Actual.lock_sha256 -or
        [string]$Expected.manifest_sha256 -ine [string]$Actual.manifest_sha256 -or
        ($Expected.format -eq 2 -and -not $sameStrictFormat2Stamp) -or
        ($Expected.format -eq 2 -and ($StrictBuildInput -or -not $AllowBuildInputMismatch) -and
            ([string]$Expected.build_input_sha256 -ine [string]$Actual.build_input_sha256 -or
             [string]$Expected.cache_key -cne [string]$Actual.cache_key))) {
        throw "$Label 的格式、并行度、轮次、范围、特性、清单、锁文件或工具链不一致"
    }
}
function Read-PhaseStatus {
    param([object]$Row, [string]$Scenario)
    $raw = [string]$Row.phase_status
    if ([string]::IsNullOrWhiteSpace($raw)) { throw "缺少分阶段状态 $Scenario" }
    $status = @{}
    foreach ($entry in ($raw -split ';')) {
        $parts = $entry -split '=', 2
        if ($parts.Count -ne 2 -or $parts[0] -notin @('compile','link','queue','test','cache_restore') -or
            $parts[1] -notmatch '^(measured|invalid:.+)$') {
            throw "无效分阶段状态 $Scenario"
        }
        $status[$parts[0]] = $parts[1]
    }
    foreach ($name in @('compile','link','queue','test','cache_restore')) {
        if (-not $status.ContainsKey($name)) { throw "缺少分阶段状态 $name $Scenario" }
    }
    return $status
}
function Read-PhaseReason {
    param([object]$Row, [string]$Scenario)
    $raw = [string]$Row.phase_reason
    if ([string]::IsNullOrWhiteSpace($raw)) { throw "缺少分阶段原因 $Scenario" }
    $allowed = @{
        compile = @('cargo_unit_duration','timing_unavailable')
        link = @('terminal_link','no_link_stage','timing_unavailable')
        queue = @('cargo_concurrency_wait','timing_unavailable')
        test = @('command_elapsed_minus_cargo_critical_path','no_test_command','timing_unavailable')
        cache_restore = @('warm_command_elapsed','no_cache_hit','test_command_no_independent_restore','timing_unavailable')
    }
    $reason = @{}
    foreach ($entry in ($raw -split ';')) {
        $parts = $entry -split '=', 2
        if ($parts.Count -ne 2 -or -not $allowed.ContainsKey($parts[0]) -or
            $allowed[$parts[0]] -notcontains $parts[1] -or $reason.ContainsKey($parts[0])) {
            throw "无效分阶段原因 $Scenario"
        }
        $reason[$parts[0]] = $parts[1]
    }
    foreach ($name in @('compile','link','queue','test','cache_restore')) {
        if (-not $reason.ContainsKey($name)) { throw "缺少分阶段原因 $name $Scenario" }
    }
    return $reason
}
function Requires-RuneCompilation {
    param([object]$Row, [object]$Stamp)
    if ($Row.scenario -notin $slowdownAllowsRune) { return $false }
    if ($Row.scenario -ne 'cold_affected' -or $Stamp.format -ne 2) { return $true }
    $affectedPackages = @($Stamp.affected_packages | ForEach-Object { [string]$_ } | Where-Object { $_ })
    if ($affectedPackages.Count -eq 0) { return $true }
    return @($affectedPackages | Where-Object { $_ -in @('fb-ui', 'floatbean') }).Count -gt 0
}
function Read-FloatBeanRows {
    param([string]$Path, [object]$Stamp)
    $rows = @(Import-Csv -LiteralPath $Path -Encoding utf8)
    if ($rows.Count -eq 0) { throw "空计时集 $Path" }
    $requiredSingle = @($single)
    $requiredTimed = @($timed)
    if ($Stamp.format -eq 2) {
        switch ([string]$Stamp.scope) {
            'Core' { $requiredSingle = @('cold_core_test'); $requiredTimed = @('warm_core_test','edit_core_test') }
            'Language' { $requiredSingle = @('language_binary'); $requiredTimed = @('warm_language_binary') }
            'UI' { $requiredSingle = @('cold_check','cold_dev','tests_after_dev'); $requiredTimed = @('warm_check','warm_dev','warm_workspace_test','edit_ui_dev') }
            'Windows' { $requiredSingle = @('cold_check','cold_dev','tests_after_dev'); $requiredTimed = @('warm_check','warm_dev','warm_workspace_test') }
            'Full' { $requiredSingle += 'language_binary'; $requiredTimed += 'warm_language_binary' }
            default { }
        }
        $requiredSingle += 'cold_affected'
        $requiredTimed += 'warm_affected'
    }
    if (@($rows | Where-Object scenario -eq 'cold_release').Count -gt 1) { throw "发布构建样本重复 $Path" }
    foreach ($scene in $requiredSingle) {
        if (@($rows | Where-Object scenario -eq $scene).Count -ne 1) { throw "缺少或重复 $scene" }
    }
    foreach ($scene in $requiredTimed) {
        $trials = @($rows | Where-Object scenario -eq $scene | ForEach-Object { [int]$_.trial } | Sort-Object)
        if (($trials -join ',') -ne ((1..$Stamp.rounds) -join ',')) { throw "试次与元数据不一致 $scene" }
    }
    foreach ($row in $rows) {
        if ($row.scenario -cnotin $known -or $row.trial -notmatch '^[1-9][0-9]*$' -or
            ($row.scenario -notin ($timed + $affectedTimed + $languageTimed) -and $row.trial -ne '1')) { throw "未知场景或无效序号 $($row.scenario)" }
        if ($row.command -notmatch '^cargo .+ -j [1-9][0-9]*$' -or [int]$row.jobs -ne $Stamp.jobs -or
            $row.command -notmatch (' -j ' + $row.jobs + '$')) { throw "命令或并行度不一致 $($row.scenario)" }
        if ($row.exit -ne '0' -or $row.units -notmatch '^\d+$' -or $row.rune_units -notmatch '^\d+$' -or
            $row.wall_ms -notmatch '^\d+(\.\d+)?$' -or [double]$row.wall_ms -le 0) { throw "失败或无效数据 $($row.scenario)" }
        $units = [long]$row.units
        $runeUnits = [long]$row.rune_units
        if ($runeUnits -gt $units) { throw "编译记录不一致 $($row.scenario)" }
        $allowsColdCoreRune = $Stamp.format -eq 2 -and [string]$Stamp.scope -eq 'Full' -and $row.scenario -eq 'cold_core_test'
        if ($row.scenario -notin $slowdownAllowsRune -and -not $allowsColdCoreRune -and $runeUnits -gt 0) { throw "出现不应发生的 Rune 重编 $($row.scenario)" }
        if ((Requires-RuneCompilation $row $Stamp) -and $runeUnits -eq 0) { throw "缺少 Rune 编译记录 $($row.scenario)" }
        if ($row.scenario -like 'edit_*' -and $units -lt 1) { throw "源码变更未触发编译 $($row.scenario)" }
        if ($Stamp.format -eq 2) {
            $names = @($row.PSObject.Properties.Name)
            foreach ($column in $phaseColumns) {
                if ($column -notin $names) { throw "缺少分阶段计时列 $column $($row.scenario)" }
            }
            $phaseStatus = Read-PhaseStatus $row $row.scenario
            $phaseReason = Read-PhaseReason $row $row.scenario
            $phaseNames = @{ compile_ms='compile'; link_ms='link'; queue_ms='queue'; test_ms='test'; cache_restore_ms='cache_restore' }
            foreach ($column in $phaseNames.Keys) {
                $value = [string]$row.$column
                $name = $phaseNames[$column]
                if ($value -match '^invalid:.+') {
                    throw "无效分阶段计时 $($row.scenario)"
                }
                if ($value -notmatch '^\d+(\.\d+)?$' -or [double]$value -lt 0 -or $phaseStatus[$name] -ne 'measured') {
                    $label = switch ($column) { 'compile_ms' { '编译阶段' } 'link_ms' { '链接阶段' } 'queue_ms' { '排队阶段' } 'test_ms' { '测试阶段' } default { '缓存恢复阶段' } }
                    throw "无效${label}计时 $($row.scenario)"
                }
                if ($column -eq 'compile_ms' -and $units -gt 0 -and [double]$value -le 0) {
                    throw "无效编译阶段计时 $($row.scenario)"
                }
            }
            $linkMs = [double]$row.link_ms
            if (($linkMs -eq 0 -and $phaseReason.link -ne 'no_link_stage') -or
                ($linkMs -gt 0 -and $phaseReason.link -ne 'terminal_link')) {
                throw "链接阶段计时与原因不一致 $($row.scenario)"
            }
            if ($row.cache_hit -notin @('0','1')) { throw "无效缓存命中标记 $($row.scenario)" }
            $actualPackages = @(([string]$row.affected_packages) -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ } | Sort-Object -Unique)
            $expectedPackages = @($Stamp.affected_packages | ForEach-Object { [string]$_ } | Sort-Object -Unique)
            if (($actualPackages -join ',') -cne ($expectedPackages -join ',')) { throw "受影响包与计时元数据不一致 $($row.scenario)" }
            if ($row.scenario -like 'warm_*' -and ($row.cache_hit -ne '1' -or $units -gt 0)) {
                throw "缓存污染导致热构建重新编译 $($row.scenario)"
            }
        }
    }
    foreach ($scene in ($timed + $affectedTimed + $languageTimed)) {
        $sceneRows = @($rows | Where-Object scenario -eq $scene)
        if ($sceneRows.Count -eq 0) { continue }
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
function Get-FloatBeanPhaseMedian {
    param([object[]]$Rows, [string]$Column)
    if (@($Rows | Where-Object { [string]$_.$Column -match '^invalid:' }).Count -gt 0) { return $null }
    return Get-FloatBeanMedian @($Rows | ForEach-Object { [pscustomobject]@{ wall_ms = $_.$Column } })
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
    $report.format = $baseStamp.format
    $report.affected_packages = @($baseStamp.affected_packages)
    $report.cache_key = if ($baseStamp.format -eq 2) { [string]$baseStamp.cache_key } else { $null }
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
        # The baseline override is deliberately one-way. A recheck must replay the
        # exact sample build input so a passing second round cannot come from a
        # different scope, toolchain, cache or source tree.
        Assert-SameStamp $sampleStamp $recheckStamp '复测' -StrictBuildInput
        Assert-SameCommands $baseRows $recheckRows '复测'
    }
    $compareScenes = @($timed)
    if ($baseStamp.format -eq 2) {
        switch ([string]$baseStamp.scope) {
            'Core' { $compareScenes = @('warm_core_test','edit_core_test') }
            'Language' { $compareScenes = @('warm_language_binary') }
            'UI' { $compareScenes = @('warm_check','warm_dev','warm_workspace_test','edit_ui_dev') }
            'Windows' { $compareScenes = @('warm_check','warm_dev','warm_workspace_test') }
            'Full' { $compareScenes = @('warm_core_test','edit_core_test','warm_check','warm_dev','warm_workspace_test','edit_ui_dev','edit_core_dev','warm_language_binary') }
            default { }
        }
    }
    if ($baseStamp.format -eq 2) {
        $compareScenes += @($affectedTimed | Where-Object { @($baseRows | Where-Object scenario -eq $_).Count -gt 0 })
    }
    foreach ($scene in $compareScenes) {
        $baseMedian = Get-FloatBeanMedian @($baseRows | Where-Object scenario -eq $scene)
        $sampleMedian = Get-FloatBeanMedian @($sampleRows | Where-Object scenario -eq $scene)
        $sampleDelta = $sampleMedian - $baseMedian
        $samplePct = if ($baseMedian -eq 0) { 0 } else { 100.0 * $sampleDelta / $baseMedian }
        $sampleSlow = $sampleDelta -gt $thresholdMs -and $samplePct -gt $thresholdPct
        $sampleMetricSummary = $null
        $baseMetricSummary = $null
        if ($baseStamp.format -eq 2) {
            $baseMetricSummary = [ordered]@{}
            $sampleMetricSummary = [ordered]@{}
            foreach ($column in @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms')) {
                $baseMetricSummary[$column] = Get-FloatBeanPhaseMedian @($baseRows | Where-Object scenario -eq $scene) $column
                $sampleMetricSummary[$column] = Get-FloatBeanPhaseMedian @($sampleRows | Where-Object scenario -eq $scene) $column
            }
            $baseMetricSummary['cache_hit'] = @($baseRows | Where-Object scenario -eq $scene | ForEach-Object { [int]$_.cache_hit } | Sort-Object | Select-Object -Last 1)
            $sampleMetricSummary['cache_hit'] = @($sampleRows | Where-Object scenario -eq $scene | ForEach-Object { [int]$_.cache_hit } | Sort-Object | Select-Object -Last 1)
        }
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
        $report.scenarios += [ordered]@{ scenario=$scene; baseline_ms=$baseMedian; sample_ms=$sampleMedian; sample_delta_ms=$sampleDelta; sample_change_pct=[math]::Round($samplePct,1); baseline_metrics=$baseMetricSummary; sample_metrics=$sampleMetricSummary; recheck_ms=$recheckMedian; recheck_delta_ms=$recheckDelta; recheck_change_pct=if($null -eq $recheckPct){$null}else{[math]::Round($recheckPct,1)}; result=$result }
        if ($blocked) { $report.blocked = $true }
    }
    foreach ($scene in ($single + $affectedSingle + @('cold_release'))) {
        $baseCold = @($baseRows | Where-Object scenario -eq $scene)
        $sampleCold = @($sampleRows | Where-Object scenario -eq $scene)
        if ($baseCold.Count -eq 0 -or $sampleCold.Count -eq 0) { continue }
        $report.scenarios += [ordered]@{
            scenario=$scene
            baseline_ms=(Get-FloatBeanMedian $baseCold)
            sample_ms=(Get-FloatBeanMedian $sampleCold)
            sample_delta_ms=((Get-FloatBeanMedian $sampleCold) - (Get-FloatBeanMedian $baseCold))
            sample_change_pct=$null
            baseline_metrics=$null
            sample_metrics=$null
            recheck_ms=$null
            recheck_delta_ms=$null
            recheck_change_pct=$null
            result='descriptive'
        }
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
