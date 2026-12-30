#Requires -Version 7.2
[CmdletBinding()]
param(
    [switch]$Offline,
    [ValidateSet('debug','release')][string]$Profile = 'debug',
    [string]$ArtifactDirectory = '',
    [string]$RuntimeDirectory = '',
    [string]$BundleDirectory = '',
    [string]$ArchivePath = '',
    [string]$Version = '0.1.0',
    [string]$Signature = 'hy-mt3',
    [ValidateRange(1,65535)][int]$ProtocolVersion = 1
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$manifestPath = Join-Path $root 'engines/hy-mt3/files.sha256'
if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) { throw "Hy-MT3 manifest is missing: $manifestPath" }

function Resolve-Directory([string]$Path, [string]$Fallback) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return [IO.Path]::GetFullPath((Join-Path $root $Fallback)) }
    return [IO.Path]::GetFullPath($Path)
}

function Copy-VerifiedResource([string]$Name, [int64]$Bytes, [string]$Digest, [string[]]$Candidates, [string]$DestinationRoot) {
    $source = $null
    foreach ($candidate in $Candidates) {
        if (-not [string]::IsNullOrWhiteSpace($candidate) -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            $source = [IO.Path]::GetFullPath($candidate)
            break
        }
    }
    if ($null -eq $source) {
        $hint = if ($Offline) { 'Offline mode only uses local artifacts. Populate artifacts/hy-mt3-genai-cpu-int4-v3 and artifacts/hy-mt3-runtime.' } else { 'Place the pinned Hy-MT3 artifacts in artifacts/hy-mt3-genai-cpu-int4-v3 and runtime DLLs in artifacts/hy-mt3-runtime, then retry.' }
        throw "Missing Hy-MT3 resource '$Name'. $hint"
    }
    $item = Get-Item -LiteralPath $source
    if ([int64]$item.Length -ne $Bytes) { throw "Hy-MT3 resource size mismatch for $Name. Expected $Bytes, got $($item.Length)." }
    $actual = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -cne $Digest.ToLowerInvariant()) { throw "Hy-MT3 resource SHA-256 mismatch for $Name." }
    $destination = Join-Path $DestinationRoot ($Name -replace '/', '\')
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
    Copy-Item -LiteralPath $source -Destination $destination -Force
}

Push-Location $root
try {
    $modelRoot = Resolve-Directory $ArtifactDirectory 'artifacts/hy-mt3-genai-cpu-int4-v3'
    $runtimeRoot = Resolve-Directory $RuntimeDirectory 'artifacts/hy-mt3-runtime'
    $cacheRoot = Resolve-Directory '' 'artifacts/hy-mt3'
    $output = [IO.Path]::GetFullPath((Join-Path $root "target/$Profile/language/hy-mt3"))
    if (Test-Path -LiteralPath $output) { Remove-Item -LiteralPath $output -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $output | Out-Null

    foreach ($line in (Get-Content -LiteralPath $manifestPath)) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $parts = $line -split '\s+'
        if ($parts.Count -ne 3) { throw "Invalid Hy-MT3 manifest line: $line" }
        $name = $parts[0]
        [int64]$bytes = $parts[1]
        $digest = $parts[2]
        $leaf = Split-Path -Leaf $name
        $candidates = @(
            (Join-Path $modelRoot ($name -replace '/', '\')),
            (Join-Path $runtimeRoot ($name -replace '/', '\')),
            (Join-Path $cacheRoot ($name -replace '/', '\')),
            (Join-Path $root ("artifacts/hy-mt3/$($name -replace '/', '\')"))
        )
        if ($name -in @('LICENSE.txt','NOTICE.md')) { $candidates += Join-Path $root ("engines/hy-mt3/$name") }
        Copy-VerifiedResource $name $bytes $digest $candidates $output
    }

    # Re-read the manifest after copying so the staged payload is independently verified.
    foreach ($line in (Get-Content -LiteralPath $manifestPath)) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $parts = $line -split '\s+'
        $name = $parts[0]
        $path = Join-Path $output ($name -replace '/', '\')
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Staged Hy-MT3 resource is missing: $name" }
        $item = Get-Item -LiteralPath $path
        if ([int64]$item.Length -ne [int64]$parts[1]) { throw "Staged Hy-MT3 resource size mismatch: $name" }
        $actual = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -cne $parts[2].ToLowerInvariant()) { throw "Staged Hy-MT3 resource SHA-256 mismatch: $name" }
    }

    if (-not [string]::IsNullOrWhiteSpace($BundleDirectory)) {
        $newBundle = Join-Path $root 'scripts/release/New-OfflineBundle.ps1'
        $verifyBundle = Join-Path $root 'scripts/release/Verify-OfflineBundle.ps1'
        $bundle = [IO.Path]::GetFullPath($BundleDirectory)
        $bundleArgs = @('-SourceDirectory', $output, '-OutputDirectory', $bundle, '-Version', $Version, '-Signature', $Signature, '-ProtocolVersion', $ProtocolVersion)
        if ($ArchivePath) { $bundleArgs += @('-ArchivePath', [IO.Path]::GetFullPath($ArchivePath)) }
        & pwsh -NoProfile -File $newBundle @bundleArgs
        if ($LASTEXITCODE) { throw 'Hy-MT3 offline bundle creation failed' }
        & pwsh -NoProfile -File $verifyBundle -BundleDirectory $bundle -TrustedSignature $Signature -ExpectedProtocolVersion $ProtocolVersion
        if ($LASTEXITCODE) { throw 'Hy-MT3 offline bundle verification failed' }
    }
    Write-Output "Prepared Hy-MT3 package at $output"
} finally { Pop-Location }
