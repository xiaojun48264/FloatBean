#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$temp = Join-Path ([IO.Path]::GetTempPath()) ('floatbean-evidence-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $temp | Out-Null
try {
  $collector = Join-Path $root 'scripts/Collect-ReleaseEvidence.ps1'
  $out = Join-Path $temp 'evidence.json'
  & pwsh -NoProfile -File $collector -ReportDirectory $temp -OutputPath $out -AllowBlocked 2>$null
  if (!$LASTEXITCODE -or (Test-Path $out)) { throw 'Empty directory used default reports' }
  @('# Report','| 项目 | 状态 | 证据 |','| --- | --- | --- |','| install | 通过 | install-test |','| runtime | 受阻 | no hardware |') | Set-Content (Join-Path $temp 'T18.md') -Encoding utf8
  @('# Report','| 项目 | 状态 | 证据 |','| --- | --- | --- |','| release | 通过 | release-test |') | Set-Content (Join-Path $temp 'T23.md') -Encoding utf8
  @('| 用例 | 本次证据 | 仍需实机验证 |','| --- | --- | --- |','| L01 | 示例 | 签名 |') | Set-Content (Join-Path $temp 'T20.md')
  $out = Join-Path $temp 'evidence.json'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/Collect-ReleaseEvidence.ps1') -ReportDirectory $temp -OutputPath $out -AllowBlocked
  if ($LASTEXITCODE -ne 0) { throw 'evidence aggregation failed' }
  $data = Get-Content $out -Raw | ConvertFrom-Json
  if ($data.status -ne 'blocked' -or @($data.blockers).Count -ne 7 -or @($data.records).Count -ne 9) { throw 'evidence aggregation mismatch' }
  @('| 项目 | 状态 | 证据 |','| --- | --- | --- |','| L01 | typo | example |') | Set-Content (Join-Path $temp 'T20.md')
  & pwsh -NoProfile -File (Join-Path $root 'scripts/Collect-ReleaseEvidence.ps1') -ReportDirectory $temp -OutputPath $out -AllowBlocked
  if (!$LASTEXITCODE -or (Get-Content $out -Raw | ConvertFrom-Json).status -ne 'failed') { throw 'Unknown status was accepted' }
  $matrix = Join-Path $temp 'T23-release-candidate.md'
  $header = @('| 项目 | 状态 | 证据 |','| --- | --- | --- |')
  $header + @('| I01 | 通过 | test |','| I01 | 通过 | test |') | Set-Content $matrix
  & pwsh -NoProfile -File $collector -ReportPath $matrix -OutputPath $out
  $data = Get-Content $out -Raw | ConvertFrom-Json
  if (!$LASTEXITCODE -or $data.release_allowed -or $data.blockers.Count -ne 37) { throw 'Incomplete or duplicate matrix accepted' }
  $header + @('| I01 | 通过 | test |','| I02 | 通过 | |') | Set-Content $matrix
  & pwsh -NoProfile -File $collector -ReportPath $matrix -OutputPath $out -AllowBlocked 2>$null
  if (!$LASTEXITCODE) { throw 'Blank evidence accepted' }
  $design = Get-Content (Join-Path $root 'docs/FloatBean.md') -Raw -Encoding utf8
  $chapters = [regex]::Match($design, '(?ms)^## 18 .*?(?=^## 20 )').Value
  $ids = @([regex]::Matches($chapters, '(?m)^\| ([A-Z]\d\d) \|') | ForEach-Object { $_.Groups[1].Value })
  if ($ids.Count -ne 26) { throw 'Review the product acceptance inventory' }
  $ids += 'R0','R1','R2','R3','R4','U01','V01'
  $header + @($ids | ForEach-Object { "| $_ | 通过 | fixture |" }) | Set-Content $matrix
  & pwsh -NoProfile -File $collector -ReportPath $matrix -OutputPath $out
  if (!$LASTEXITCODE -or (Get-Content $out -Raw | ConvertFrom-Json).release_allowed) { throw 'Matrix alone authorized release' }
  $full = Join-Path $temp 'full'
  New-Item -ItemType Directory $full | Out-Null
  Copy-Item -LiteralPath $matrix -Destination $full
  foreach ($name in 'T18-install-lifecycle.md','T19-desktop-r3.md','T20-language-privacy-r4.md','T21-runtime-performance.md') {
    $header + @('| test | 通过 | fixture |') | Set-Content (Join-Path $full $name)
  }
  & pwsh -NoProfile -File $collector -ReportDirectory $full -OutputPath $out
  if ($LASTEXITCODE -or !(Get-Content $out -Raw | ConvertFrom-Json).release_allowed) { throw 'Complete fixture rejected' }
  Write-Output 'PASS release evidence aggregation'
} finally { if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Recurse -Force } }
