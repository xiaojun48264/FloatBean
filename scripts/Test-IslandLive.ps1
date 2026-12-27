#Requires -Version 7.0
# Interactive desktop test. Keep mouse and keyboard idle during the run.
[CmdletBinding()]
param([switch]$Offline, [switch]$RunInteractive, [switch]$LongPressOnly)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $out = (New-Item -ItemType Directory -Path "artifacts/island-live-$([guid]::NewGuid())").FullName
    $options = @('--locked','--message-format=json','-p','fb-ui','-p','fb-win')
    if ($Offline) { $options += '--offline' }
    $refs = @{}
    cargo build @options | ForEach-Object {
        $item = $_ | ConvertFrom-Json
        if ($item.reason -eq 'compiler-artifact' -and $item.target.name -in 'fb_core','fb_ui','fb_win') {
            $file = $item.filenames | Where-Object { $_.EndsWith('.rlib') } | Select-Object -First 1
            if ($file) { $refs[$item.target.name] = $file }
        }
    }
    if ($LASTEXITCODE -or $refs.Count -ne 3) { throw 'Missing test host dependencies' }
    $flags = @('--edition','2024','-C','debuginfo=0','-C','link-arg=/STACK:16777216','-L',"dependency=$(Split-Path $refs.fb_ui)/deps")
    foreach ($key in $refs.Keys) { $flags += @('--extern',"$key=$($refs[$key])") }
    rustc @flags scripts/verification/island_live.rs -o "$out/island_live.exe"
    if ($LASTEXITCODE) { throw 'Failed to build test host' }
    Write-Output $out
    if ($RunInteractive) {
        $inputOptions = @()
        if ($LongPressOnly) { $inputOptions += '--press' }
        python -u scripts/verification/island_input.py "$out/island_live.exe" @inputOptions
        if ($LASTEXITCODE) { throw "Desktop verification failed. See $out" }
    }
} finally { Pop-Location }
