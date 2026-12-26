$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Get-AffectedPackages.ps1') @args
exit $LASTEXITCODE
