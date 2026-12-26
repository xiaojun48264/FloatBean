#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateRange(1,64)][int]$Workers = 3,
    [switch]$Offline,
    [string]$ReportPath = (Join-Path $PSScriptRoot '..' 'artifacts' 'r0-report.json')
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$report = [ordered]@{ layer = 'R0'; passed = $false; commands = @() }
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
    Invoke-R0Command 'pwsh' @('-NoProfile','-File',(Join-Path $root 'scripts/Test-Architecture.ps1'),'-Scope','Core', '-Workers', "$Workers")
    Invoke-R0Command 'cargo' @('test','--workspace','--lib','--locked','-j',"$Workers")
    $verification = Join-Path $root 'docs/architecture/verification'
    Invoke-R0Command 'pwsh' @('-NoProfile','-File',(Join-Path $verification 'Test-Architecture.ps1'),'-Scope','Core','-Workers',"$Workers") $verification
    $report.passed = $true
    Write-Output 'R0 规则回归通过'
} catch {
    $report.error = $_.Exception.Message
    Write-Error $_
    exit 1
} finally {
    $env:CARGO_TERM_COLOR = $oldColor
    $parent = Split-Path -Parent $ReportPath
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    $report | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $ReportPath -Encoding utf8
}
