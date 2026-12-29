#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$Root = (Join-Path $PSScriptRoot '..'),
    [ValidateSet('Changed','Core','UI','Windows','Language','Full')][string]$Scope = 'Changed',
    [string[]]$ChangedPath = @(),
    [string]$Base = 'HEAD~1',
    [string]$Head = 'HEAD'
)

$ErrorActionPreference = 'Stop'
$rootPath = [IO.Path]::GetFullPath($Root)
$all = @('fb-core','fb-metrics','fb-image','fb-win','fb-ui','fb-wire','floatbean','fb-language')
$scopePackages = @{
    Core = @('fb-core','fb-metrics','fb-image','fb-win','fb-wire')
    UI = @('fb-ui','floatbean')
    Windows = @('fb-win','floatbean')
    Language = @('fb-wire','fb-language','floatbean')
    Full = $all
}

function Normalize-ChangedPath {
    param([string]$Path)
    $value = ([string]$Path).Trim().Replace('\','/')
    while ($value.StartsWith('./')) { $value = $value.Substring(2) }
    return $value
}

if ($ChangedPath.Count -eq 0) {
    Push-Location $rootPath
    try {
        $gitOutput = @(& git diff --name-only "$Base..$Head" 2>$null)
        if ($LASTEXITCODE -ne 0) {
            # A new checkout may not have Base. Treat the current tree as a full workspace change.
            $gitOutput = @('Cargo.toml')
        }
        $ChangedPath = @($gitOutput)
    } finally { Pop-Location }
}
$normalized = @($ChangedPath | ForEach-Object { Normalize-ChangedPath $_ } | Where-Object { $_ })

if ($Scope -ne 'Changed') {
    $packages = @($scopePackages[$Scope])
} else {
    $fullChange = @($normalized | Where-Object {
        $_ -in @('Cargo.toml','Cargo.lock','rust-toolchain.toml') -or
        $_ -like '.cargo/*' -or $_ -like '.github/*'
    }).Count -gt 0
    if ($fullChange) {
        $packages = $all
    } else {
        $packages = [Collections.Generic.List[string]]::new()
        foreach ($path in $normalized) {
            if ($path -like 'assets/brand/*') { $path = 'crates/fb-ui' }
            if ($path -like 'engines/hy-mt3/*' -or $path -like 'engines/marian/*') { $path = 'crates/fb-language' }
            if ($path -match '^crates/([^/]+)(?:/|$)') {
                $name = $Matches[1]
                switch ($name) {
                    'fb-core' {
                        foreach ($item in @('fb-core','fb-metrics','fb-image','fb-win','fb-ui','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } }
                    }
                    'fb-metrics' { foreach ($item in @('fb-metrics','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'fb-image' { foreach ($item in @('fb-image','fb-win','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'fb-win' { foreach ($item in @('fb-win','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'fb-ui' { foreach ($item in @('fb-ui','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'fb-wire' { foreach ($item in @('fb-wire','fb-language','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'fb-language' { foreach ($item in @('fb-language','floatbean')) { if ($packages -notcontains $item) { $packages.Add($item) } } }
                    'floatbean' { if ($packages -notcontains 'floatbean') { $packages.Add('floatbean') } }
                }
            }
        }
    }
}

$result = [ordered]@{
    format = 1
    scope = $Scope
    root = $rootPath
    changed_paths = @($normalized)
    packages = @($packages | Sort-Object -Unique)
    full_workspace = ($packages.Count -eq $all.Count -and @($packages | Where-Object { $_ -notin $all }).Count -eq 0)
}
$result | ConvertTo-Json -Depth 5 -Compress
