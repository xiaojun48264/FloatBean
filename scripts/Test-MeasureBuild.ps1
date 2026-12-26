#Requires -Version 7.2
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$measure = Join-Path $root 'scripts/Measure-Build.ps1'
$case = Join-Path ([IO.Path]::GetTempPath()) ('FloatBean-measure-timing-missing-' + [guid]::NewGuid().ToString('N'))
$fakeBin = Join-Path $case 'bin'
$workRoot = Join-Path $case 'work'
$output = Join-Path $case 'output'
New-Item -ItemType Directory -Force -Path $fakeBin, $workRoot, $output | Out-Null
$oldPath = $env:PATH
try {
    @'
@echo off
if "%1"=="-V" (
  echo cargo 1.99.1
  exit /b 0
)
echo Compiling rune v0.0.0
exit /b 0
'@ | Set-Content -LiteralPath (Join-Path $fakeBin 'cargo.cmd') -Encoding ascii
    @'
@echo off
if "%1"=="-Vv" (
  echo rustc 1.99.1 (58cf8f9c3 2026-10-13)
  echo binary: rustc
  echo commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67
  echo commit-date: 2026-10-13
  echo host: x86_64-pc-windows-msvc
  echo release: 1.99.1
  echo LLVM version: 23.1.1
  exit /b 0
)
exit /b 0
'@ | Set-Content -LiteralPath (Join-Path $fakeBin 'rustc.cmd') -Encoding ascii
    $env:PATH = "$fakeBin;$oldPath"
    & pwsh -NoProfile -File $measure -Scope Core -Rounds 5 -Workers 1 -WorkRoot $workRoot -OutputDirectory $output -ChangedPath 'crates/fb-core/src/lib.rs' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Measure-Build failed while collecting the timing-missing regression fixture' }
    $sample = Join-Path $output 'samples.csv'
    if (-not (Test-Path -LiteralPath $sample -PathType Leaf)) { throw 'Measure-Build did not produce samples.csv' }
    $rows = @(Import-Csv -LiteralPath $sample)
    if ($rows.Count -eq 0) { throw 'Measure-Build produced no timing-missing rows' }
    foreach ($row in $rows) {
        foreach ($column in @('compile_ms','link_ms','queue_ms','test_ms','cache_restore_ms')) {
            if ([string]$row.$column -notmatch '^invalid:timing_unavailable$') {
                throw "timing-missing output fabricated $column for $($row.scenario)"
            }
        }
        if ([string]$row.phase_status -notmatch '^compile=invalid:timing_unavailable;link=invalid:timing_unavailable;queue=invalid:timing_unavailable;test=invalid:timing_unavailable;cache_restore=invalid:timing_unavailable$') {
            throw "timing-missing phase status is not explicit for $($row.scenario)"
        }
    }
    Write-Output 'PASS timing-missing metrics remain explicitly invalid'
} finally {
    $env:PATH = $oldPath
    if (Test-Path -LiteralPath $case) { Remove-Item -LiteralPath $case -Recurse -Force }
}
