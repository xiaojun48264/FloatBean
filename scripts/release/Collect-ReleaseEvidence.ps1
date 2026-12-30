#Requires -Version 7.2
[CmdletBinding()]
param(
    [string[]]$ReportPath = @(),
    [string]$ReportDirectory = '',
    [Parameter(Mandatory)][string]$OutputPath,
    [switch]$AllowBlocked
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
if ($ReportDirectory) {
    $directory = [IO.Path]::GetFullPath($ReportDirectory)
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) { throw "Evidence report directory does not exist: $directory" }
    $ReportPath = @(Get-ChildItem -LiteralPath $directory -Filter '*.md' -File | Sort-Object Name | ForEach-Object FullName)
    if (!$ReportPath.Count) { throw "No Markdown evidence reports in $directory" }
}
$requiredReports = @('T18-install-lifecycle.md','T19-desktop-r3.md','T20-language-privacy-r4.md','T21-runtime-performance.md','T23-release-candidate.md')
if ($ReportPath.Count -eq 0) { $ReportPath = $requiredReports | ForEach-Object { Join-Path $root ('docs/reports/' + $_) } }
$records = [Collections.Generic.List[object]]::new()
$map = @{ '部分通过'='blocked'; '组件通过'='blocked'; '通过'='passed'; 'passed'='passed'; 'PASS'='passed'; '失败'='failed'; 'failed'='failed'; '受阻'='blocked'; 'blocked'='blocked'; '未运行'='not-run'; 'not-run'='not-run'; 'NotRun'='not-run' }
foreach ($path in $ReportPath) {
    $resolved = [IO.Path]::GetFullPath($path)
    if (-not (Test-Path -LiteralPath $resolved -PathType Leaf)) { throw "Evidence report does not exist: $resolved" }
    $lines = @(Get-Content -LiteralPath $resolved -Encoding utf8)
    $before = $records.Count
    $statusTable = $false
    foreach ($line in $lines) {
        if (!$line.StartsWith('|')) { $statusTable = $false; continue }

        if ($line -notmatch '^\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|') {
            if ($statusTable) { throw "Incomplete evidence row in $resolved - $line" }
            continue
        }
        $item = $Matches[1].Trim(); $statusRaw = $Matches[2].Trim(); $evidence = $Matches[3].Trim()
        if ($statusRaw -in @('状态','status')) { $statusTable = $true; continue }
        if (!$statusTable -or ($item -match '^:?-+:?$' -and $statusRaw -match '^:?-+:?$')) { continue }
        if (!$item -or !$evidence) { throw "Missing item or evidence in $resolved - $line" }
        $status = if ($map.ContainsKey($statusRaw)) { $map[$statusRaw] } else { 'unknown' }
        $records.Add([ordered]@{ report=[IO.Path]::GetFileName($resolved); item=$item; status=$status; status_raw=$statusRaw; evidence=$evidence })
    }
    if ([IO.Path]::GetFileName($resolved) -eq 'T23-release-candidate.md') {
        $required = 'I01 I02 I03 I04 I05 I06 I07 M01 M02 M03 M04 M05 M06 C01 C02 C03 C04 L01 L02 L03 L04 S01 S02 P01 A01 Q01 R0 R1 R2 R3 R4 U01 V01' -split ' '
        $rows = @($records | Select-Object -Skip $before)
        foreach ($id in $required) {
            if (@($rows | Where-Object item -eq $id).Count -ne 1) {
                $records.Add([ordered]@{ report=[IO.Path]::GetFileName($resolved); item=$id; status='blocked'; status_raw=''; evidence='Missing or duplicate verdict' })
            }
        }
    }
    if ($records.Count -eq $before) {
        $records.Add([ordered]@{ report=[IO.Path]::GetFileName($resolved); item='Missing status table'; status='blocked'; status_raw=''; evidence='No structured verdict' })
    }
}
if ($records.Count -eq 0) { throw 'No evidence records found' }
$names = @($ReportPath | ForEach-Object { [IO.Path]::GetFileName($_) })
foreach ($name in $requiredReports) {
    if (@($names | Where-Object { $_ -eq $name }).Count -ne 1) {
        $records.Add([ordered]@{ report=$name; item='Report inventory'; status='blocked'; status_raw=''; evidence='Missing or duplicate report' })
    }
}
$failed = @($records | Where-Object status -in @('failed','unknown','not-run')); $blocked = @($records | Where-Object status -eq 'blocked')
$status = if ($failed.Count -gt 0) { 'failed' } elseif ($blocked.Count -gt 0) { 'blocked' } else { 'passed' }
$result = [ordered]@{ format=1; generated_at_utc=[DateTime]::UtcNow.ToString('o'); status=$status; release_allowed=($status -eq 'passed'); reports=@($ReportPath | ForEach-Object { [IO.Path]::GetFullPath($_) }); records=@($records); blockers=@($blocked + $failed) }
$out = [IO.Path]::GetFullPath($OutputPath); New-Item -ItemType Directory -Force -Path (Split-Path -Parent $out) | Out-Null; [IO.File]::WriteAllText($out, ($result | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
Write-Output "Release evidence status: $status ($($records.Count) records)"
if ($status -eq 'failed' -or ($status -eq 'blocked' -and -not $AllowBlocked)) { exit 1 }
