#Requires -Version 7.2
# 使用独立工作副本。预先在本目录运行 cargo fetch --locked，计时时禁用网络。
[CmdletBinding()]
param(
    [ValidateRange(1, 30)][int]$Rounds = 5,
    [ValidateRange(1, 64)][int]$Workers = 3,
    [switch]$WithRelease,
    [switch]$DesktopSubset,
    [string]$WorkRoot = [System.IO.Path]::GetTempPath()
)

$ErrorActionPreference = 'Stop'
$base = Join-Path ([System.IO.Path]::GetFullPath($WorkRoot)) ('FloatBean-build-' + [guid]::NewGuid().ToString('N'))
$work = Join-Path $base 'verification'
New-Item -ItemType Directory -Path $work | Out-Null
foreach ($item in @('Cargo.toml','Cargo.lock','core','ui')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $item) -Destination $work -Recurse
}
if ($DesktopSubset) {
    foreach ($item in @('Cargo.toml','Cargo.lock')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot ('subset-config/' + $item)) -Destination (Join-Path $work $item) -Force
    }
}
$csv = Join-Path $base 'samples.csv'
$oldTarget = $env:CARGO_TARGET_DIR
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
$utf8 = [System.Text.UTF8Encoding]::new($false)
Write-Output "工作副本 $base"

function Measure-FloatBeanCargo {
    param([string]$Scene, [int]$Trial, [string[]]$Arguments)
    $log = Join-Path $base "$Scene-$Trial.log"
    $callArgs = $Arguments + @('--offline','--locked','-j',"$Workers")
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    & cargo @callArgs *> $log
    $exitCode = $LASTEXITCODE
    $clock.Stop()
    $elapsed = [math]::Round($clock.Elapsed.TotalMilliseconds, 1)
    $lines = @(Get-Content -LiteralPath $log)
    $units = @($lines | Where-Object {$_ -match '^\s*(Compiling|Checking)\s+'})
    $runeUnits = @($units | Where-Object {$_ -match '^\s*(Compiling|Checking)\s+rune(-|\s)'}).Count
    $record = [pscustomobject][ordered]@{
        scenario=$Scene; trial=$Trial; wall_ms=$elapsed.ToString([Globalization.CultureInfo]::InvariantCulture); exit=$exitCode
        units=$units.Count; rune_units=$runeUnits; jobs=$Workers
        command=('cargo ' + ($callArgs -join ' '))
    }
    $record | Export-Csv -LiteralPath $csv -Encoding utf8 -Append
    Write-Output "$Scene #$Trial  $elapsed ms   Rune=$runeUnits"
    if ($exitCode -ne 0) { throw "构建失败，请检查 $log" }
    if ($Scene -like 'edit_*' -and $units.Count -eq 0) { throw "源码变更未触发编译，请检查 $log" }
}

function Set-FloatBeanVariant {
    param([string]$File, [string]$Text, [string]$Token, [string]$NewToken)
    if (-not $Text.Contains($Token)) { throw "未找到预期测试字段 $Token" }
    [System.IO.File]::WriteAllText($File,$Text.Replace($Token,$NewToken),$utf8)
}

Push-Location -LiteralPath $work
try {
    $core = Join-Path $work 'core/src/lib.rs'
    $ui = Join-Path $work 'ui/src/lib.rs'
    $coreText = [System.IO.File]::ReadAllText($core)
    $uiText = [System.IO.File]::ReadAllText($ui)
    $coreTest = @('test','-p','fb-core-check','--lib')
    $allTests = @('test','--workspace','--lib')
    $check = @('check','--workspace','--all-targets')
    $build = @('build','-p','fb-ui-check','--bin','fb-link-check')
    & rustc -Vv | Out-File (Join-Path $base 'toolchain.txt')
    & cargo -V | Out-File (Join-Path $base 'toolchain.txt') -Append
    $stamp = [ordered]@{
        format = 1
        preset = $(if ($DesktopSubset) { 'desktop-subset' } else { 'default' })
        jobs = $Workers
        rounds = $Rounds
        toolchain = @(Get-Content -LiteralPath (Join-Path $base 'toolchain.txt'))
        lock_sha256 = (Get-FileHash -LiteralPath './Cargo.lock' -Algorithm SHA256).Hash
        manifest_sha256 = (Get-FileHash -LiteralPath './Cargo.toml' -Algorithm SHA256).Hash
    }
    $stamp | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $base 'samples.json') -Encoding utf8
    $env:CARGO_TARGET_DIR = Join-Path $base 'pure-target'
    Measure-FloatBeanCargo 'cold_core_test' 1 $coreTest
    foreach ($i in 1..$Rounds) { Measure-FloatBeanCargo 'warm_core_test' $i $coreTest }
    foreach ($i in 1..$Rounds) {
        $sub = if ($i % 2 -eq 1) { 'if elapsed_ms < 1' } else { 'if elapsed_ms == 0' }
        Set-FloatBeanVariant $core $coreText 'if elapsed_ms == 0' $sub
        Measure-FloatBeanCargo 'edit_core_test' $i $coreTest
    }
    [System.IO.File]::WriteAllText($core,$coreText,$utf8)
    $env:CARGO_TARGET_DIR = Join-Path $base 'check-target'
    Measure-FloatBeanCargo 'cold_check' 1 ($check + @('--timings'))
    foreach ($i in 1..$Rounds) { Measure-FloatBeanCargo 'warm_check' $i $check }
    $env:CARGO_TARGET_DIR = Join-Path $base 'dev-target'
    Measure-FloatBeanCargo 'cold_dev' 1 ($build + @('--timings'))
    foreach ($i in 1..$Rounds) { Measure-FloatBeanCargo 'warm_dev' $i $build }
    Measure-FloatBeanCargo 'tests_after_dev' 1 $allTests
    foreach ($i in 1..$Rounds) { Measure-FloatBeanCargo 'warm_workspace_test' $i $allTests }
    foreach ($i in 1..$Rounds) {
        $sub = if ($i % 2 -eq 1) { 'architecture-check-alt' } else { 'architecture-check' }
        Set-FloatBeanVariant $ui $uiText 'architecture-check' $sub
        Measure-FloatBeanCargo 'edit_ui_dev' $i $build
    }
    [System.IO.File]::WriteAllText($ui,$uiText,$utf8)
    Measure-FloatBeanCargo 'restore_ui' 1 $build
    foreach ($i in 1..$Rounds) {
        $sub = if ($i % 2 -eq 1) { 'if elapsed_ms < 1' } else { 'if elapsed_ms == 0' }
        Set-FloatBeanVariant $core $coreText 'if elapsed_ms == 0' $sub
        Measure-FloatBeanCargo 'edit_core_dev' $i $build
    }
    [System.IO.File]::WriteAllText($core,$coreText,$utf8)
    Measure-FloatBeanCargo 'restored_tests' 1 $allTests
    if ($WithRelease) {
        $env:CARGO_TARGET_DIR = Join-Path $base 'release-target'
        Measure-FloatBeanCargo 'cold_release' 1 ($build + @('--release','--timings'))
    }
    Write-Output "计时记录 $csv"
}
finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:CARGO_TERM_COLOR = $oldColor
}
