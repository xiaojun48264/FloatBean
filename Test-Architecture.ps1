$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Test-Architecture.ps1') @args
exit $LASTEXITCODE
