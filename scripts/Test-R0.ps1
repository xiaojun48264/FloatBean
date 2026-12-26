#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateRange(1,64)][int]$Workers = [Math]::Min(64, [Math]::Max(1, [Environment]::ProcessorCount)),
    [switch]$Offline,
    [string]$ReportPath = ''
)
$ErrorActionPreference = 'Stop'
$reportPathWasExplicit = $PSBoundParameters.ContainsKey('ReportPath')
if (-not $ReportPath) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmssfff'
    $ReportPath = Join-Path $PSScriptRoot '..' 'artifacts' ("r0-report-$stamp-$([guid]::NewGuid().ToString('N')).json")
}
$ReportPath = [IO.Path]::GetFullPath($ReportPath)
if ($reportPathWasExplicit -and (Test-Path -LiteralPath $ReportPath)) {
    throw "ReportPath already exists and will not be overwritten: $ReportPath"
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$report = [ordered]@{ layer = 'R0'; passed = $false; commands = @() }
$runRoot = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-r0-' + [guid]::NewGuid().ToString('N'))
$productionTarget = Join-Path $runRoot 'production-target'
$verificationTarget = Join-Path $runRoot 'verification-target'
$oldTarget = $env:CARGO_TARGET_DIR
New-Item -ItemType Directory -Force -Path $productionTarget,$verificationTarget | Out-Null
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
function Invoke-R0Command {
    param([string]$Name, [string[]]$Arguments, [string]$WorkingDirectory = $root)
    Push-Location $WorkingDirectory
    try {
        $args = @($Arguments)
        if ($Offline -and $Name -eq 'cargo' -and $args -notcontains '--offline') { $args += '--offline' }
        $output = @(& $Name @args 2>&1)
        $status = $LASTEXITCODE
        $output | Write-Output
        $script:report.commands += [ordered]@{ name = $Name; arguments = $args; exit = $status }
        if ($status -ne 0) { throw "命令失败: $Name $($args -join ' ')" }
    } finally { Pop-Location }
}
try {
    $env:CARGO_TARGET_DIR = $productionTarget
    $architectureArgs = @('-NoProfile','-File',(Join-Path $root 'scripts/Test-Architecture.ps1'),'-Scope','Core', '-Workers', "$Workers")
    if ($Offline) { $architectureArgs += '-Offline' }
    Invoke-R0Command 'pwsh' $architectureArgs
    foreach ($package in @('fb-core','fb-metrics','fb-image','fb-win','fb-wire')) {
        Invoke-R0Command 'cargo' @('test','-p',$package,'--lib','--locked','-j',"$Workers")
    }
    $verification = Join-Path $root 'docs/architecture/verification'
    $env:CARGO_TARGET_DIR = $verificationTarget
    Invoke-R0Command 'pwsh' @('-NoProfile','-File',(Join-Path $verification 'Test-Architecture.ps1'),'-Scope','Core','-Workers',"$Workers") $verification
    $report.passed = $true
    Write-Output 'R0 规则回归通过'
} catch {
    $report.error = $_.Exception.Message
    Write-Error $_
    exit 1
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:CARGO_TERM_COLOR = $oldColor
    $parent = Split-Path -Parent $ReportPath
    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    if (Test-Path -LiteralPath $ReportPath) {
        throw "ReportPath already exists and will not be overwritten: $ReportPath"
    }
    $json = $report | ConvertTo-Json -Depth 20
    [IO.File]::WriteAllText($ReportPath, $json, [Text.UTF8Encoding]::new($false))
    if (Test-Path -LiteralPath $runRoot) { Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue }
}
