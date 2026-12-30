#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$temp = Join-Path ([IO.Path]::GetTempPath()) ('floatbean-runtime-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $temp | Out-Null
try {
  $report = Join-Path $temp 'runtime'
  $args = '-Version'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/benchmark/Measure-Runtime.ps1') -Mode Sample -Executable (Get-Command pwsh).Source -ArgumentList $args -Iterations 2 -OutputDirectory $report -SampleIntervalMs 10
  if ($LASTEXITCODE -ne 0) { throw 'runtime performance harness failed' }
  $data = Get-Content (Join-Path $report 'runtime-report.json') -Raw | ConvertFrom-Json
  foreach ($name in @('p95_process_create_ms','failure_count','peak_private_bytes','peak_working_set_bytes','peak_handles','samples')) { if ($null -eq $data.$name) { throw "missing runtime field $name" } }
  if ($data.samples -ne 2 -or $data.failure_count -ne 0) { throw 'runtime sample count/failure mismatch' }
  $loop = Join-Path $temp 'loop'
  & pwsh -NoProfile -File (Join-Path $root 'scripts/benchmark/Measure-Runtime.ps1') -Mode Stability -Executable (Get-Command pwsh).Source -ArgumentList $args -Iterations 2 -OutputDirectory $loop -SampleIntervalMs 10
  if ($LASTEXITCODE -ne 0) { throw 'stability loop failed' }
  $loopData = Get-Content (Join-Path $loop 'stability-report.json') -Raw | ConvertFrom-Json
  if ($loopData.measurement_kind -ne 'host-process-restart-loop' -or $data.p95_startup_ms) { throw 'Unexpected client readiness or soak claim' }
  if ($loopData.iterations -ne 2 -or $loopData.failure_count -ne 0) { throw 'stability report mismatch' }
  Write-Output 'PASS runtime and stability harness contracts'
} finally { if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Recurse -Force } }
