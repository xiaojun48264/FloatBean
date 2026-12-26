$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Test-R1.ps1') @args
exit $LASTEXITCODE
