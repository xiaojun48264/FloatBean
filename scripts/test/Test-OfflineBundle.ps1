#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$temp = Join-Path ([IO.Path]::GetTempPath()) ('floatbean-installer-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $temp | Out-Null
try {
  $source = Join-Path $temp 'source'; New-Item -ItemType Directory -Force $source | Out-Null
  Set-Content -LiteralPath (Join-Path $source 'floatbean.exe') -Value 'fake app' -NoNewline
  New-Item -ItemType Directory -Force -Path (Join-Path $source 'language') | Out-Null
  Set-Content -LiteralPath (Join-Path $source 'language\en-zh.model') -Value 'offline model' -NoNewline
  $bundle = Join-Path $temp 'bundle'
  $archive = Join-Path $temp 'floatbean-1.2.3.zip'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/release/New-OfflineBundle.ps1') -SourceDirectory $source -OutputDirectory $bundle -ArchivePath $archive -Version '1.2.3' -Signature 'test-signature' -ProtocolVersion 1
  if ($LASTEXITCODE -ne 0) { throw 'bundle creation failed' }
  if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) { throw 'bundle archive missing' }
  $manifest = Get-Content (Join-Path $bundle 'manifest.json') -Raw | ConvertFrom-Json
  if ($manifest.app_version -ne '1.2.3' -or $manifest.protocol_version -ne 1 -or $manifest.signature -ne 'test-signature') { throw 'manifest metadata mismatch' }
  if (@($manifest.resources).Count -ne 2) { throw 'manifest resource count mismatch' }
  & pwsh -NoProfile -File (Join-Path $root 'scripts/release/Verify-OfflineBundle.ps1') -BundleDirectory $bundle -TrustedSignature 'test-signature'
  if ($LASTEXITCODE -ne 0) { throw 'bundle verification failed' }
  $verification = Join-Path $temp 'verification.json'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/release/Verify-OfflineBundle.ps1') -BundleDirectory $bundle -TrustedSignature 'test-signature' -ReportPath $verification
  $verificationData = Get-Content $verification -Raw | ConvertFrom-Json
  if ($verificationData.signature_verified -ne $false -or $verificationData.signature_status -ne 'declared-signature-unverified') { throw 'bundle verification overstated signature evidence' }
  $extra = Join-Path $bundle '.unexpected.dll'
  Set-Content -LiteralPath $extra -Value 'unlisted'
  if ($IsWindows) { [IO.File]::SetAttributes($extra, [IO.FileAttributes]::Hidden) }
  try {
    & (Join-Path $root 'scripts/release/Verify-OfflineBundle.ps1') -BundleDirectory $bundle -TrustedSignature 'test-signature'
    throw 'hidden file accepted'
  } catch {
    if ($_.Exception.Message -notlike 'Unexpected bundle files:*') { throw }
  } finally { Remove-Item -LiteralPath $extra -Force }
  Add-Content -LiteralPath (Join-Path $bundle 'floatbean.exe') -Value 'tamper'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/release/Verify-OfflineBundle.ps1') -BundleDirectory $bundle -TrustedSignature 'test-signature' 2>$null
  if ($LASTEXITCODE -eq 0) { throw 'tampered bundle accepted' }

  function Assert-UnsafeOutputRejected {
    param([string]$name, [string]$unsafeOutput)
    $sourceSentinel = Join-Path $source 'floatbean.exe'
    $outputSentinel = Join-Path $unsafeOutput "$name-sentinel.txt"
    New-Item -ItemType Directory -Force -Path $unsafeOutput | Out-Null
    Set-Content -LiteralPath $outputSentinel -Value "$name sentinel" -NoNewline
    & pwsh -NoProfile -File (Join-Path $root 'scripts/release/New-OfflineBundle.ps1') `
      -SourceDirectory $source -OutputDirectory $unsafeOutput -Version '1.2.3' -Signature 'test-signature' 2>$null
    if ($LASTEXITCODE -eq 0) { throw "unsafe output accepted: $name" }
    if (-not (Test-Path -LiteralPath $sourceSentinel -PathType Leaf)) { throw "source was removed: $name" }
    if (-not (Test-Path -LiteralPath $outputSentinel -PathType Leaf)) { throw "unsafe output was modified: $name" }
  }

  Assert-UnsafeOutputRejected -name 'equal' -unsafeOutput $source
  Assert-UnsafeOutputRejected -name 'child' -unsafeOutput (Join-Path $source 'nested-output')
  Assert-UnsafeOutputRejected -name 'parent' -unsafeOutput $temp
  Write-Output 'PASS offline bundle manifest and tamper rejection'
} finally { if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Recurse -Force } }
