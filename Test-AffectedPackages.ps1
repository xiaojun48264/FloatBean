$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Test-AffectedPackages.ps1') @args
exit $LASTEXITCODE
