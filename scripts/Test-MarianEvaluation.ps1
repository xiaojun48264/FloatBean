#Requires -Version 7.0
# Recompute the release metric from the corpus and predictions, independently of the worker.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Results,
    [string]$Corpus = (Join-Path $PSScriptRoot '../crates/fb-language/evaluation/parallel.tsv'),
    [string]$Manifest = (Join-Path $PSScriptRoot '../engines/marian/files.sha256'),
    [string]$ResourceRoot,
    [switch]$RequirePass
)
$ErrorActionPreference = 'Stop'
$manifestRows = @(Get-Content -LiteralPath $Manifest | Where-Object { $_.Trim() })
if ($manifestRows.Count -ne 11) { throw 'Expected 11 Marian manifest entries' }
foreach ($line in $manifestRows) {
    $parts = $line -split '\s+'
    $size = 0L
    if ($parts.Count -ne 3 -or [string]::IsNullOrWhiteSpace($parts[0]) -or
        [IO.Path]::IsPathRooted($parts[0]) -or $parts[0] -match '(^|/)\.\.(/|$)' -or
        ![int64]::TryParse($parts[1], [ref]$size) -or $size -le 0 -or
        $parts[2] -notmatch '^[0-9a-fA-F]{64}$') {
        throw "Malformed Marian manifest entry: $line"
    }
    if ($ResourceRoot) {
        $relative = $parts[0] -replace '/', [IO.Path]::DirectorySeparatorChar
        $path = Join-Path $ResourceRoot $relative
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing Marian component $($parts[0])" }
        $item = Get-Item -LiteralPath $path
        if ($item.Length -ne $size -or
            (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $parts[2]) {
            throw "Marian component checksum mismatch: $($parts[0])"
        }
    }
}
$notice = Join-Path (Split-Path -Parent $Manifest) 'NOTICE.md'
if (!(Test-Path -LiteralPath $notice -PathType Leaf)) { throw 'Missing Marian NOTICE.md' }
if ($ResourceRoot) {
    foreach ($license in 'Apache-2.0.txt', 'CC-BY-4.0.txt') {
        if (!(Test-Path -LiteralPath (Join-Path $ResourceRoot $license) -PathType Leaf)) {
            throw "Missing Marian license text $license"
        }
    }
}
$cases = @(Import-Csv -LiteralPath $Corpus -Delimiter "`t" -Header category,en,zh,key)
if ($cases.Count -ne 100) {throw 'Expected 100 fixed cases'}
foreach ($category in 'normal','error','negation','number','identifier') {
    $group = @($cases | Where-Object category -CEQ $category)
    if ($group.Count -ne 20 -or @($group | Where-Object key -CEQ '1').Count -ne 4) {
        throw "Invalid category or critical case count for $category"
    }
}
$blocked = $false
foreach ($direction in 'en-zh','zh-en') {
    $src,$dst = $direction.Split('-')
    $rows = @(Import-Csv -LiteralPath (Join-Path $Results "$direction.tsv") -Delimiter "`t")
    if ($rows.Count -ne $cases.Count) {throw "Missing rows in $direction"}
    $exact = $critical = $empty = 0
    for ($i=0; $i -lt $cases.Count; $i++) {
        $case = $cases[$i]
        $row = $rows[$i]
        $isKey = $case.key -ceq '1'
        if ($row.id -ne ($i+1).ToString() -or $row.category -cne $case.category -or
            $row.critical -cne $isKey.ToString().ToLowerInvariant() -or
            ![string]::Equals($row.source,$case.$src,[StringComparison]::Ordinal) -or
            ![string]::Equals($row.reference,$case.$dst,[StringComparison]::Ordinal)) {
            throw "Case mismatch in $direction at row $($i+1)"
        }
        if ([string]::IsNullOrWhiteSpace($row.prediction)) { $empty++ }
        if ([string]::Equals($row.prediction,$case.$dst,[StringComparison]::Ordinal)) {
            $exact++
            if ($isKey) { $critical++ }
        }
    }
    $pass = $exact -ge 95 -and $critical -eq 20
    $blocked = $blocked -or !$pass
    [pscustomobject]@{Direction=$direction; Total=$rows.Count; Exact=$exact; CriticalExact=$critical; Empty=$empty; Passed=$pass}
}
if ($RequirePass -and $blocked) { throw 'Translation release gate failed' }
