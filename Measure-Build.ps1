$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'scripts/Measure-Build.ps1') @args
exit $LASTEXITCODE
