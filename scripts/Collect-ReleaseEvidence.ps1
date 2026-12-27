#Requires -Version 7.2
[CmdletBinding()]
param(
    [string[]]$ReportPath = @(),
    [string]$ReportDirectory = '',
    [Parameter(Mandatory)][string]$OutputPath,
    [switch]$AllowBlocked
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if ($ReportDirectory) {
    $directory = [IO.Path]::GetFullPath($ReportDirectory)
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) { throw "Evidence report directory does not exist: $directory" }
    $ReportPath = @(Get-ChildItem -LiteralPath $directory -Filter '*.md' -File | Sort-Object Name | ForEach-Object FullName)
}
if ($ReportPath.Count -eq 0) { $ReportPath = @('T18-install-lifecycle.md','T19-desktop-r3.md','T20-language-privacy-r4.md','T21-runtime-performance.md','T23-release-candidate.md') | ForEach-Object { Join-Path $root ('docs/reports/' + $_) } }
$records = [Collections.Generic.List[object]]::new()
$map = @{ '通过'='passed'; 'passed'='passed'; 'PASS'='passed'; '失败'='failed'; 'failed'='failed'; '受阻'='blocked'; 'blocked'='blocked'; '未运行'='not-run'; 'not-run'='not-run'; 'NotRun'='not-run' }
foreach ($path in $ReportPath) {
    $resolved = [IO.Path]::GetFullPath($path)
    if (-not (Test-Path -LiteralPath $resolved -PathType Leaf)) { throw "Evidence report does not exist: $resolved" }
    $lines = @(Get-Content -LiteralPath $resolved -Encoding utf8)
    foreach ($line in $lines) {
        if ($line -notmatch '^\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|') { continue }
        $item = $Matches[1].Trim(); $statusRaw = $Matches[2].Trim(); $evidence = $Matches[3].Trim()
        if ($item -in @('项目','item','状态','status','证据','evidence') -or $statusRaw -in @('状态','status','证据','evidence') -or $item -match '^---+$') { continue }
        if ($statusRaw -match '^[-: ]+$') { continue }
        $status = if ($map.ContainsKey($statusRaw)) { $map[$statusRaw] } else { 'unknown' }
        $records.Add([ordered]@{ report=[IO.Path]::GetFileName($resolved); item=$item; status=$status; status_raw=$statusRaw; evidence=$evidence })
    }
}
if ($records.Count -eq 0) { throw 'No evidence records found' }
$failed = @($records | Where-Object status -in @('failed','unknown','not-run')); $blocked = @($records | Where-Object status -eq 'blocked')
$status = if ($failed.Count -gt 0) { 'failed' } elseif ($blocked.Count -gt 0) { 'blocked' } else { 'passed' }
$result = [ordered]@{ format=1; generated_at_utc=[DateTime]::UtcNow.ToString('o'); status=$status; release_allowed=($status -eq 'passed'); reports=@($ReportPath | ForEach-Object { [IO.Path]::GetFullPath($_) }); records=@($records); blockers=@($blocked + $failed) }
$out = [IO.Path]::GetFullPath($OutputPath); New-Item -ItemType Directory -Force -Path (Split-Path -Parent $out) | Out-Null; [IO.File]::WriteAllText($out, ($result | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
Write-Output "Release evidence status: $status ($($records.Count) records)"
if ($status -eq 'failed' -or ($status -eq 'blocked' -and -not $AllowBlocked)) { exit 1 }
