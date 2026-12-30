#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BundleDirectory,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$TrustedSignature,
    [ValidateRange(1,65535)][int]$ExpectedProtocolVersion = 1,
    [string]$ReportPath = ''
)
$ErrorActionPreference = 'Stop'
$bundle = [IO.Path]::GetFullPath($BundleDirectory)
if (-not (Test-Path -LiteralPath $bundle -PathType Container)) { throw "Bundle directory does not exist: $bundle" }
if ((Get-Item -LiteralPath $bundle -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked bundle root' }
$entries = @(Get-ChildItem -LiteralPath $bundle -Force -Recurse)
foreach ($entry in $entries) {
    if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked bundle entry' }
}
$manifestPath = Join-Path $bundle 'manifest.json'
if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) { throw 'Bundle manifest.json is missing' }
$manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding utf8 | ConvertFrom-Json
if ([int]$manifest.bundle_format -ne 1) { throw 'Unsupported bundle format' }
if ([string]::IsNullOrWhiteSpace([string]$manifest.app_version)) { throw 'Manifest app_version is empty' }
if ([int]$manifest.protocol_version -ne $ExpectedProtocolVersion) { throw 'Manifest protocol version mismatch' }
if ([string]$manifest.signature -cne $TrustedSignature) { throw 'Manifest signature mismatch' }
$resources = @($manifest.resources)
if ($resources.Count -eq 0) { throw 'Manifest has no resources' }
$seen = @{}
foreach ($resource in $resources) {
    $name = [string]$resource.name
    if ([string]::IsNullOrWhiteSpace($name) -or [IO.Path]::IsPathRooted($name) -or $name -match '(^|/)\.\.(?:/|$)' -or $name -match '[\\:*?"<>|]|(^|/)(\.|)(/|$)|[. ](/|$)' -or $name -in @('manifest.json','bundle-report.json')) { throw "Unsafe resource path: $name" }
    if ($seen.ContainsKey($name)) { throw "Duplicate resource: $name" }
    $seen[$name] = $true
    $path = Join-Path $bundle ($name -replace '/','\')
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing resource: $name" }
    $item = Get-Item -LiteralPath $path
    $actualHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ([int64]$resource.size -ne [int64]$item.Length) { throw "Resource size mismatch: $name" }
    if ([string]$resource.sha256 -notmatch '^[0-9a-fA-F]{64}$' -or $actualHash -cne ([string]$resource.sha256).ToLowerInvariant()) { throw "Resource SHA-256 mismatch: $name" }
    if ([string]::IsNullOrWhiteSpace([string]$resource.version)) { throw "Resource version is empty: $name" }
}
$allowed = @('manifest.json','bundle-report.json') + @($resources | ForEach-Object { [string]$_.name })
$actual = @( $entries | Where-Object { !$_.PSIsContainer } | ForEach-Object { [IO.Path]::GetRelativePath($bundle,$_.FullName).Replace('\','/') })
$unexpected = @($actual | Where-Object { $_ -notin $allowed })
if ($unexpected.Count -gt 0) { throw "Unexpected bundle files: $($unexpected -join ', ')" }
$result = [ordered]@{ format=1; passed=$true; bundle_directory=$bundle; app_version=[string]$manifest.app_version; protocol_version=[int]$manifest.protocol_version; resource_count=$resources.Count; signature_verified=$false; signature_status='declared-signature-unverified' }
if ($ReportPath) { $resolved = [IO.Path]::GetFullPath($ReportPath); New-Item -ItemType Directory -Force -Path (Split-Path -Parent $resolved) | Out-Null; [IO.File]::WriteAllText($resolved, ($result | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false)) }
Write-Output "Offline bundle verified: $bundle ($($resources.Count) resources)"

