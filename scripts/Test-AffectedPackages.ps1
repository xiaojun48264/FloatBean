#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$detector = Join-Path $PSScriptRoot 'Get-AffectedPackages.ps1'

function Assert-Affected {
    param(
        [string]$Name,
        [string[]]$ChangedPath,
        [string[]]$Expected,
        [string]$Scope = 'Changed'
    )
    $json = @(& pwsh -NoProfile -File $detector -Root $root -Scope $Scope -ChangedPath $ChangedPath 2>&1)
    if ($LASTEXITCODE -ne 0) { throw "$Name detector failed: $($json -join ' ')" }
    $result = $json -join "`n" | ConvertFrom-Json
    $actual = @($result.packages | Sort-Object)
    $want = @($Expected | Sort-Object)
    if (($actual -join ',') -cne ($want -join ',')) {
        throw "$Name expected $($want -join ',') but got $($actual -join ',')"
    }
    Write-Output "PASS $Name"
}

Assert-Affected 'core reverse dependencies' @('crates/fb-core/src/lib.rs') @('fb-core','fb-image','fb-metrics','fb-ui','fb-win','floatbean')
Assert-Affected 'ui desktop entry' @('crates/fb-ui/src/lib.rs') @('fb-ui','floatbean')
Assert-Affected 'language protocol' @('crates/fb-wire/src/lib.rs') @('fb-language','fb-wire','floatbean')
Assert-Affected 'workspace change is full' @('Cargo.lock') @('fb-core','fb-image','fb-language','fb-metrics','fb-ui','fb-win','fb-wire','floatbean')
Assert-Affected 'scope core' @('crates/fb-ui/src/lib.rs') @('fb-core','fb-image','fb-metrics','fb-win','fb-wire') 'Core'
