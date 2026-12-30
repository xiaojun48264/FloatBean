#Requires -Version 7.2
# Windows desktop island probe (non-activating window styles or interactive input harness).
[CmdletBinding()]
param(
    [ValidateSet('Window','Live')][string]$Mode = 'Window',
    [switch]$Offline,
    [switch]$BuildOnly,
    [switch]$Release,
    [switch]$RunInteractive,
    [switch]$LongPressOnly
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
Push-Location $repo
try {
    $prefix = if ($Mode -eq 'Window') { 'island-window' } else { 'island-live' }
    $out = (New-Item -ItemType Directory -Path "artifacts/$prefix-$([guid]::NewGuid())").FullName
    $options = @('--locked','--message-format=json','-p','fb-ui','-p','fb-win')
    if ($Offline) { $options += '--offline' }
    if ($Mode -eq 'Window' -and $Release) { $options += '--release' }

    $wanted = if ($Mode -eq 'Window') { @('fb_core','fb_win','rune','windows') } else { @('fb_core','fb_ui','fb_win') }
    $refs = @{}
    cargo build @options | ForEach-Object {
        $item = $_ | ConvertFrom-Json
        if ($item.reason -eq 'compiler-artifact' -and $item.target.name -in $wanted) {
            $file = $item.filenames | Where-Object { $_.EndsWith('.rlib') } | Select-Object -First 1
            if ($file) { $refs[$item.target.name] = $file }
        }
    }
    if ($LASTEXITCODE -or $refs.Count -ne $wanted.Count) { throw 'Missing island verification dependencies' }

    $depDir = if ($Mode -eq 'Window') { Split-Path $refs.rune } else { "$(Split-Path $refs.fb_ui)/deps" }
    $flags = @('--edition','2024','-C','debuginfo=0','-C','link-arg=/STACK:16777216','-L',"dependency=$depDir")
    if ($Mode -eq 'Window' -and $Release) { $flags += @('-O','-C','lto=thin','-C','codegen-units=1') }
    foreach ($key in $refs.Keys) { $flags += @('--extern',"$key=$($refs[$key])") }

    $source = if ($Mode -eq 'Window') { 'scripts/test/verification/island_window.rs' } else { 'scripts/test/verification/island_live.rs' }
    $exe = Join-Path $out ("$($prefix -replace '-','_').exe")
    rustc @flags $source -o $exe
    if ($LASTEXITCODE) { throw "Failed to build $Mode probe" }

    if ($Mode -eq 'Window') {
        if ($BuildOnly) { Write-Output $out; return }
        foreach ($motion in 'normal','reduced') {
            $log = "$out/$motion.log"
            & $exe "--$motion" > $log
            if ($LASTEXITCODE -or !(Select-String -Path $log -Pattern '^hidden$' -Quiet)) { throw "Incomplete presentation in $log" }
            Get-Content $log | Select-Object -First 2 -Last 3
        }
        Write-Output $out
    } else {
        Write-Output $out
        if ($RunInteractive) {
            $inputOptions = @()
            if ($LongPressOnly) { $inputOptions += '--press' }
            python -u scripts/test/verification/island_input.py $exe @inputOptions
            if ($LASTEXITCODE) { throw "Desktop verification failed. See $out" }
        }
    }
} finally { Pop-Location }
