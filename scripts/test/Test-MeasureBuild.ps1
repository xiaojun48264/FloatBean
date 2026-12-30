#Requires -Version 7.2
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$measure = Join-Path $root 'scripts/benchmark/Measure-Build.ps1'
$case = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-measure-timing-missing-' + [guid]::NewGuid().ToString('N'))
$fakeBin = Join-Path $case 'bin'
$workRoot = Join-Path $case 'work'
$output = Join-Path $case 'output'
New-Item -ItemType Directory -Force -Path $fakeBin, $workRoot, $output | Out-Null
$oldPath = $env:PATH
try {
    @'
@echo off
if "%1"=="-V" (
  echo cargo 1.99.1
  exit /b 0
)
if not "%FLOATBEAN_FAKE_EMPTY_UNITS%"=="1" echo Compiling fb-core v0.0.0
if not "%FLOATBEAN_FAKE_TIMING%"=="1" goto done
if not exist "%CARGO_TARGET_DIR%\cargo-timings" mkdir "%CARGO_TARGET_DIR%\cargo-timings"
if "%FLOATBEAN_FAKE_EMPTY_UNITS%"=="1" goto empty_units
if "%FLOATBEAN_FAKE_TEST_UNITS%"=="1" goto test_units
if "%FLOATBEAN_FAKE_ACTION_UNITS%"=="1" if "%1"=="build" goto build_bin
if "%FLOATBEAN_FAKE_ACTION_UNITS%"=="1" goto check_action
if "%FLOATBEAN_FAKE_NO_LINK%"=="1" goto no_link
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = [{"i":0,"name":"fb-core","mode":"compile","target":" (check)","start":0,"duration":0.001,"sections":[["frontend",{"start":0,"end":0.001}]]},{"i":1,"name":"floatbean","mode":"link","target":" (bin)","start":0.001,"duration":0.001,"sections":[]}]; const CONCURRENCY_DATA = [{"t":0,"active":1,"waiting":0,"inactive":0},{"t":0.001,"active":1,"waiting":1,"inactive":0},{"t":0.002,"active":0,"waiting":0,"inactive":0}];
goto done
:empty_units
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = []; const CONCURRENCY_DATA = [];
goto done
:test_units
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = [{"i":0,"name":"fb-core","mode":"compile","target":" (test)","start":0,"duration":0.001,"sections":null},{"i":1,"name":"fb-core","mode":"compile","target":" (lib)","start":0.001,"duration":0.001,"sections":null}]; const CONCURRENCY_DATA = [{"t":0,"active":1,"waiting":0,"inactive":0},{"t":0.002,"active":0,"waiting":0,"inactive":0}];
goto done
:no_link
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = [{"i":0,"name":"fb-core","mode":"compile","target":" (check)","start":0,"duration":0.001,"sections":[["frontend",{"start":0,"end":0.001}]]}]; const CONCURRENCY_DATA = [{"t":0,"active":1,"waiting":0,"inactive":0},{"t":0.001,"active":0,"waiting":0,"inactive":0}];
goto done
:check_action
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = [{"i":0,"name":"floatbean","mode":"link","target":"floatbean \"bin\" (check)","start":0,"duration":0.001,"sections":[]}]; const CONCURRENCY_DATA = [{"t":0,"active":1,"waiting":0,"inactive":0},{"t":0.001,"active":0,"waiting":0,"inactive":0}];
goto done
:build_bin
>"%CARGO_TARGET_DIR%\cargo-timings\cargo-timing-fake.html" echo const UNIT_DATA = [{"i":0,"name":"floatbean","mode":"link","target":"floatbean \"bin\"","start":0,"duration":0.001,"sections":[]}]; const CONCURRENCY_DATA = [{"t":0,"active":1,"waiting":0,"inactive":0},{"t":0.001,"active":0,"waiting":0,"inactive":0}];
:done
exit /b 0
'@ | Set-Content -LiteralPath (Join-Path $fakeBin 'cargo.cmd') -Encoding ascii
    @'
@echo off
if "%1"=="-Vv" (
  echo rustc 1.99.1 (58cf8f9c3 2026-10-13)
  echo binary: rustc
  echo commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67
  echo commit-date: 2026-10-13
  echo host: x86_64-pc-windows-msvc
  echo release: 1.99.1
  echo LLVM version: 23.1.1
  exit /b 0
)
exit /b 0
'@ | Set-Content -LiteralPath (Join-Path $fakeBin 'rustc.cmd') -Encoding ascii
    $env:PATH = "$fakeBin;$oldPath"
    & pwsh -NoProfile -File $measure -Scope Core -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $output -ChangedPath 'crates/fb-core/src/lib.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the timing-missing regression fixture' }
    $sample = Join-Path $output 'samples.csv'
    if (-not (Test-Path -LiteralPath $sample -PathType Leaf)) { throw 'Measure-Build did not produce samples.csv' }
    $rows = @(Import-Csv -LiteralPath $sample)
    if ($rows.Count -eq 0) { throw 'Measure-Build produced no timing-missing rows' }
    foreach ($row in $rows) {
        foreach ($column in @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms')) {
            if ([string]$row.$column -notmatch '^invalid:timing_unavailable$') {
                throw "timing-missing output fabricated $column for $($row.scenario)"
            }
        }
        if ([string]$row.phase_status -notmatch '^compile=invalid:timing_unavailable;link=invalid:timing_unavailable;queue=invalid:timing_unavailable;test=invalid:timing_unavailable;cache_restore=invalid:timing_unavailable$') {
            throw "timing-missing phase status is not explicit for $($row.scenario)"
        }
    }
    Write-Output 'PASS timing-missing metrics remain explicitly invalid'
    $availableOutput = Join-Path $case 'available-output'
    $env:FLOATBEAN_FAKE_TIMING = '1'
    & pwsh -NoProfile -File $measure -Scope Core -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $availableOutput -ChangedPath 'crates/fb-core/src/lib.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the timing-available regression fixture' }
    $availableRows = @(Import-Csv -LiteralPath (Join-Path $availableOutput 'samples.csv'))
    if ($availableRows.Count -eq 0) { throw 'Measure-Build produced no timing-available rows' }
    foreach ($row in $availableRows) {
        foreach ($column in @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms')) {
            if ([string]$row.$column -notmatch '^\d+(\.\d+)?$') {
                throw "timing-available $column metric is invalid for $($row.scenario)"
            }
        }
        if ([string]$row.phase_status -notmatch '^compile=measured;link=measured;queue=measured;test=measured;cache_restore=measured$') {
            throw "timing-available phase status is not fully measured for $($row.scenario)"
        }
        if ([string]$row.phase_reason -notmatch 'link=terminal_link') {
            throw "timing-available output did not record the terminal link reason for $($row.scenario)"
        }
    }
    Write-Output 'PASS timing-available metrics are measured from Cargo and command timing'
    $noLinkOutput = Join-Path $case 'no-link-output'
    $env:FLOATBEAN_FAKE_NO_LINK = '1'
    & pwsh -NoProfile -File $measure -Scope Core -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $noLinkOutput -ChangedPath 'crates/fb-core/src/lib.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the no-link regression fixture' }
    $noLinkRows = @(Import-Csv -LiteralPath (Join-Path $noLinkOutput 'samples.csv'))
    foreach ($row in $noLinkRows) {
        if ([string]$row.link_ms -ne '0' -or [string]$row.phase_reason -notmatch '(^|;)link=no_link_stage(;|$)') {
            throw "no-link output did not record an explicit measured no-link phase for $($row.scenario)"
        }
    }
    Write-Output 'PASS no-link phases are measured zero with an explicit reason'
    $testUnitsOutput = Join-Path $case 'test-units-output'
    $env:FLOATBEAN_FAKE_TEST_UNITS = '1'
    & pwsh -NoProfile -File $measure -Scope Core -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $testUnitsOutput -ChangedPath 'crates/fb-core/src/lib.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the test-unit null-sections fixture' }
    $testUnitRows = @(Import-Csv -LiteralPath (Join-Path $testUnitsOutput 'samples.csv'))
    foreach ($row in $testUnitRows) {
        if ([string]$row.link_ms -ne '0' -or [string]$row.phase_reason -notmatch '(^|;)link=no_link_stage(;|$)') {
            throw "test-unit null-sections output misclassified compiler work as link for $($row.scenario)"
        }
    }
    Write-Output 'PASS test units with null sections remain compile work'
    $actionOutput = Join-Path $case 'action-output'
    Remove-Item Env:FLOATBEAN_FAKE_TEST_UNITS -ErrorAction SilentlyContinue
    $env:FLOATBEAN_FAKE_ACTION_UNITS = '1'
    & pwsh -NoProfile -File $measure -Scope Language -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $actionOutput -ChangedPath 'crates/fb-language/src/main.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the Cargo action-marker fixture' }
    $actionRows = @(Import-Csv -LiteralPath (Join-Path $actionOutput 'samples.csv'))
    $checkRows = @($actionRows | Where-Object { $_.scenario -in @('cold_affected','warm_affected') })
    if ($checkRows.Count -eq 0) { throw 'Cargo action-marker fixture produced no check rows' }
    foreach ($row in $checkRows) {
        if ([string]$row.link_ms -ne '0' -or [string]$row.phase_reason -notmatch '(^|;)link=no_link_stage(;|$)') {
            throw "Cargo (check) target was misclassified as a terminal link for $($row.scenario)"
        }
    }
    $buildRows = @($actionRows | Where-Object { $_.scenario -in @('language_binary','warm_language_binary') })
    if ($buildRows.Count -eq 0) { throw 'Cargo build fixture produced no binary rows' }
    foreach ($row in $buildRows) {
        if ([double]$row.link_ms -le 0 -or [string]$row.phase_reason -notmatch '(^|;)link=terminal_link(;|$)') {
            throw "Cargo build bin target was not classified as a terminal link for $($row.scenario)"
        }
    }
    Write-Output 'PASS Cargo check targets exclude terminal links while build bins retain them'
    $emptyOutput = Join-Path $case 'empty-units-output'
    $env:FLOATBEAN_FAKE_EMPTY_UNITS = '1'
    & pwsh -NoProfile -File $measure -Scope Language -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $emptyOutput -ChangedPath 'crates/fb-language/src/main.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the empty-unit cache fixture' }
    $emptyRows = @(Import-Csv -LiteralPath (Join-Path $emptyOutput 'samples.csv'))
    foreach ($row in $emptyRows) {
        foreach ($column in @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms')) {
            if ([string]$row.$column -notmatch '^\d+(\.\d+)?$') { throw "empty-unit $column metric is invalid for $($row.scenario)" }
        }
        if ([string]$row.phase_status -notmatch '^compile=measured;link=measured;queue=measured;test=measured;cache_restore=measured$') { throw "empty-unit phase status is not measured for $($row.scenario)" }
    }
    if (@($emptyRows | Where-Object { $_.scenario -like 'warm_*' -and $_.cache_hit -ne '1' }).Count -gt 0) { throw 'empty-unit warm cache hit was not recorded' }
    Write-Output 'PASS empty Cargo timing reports measure cache restore from command timing'
} finally {
    $env:PATH = $oldPath
    Remove-Item Env:FLOATBEAN_FAKE_TIMING -ErrorAction SilentlyContinue
    Remove-Item Env:FLOATBEAN_FAKE_NO_LINK -ErrorAction SilentlyContinue
    Remove-Item Env:FLOATBEAN_FAKE_TEST_UNITS -ErrorAction SilentlyContinue
    Remove-Item Env:FLOATBEAN_FAKE_ACTION_UNITS -ErrorAction SilentlyContinue
    Remove-Item Env:FLOATBEAN_FAKE_EMPTY_UNITS -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $case) { Remove-Item -LiteralPath $case -Recurse -Force }
}
