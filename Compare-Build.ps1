$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Compare-Build.ps1') @args
exit $LASTEXITCODE
