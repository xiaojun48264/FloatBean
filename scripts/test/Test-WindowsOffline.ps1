#Requires -Version 7.2
param([Parameter(Mandatory)][guid]$TestId)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$root = Join-Path $repo "target/installer-$TestId"
$active = Join-Path $root active
$worker = Join-Path $active fb-language.exe
if (!(Test-Path -LiteralPath $worker)) { throw 'Install the isolated bundle first' }
$build = cargo test --locked --offline -p fb-language --test child_client --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'child_client' -and $_.executable }
if ($LASTEXITCODE -or !$build) { throw 'Test build failed' }
$exe = Join-Path $root probe.exe
$ocr = cargo test --locked --offline -p floatbean --test language_process --no-run --message-format=json |
    ConvertFrom-Json | Where-Object { $_.target.name -eq 'language_process' -and $_.executable }
if ($LASTEXITCODE -or !$ocr) { throw 'OCR test build failed' }
if (Test-Path -LiteralPath $exe) { throw 'Probe path already exists' }
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
try {
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $control = [Net.Sockets.TcpClient]::new('127.0.0.1',$port)
    $listener.AcceptTcpClient().Dispose()
    $control.Dispose()
    Write-Output 'PASS host loopback control'
    foreach ($test in 'windows_worker_reads_a_synthetic_image_through_the_real_pipe','container_denies_loopback','installed_hy_mt3_translates_both_directions_over_the_real_pipe','cancelled_cold_load_does_not_discard_immediate_retry','interrupted_worker_drops_old_job_and_recovers') {
        $binary = if ($test -like 'windows_worker_*') { $ocr.executable } else { $build.executable }
        if ("$test`: test" -notin (& $binary --ignored --list)) { throw "Missing test $test" }
        Copy-Item -LiteralPath $binary -Destination $exe
        $info = [Diagnostics.ProcessStartInfo]::new("$repo/target/offline_container.exe")
        $info.WorkingDirectory = $root
        $info.ArgumentList.Add($exe)
        $info.ArgumentList.Add($test)
        $info.Environment['FLOATBEAN_TEST_WORKER'] = $worker
        $info.Environment['FLOATBEAN_PROBE_PORT'] = "$port"
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.RedirectStandardInput = $info.RedirectStandardOutput = $true
        $process = [Diagnostics.Process]::Start($info)
        try {
            $sid = $process.StandardOutput.ReadLine()
            if ($sid -notmatch '^S-1-15-2-\d+(-\d+)+$') { throw 'Profile creation failed' }
            icacls $root /grant "*${sid}:(OI)(CI)RX" | Out-Null
            if ($LASTEXITCODE) { throw 'Cannot grant read access' }
            $process.StandardInput.WriteLine('ready')
            $samples = 0
            $interrupted = $false
            while (!$process.WaitForExit(100)) {
                if ($test -eq 'container_denies_loopback') { continue }
                foreach ($child in Get-Process -Name fb-language -ErrorAction SilentlyContinue) {
                    if ($child.Path -ne $worker -or $child.StartTime -lt $process.StartTime) { continue }
                    if ($test -like 'interrupted_*' -and !$interrupted) {
                        $child.Kill()
                        $interrupted = $true
                        continue
                    }
                    $connections = netstat.exe -ano | Select-String "\s$($child.Id)\s*$"
                    if ($LASTEXITCODE -or $connections) { throw 'Socket sample failed or worker endpoint detected' }
                    $samples++
                }
            }
            if ($test -eq 'container_denies_loopback') {
                if ($process.ExitCode -notin 10013,10060 -or $listener.Pending()) { throw 'Loopback was not isolated' }
                Write-Output "Loopback WSA $($process.ExitCode)"
            } else {
                if ($process.ExitCode -or !$samples -or ($test -like 'interrupted_*' -and !$interrupted)) {
                    throw "$test failed ($($process.ExitCode)), samples=$samples"
                }
                Write-Output "Worker TCP/UDP endpoint samples=$samples hits=0 interrupted=$interrupted"
            }
            Write-Output "PASS zero-capability AppContainer $test"
        } finally {
            $process.StandardInput.Close()
            $process.WaitForExit()
            $process.Dispose()
            if ($sid -match '^S-1-15-2-\d+(-\d+)+$') { icacls $root /remove:g "*$sid" | Out-Null }
        }
    }
} finally {
    $listener.Stop()
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe }
}
