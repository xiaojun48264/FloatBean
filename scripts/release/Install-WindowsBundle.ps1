#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Install','Rollback','Recover','Uninstall')][string]$Action,
    [string]$BundleDirectory,
    [string]$ManifestSha256,
    [string]$PublisherThumbprint,
    [guid]$TestId = [guid]::Empty
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Windows required' }
$test = $TestId -ne [guid]::Empty
$root = if ($test) { Join-Path ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))) "target/installer-$TestId" }
        else { Join-Path $env:LOCALAPPDATA 'Programs/FloatBean' }
$verify = Join-Path $PSScriptRoot 'Verify-OfflineBundle.ps1'
function Assert-Publisher([string]$Path) {
    if ($test) { return }
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($PublisherThumbprint -notmatch '^[a-f0-9]{40}$' -or $signature.Status -ne 'Valid' -or
        $signature.SignerCertificate.Thumbprint -ne $PublisherThumbprint) { throw 'Untrusted publisher' }
}
Assert-Publisher $PSCommandPath
Assert-Publisher $verify
$programs = 'floatbean.exe','fb-language.exe','fb_win.dll'
$model = 'chat_template.jinja','genai_config.json','model.onnx','model.onnx.data','tokenizer_config.json',
    'tokenizer.json','onnxruntime-genai.dll','onnxruntime.dll','onnxruntime_providers_shared.dll',
    'LICENSE.txt','NOTICE.md','onnxruntime/LICENSE','onnxruntime/ThirdPartyNotices.txt',
    'onnxruntime_genai/LICENSE','onnxruntime_genai/ThirdPartyNotices.txt'
$payload = $programs + @($model | ForEach-Object { "language/hy-mt3/$_" })
function Assert-Package([string]$Path) {
    if ($ManifestSha256 -notmatch '^[a-f0-9]{64}$' -or
        (Get-FileHash -LiteralPath "$Path/manifest.json").Hash -ne $ManifestSha256) { throw 'Manifest digest mismatch' }
    & $verify -BundleDirectory $Path -TrustedSignature FloatBean | Out-Null
    $manifest = Get-Content -LiteralPath "$Path/manifest.json" -Raw | ConvertFrom-Json
    if ($manifest.resources.Count -ne $payload.Count -or
        (Compare-Object $payload $manifest.resources.name -CaseSensitive) -or
        ($manifest.resources | Where-Object { $_.version -cne 'hy-mt3-1.8b-ort-int4-v1' })) { throw 'Incomplete Windows package' }
    foreach ($name in $programs) { Assert-Publisher "$Path/$name" }
    return [version]$manifest.app_version
}
function Assert-Idle {
    foreach ($process in Get-Process -Name floatbean,fb-language -ErrorAction SilentlyContinue) {
        if (!$process.Path -or $process.Path.StartsWith("$root\",[StringComparison]::OrdinalIgnoreCase)) {
            throw 'Close FloatBean and finish editing first'
        }
    }
}
$active = Join-Path $root active
$previous = Join-Path $root previous
$stage = Join-Path $root staging
function Remove-Package([string]$Path) {
    if ($Path -notin @($active,$previous,$stage)) { throw 'Unknown package directory' }
    if (![IO.Directory]::Exists($Path)) { return }
    # Never recursively delete an installation. Unknown files (including exports) stay intact.
    $items = @(Get-ChildItem -LiteralPath $Path -Force -Recurse)
    foreach ($item in $items) {
        $relative = [IO.Path]::GetRelativePath($Path,$item.FullName).Replace('\','/')
        if (!$item.PSIsContainer -and $relative -notin ($payload + 'manifest.json' + 'bundle-report.json')) {
            throw 'Move personal files outside the package first'
        }
    }
    foreach ($item in $items | Sort-Object FullName -Descending) {
        if ($item.PSIsContainer) { [IO.Directory]::Delete($item.FullName) }
        else { [IO.File]::Delete($item.FullName) }
    }
    [IO.Directory]::Delete($Path)
}
if ($Action -eq 'Install') {
    $bundle = [IO.Path]::GetFullPath($BundleDirectory)
    $version = Assert-Package $bundle
}
$marker = Join-Path $root '.floatbean-v1'
if (![IO.Directory]::Exists($root)) {
    if ($Action -ne 'Install') { throw 'Installation missing' }
    New-Item -ItemType Directory -Path $root | Out-Null
    [IO.File]::WriteAllText($marker,'FloatBean')
}
foreach ($dir in $root,$active,$previous,$stage,$marker) {
    if ((Get-Item -LiteralPath $dir -Force -ErrorAction SilentlyContinue).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked installation path' }
}
if ([IO.File]::ReadAllText($marker) -cne 'FloatBean') { throw 'Unknown installation' }
$lock = [IO.File]::Open($marker,'Open','ReadWrite','None')
try {
    Assert-Idle
    foreach ($dir in $active,$previous,$stage) {
        if ([IO.Directory]::Exists($dir) -and (Get-ChildItem -LiteralPath $dir -Force -Recurse -Attributes ReparsePoint)) { throw 'Linked installation entry' }
    }
    if (![IO.Directory]::Exists($active) -and [IO.Directory]::Exists($previous)) {
        [IO.Directory]::Move($previous,$active)
    }
    Remove-Package $stage
    switch ($Action) {
        Install {
            if ([IO.Directory]::Exists($active)) {
                $old = Get-Content -LiteralPath "$active/manifest.json" -Raw | ConvertFrom-Json
                if ($version -le [version]$old.app_version) { throw 'Upgrade requires a newer version' }
            }
            [IO.Directory]::CreateDirectory($stage) | Out-Null
            foreach ($name in ($payload + 'manifest.json')) {
                $dest = Join-Path $stage $name
                [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest)) | Out-Null
                [IO.File]::Copy((Join-Path $bundle $name),$dest)
            }
            $null = Assert-Package $stage
            Assert-Idle
            Remove-Package $previous
            if ([IO.Directory]::Exists($active)) { [IO.Directory]::Move($active,$previous) }
            try { [IO.Directory]::Move($stage,$active) }
            catch {
                if ([IO.Directory]::Exists($previous)) { [IO.Directory]::Move($previous,$active) }
                throw
            }
        }
        Rollback {
            $null = Assert-Package $previous
            Assert-Idle
            [IO.Directory]::Move($active,$stage)
            try { [IO.Directory]::Move($previous,$active) }
            catch { [IO.Directory]::Move($stage,$active); throw }
            Remove-Package $stage
        }
        Recover { $null = Assert-Package $active }
        Uninstall {
            Remove-Package $previous
            Remove-Package $active
        }
    }
} finally { $lock.Dispose() }
if ($Action -eq 'Uninstall' -and !(Get-ChildItem -LiteralPath $root -Force -Exclude '.floatbean-v1' | Where-Object Name -ne '.floatbean-v1')) {
    [IO.File]::Delete($marker)
    [IO.Directory]::Delete($root)
}
Write-Output "$Action OK (isolated=$test)"
