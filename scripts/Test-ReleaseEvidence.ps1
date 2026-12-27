#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$temp = Join-Path ([IO.Path]::GetTempPath()) ('floatbean-evidence-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $temp | Out-Null
try {
  @('# Report','| 项目 | 状态 | 证据 |','| --- | --- | --- |','| install | 通过 | install-test |','| runtime | 受阻 | no hardware |') | Set-Content (Join-Path $temp 'T18.md') -Encoding utf8
  @('# Report','| 项目 | 状态 | 证据 |','| --- | --- | --- |','| release | 通过 | release-test |') | Set-Content (Join-Path $temp 'T23.md') -Encoding utf8
  $out = Join-Path $temp 'evidence.json'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/Collect-ReleaseEvidence.ps1') -ReportDirectory $temp -OutputPath $out -AllowBlocked
  if ($LASTEXITCODE -ne 0) { throw 'evidence aggregation failed' }
  $data = Get-Content $out -Raw | ConvertFrom-Json
  if ($data.status -ne 'blocked' -or @($data.blockers).Count -ne 1 -or @($data.records).Count -ne 3) { throw 'evidence aggregation mismatch' }
  Write-Output 'PASS release evidence aggregation'
} finally { if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Recurse -Force } }
