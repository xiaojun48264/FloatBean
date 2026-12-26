#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateRange(1,30)][int]$Rounds = 5,
    [ValidateRange(1,64)][int]$Workers = 3,
    [switch]$WithRelease,
    [string]$WorkRoot = [IO.Path]::GetTempPath(),
    [string]$OutputDirectory = ''
)
$ErrorActionPreference = 'Stop'
$source = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$base = Join-Path ([IO.Path]::GetFullPath($WorkRoot)) ('FloatBean-production-build-' + [guid]::NewGuid().ToString('N'))
$work = Join-Path $base 'workspace'
New-Item -ItemType Directory -Force -Path $work | Out-Null
foreach ($item in @('Cargo.toml','Cargo.lock','rust-toolchain.toml','crates')) {
    Copy-Item -LiteralPath (Join-Path $source $item) -Destination $work -Recurse
}
$out = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { $base }
New-Item -ItemType Directory -Force -Path $out | Out-Null
$csv = Join-Path $out 'samples.csv'
$stampPath = Join-Path $out 'samples.json'
$reportPath = Join-Path $out 'measurement-report.json'
$oldTarget = $env:CARGO_TARGET_DIR
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
$utf8 = [Text.UTF8Encoding]::new($false)
$rows = [Collections.Generic.List[object]]::new()
$report = [ordered]@{ format = 1; passed = $false; workspace = $work; output = $out; rounds = $Rounds; workers = $Workers; rows = 0 }
function Invoke-BuildCommand {
    param([string]$Scene, [int]$Trial, [string[]]$Arguments)
    $log = Join-Path $base "$Scene-$Trial.log"
    $callArgs = @($Arguments) + @('--offline','--locked','-j',"$Workers")
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Push-Location $work
    try { & cargo @callArgs *> $log; $exitCode = $LASTEXITCODE } finally { Pop-Location }
    $clock.Stop()
    $elapsed = [math]::Round($clock.Elapsed.TotalMilliseconds, 1)
    $lines = if (Test-Path -LiteralPath $log) { @(Get-Content -LiteralPath $log) } else { @() }
    $units = @($lines | Where-Object { $_ -match '^\s*(Compiling|Checking)\s+' })
    $runeUnits = @($units | Where-Object { $_ -match '^\s*(Compiling|Checking)\s+rune(-|\s)' }).Count
    $record = [pscustomobject][ordered]@{ scenario=$Scene; trial=$Trial; wall_ms=$elapsed.ToString([Globalization.CultureInfo]::InvariantCulture); exit=$exitCode; units=$units.Count; rune_units=$runeUnits; jobs=$Workers; command=('cargo ' + ($callArgs -join ' ')) }
    $rows.Add($record)
    $record | Export-Csv -LiteralPath $csv -Encoding utf8 -Append
    Write-Output "$Scene #$Trial $elapsed ms Rune=$runeUnits"
    if ($exitCode -ne 0) { throw "构建失败，请检查 $log" }
    if ($Scene -like 'edit_*' -and $units.Count -eq 0) { throw "源码变更未触发编译，请检查 $log" }
}
function Set-BuildVariant {
    param([string]$File, [string]$Text, [string]$Token, [string]$Replacement)
    if (-not $Text.Contains($Token)) { throw "未找到预期源码标记 $Token" }
    [IO.File]::WriteAllText($File, $Text.Replace($Token,$Replacement),$utf8)
}
try {
    $core = Join-Path $work 'crates/fb-core/src/lib.rs'
    $ui = Join-Path $work 'crates/fb-ui/src/lib.rs'
    $coreText = [IO.File]::ReadAllText($core)
    $uiText = [IO.File]::ReadAllText($ui)
    $coreTest = @('test','-p','fb-core','--lib')
    $allTests = @('test','--workspace','--lib')
    $check = @('check','--workspace','--all-targets')
    $build = @('build','-p','floatbean','--bin','floatbean')
    & rustc -Vv | Out-File (Join-Path $base 'toolchain.txt')
    & cargo -V | Out-File (Join-Path $base 'toolchain.txt') -Append
    $stamp = [ordered]@{ format=1; preset='default'; jobs=$Workers; rounds=$Rounds; toolchain=@(Get-Content (Join-Path $base 'toolchain.txt')); lock_sha256=(Get-FileHash (Join-Path $work 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant(); manifest_sha256=(Get-FileHash (Join-Path $work 'Cargo.toml') -Algorithm SHA256).Hash.ToLowerInvariant() }
    $stamp | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $stampPath -Encoding utf8
    $env:CARGO_TARGET_DIR = Join-Path $base 'core-target'
    Invoke-BuildCommand 'cold_core_test' 1 $coreTest
    foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_core_test' $i $coreTest }
    foreach ($i in 1..$Rounds) {
        $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }
        Set-BuildVariant $core $coreText '// architecture-check' $replacement
        Invoke-BuildCommand 'edit_core_test' $i $coreTest
        [IO.File]::WriteAllText($core,$coreText,$utf8)
    }
    $env:CARGO_TARGET_DIR = Join-Path $base 'check-target'
    Invoke-BuildCommand 'cold_check' 1 ($check + @('--timings'))
    foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_check' $i $check }
    $env:CARGO_TARGET_DIR = Join-Path $base 'dev-target'
    Invoke-BuildCommand 'cold_dev' 1 ($build + @('--timings'))
    foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_dev' $i $build }
    Invoke-BuildCommand 'tests_after_dev' 1 $allTests
    foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_workspace_test' $i $allTests }
    foreach ($i in 1..$Rounds) {
        $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }
        Set-BuildVariant $ui $uiText '// architecture-check' $replacement
        Invoke-BuildCommand 'edit_ui_dev' $i $build
        [IO.File]::WriteAllText($ui,$uiText,$utf8)
    }
    Invoke-BuildCommand 'restore_ui' 1 $build
    foreach ($i in 1..$Rounds) {
        $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }
        Set-BuildVariant $core $coreText '// architecture-check' $replacement
        Invoke-BuildCommand 'edit_core_dev' $i $build
        [IO.File]::WriteAllText($core,$coreText,$utf8)
    }
    Invoke-BuildCommand 'restored_tests' 1 $allTests
    if ($WithRelease) {
        $env:CARGO_TARGET_DIR = Join-Path $base 'release-target'
        Invoke-BuildCommand 'cold_release' 1 ($build + @('--release','--timings'))
    }
    $report.rows = $rows.Count
    $report.passed = $true
    $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $reportPath -Encoding utf8
    Write-Output "构建样本 $csv"
} catch {
    $report.error = $_.Exception.Message
    $report.rows = $rows.Count
    $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $reportPath -Encoding utf8
    Write-Error $_
    exit 1
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:CARGO_TERM_COLOR = $oldColor
}
