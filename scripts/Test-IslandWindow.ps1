#Requires -Version 7.0
# Displays a temporary non-activating island on the primary Windows display.
[CmdletBinding()]
param([switch]$Offline, [switch]$BuildOnly, [switch]$Release)
$ErrorActionPreference='Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $out=(New-Item -ItemType Directory -Path "artifacts/island-window-$([guid]::NewGuid())").FullName
    $options=@('--locked','--message-format=json','-p','fb-ui','-p','fb-win')
    if ($Offline) { $options+='--offline' }
    if ($Release) { $options+='--release' }
    $refs=@{}
    cargo build @options | ForEach-Object {
        $item = $_ | ConvertFrom-Json
        if ($item.reason -eq 'compiler-artifact' -and $item.target.name -in 'fb_core','fb_win','rune','windows') {
            $file = $item.filenames | Where-Object { $_.EndsWith('.rlib') } | Select-Object -First 1
            if ($file) { $refs[$item.target.name]=$file }
        }
    }
    if ($LASTEXITCODE -or $refs.Count -ne 4) {throw 'Missing probe dependencies'}
    $flags=@('--edition','2024','-C','debuginfo=0','-C','link-arg=/STACK:16777216','-L',"dependency=$(Split-Path $refs.rune)")
    # Workspace release dependencies contain LLVM bitcode for thin LTO.
    if ($Release) { $flags+=@('-O','-C','lto=thin','-C','codegen-units=1') }
    foreach($key in $refs.Keys){ $flags+=@('--extern',"$key=$($refs[$key])") }
    rustc @flags scripts/verification/island_window.rs -o "$out/island_window.exe"
    if ($LASTEXITCODE) {throw 'Failed to build window probe'}
    if ($BuildOnly) {Write-Output $out; return}
    foreach($mode in 'normal','reduced') {
        $log="$out/$mode.log"
        & "$out/island_window.exe" "--$mode" > $log
        if ($LASTEXITCODE -or !(Select-String -Path $log -Pattern '^hidden$' -Quiet)) {throw "Incomplete presentation in $log"}
        Get-Content $log | Select-Object -First 2 -Last 3
    }
    Write-Output $out
} finally { Pop-Location }
