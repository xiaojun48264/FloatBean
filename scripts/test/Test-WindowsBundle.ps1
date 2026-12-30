#Requires -Version 7.2
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$id = [guid]::NewGuid()
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$root = Join-Path $repo "target/installer-$id"
$bundle = Join-Path $repo "target/fixture-$id"
$installer = Join-Path $repo 'scripts/release/Install-WindowsBundle.ps1'
$manifest = Join-Path $bundle manifest.json
$active = Join-Path $root active
function Assert-Version([string]$Expected) {
    if ((Get-Content -LiteralPath "$active/manifest.json" -Raw | ConvertFrom-Json).app_version -ne $Expected) { throw 'Wrong active version' }
}
function Assert-Rejected([scriptblock]$Operation,[string]$Reason) {
    try { & $Operation }
    catch {
        if ($_.Exception.Message -notlike "*$Reason*") { throw }
        Write-Output "PASS rejected $Reason"
        return
    }
    throw "Expected rejection $Reason"
}
Push-Location $repo
$worker = $env:FLOATBEAN_TEST_WORKER
try {
    & (Join-Path $repo 'scripts/release/New-WindowsBundle.ps1') -Profile debug -OutputDirectory $bundle
    $hash = (Get-FileHash -LiteralPath $manifest).Hash
    $argsInstall = @{ Action='Install'; BundleDirectory=$bundle; ManifestSha256=$hash; TestId=$id }
    & $installer @argsInstall
    Assert-Version '0.1.0'
    $env:FLOATBEAN_TEST_WORKER = "$active/fb-language.exe"
    cargo test --offline --locked -p fb-language --test child_client installed_hy_mt3_translates_both_directions_over_the_real_pipe -- --ignored --exact
    if ($LASTEXITCODE) { throw 'Installed worker failed' }
    Set-Content -LiteralPath "$root/settings.json" -Value '{"preserve":true}' -NoNewline
    Set-Content -LiteralPath "$root/export.png" -Value 'export' -NoNewline
    $data = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    $data.app_version = '0.1.1'
    $data | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $manifest
    Assert-Rejected { & $installer @argsInstall } 'Manifest digest mismatch'
    $argsInstall.ManifestSha256 = (Get-FileHash -LiteralPath $manifest).Hash
    $file = "$bundle/language/hy-mt3/chat_template.jinja"
    $original = [IO.File]::ReadAllBytes($file)
    [IO.File]::WriteAllBytes($file,[byte[]]::new($original.Length))
    Assert-Rejected { & $installer @argsInstall } 'SHA-256 mismatch'
    [IO.File]::WriteAllBytes($file,$original)
    Assert-Version '0.1.0'
    # Reproduce the persisted state at interruption between directory renames.
    [IO.Directory]::Move($active,"$root/previous")
    [IO.Directory]::CreateDirectory("$root/staging") | Out-Null
    Copy-Item -LiteralPath $manifest -Destination "$root/staging"
    & $installer -Action Recover -TestId $id -ManifestSha256 $hash
    Assert-Version '0.1.0'
    if (Test-Path -LiteralPath "$root/staging") { throw 'Staging survived recovery' }
    & $installer @argsInstall
    Assert-Version '0.1.1'
    & $installer -Action Rollback -TestId $id -ManifestSha256 $hash
    Assert-Version '0.1.0'
    & $installer -Action Uninstall -TestId $id
    if ((Test-Path -LiteralPath $active) -or (Test-Path -LiteralPath "$root/previous") -or
        [IO.File]::ReadAllText("$root/settings.json") -cne '{"preserve":true}' -or
        [IO.File]::ReadAllText("$root/export.png") -cne 'export') { throw 'Uninstall invariant failed' }
    Write-Output 'PASS settings and export preserved'
} finally {
    $env:FLOATBEAN_TEST_WORKER = $worker
    Pop-Location
    foreach ($path in $bundle,$root) {
        if ([IO.Path]::GetDirectoryName($path) -eq (Join-Path $repo target) -and $path.EndsWith("-$id") -and (Test-Path -LiteralPath $path)) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }
}
