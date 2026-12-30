#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Core','UI','Windows','Language','Full')][string]$Scope = 'Core',
    [ValidateRange(1,64)][int]$Workers = [Math]::Min(64, [Math]::Max(1, [Environment]::ProcessorCount)),
    [string]$ManifestPath = (Join-Path $PSScriptRoot '../..' 'Cargo.toml'),
    [string]$ReportPath = '',
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$reportPathWasExplicit = $PSBoundParameters.ContainsKey('ReportPath')
if (-not $ReportPath) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmssfff'
    $ReportPath = Join-Path $PSScriptRoot '../..' 'artifacts' ("architecture-report-$stamp-$([guid]::NewGuid().ToString('N')).json")
}
$ReportPath = [IO.Path]::GetFullPath($ReportPath)
if ($reportPathWasExplicit -and (Test-Path -LiteralPath $ReportPath)) {
    throw "ReportPath already exists and will not be overwritten: $ReportPath"
}
$manifest = [IO.Path]::GetFullPath($ManifestPath)
$root = Split-Path -Parent $manifest
$report = [ordered]@{ scope = $Scope; manifest = $manifest; checks = @(); passed = $false; scope_packages = @() }
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'

function Add-ArchitectureCheck {
    param([string]$Name, [bool]$Passed, [string]$Detail)
    $script:report.checks += [ordered]@{ name = $Name; passed = $Passed; detail = $Detail }
    if (-not $Passed) { throw $Detail }
}
function Invoke-Cargo {
    param([string[]]$Arguments)
    $args = @('--manifest-path', $manifest) + $Arguments
    if ($Offline) { $args += '--offline' }
    $text = @(& cargo @args 2>&1)
    if ($LASTEXITCODE -ne 0) { throw (($text -join [Environment]::NewLine) + "`nCargo command failed") }
    return $text
}
function Get-NodeNames {
    param([object]$Node)
    @($Node.deps | ForEach-Object {
        if ($_.pkg) { $byId[[string]$_.pkg].name }
        elseif ($_.name) { [string]$_.name }
    } | Where-Object { $_ })
}
function Get-ReachableNames {
    param([string]$Name)
    $seen = @{}
    $queue = [Collections.Generic.Queue[string]]::new()
    foreach ($dep in @($nodeByName[$Name].deps)) {
        if ($dep.pkg) { $queue.Enqueue([string]$dep.pkg) }
    }
    while ($queue.Count -gt 0) {
        $id = $queue.Dequeue()
        if ($seen.ContainsKey($id)) { continue }
        $seen[$id] = $true
        if (-not $byId.ContainsKey($id)) { continue }
        $package = $byId[$id]
        $package.name
        if ($nodeById.ContainsKey($id)) {
            foreach ($dep in @($nodeById[$id].deps)) {
                if ($dep.pkg) { $queue.Enqueue([string]$dep.pkg) }
            }
        }
    }
}

try {
    Push-Location $root
    $metadataArgs = @('metadata','--format-version','1','--locked')
    if ($Offline) { $metadataArgs += '--offline' }
    $raw = @(& cargo @metadataArgs 2>&1)
    if ($LASTEXITCODE -ne 0) { throw (($raw -join [Environment]::NewLine) + "`n无法解析锁定依赖") }
    $metadataText = $raw -join [Environment]::NewLine
    $jsonStart = $metadataText.IndexOf('{')
    $jsonEnd = $metadataText.LastIndexOf('}')
    if ($jsonStart -lt 0 -or $jsonEnd -lt $jsonStart) { throw 'cargo metadata 未返回 JSON' }
    $meta = ConvertFrom-Json -InputObject $metadataText.Substring($jsonStart, $jsonEnd - $jsonStart + 1) -Depth 100
    $packages = @($meta.packages)
    $script:byId = @{}
    $script:nodeById = @{}
    foreach ($package in $packages) { $script:byId[[string]$package.id] = $package }
    foreach ($node in @($meta.resolve.nodes)) { $script:nodeById[[string]$node.id] = $node }
    $expected = @('fb-core','fb-metrics','fb-image','fb-win','fb-ui','fb-wire','floatbean','fb-language')
    $workspaceNames = @($meta.workspace_members | ForEach-Object { if ($byId.ContainsKey([string]$_)) { $byId[[string]$_].name } } | Sort-Object)
    $expectedNames = @($expected | Sort-Object)
    Add-ArchitectureCheck 'production-package-set' (($workspaceNames -join ',') -eq ($expectedNames -join ',')) "工作区成员为 $($workspaceNames -join ',')，期望 $($expectedNames -join ',')"
    Add-ArchitectureCheck 'edition-2024' (@($packages | Where-Object { $_.name -in $expected -and $_.edition -ne '2024' }).Count -eq 0) '生产包必须使用 Rust 2024'

    $nodes = @($meta.resolve.nodes)
    $nodeByName = @{}
    foreach ($name in $expected) {
        $package = @($packages | Where-Object name -eq $name)
        if ($package.Count -ne 1) { throw "缺少或重复生产包 $name" }
        $node = @($nodes | Where-Object id -eq $package[0].id)
        if ($node.Count -ne 1) { throw "缺少依赖节点 $name" }
        $nodeByName[$name] = $node[0]
    }
    $direct = @{}
    foreach ($name in $expected) { $direct[$name] = @(Get-NodeNames $nodeByName[$name] | Sort-Object -Unique) }
    $allow = @{
        'fb-core' = @()
        'fb-metrics' = @('fb-core')
        'fb-image' = @('fb-core')
        # Windows UI Automation is isolated behind a target-specific dependency. It is only
        # present for Windows builds and cannot enter the core, UI, or language packages.
        'fb-win' = @('fb-core','fb-image','windows')
        'fb-ui' = @('fb-core','rune')
        'fb-wire' = @()
        'floatbean' = @('fb-core','fb-metrics','fb-image','fb-win','fb-ui','fb-wire','fb-language')
        'fb-language' = @('fb-wire')
    }
    foreach ($name in $expected) {
        $want = @($allow[$name] | Sort-Object)
        Add-ArchitectureCheck "direct-dependencies-$name" (($direct[$name] -join ',') -eq ($want -join ',')) "$name 直接依赖 $($direct[$name] -join ',')，期望 $($want -join ',')"
    }
    $runePackages = @($packages | Where-Object { $_.name -eq 'rune' -or $_.name -like 'rune-*' })
    $rune = @($runePackages | Where-Object name -eq 'rune')
    $expectedRune = 'git+https://github.com/anomalyco/rune?rev=fe9b5cfd5409a32d66958d3ecad4645197ae2c75#fe9b5cfd5409a32d66958d3ecad4645197ae2c75'
    Add-ArchitectureCheck 'rune-revision' ($runePackages.Count -gt 0 -and @($runePackages | Where-Object { $_.source -cne $expectedRune }).Count -eq 0) '所有 Rune 包必须固定在评审提交 fe9b5cfd5409a32d66958d3ecad4645197ae2c75'

    $forbiddenPattern = '^(rune|windows|windows-sys|winapi|ort|onnx|candle|tch|tensorflow|inference)'
    foreach ($name in @('fb-core','fb-metrics','fb-image','fb-wire','fb-language')) {
        Add-ArchitectureCheck "forbidden-dependencies-$name" (@($direct[$name] | Where-Object { $_ -match $forbiddenPattern }).Count -eq 0) "$name 不得依赖 Rune、Windows 绑定或推理库"
    }
    foreach ($name in @('fb-core','fb-metrics','fb-image','fb-wire','fb-language')) {
        $reachable = @(Get-ReachableNames $name)
        Add-ArchitectureCheck "transitive-forbidden-dependencies-$name" (@($reachable | Where-Object { $_ -match $forbiddenPattern }).Count -eq 0) "$name 的传递依赖不得包含 Rune、Windows 绑定或推理库"
    }
    Add-ArchitectureCheck 'language-boundary' (@($direct['fb-language'] | Where-Object { $_ -in @('fb-ui','fb-metrics','fb-image','fb-win') }).Count -eq 0) '语言进程不得依赖 UI、监控或取景'
    Add-ArchitectureCheck 'wire-boundary' (@($direct['fb-wire'] | Where-Object { $_ -ne $null }).Count -eq 0) 'fb-wire 必须保持独立协议边界'
    $fbWinPackage = @($packages | Where-Object name -eq 'fb-win')[0]
    $windowsDependencies = @($fbWinPackage.dependencies | Where-Object name -eq 'windows')
    Add-ArchitectureCheck 'windows-binding-target-isolation' ($windowsDependencies.Count -eq 1 -and $windowsDependencies[0].target -eq 'cfg(windows)') 'windows 绑定只能作为 fb-win 的 cfg(windows) 目标依赖'
    $nonWindowsBindings = @($packages | Where-Object { $_.name -in @('fb-core','fb-metrics','fb-image','fb-ui','fb-wire','fb-language') } | ForEach-Object { $_.dependencies | Where-Object name -match '^(windows|windows-sys|winapi)$' })
    Add-ArchitectureCheck 'windows-binding-boundary' ($nonWindowsBindings.Count -eq 0) 'Windows 绑定不得进入核心、图像、界面、协议或语言包'

    $scopePackages = switch ($Scope) {
        'Core' { @('fb-core','fb-metrics','fb-image','fb-win','fb-wire') }
        'UI' { @('fb-ui','floatbean') }
        'Windows' { @('fb-win','floatbean') }
        'Language' { @('fb-wire','fb-language','floatbean') }
        default { @() }
    }
    $report.scope_packages = $scopePackages
    if ($Scope -ne 'Full') {
        $scopedCheck = @('check','--all-targets','--locked','-j',"$Workers")
        foreach ($package in $scopePackages) { $scopedCheck += @('-p',$package) }
        if ($Offline) { $scopedCheck += '--offline' }
        & cargo @scopedCheck
        if ($LASTEXITCODE -ne 0) { throw "$Scope 范围 cargo check 失败" }
        $scopedTest = @('test','--locked','-j',"$Workers")
        foreach ($package in $scopePackages) { $scopedTest += @('-p',$package) }
        if ($Offline) { $scopedTest += '--offline' }
        & cargo @scopedTest
        if ($LASTEXITCODE -ne 0) { throw "$Scope 范围 cargo test 失败" }
        Add-ArchitectureCheck "scoped-build-$Scope" $true "$Scope 范围已检查 $($scopePackages -join ',')"
    }
    if ($Scope -eq 'Full') {
        $checkArgs = @('check','--workspace','--all-targets','--locked','-j',"$Workers")
        if ($Offline) { $checkArgs += '--offline' }
        & cargo @checkArgs
        if ($LASTEXITCODE -ne 0) { throw '生产工作区 cargo check 失败' }
        $buildArgs = @('build','-p','floatbean','--bin','floatbean','--locked','-j',"$Workers")
        if ($Offline) { $buildArgs += '--offline' }
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) { throw '桌面入口链接失败' }
        $languageArgs = @('build','-p','fb-language','--bin','fb-language','--locked','-j',"$Workers")
        if ($Offline) { $languageArgs += '--offline' }
        & cargo @languageArgs
        if ($LASTEXITCODE -ne 0) { throw '语言入口链接失败' }
        $testArgs = @('test','--workspace','--locked','-j',"$Workers")
        if ($Offline) { $testArgs += '--offline' }
        & cargo @testArgs
        if ($LASTEXITCODE -ne 0) { throw '生产工作区 cargo test 失败' }
        Add-ArchitectureCheck 'full-build' $true '两个生产入口均已链接并完成全工作区测试'
    }
    $report.passed = $true
    Write-Output '生产工作区依赖方向检查通过'
} catch {
    $report.error = $_.Exception.Message
    Write-Error $_
    exit 1
} finally {
    Pop-Location -ErrorAction SilentlyContinue
    $env:CARGO_TERM_COLOR = $oldColor
    $parent = Split-Path -Parent $ReportPath
    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    if (Test-Path -LiteralPath $ReportPath) {
        throw "ReportPath already exists and will not be overwritten: $ReportPath"
    }
    $json = $report | ConvertTo-Json -Depth 20
    [IO.File]::WriteAllText($ReportPath, $json, [Text.UTF8Encoding]::new($false))
}
if (-not $report.passed) { exit 1 }
