#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('debug','release')][string]$Profile = 'release',
    [version]$Version = '0.1.0'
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
        Copy-Item -LiteralPath (Join-Path $build $name) -Destination $source
    }
    foreach ($line in Get-Content -LiteralPath "$root/engines/hy-mt3/files.sha256") {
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
    & "$PSScriptRoot/New-OfflineBundle.ps1" -SourceDirectory $source -OutputDirectory $output -Version $Version -Signature FloatBean -ResourceVersion hy-mt3-1.8b-ort-int4-v1
    (Get-FileHash -LiteralPath "$output/manifest.json").Hash
} finally {
    if ([IO.Path]::GetDirectoryName($source) -eq (Join-Path $root 'target')) {
        Remove-Item -LiteralPath $source -Recurse -Force
    }
}
