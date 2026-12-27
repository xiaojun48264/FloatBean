#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SourceDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Version,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Signature,
    [ValidateRange(1,65535)][int]$ProtocolVersion = 1,
    [ValidateNotNullOrEmpty()][string]$ResourceVersion = '1',
    [string]$ArchivePath = ''
)
$ErrorActionPreference = 'Stop'
$source = [IO.Path]::GetFullPath($SourceDirectory)
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (-not (Test-Path -LiteralPath $source -PathType Container)) { throw "Source directory does not exist: $source" }

function Test-PathWithinDirectory {
    param(
        [Parameter(Mandatory)][string]$Candidate,
        [Parameter(Mandatory)][string]$Ancestor
    )

    $relative = [IO.Path]::GetRelativePath($Ancestor, $Candidate)
    if ($relative -eq '.') { return $true }
    if ([IO.Path]::IsPathRooted($relative)) { return $false }
    return $relative -ne '..' -and
        -not $relative.StartsWith('../', [StringComparison]::Ordinal) -and
        -not $relative.StartsWith('..\', [StringComparison]::Ordinal)
}

if ((Test-PathWithinDirectory -Candidate $output -Ancestor $source) -or
    (Test-PathWithinDirectory -Candidate $source -Ancestor $output)) {
    throw 'OutputDirectory must be unrelated to SourceDirectory'
}
if (Test-Path -LiteralPath $output) { Remove-Item -LiteralPath $output -Recurse -Force }
New-Item -ItemType Directory -Force -Path $output | Out-Null
$files = @(Get-ChildItem -LiteralPath $source -Recurse -File | Sort-Object FullName)
if ($files.Count -eq 0) { throw 'Source directory contains no resources' }
$resources = [Collections.Generic.List[object]]::new()
foreach ($file in $files) {
    $relative = [IO.Path]::GetRelativePath($source, $file.FullName).Replace('\','/')
    if ([IO.Path]::IsPathRooted($relative) -or $relative.StartsWith('../') -or $relative -eq '..') { throw "Unsafe resource path: $relative" }
    if ($relative -in @('manifest.json','bundle-report.json')) { throw "Source uses reserved bundle file name: $relative" }
    $destination = Join-Path $output ($relative -replace '/','\')
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
    Copy-Item -LiteralPath $file.FullName -Destination $destination -Force
    $hash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
    $resources.Add([ordered]@{ name=$relative; version=$ResourceVersion; size=[int64]$file.Length; sha256=$hash })
}
$manifest = [ordered]@{
    bundle_format = 1
    app_version = $Version
    protocol_version = $ProtocolVersion
    signature = $Signature
    signature_kind = 'declared-signature-unverified'
    resources = @($resources)
}
$manifestPath = Join-Path $output 'manifest.json'
$utf8 = [Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 8), $utf8)
$manifestHash = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
$report = [ordered]@{ format=1; passed=$true; app_version=$Version; protocol_version=$ProtocolVersion; resource_count=$resources.Count; manifest_sha256=$manifestHash; signature_kind='declared-signature-unverified' }
[IO.File]::WriteAllText((Join-Path $output 'bundle-report.json'), ($report | ConvertTo-Json -Depth 8), $utf8)
if ($ArchivePath) {
    $archive = [IO.Path]::GetFullPath($ArchivePath)
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $archive) | Out-Null
    if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive -Force }
    Compress-Archive -Path (Join-Path $output '*') -DestinationPath $archive -CompressionLevel Optimal
    Write-Output "Offline bundle archive: $archive"
}
Write-Output "Offline bundle created: $output ($($resources.Count) resources)"

