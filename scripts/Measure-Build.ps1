#Requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateRange(5,30)][int]$Rounds = 5,
    [ValidateRange(1,64)][int]$Workers = [Math]::Min(64, [Math]::Max(1, [Environment]::ProcessorCount)),
    [switch]$WithRelease,
    [switch]$DesktopSubset,
    [ValidateSet('Core','UI','Windows','Language','Full')][string]$Scope = 'Full',
    [string[]]$ChangedPath = @(),
    [string]$WorkRoot = [IO.Path]::GetTempPath(),
    [string]$OutputDirectory = ''
)
$ErrorActionPreference = 'Stop'
$source = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$base = Join-Path ([IO.Path]::GetFullPath($WorkRoot)) ('FloatBean-production-build-' + [guid]::NewGuid().ToString('N'))
$work = Join-Path $base 'workspace'
New-Item -ItemType Directory -Force -Path $work | Out-Null
foreach ($item in @('Cargo.toml','Cargo.lock','rust-toolchain.toml','crates','.cargo')) {
    $sourceItem = Join-Path $source $item
    if (Test-Path -LiteralPath $sourceItem) { Copy-Item -LiteralPath $sourceItem -Destination $work -Recurse }
}
# Copy only compile-time inputs. Never stage the installed models or engine targets.
foreach ($item in @('assets/brand/FloatBean-white.ico','assets/brand/FloatBean-white.png',
    'assets/brand/FloatBean.svg','assets/brand/IslandPreview.png','engines/hy-mt3/files.sha256',
    'engines/marian/Cargo.toml','engines/marian/Cargo.lock','engines/marian/files.sha256',
    'engines/marian/src/lib.rs','engines/marian/src/identity.rs')) {
    $dest = Join-Path $work $item
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
    Copy-Item -LiteralPath (Join-Path $source $item) -Destination $dest
}
# Git can check out manifests as LF or CRLF. Hash the exact normalized files Cargo reads.
foreach ($file in Get-ChildItem -LiteralPath $work -File -Recurse -Force) {
    if ($file.Name -in @('Cargo.toml','Cargo.lock','rust-toolchain.toml')) {
        [IO.File]::WriteAllText($file.FullName, [IO.File]::ReadAllText($file.FullName).Replace("`r`n","`n"))
    }
}
$out = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { $base }
New-Item -ItemType Directory -Force -Path $out | Out-Null
$csv = Join-Path $out 'samples.csv'
$stampPath = Join-Path $out 'samples.json'
$reportPath = Join-Path $out 'measurement-report.json'
$oldTarget = $env:CARGO_TARGET_DIR
$oldColor = $env:CARGO_TERM_COLOR
$env:CARGO_TERM_COLOR = 'never'
$utf8 = [Text.UTF8Encoding]::new($false)
$rows = [Collections.Generic.List[object]]::new()
$scopePackagesByName = @{
    Core = @('fb-core','fb-metrics','fb-image','fb-win','fb-wire')
    UI = @('fb-ui','floatbean')
    Windows = @('fb-win','floatbean')
    Language = @('fb-wire','fb-language','floatbean')
    Full = @('fb-core','fb-metrics','fb-image','fb-win','fb-ui','fb-wire','floatbean','fb-language')
}
$scopePackages = @($scopePackagesByName[$Scope])
$detector = Join-Path $PSScriptRoot 'Get-AffectedPackages.ps1'
$detectorScope = if ($ChangedPath.Count -gt 0) { 'Changed' } else { $Scope }

$affected = (@(& $detector -Root $source -Scope $detectorScope -ChangedPath $ChangedPath) -join "`n" | ConvertFrom-Json)
$detectedPackages = @($affected.packages | ForEach-Object { [string]$_ } | Sort-Object -Unique)
$affectedPackages = if ($ChangedPath.Count -gt 0) { @($detectedPackages | Where-Object { $_ -in $scopePackages }) } else { @($scopePackages) }
if ($affectedPackages.Count -eq 0) { $affectedPackages = @($scopePackages) }
$preset = if ($DesktopSubset) { 'desktop-subset' } else { 'default' }
$report = [ordered]@{ format = 2; passed = $false; workspace = $work; output = $out; rounds = $Rounds; workers = $Workers; scope = $Scope; scope_packages = $scopePackages; affected_packages = $affectedPackages; rows = 0 }

function Get-RelativePath {
    param([string]$Path)
    return ([IO.Path]::GetRelativePath($work, $Path)).Replace('\','/')
}

function Get-InputHashes {
    $files = @(Get-ChildItem -LiteralPath $work -Recurse -Force -File | Where-Object {
        $_.Name -in @('Cargo.toml','Cargo.lock','rust-toolchain.toml','build.rs') -or
        $_.FullName -match '[\\/]\.cargo[\\/]' -or $_.Extension -in @('.rs','.py','.swift','.rc','.tsv','.sha256','.ico','.png','.svg')
    } | Sort-Object FullName)
    $entries = @($files | ForEach-Object {
        [pscustomobject]@{ path = Get-RelativePath $_.FullName; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
    })
    $lines = @($entries | ForEach-Object { "$($_.path)=$($_.sha256)" })
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $digest = [Convert]::ToHexString($sha.ComputeHash($utf8.GetBytes(($lines -join "`n")))).ToLowerInvariant() } finally { $sha.Dispose() }
    [ordered]@{ digest = $digest; files = $entries }
}

function Read-CargoTimingData {
    param([string]$TargetDirectory, [DateTime]$StartedUtc)
    $timingDir = Join-Path $TargetDirectory 'cargo-timings'
    if (-not (Test-Path -LiteralPath $timingDir -PathType Container)) { return $null }
    $file = Get-ChildItem -LiteralPath $timingDir -Filter 'cargo-timing-*.html' -File | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if ($null -eq $file -or $file.LastWriteTimeUtc -lt $StartedUtc) { return $null }
    $raw = [IO.File]::ReadAllText($file.FullName)
    $opts = [Text.RegularExpressions.RegexOptions]::Singleline
    $unitMatch = [regex]::Match($raw, 'const UNIT_DATA = (?<json>\[.*?\]);\s*const CONCURRENCY_DATA', $opts)
    $concurrencyMatch = [regex]::Match($raw, 'const CONCURRENCY_DATA = (?<json>\[.*?\]);', $opts)
    if (-not $unitMatch.Success -or -not $concurrencyMatch.Success) { return $null }
    try {
        $units = @($unitMatch.Groups['json'].Value | ConvertFrom-Json)
        $concurrency = @($concurrencyMatch.Groups['json'].Value | ConvertFrom-Json | Sort-Object t)
    } catch { return $null }
    # Cargo writes a valid empty timing report for cache hits. An empty unit and
    # concurrency list is evidence of no compiler/link work, so retain it as a
    # measured report instead of treating the cache hit as missing timing data.
    $compileSeconds = 0.0
    $linkSeconds = 0.0
    $criticalPathSeconds = 0.0
    $linkUnits = 0
    foreach ($unit in $units) {
        $duration = 0.0
        $start = 0.0
        try {
            $duration = [double]$unit.duration
            if ($unit.PSObject.Properties.Name -contains 'start') { $start = [double]$unit.start }
        } catch { return $null }
        if ($duration -lt 0 -or $start -lt 0) { return $null }
        $end = $start + $duration
        if ($end -gt $criticalPathSeconds) { $criticalPathSeconds = $end }
        $target = [string]$unit.target
        $mode = [string]$unit.mode
        # Cargo test and library units can legitimately omit timing sections.
        # Their null sections do not identify a terminal linker phase. Link
        # work requires explicit mode or target evidence for a linkable artifact.
        # Cargo check and test units can retain the artifact target name, so a
        # trailing action marker is evidence that the unit is compiler work.
        $hasLinkEvidence = $mode -match '(?i)(^|[-_])link($|[-_])' -or
            $target -match '(?i)(\((bin|cdylib|dylib|staticlib|proc-macro)(\s|\))|"(bin|cdylib|dylib|staticlib|proc-macro)")'
        $hasNonTerminalAction = $target -match '(?i)\(\s*(check|check-test|test)\s*\)\s*$'
        $isLink = $hasLinkEvidence -and -not $hasNonTerminalAction
        if ($isLink) {
            $linkSeconds += $duration
            $linkUnits++
        } else {
            $compileSeconds += $duration
        }
    }
    $queueSeconds = 0.0
    for ($index = 0; $index -lt $concurrency.Count - 1; $index++) {
        try {
            $waiting = [int]$concurrency[$index].waiting
            $delta = [double]$concurrency[$index + 1].t - [double]$concurrency[$index].t
        } catch { return $null }
        if ($delta -lt 0) { return $null }
        if ($waiting -gt 0) { $queueSeconds += $delta }
    }
    [ordered]@{
        file = Get-RelativePath $file.FullName
        compile_ms = [math]::Round($compileSeconds * 1000.0, 1)
        link_ms = [math]::Round($linkSeconds * 1000.0, 1)
        queue_ms = [math]::Round($queueSeconds * 1000.0, 1)
        build_path_ms = [math]::Round($criticalPathSeconds * 1000.0, 1)
        link_reason = if ($linkUnits -gt 0) { 'terminal_link' } else { 'no_link_stage' }
    }
}

function Format-PhaseValue {
    param([object]$Value, [string]$InvalidReason)
    if ($null -ne $Value) { return ([double]$Value).ToString([Globalization.CultureInfo]::InvariantCulture) }
    return "invalid:$InvalidReason"
}

function Invoke-BuildCommand {
    param([string]$Scene, [int]$Trial, [string[]]$Arguments)
    $log = Join-Path $base "$Scene-$Trial.log"
    $callArgs = @($Arguments)
    if ($callArgs -notcontains '--timings') { $callArgs += '--timings' }
    $callArgs += @('--offline','--locked','-j',"$Workers")
    $targetForTiming = $env:CARGO_TARGET_DIR
    $startedUtc = [DateTime]::UtcNow
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Push-Location $work
    try { & cargo @callArgs *> $log; $exitCode = $LASTEXITCODE } finally { Pop-Location }
    $clock.Stop()
    $elapsed = [math]::Round($clock.Elapsed.TotalMilliseconds, 1)
    $lines = if (Test-Path -LiteralPath $log) { @(Get-Content -LiteralPath $log) } else { @() }
    $units = @($lines | Where-Object { $_ -match '^\s*(Compiling|Checking)\s+' })
    $runeUnits = @($units | Where-Object { $_ -match '^\s*(Compiling|Checking)\s+rune(-|\s)' }).Count
    $isTest = $Arguments.Count -gt 0 -and $Arguments[0] -eq 'test'
    $timing = Read-CargoTimingData $targetForTiming $startedUtc
    $cacheHit = if ($Scene -like 'warm_*' -and $units.Count -eq 0) { '1' } else { '0' }
    $phaseStatus = @{}
    $phaseReason = @{}
    if ($null -ne $timing) {
        $compileMs = $timing.compile_ms; $queueMs = $timing.queue_ms; $linkMs = $timing.link_ms
        $phaseStatus.compile = 'measured'; $phaseStatus.queue = 'measured'
        $phaseStatus.link = 'measured'; $phaseReason.compile = 'cargo_unit_duration'; $phaseReason.queue = 'cargo_concurrency_wait'; $phaseReason.link = [string]$timing.link_reason
    } else {
        $compileMs = $null
        $queueMs = $null
        $linkMs = $null
        $phaseStatus.compile = 'invalid:timing_unavailable'; $phaseStatus.queue = 'invalid:timing_unavailable'
        $phaseStatus.link = 'invalid:timing_unavailable'; $phaseReason.compile = 'timing_unavailable'; $phaseReason.queue = 'timing_unavailable'; $phaseReason.link = 'timing_unavailable'
    }
    if ($null -ne $timing) {
        if ($isTest) {
            $testMs = [math]::Round($elapsed - [double]$timing.build_path_ms, 1)
            if ($testMs -lt 0) {
                $testMs = $null
                $phaseStatus.test = 'invalid:timing_inconsistent'
                $phaseReason.test = 'command_elapsed_before_build_path'
            } else {
                $phaseStatus.test = 'measured'; $phaseReason.test = 'command_elapsed_minus_cargo_critical_path'
            }
        } else {
            $testMs = 0.0; $phaseStatus.test = 'measured'; $phaseReason.test = 'no_test_command'
        }
        if ($cacheHit -eq '1' -and -not $isTest) {
            $cacheRestoreMs = $elapsed; $phaseStatus.cache_restore = 'measured'; $phaseReason.cache_restore = 'warm_command_elapsed'
        } elseif ($cacheHit -eq '0') {
            $cacheRestoreMs = 0.0; $phaseStatus.cache_restore = 'measured'; $phaseReason.cache_restore = 'no_cache_hit'
        } else {
            $cacheRestoreMs = 0.0; $phaseStatus.cache_restore = 'measured'; $phaseReason.cache_restore = 'test_command_no_independent_restore'
        }
    } else {
        $testMs = $null; $cacheRestoreMs = $null
        $phaseStatus.test = 'invalid:timing_unavailable'; $phaseStatus.cache_restore = 'invalid:timing_unavailable'
        $phaseReason.test = 'timing_unavailable'; $phaseReason.cache_restore = 'timing_unavailable'
    }
    $record = [pscustomobject][ordered]@{
        scenario=$Scene; trial=$Trial; wall_ms=$elapsed.ToString([Globalization.CultureInfo]::InvariantCulture); exit=$exitCode
        units=$units.Count; rune_units=$runeUnits; jobs=$Workers; command=('cargo ' + ($callArgs -join ' '))
        compile_ms=(Format-PhaseValue $compileMs $phaseStatus.compile.Substring(8)); link_ms=(Format-PhaseValue $linkMs $phaseStatus.link.Substring(8))
        queue_ms=(Format-PhaseValue $queueMs $phaseStatus.queue.Substring(8)); test_ms=(Format-PhaseValue $testMs $phaseStatus.test.Substring(8))
        cache_restore_ms=(Format-PhaseValue $cacheRestoreMs $phaseStatus.cache_restore.Substring(8)); cache_hit=$cacheHit
        phase_status=("compile={0};link={1};queue={2};test={3};cache_restore={4}" -f $phaseStatus.compile,$phaseStatus.link,$phaseStatus.queue,$phaseStatus.test,$phaseStatus.cache_restore)
        phase_reason=("compile={0};link={1};queue={2};test={3};cache_restore={4}" -f $phaseReason.compile,$phaseReason.link,$phaseReason.queue,$phaseReason.test,$phaseReason.cache_restore)
        affected_packages=($affectedPackages -join ',')
    }
    $rows.Add($record); $record | Export-Csv -LiteralPath $csv -Encoding utf8 -Append
    Write-Output "$Scene #$Trial $elapsed ms Rune=$runeUnits"
    if ($Scene -like '*_core_test' -and @($units | Where-Object { $_ -match '^\s*(Compiling|Checking)\s+(rune|windows|fb-win|fb-language)(-|\s)' }).Count) {
        throw "Unexpected platform, UI or language dependency in $Scene"
    }
    if ($Scene -eq 'edit_ui_dev' -and !($units -match '^\s*Compiling\s+floatbean\s')) {
        throw "UI edit did not rebuild the desktop entry: $log"
    }
    if ($exitCode -ne 0) { throw "构建失败，请检查 $log" }
    if ($Scene -like 'edit_*' -and $units.Count -eq 0) { throw "源码变更未触发编译，请检查 $log" }
}

function Add-PackageArguments {
    param([string[]]$Arguments, [string[]]$Packages)
    $result = @($Arguments); foreach ($package in $Packages) { $result += @('-p',$package) }; return $result
}
function Set-BuildVariant {
    param([string]$File, [string]$Text, [string]$Token, [string]$Replacement)
    if (-not $Text.Contains($Token)) { throw "未找到预期源码标记 $Token" }
    [IO.File]::WriteAllText($File, $Text.Replace($Token,$Replacement),$utf8)
}

try {
    $core = Join-Path $work 'crates/fb-core/src/lib.rs'; $ui = Join-Path $work 'crates/fb-ui/src/lib.rs'
    $coreText = [IO.File]::ReadAllText($core); $uiText = [IO.File]::ReadAllText($ui)
    $scopeTest = Add-PackageArguments @('test','--all-targets') $scopePackages
    $scopeCheck = Add-PackageArguments @('check','--all-targets') $scopePackages
    $scopeBuild = Add-PackageArguments @('build') $scopePackages
    $languageBinary = @('build','-p','fb-language','--bin','fb-language')
    $affectedArgs = Add-PackageArguments @('check','--all-targets') $affectedPackages
    & rustc -Vv | Out-File (Join-Path $base 'toolchain.txt'); & cargo -V | Out-File (Join-Path $base 'toolchain.txt') -Append
    $toolchain = @(Get-Content (Join-Path $base 'toolchain.txt')); $lockHash = (Get-FileHash (Join-Path $work 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant()
    $inputHashes = Get-InputHashes; $manifestEntries = @($inputHashes.files | Where-Object { $_.path -match '(^|/)Cargo\.toml$|(^|/)Cargo\.lock$|(^|/)rust-toolchain\.toml$' })
    $manifestLines = @($manifestEntries | ForEach-Object { "$($_.path)=$($_.sha256)" }); $manifestSha = [Convert]::ToHexString(([Security.Cryptography.SHA256]::HashData($utf8.GetBytes(($manifestLines -join "`n"))))).ToLowerInvariant()
    $flags = @('RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','CARGO_BUILD_TARGET','CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS','CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER','CARGO_INCREMENTAL','RUSTC_WRAPPER','LINK') |
        ForEach-Object { "$_=$([Environment]::GetEnvironmentVariable($_))" }
    $flagsHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($utf8.GetBytes(($flags -join "`n"))))
    $cacheKey = "windows-msvc|$($toolchain | Where-Object { $_ -match '^rustc ' } | Select-Object -First 1)|$preset|$Workers|$lockHash|$flagsHash|$($inputHashes.digest)"
    $stamp = [ordered]@{ format=2; flags_sha256=$flagsHash; preset=$preset; scope=$Scope; scope_packages=$scopePackages; jobs=$Workers; rounds=$Rounds; affected_packages=$affectedPackages; cache_key=$cacheKey; toolchain=$toolchain; lock_sha256=$lockHash; manifest_sha256=$manifestSha; build_input_sha256=$inputHashes.digest; input_files=$inputHashes.files }
    $stamp | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $stampPath -Encoding utf8
    $runCore = $Scope -in @('Core','Full'); $runDesktop = $Scope -in @('UI','Windows','Full'); $runLanguage = $Scope -in @('Language','Full')
    if ($runCore) {
        $coreTest = Add-PackageArguments @('test','--all-targets') @('fb-core','fb-metrics','fb-image','fb-wire')
        $env:CARGO_TARGET_DIR = Join-Path $base 'core-target'; Invoke-BuildCommand 'cold_core_test' 1 $coreTest
        foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_core_test' $i $coreTest }
        foreach ($i in 1..$Rounds) { $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }; Set-BuildVariant $core $coreText '// architecture-check' $replacement; Invoke-BuildCommand 'edit_core_test' $i $coreTest; [IO.File]::WriteAllText($core,$coreText,$utf8) }
    }
    $env:CARGO_TARGET_DIR = Join-Path $base 'affected-target'; Invoke-BuildCommand 'cold_affected' 1 $affectedArgs
    foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_affected' $i $affectedArgs }
    if ($runDesktop) {
        $env:CARGO_TARGET_DIR = Join-Path $base 'check-target'; Invoke-BuildCommand 'cold_check' 1 $scopeCheck
        foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_check' $i $scopeCheck }
        $env:CARGO_TARGET_DIR = Join-Path $base 'dev-target'; Invoke-BuildCommand 'cold_dev' 1 $scopeBuild
        foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_dev' $i $scopeBuild }
        Invoke-BuildCommand 'tests_after_dev' 1 $scopeTest; foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_workspace_test' $i $scopeTest }
        if ($Scope -in @('UI','Full')) {
            foreach ($i in 1..$Rounds) { $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }; Set-BuildVariant $ui $uiText '// architecture-check' $replacement; Invoke-BuildCommand 'edit_ui_dev' $i $scopeBuild; [IO.File]::WriteAllText($ui,$uiText,$utf8) }
            Invoke-BuildCommand 'restore_ui' 1 $scopeBuild
        }
        if ($Scope -eq 'Full') {
            foreach ($i in 1..$Rounds) { $replacement = if ($i % 2 -eq 1) { '// architecture-check-alt' } else { '// architecture-check' }; Set-BuildVariant $core $coreText '// architecture-check' $replacement; Invoke-BuildCommand 'edit_core_dev' $i $scopeBuild; [IO.File]::WriteAllText($core,$coreText,$utf8) }
            Invoke-BuildCommand 'restored_tests' 1 $scopeTest
        }
    }
    if ($runLanguage) { $env:CARGO_TARGET_DIR = Join-Path $base 'language-target'; Invoke-BuildCommand 'language_binary' 1 $languageBinary; foreach ($i in 1..$Rounds) { Invoke-BuildCommand 'warm_language_binary' $i $languageBinary } }
    if ($WithRelease) { $env:CARGO_TARGET_DIR = Join-Path $base 'release-target'; Invoke-BuildCommand 'cold_release' 1 ($scopeBuild + @('--release')) }
    $report.rows = $rows.Count; $report.passed = $true; $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $reportPath -Encoding utf8; Write-Output "构建样本 $csv"
} catch {
    $report.error = $_.Exception.Message; $report.rows = $rows.Count; $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $reportPath -Encoding utf8; Write-Error $_; exit 1
} finally { $env:CARGO_TARGET_DIR = $oldTarget; $env:CARGO_TERM_COLOR = $oldColor }
