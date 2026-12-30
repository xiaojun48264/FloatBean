#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$detector = Join-Path $root 'scripts/build/Get-AffectedPackages.ps1'

function Assert-Affected {
    param(
        [string]$Name,
        [string[]]$ChangedPath,
        [string[]]$Expected,
        [string]$Scope = 'Changed'
    )
    $json = @(& $detector -Root $root -Scope $Scope -ChangedPath $ChangedPath 2>&1)

    $result = $json -join "`n" | ConvertFrom-Json
    $actual = @($result.packages | Sort-Object)
    $want = @($Expected | Sort-Object)
    if (($actual -join ',') -cne ($want -join ',')) {
        throw "$Name expected $($want -join ',') but got $($actual -join ',')"
    }
    Write-Output "PASS $Name"
}

Assert-Affected 'image adapter' @('crates/fb-image/src/lib.rs') @('fb-image','fb-win','floatbean')
Assert-Affected 'embedded inputs' @('assets/brand/FloatBean.svg','engines/hy-mt3/files.sha256') @('fb-ui','fb-language','floatbean')
Assert-Affected 'core reverse dependencies' @('crates/fb-core/src/lib.rs') @('fb-core','fb-image','fb-metrics','fb-ui','fb-win','floatbean')
Assert-Affected 'ui desktop entry' @('crates/fb-ui/src/lib.rs') @('fb-ui','floatbean')
Assert-Affected 'language protocol' @('crates/fb-wire/src/lib.rs') @('fb-language','fb-wire','floatbean')
Assert-Affected 'workspace change is full' @('Cargo.lock') @('fb-core','fb-image','fb-language','fb-metrics','fb-ui','fb-win','fb-wire','floatbean')
Assert-Affected 'scope core' @('crates/fb-ui/src/lib.rs') @('fb-core','fb-image','fb-metrics','fb-win','fb-wire') 'Core'
