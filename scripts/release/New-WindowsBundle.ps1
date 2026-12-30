#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('debug','release')][string]$Profile = 'release',
    [ValidatePattern('^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$')][string]$Version = '0.1.0',
    [string]$ArchivePath = '',
    [switch]$CoreOnly
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$build = Join-Path $root "target/$Profile"
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new output directory' }
$source = Join-Path $root "target/package-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $source | Out-Null
try {
    foreach ($name in 'floatbean.exe','fb-language.exe','fb_win.dll') {
        $binPath = Join-Path $build $name
        if (-not (Test-Path -LiteralPath $binPath -PathType Leaf)) {
            throw "Missing built binary: $binPath"
        }
        Copy-Item -LiteralPath $binPath -Destination $source
    }
    if ($CoreOnly) {
        foreach ($notice in 'LICENSE.txt','NOTICE.md','files.sha256') {
            $noticeSrc = Join-Path $root "engines/hy-mt3/$notice"
            if (Test-Path -LiteralPath $noticeSrc -PathType Leaf) {
                $dest = Join-Path $source "engines/hy-mt3/$notice"
                [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest)) | Out-Null
                Copy-Item -LiteralPath $noticeSrc -Destination $dest
            }
        }
        $resourceVersion = 'core-only'
    } else {
        foreach ($line in Get-Content -LiteralPath "$root/engines/hy-mt3/files.sha256") {
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            $name,$bytes,$digest = $line -split '\s+'
            $path = "language/hy-mt3/$name"
            $item = Get-Item -LiteralPath (Join-Path $build $path)
            if ($item.Length -ne [long]$bytes -or (Get-FileHash -LiteralPath $item.FullName).Hash -ne $digest) {
                throw "Unrecognized Hy-MT3 resource $name"
            }
            $dest = Join-Path $source $path
            [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest)) | Out-Null
            Copy-Item -LiteralPath $item.FullName -Destination $dest
        }
        $resourceVersion = 'hy-mt3-1.8b-ort-int4-v1'
    }
    $bundleArgs = @{
        SourceDirectory = $source
        OutputDirectory = $output
        Version = $Version
        Signature = 'FloatBean'
        ResourceVersion = $resourceVersion
    }
    if ($ArchivePath) {
        $bundleArgs.ArchivePath = [IO.Path]::GetFullPath($ArchivePath)
    }
    & "$PSScriptRoot/New-OfflineBundle.ps1" @bundleArgs
    (Get-FileHash -LiteralPath "$output/manifest.json").Hash
} finally {
    if ([IO.Path]::GetDirectoryName($source) -eq (Join-Path $root 'target')) {
        Remove-Item -LiteralPath $source -Recurse -Force
    }
}
