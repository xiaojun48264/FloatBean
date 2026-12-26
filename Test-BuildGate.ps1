$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Test-BuildGate.ps1') @args
exit $LASTEXITCODE
