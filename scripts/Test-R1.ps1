#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateRange(1,64)][int]$Workers = 3,
    [switch]$Offline,
    [string]$ReportPath = (Join-Path $PSScriptRoot '..' 'artifacts' 'r1-report.json')
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$report = [ordered]@{ layer = 'R1'; passed = $false; commands = @() }
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
function Invoke-R1Command {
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
    Invoke-R1Command 'pwsh' @('-NoProfile','-File',(Join-Path $root 'scripts/Test-Architecture.ps1'),'-Scope','Full', '-Workers', "$Workers")
    Invoke-R1Command 'cargo' @('test','-p','fb-ui','--lib','--locked','-j',"$Workers")
    $verification = Join-Path $root 'docs/architecture/verification'
    Invoke-R1Command 'pwsh' @('-NoProfile','-File',(Join-Path $verification 'Test-Architecture.ps1'),'-Scope','Full','-Workers',"$Workers") $verification
    $report.passed = $true
    Write-Output 'R1 Rune 回归通过'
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
