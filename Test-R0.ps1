$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Test-R0.ps1') @args
exit $LASTEXITCODE
