#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Core','Full')][string]$Scope = 'Core',
    [ValidateRange(1,64)][int]$Workers = 3
)
$ErrorActionPreference = 'Stop'
$expectedRev = 'fe9b5cfd5409a32d66958d3ecad4645197ae2c75'
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
Push-Location -LiteralPath $PSScriptRoot
try {
    $raw = & cargo metadata --format-version 1 --locked --offline
    if ($LASTEXITCODE -ne 0) { throw '无法解析锁定依赖。首次验证前执行 cargo fetch --locked。' }
    $meta = ConvertFrom-Json -InputObject ($raw -join [Environment]::NewLine) -Depth 90
    $core = @($meta.packages | Where-Object name -eq 'fb-core-check')
    $ui = @($meta.packages | Where-Object name -eq 'fb-ui-check')
    if ($core.Count -ne 1 -or $ui.Count -ne 1) { throw '缺少唯一的核心包或界面包' }
    $node = @($meta.resolve.nodes | Where-Object id -eq $core[0].id)
    if ($node.Count -ne 1 -or @($node[0].deps).Count -ne 0) { throw '核心验证包必须无外部依赖' }
    $rune = @($meta.packages | Where-Object name -eq 'rune')
    $from = "git+https://github.com/anomalyco/rune?rev=$expectedRev#$expectedRev"
    if ($rune.Count -ne 1 -or $rune[0].source -cne $from) { throw 'Rune 来源或提交与评审基线不符' }
    $uiNode = @($meta.resolve.nodes | Where-Object id -eq $ui[0].id)
    if ($uiNode.Count -ne 1 -or @($uiNode[0].dependencies).Count -ne 2 -or $rune[0].id -notin $uiNode[0].dependencies -or $core[0].id -notin $uiNode[0].dependencies) { throw 'UI 验证包必须依赖核心包及固定的 Rune' }
    Write-Output '依赖检查通过'
    $required = Get-Content -LiteralPath './required-tests.txt' -Encoding UTF8
    if (@($required | Where-Object { $_ -cnotmatch '^fb-(core|ui)-check tests::[a-z0-9_]+$' }).Count -or
        @($required | Sort-Object -Unique).Count -ne $required.Count) { throw '用例清单有无效项或重复项' }
    $packages = @('fb-core-check')
    if ($Scope -eq 'Full') {
        & cargo check --workspace --all-targets --offline --locked -j $Workers
        if ($LASTEXITCODE -ne 0) { throw '工作区检查失败' }
        & cargo build -p fb-ui-check --bin fb-link-check --offline --locked -j $Workers
        if ($LASTEXITCODE -ne 0) { throw 'Rune 样本链接失败' }
        $packages += 'fb-ui-check'
    }
    foreach ($pkg in $packages) {
        $actual = @(& cargo test --locked --offline --lib -p $pkg -j $Workers -- --test-threads=1)
        $status = $LASTEXITCODE
        $actual | Write-Output
        if ($status -ne 0) { throw "$pkg 回归失败" }
        $expected = @($required | Where-Object { $_.StartsWith($pkg + ' ') } | ForEach-Object {($_ -split ' ')[1]})
        if ($expected.Count -eq 0) { throw "$pkg 缺少基线" }
        foreach ($test in $expected) {
            if ("test $test ... ok" -cnotin $actual) { throw "用例缺失、被忽略或未通过 $pkg $test" }
        }
    }
} finally {
    Pop-Location
    $env:CARGO_TERM_COLOR = $oldColor
}
