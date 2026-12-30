#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$ReportDirectory = ''
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$judge = Join-Path $root 'scripts/benchmark/Compare-Build.ps1'
$productionBaseline = Join-Path $root 'scripts/benchmark/baselines/production-baseline.csv'
$case = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-build-gate-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $case | Out-Null
$persistentReports = if ($ReportDirectory) { [IO.Path]::GetFullPath($ReportDirectory) } else { $case }
New-Item -ItemType Directory -Force -Path $persistentReports | Out-Null

# Build a self-contained Format 1 seed fixture for negative and dual-threshold tests.
$baseline = Join-Path $case 'seed-f1.csv'
$baselineStamp = Join-Path $case 'seed-f1.json'
$seedRows = [Collections.Generic.List[object]]::new()
function Add-SeedRow([string]$Scenario, [int]$Trial, [string]$WallMs, [int]$Units, [int]$RuneUnits, [string]$Command) {
    $seedRows.Add([pscustomobject][ordered]@{
        scenario = $Scenario; trial = "$Trial"; wall_ms = $WallMs; exit = '0'
        units = "$Units"; rune_units = "$RuneUnits"; jobs = '3'; command = $Command
    })
}
Add-SeedRow 'cold_core_test' 1 '800.0' 5 0 'cargo test -p fb-core --offline --locked -j 3'
foreach ($t in 1..5) { Add-SeedRow 'warm_core_test' $t '120.0' 0 0 'cargo test -p fb-core --offline --locked -j 3' }
foreach ($t in 1..5) { Add-SeedRow 'edit_core_test' $t '260.0' 2 0 'cargo test -p fb-core --offline --locked -j 3' }
Add-SeedRow 'cold_check' 1 '4500.0' 40 8 'cargo check --workspace --offline --locked -j 3'
foreach ($t in 1..5) { Add-SeedRow 'warm_check' $t '150.0' 0 0 'cargo check --workspace --offline --locked -j 3' }
Add-SeedRow 'cold_dev' 1 '6200.0' 42 8 'cargo build --workspace --offline --locked -j 3'
foreach ($t in 1..5) { Add-SeedRow 'warm_dev' $t '180.0' 0 0 'cargo build --workspace --offline --locked -j 3' }
Add-SeedRow 'tests_after_dev' 1 '900.0' 6 0 'cargo test --workspace --offline --locked -j 3'
foreach ($t in 1..5) { Add-SeedRow 'warm_workspace_test' $t '220.0' 0 0 'cargo test --workspace --offline --locked -j 3' }
foreach ($t in 1..5) { Add-SeedRow 'edit_ui_dev' $t '480.0' 2 0 'cargo build --workspace --offline --locked -j 3' }
Add-SeedRow 'restore_ui' 1 '460.0' 2 0 'cargo build --workspace --offline --locked -j 3'
foreach ($t in 1..5) { Add-SeedRow 'edit_core_dev' $t '520.0' 4 0 'cargo build --workspace --offline --locked -j 3' }
Add-SeedRow 'restored_tests' 1 '780.0' 4 0 'cargo test --workspace --offline --locked -j 3'
$seedRows | Export-Csv -LiteralPath $baseline -NoTypeInformation -Encoding utf8
[ordered]@{
    format = 1
    flags_sha256 = '06CD2C59A26476A626D8C35CFB88F95B6F65510DCC4CEA3D5F1DCA497AFD55C0'
    preset = 'default'
    jobs = 3
    rounds = 5
    toolchain = @(
        'rustc 1.99.1 (58cf8f9c3 2026-10-13)'
        'host: x86_64-pc-windows-msvc'
        'cargo 1.99.1 (5f94df478 2026-08-27)'
    )
    lock_sha256 = 'fddbfe8afc3267058fc40190350e64ecf759350cd10c536c3c8c06d0578ca76e'
    manifest_sha256 = '5c59ed5dd745a800d2948d8631a8ba8d21c822d055ebc36e5f11f5797a99debe'
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $baselineStamp -Encoding utf8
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
    $report = Join-Path $persistentReports "$Name-report.json"
    $output = @(& pwsh -NoProfile -File $judge -Baseline $baseline -Sample $Sample -ReportPath $report 2>&1)
    $status = $LASTEXITCODE
    if ($status -eq 0) { throw "$Name 应拒绝错误输入" }
    if (($output -join "`n") -notmatch $Pattern) { throw "$Name 错误不符合预期: $($output -join ' ')" }
    if (-not (Test-Path -LiteralPath $report -PathType Leaf)) { throw "$Name 失败时未保留报告" }
    Write-Output "PASS $Name"
}
function Assert-MetricFailure {
    param([string]$Name, [string]$Sample, [string]$Pattern)
    $report = Join-Path $persistentReports "$Name-report.json"
    $output = @(& pwsh -NoProfile -File $judge -Baseline $metricBaseline -Sample $Sample -ReportPath $report 2>&1)
    $status = $LASTEXITCODE
    if ($status -eq 0) { throw "$Name 应拒绝错误输入" }
    if (($output -join "`n") -notmatch $Pattern) { throw "$Name 错误不符合预期: $($output -join ' ')" }
    if (-not (Test-Path -LiteralPath $report -PathType Leaf)) { throw "$Name 失败时未保留报告" }
    Write-Output "PASS $Name"
}
function New-MetricCase {
    param([string]$Name, [scriptblock]$Mutate)
    $rows = @(Import-Csv -LiteralPath $baseline)
    foreach ($row in $rows) {
        $isWarm = $row.scenario -like 'warm_*' -and [int]$row.units -eq 0
        $row | Add-Member -NotePropertyName compile_ms -NotePropertyValue '1' -Force
        $row | Add-Member -NotePropertyName link_ms -NotePropertyValue '1' -Force
        $row | Add-Member -NotePropertyName queue_ms -NotePropertyValue '0' -Force
        $row | Add-Member -NotePropertyName test_ms -NotePropertyValue '1' -Force
        $row | Add-Member -NotePropertyName cache_restore_ms -NotePropertyValue '0' -Force
        $row | Add-Member -NotePropertyName cache_hit -NotePropertyValue ($(if ($isWarm) { '1' } else { '0' })) -Force
        $row | Add-Member -NotePropertyName phase_status -NotePropertyValue 'compile=measured;link=measured;queue=measured;test=measured;cache_restore=measured' -Force
        $row | Add-Member -NotePropertyName phase_reason -NotePropertyValue 'compile=cargo_unit_duration;link=terminal_link;queue=cargo_concurrency_wait;test=no_test_command;cache_restore=no_cache_hit' -Force
        $row | Add-Member -NotePropertyName affected_packages -NotePropertyValue 'fb-core' -Force
    }
    $affectedRows = @($rows | Where-Object scenario -eq 'warm_check' | Select-Object -First 5 | ForEach-Object {
        $copy = [pscustomobject]@{}
        foreach ($property in $_.PSObject.Properties) { $copy | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value }
        $copy.scenario = 'warm_affected'
        $copy
    })
    $rows = @($rows) + $affectedRows
    $coldAffected = @($rows | Where-Object scenario -eq 'cold_check' | Select-Object -First 1 | ForEach-Object {
        $copy = [pscustomobject]@{}
        foreach ($property in $_.PSObject.Properties) { $copy | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value }
        $copy.scenario = 'cold_affected'
        $copy.trial = '1'
        $copy
    })
    $rows = @($rows) + $coldAffected
    $languageRows = @($rows | Where-Object scenario -eq 'warm_check' | Select-Object -First 5 | ForEach-Object {
        $copy = [pscustomobject]@{}
        foreach ($property in $_.PSObject.Properties) { $copy | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value }
        $copy.scenario = 'warm_language_binary'
        $copy
    })
    $languageSingle = @($rows | Where-Object scenario -eq 'cold_check' | Select-Object -First 1 | ForEach-Object {
        $copy = [pscustomobject]@{}
        foreach ($property in $_.PSObject.Properties) { $copy | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value }
        $copy.scenario = 'language_binary'
        $copy.trial = '1'
        $copy.units = '0'
        $copy.rune_units = '0'
        $copy
    })
    $rows = @($rows) + $languageRows + $languageSingle
    if ($Mutate) { & $Mutate $rows }
    $csv = Join-Path $case "$Name.csv"
    $rows | Export-Csv -LiteralPath $csv -NoTypeInformation -Encoding utf8
    $stamp = Get-Content -LiteralPath $baselineStamp -Raw | ConvertFrom-Json
    $stamp.format = 2
    $stamp | Add-Member -NotePropertyName scope -NotePropertyValue 'Full' -Force
    $stamp | Add-Member -NotePropertyName scope_packages -NotePropertyValue @('fb-core') -Force
    $stamp | Add-Member -NotePropertyName cache_key -NotePropertyValue 'windows-msvc|1.99.1|debug|default|3|D5191F9875E9A4C39528B8F686EF1979D57F8F7FBA6B69AE6A34066C2086E425' -Force
    $stamp | Add-Member -NotePropertyName build_input_sha256 -NotePropertyValue ('1' * 64) -Force
    $stamp | Add-Member -NotePropertyName input_files -NotePropertyValue @([pscustomobject]@{ path = 'Cargo.toml'; sha256 = ('2' * 64) }) -Force
    $stamp | Add-Member -NotePropertyName affected_packages -NotePropertyValue @('fb-core') -Force
    $stamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $case "$Name.json") -Encoding utf8
    return $csv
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
    $firstReport = Join-Path $persistentReports 'first-report.json'
    & pwsh -NoProfile -File $judge -Baseline $baseline -Sample $slow -Recheck $normal -FailOnSlowdown -ReportPath $firstReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw '首轮超线、复测恢复时错误阻断' }
    if (-not (Test-Path -LiteralPath $firstReport -PathType Leaf)) { throw '首轮 Q6 报告缺失' }
    $verdicts = (Get-Content -Raw -LiteralPath $firstReport | ConvertFrom-Json).scenarios.result
    if ('recovered' -notin $verdicts -or 'remeasure' -in $verdicts) { throw 'Incorrect recovery status' }
    $repeatReport = Join-Path $persistentReports 'repeat-report.json'
    & pwsh -NoProfile -File $judge -Baseline $baseline -Sample $slow -Recheck $slow -FailOnSlowdown -ReportPath $repeatReport 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'Q6 连续两轮超线却未阻断' }
    if (-not (Test-Path -LiteralPath $repeatReport -PathType Leaf)) { throw '阻断时未保留 Q6 报告' }
    Write-Output 'PASS q6 dual threshold and report preservation'

    $metricCase = New-MetricCase 'metrics-valid'
    $metricBaseline = $metricCase
    $metricReport = Join-Path $case 'metrics-valid-report.json'
    & pwsh -NoProfile -File $judge -Baseline $metricCase -Sample $metricCase -ReportPath $metricReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw '有效分阶段计时记录被错误拒绝' }
    $languageSlow = New-MetricCase 'language-slow' { param($rows)
        foreach ($row in @($rows | Where-Object scenario -eq 'warm_language_binary')) {
            $row.wall_ms = ([double]$row.wall_ms + 500).ToString([Globalization.CultureInfo]::InvariantCulture)
        }
    }
    $languageSlowReport = Join-Path $persistentReports 'language-slow-report.json'
    & pwsh -NoProfile -File $judge -Baseline $metricCase -Sample $languageSlow -Recheck $metricCase -FailOnSlowdown -ReportPath $languageSlowReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Language 首轮超线、复测恢复时错误阻断' }
    $languageSlowData = Get-Content -LiteralPath $languageSlowReport -Raw | ConvertFrom-Json
    if (@($languageSlowData.scenarios | Where-Object scenario -eq 'warm_language_binary').Count -ne 1) { throw 'Language 热场景未进入 Q6 报告' }
    Write-Output 'PASS Language scope comparison scene'

    Assert-MetricFailure 'all-phase-metrics-invalid' (New-MetricCase 'all-phase-metrics-invalid' { param($rows)
        foreach ($row in $rows) {
            $row.compile_ms = 'invalid:timing_unavailable'
            $row.link_ms = 'invalid:timing_unavailable'
            $row.queue_ms = 'invalid:timing_unavailable'
            $row.test_ms = 'invalid:timing_unavailable'
            $row.cache_restore_ms = 'invalid:timing_unavailable'
            $row.phase_status = 'compile=invalid:timing_unavailable;link=invalid:timing_unavailable;queue=invalid:timing_unavailable;test=invalid:timing_unavailable;cache_restore=invalid:timing_unavailable'
        }
    }) '分阶段'

    Assert-MetricFailure 'missing-phase-reason' (New-MetricCase 'missing-phase-reason' { param($rows)
        ($rows | Select-Object -First 1).phase_reason = ''
    }) 'phase_reason|分阶段原因'
    Assert-MetricFailure 'unknown-phase-reason' (New-MetricCase 'unknown-phase-reason' { param($rows)
        ($rows | Select-Object -First 1).phase_reason = 'compile=unknown_reason;link=terminal_link;queue=cargo_concurrency_wait;test=no_test_command;cache_restore=no_cache_hit'
    }) 'phase_reason|分阶段原因'
    Assert-MetricFailure 'zero-link-terminal-reason' (New-MetricCase 'zero-link-terminal-reason' { param($rows)
        $row = $rows | Select-Object -First 1
        $row.link_ms = '0'
        $row.phase_reason = 'compile=cargo_unit_duration;link=terminal_link;queue=cargo_concurrency_wait;test=no_test_command;cache_restore=no_cache_hit'
    }) '链接阶段|link_ms|phase_reason'
    Assert-MetricFailure 'positive-link-no-link-reason' (New-MetricCase 'positive-link-no-link-reason' { param($rows)
        $row = $rows | Select-Object -First 1
        $row.link_ms = '1'
        $row.phase_reason = 'compile=cargo_unit_duration;link=no_link_stage;queue=cargo_concurrency_wait;test=no_test_command;cache_restore=no_cache_hit'
    }) '链接阶段|link_ms|phase_reason'

    $productionReport = Join-Path $persistentReports 'production-baseline-self-check-report.json'
    & pwsh -NoProfile -File $judge -Baseline $productionBaseline -Sample $productionBaseline -ReportPath $productionReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Checked-in production baseline failed self-comparison' }
    $productionData = Get-Content -LiteralPath $productionReport -Raw | ConvertFrom-Json
    if (-not $productionData.passed -or @($productionData.scenarios | Where-Object scenario -eq 'warm_language_binary').Count -ne 1) {
        throw 'Checked-in production baseline missing warm_language_binary scenario'
    }
    Write-Output 'PASS checked-in production baseline self-check'

    $inputMismatchBaseline = New-MetricCase 'build-input-mismatch-baseline'
    $inputMismatchSample = New-MetricCase 'build-input-mismatch-sample'
    $inputMismatchStampPath = [IO.Path]::ChangeExtension($inputMismatchSample, '.json')
    $inputMismatchStamp = Get-Content -LiteralPath $inputMismatchStampPath -Raw | ConvertFrom-Json
    $inputMismatchStamp.cache_key = 'windows-msvc|1.99.1|debug|default|3|different-build-input'
    $inputMismatchStamp.build_input_sha256 = ('3' * 64)
    $inputMismatchStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $inputMismatchStampPath -Encoding utf8
    $mismatchWithoutFlagReport = Join-Path $persistentReports 'build-input-mismatch-without-flag-report.json'
    & pwsh -NoProfile -File $judge -Baseline $inputMismatchBaseline -Sample $inputMismatchSample -ReportPath $mismatchWithoutFlagReport 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'build_input mismatch without explicit override was accepted' }
    $mismatchWithFlagReport = Join-Path $persistentReports 'build-input-mismatch-with-flag-report.json'
    & pwsh -NoProfile -File $judge -Baseline $inputMismatchBaseline -Sample $inputMismatchSample -AllowBuildInputMismatch -ReportPath $mismatchWithFlagReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'AllowBuildInputMismatch did not permit checked-in baseline input mismatch' }
    Write-Output 'PASS explicit build input mismatch override'

    $inputMismatchRecheck = New-MetricCase 'build-input-mismatch-recheck'
    $inputMismatchRecheckStampPath = [IO.Path]::ChangeExtension($inputMismatchRecheck, '.json')
    $inputMismatchRecheckStamp = Get-Content -LiteralPath $inputMismatchRecheckStampPath -Raw | ConvertFrom-Json
    $inputMismatchRecheckStamp.cache_key = 'windows-msvc|1.99.1|debug|default|3|recheck-build-input'
    $inputMismatchRecheckStamp.build_input_sha256 = ('4' * 64)
    $inputMismatchRecheckStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $inputMismatchRecheckStampPath -Encoding utf8
    $sampleRecheckMismatchReport = Join-Path $persistentReports 'sample-recheck-build-input-mismatch-report.json'
    $sampleRecheckOutput = @(& pwsh -NoProfile -File $judge -Baseline $inputMismatchBaseline -Sample $inputMismatchSample -Recheck $inputMismatchRecheck -AllowBuildInputMismatch -ReportPath $sampleRecheckMismatchReport 2>&1)
    if ($LASTEXITCODE -eq 0) { throw 'AllowBuildInputMismatch incorrectly permitted sample↔recheck build input mismatch' }
    if (($sampleRecheckOutput -join "`n") -notmatch '复测') { throw "sample↔recheck mismatch error was not attributed to recheck: $($sampleRecheckOutput -join ' ')" }
    Write-Output 'PASS sample and recheck build input metadata must match'

    $scopeMismatchBaseline = New-MetricCase 'scope-mismatch-baseline'
    $scopeMismatchSample = New-MetricCase 'scope-mismatch-sample'
    $scopeMismatchStampPath = [IO.Path]::ChangeExtension($scopeMismatchSample, '.json')
    $scopeMismatchStamp = Get-Content -LiteralPath $scopeMismatchStampPath -Raw | ConvertFrom-Json
    $scopeMismatchStamp.scope = 'Core'
    $scopeMismatchStamp.scope_packages = @('fb-core')
    $scopeMismatchStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $scopeMismatchStampPath -Encoding utf8
    $scopeMismatchReport = Join-Path $persistentReports 'scope-mismatch-with-flag-report.json'
    & pwsh -NoProfile -File $judge -Baseline $scopeMismatchBaseline -Sample $scopeMismatchSample -AllowBuildInputMismatch -ReportPath $scopeMismatchReport 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'AllowBuildInputMismatch incorrectly permitted scope mismatch' }

    $affectedMismatchBaseline = New-MetricCase 'affected-mismatch-baseline'
    $affectedMismatchSample = New-MetricCase 'affected-mismatch-sample' { param($rows)
        foreach ($row in $rows) { $row.affected_packages = 'fb-ui' }
    }
    $affectedMismatchStampPath = [IO.Path]::ChangeExtension($affectedMismatchSample, '.json')
    $affectedMismatchStamp = Get-Content -LiteralPath $affectedMismatchStampPath -Raw | ConvertFrom-Json
    $affectedMismatchStamp.scope_packages = @('fb-ui')
    $affectedMismatchStamp.affected_packages = @('fb-ui')
    $affectedMismatchStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $affectedMismatchStampPath -Encoding utf8
    $affectedMismatchReport = Join-Path $persistentReports 'affected-mismatch-with-flag-report.json'
    & pwsh -NoProfile -File $judge -Baseline $affectedMismatchBaseline -Sample $affectedMismatchSample -AllowBuildInputMismatch -ReportPath $affectedMismatchReport 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'AllowBuildInputMismatch incorrectly permitted affected package mismatch' }
    Write-Output 'PASS build gate override keeps scope and affected packages strict'

    $coreAffected = New-MetricCase 'core-affected-without-rune' { param($rows)
        foreach ($row in $rows) { $row.affected_packages = 'fb-core' }
        foreach ($row in @($rows | Where-Object scenario -in @('cold_affected','warm_affected'))) { $row.rune_units = '0' }
    }
    $coreStampPath = [IO.Path]::ChangeExtension($coreAffected, '.json')
    $coreStamp = Get-Content -LiteralPath $coreStampPath -Raw | ConvertFrom-Json
    $coreStamp.scope = 'Core'
    $coreStamp.scope_packages = @('fb-core')
    $coreStamp.affected_packages = @('fb-core')
    $coreStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $coreStampPath -Encoding utf8
    $coreAffectedReport = Join-Path $persistentReports 'core-affected-without-rune-report.json'
    & pwsh -NoProfile -File $judge -Baseline $coreAffected -Sample $coreAffected -ReportPath $coreAffectedReport 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Core 受影响构建允许 Rune=0 时被错误拒绝' }
    Write-Output 'PASS core affected build without Rune'
    $uiAffected = New-MetricCase 'ui-affected-without-rune' { param($rows)
        foreach ($row in $rows) { $row.affected_packages = 'floatbean' }
        foreach ($row in @($rows | Where-Object scenario -eq 'cold_affected')) { $row.rune_units = '0' }
    }
    $uiStampPath = [IO.Path]::ChangeExtension($uiAffected, '.json')
    $uiStamp = Get-Content -LiteralPath $uiStampPath -Raw | ConvertFrom-Json
    $uiStamp.scope = 'Full'
    $uiStamp.scope_packages = @('fb-ui', 'floatbean')
    $uiStamp.affected_packages = @('floatbean')
    $uiStamp | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $uiStampPath -Encoding utf8
    Assert-MetricFailure 'ui-affected-without-rune' $uiAffected 'Rune'
    Assert-MetricFailure 'missing-phase-metric' (New-MetricCase 'missing-phase-metric' { param($rows) $rows[0].compile_ms = '' }) '编译阶段'
    Assert-MetricFailure 'fabricated-zero-phase-metric' (New-MetricCase 'fabricated-zero-phase-metric' { param($rows) ($rows | Where-Object scenario -eq 'cold_check' | Select-Object -First 1).compile_ms = '0' }) '编译阶段'
    Assert-MetricFailure 'cache-pollution' (New-MetricCase 'cache-pollution' { param($rows) $row = $rows | Where-Object scenario -eq 'warm_check' | Select-Object -First 1; $row.cache_hit = '0'; $row.units = '1' }) '缓存污染'
    Assert-MetricFailure 'affected-package-mismatch' (New-MetricCase 'affected-package-mismatch' { param($rows) $rows[0].affected_packages = 'fb-ui' }) '受影响包'
    $missingAffected = New-MetricCase 'missing-affected-rows' { param($rows) }
    $missingRows = @(Import-Csv -LiteralPath $missingAffected | Where-Object { $_.scenario -notin @('cold_affected','warm_affected') })
    $missingRows | Export-Csv -LiteralPath $missingAffected -NoTypeInformation -Encoding utf8
    Assert-MetricFailure 'missing-affected-rows' $missingAffected 'cold_affected'
} finally {
    if (Test-Path -LiteralPath $case) { Remove-Item -LiteralPath $case -Recurse -Force }
}
exit 0
