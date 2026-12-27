#Requires -Version 7.0
[CmdletBinding()]
param([switch]$Offline, [ValidateSet('debug','release')][string]$Profile='debug')
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$root=Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $cache=(New-Item -ItemType Directory -Force artifacts/marian).FullName
    $out=(New-Item -ItemType Directory -Force "target/$Profile/language").FullName
    function Get-VerifiedComponent([string]$Name,[string]$Uri,[string]$Digest) {
        $path=Join-Path $cache $Name
        if (!(Test-Path -LiteralPath $path -PathType Leaf) -or (Get-FileHash -LiteralPath $path).Hash -ne $Digest) {
            if ($Offline) {throw "Missing or damaged cached component $Name"}
            New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
            $tmp="$path.$([guid]::NewGuid()).part"
            try {
                & curl.exe --proto '=https' --proto-redir '=https' --fail --location --silent --show-error --retry 2 --max-time 300 $Uri --output $tmp
                if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $tmp).Hash -ne $Digest) {throw "Download or checksum failed for $Name"}
                [IO.File]::Move($tmp,$path,$true)
            } finally {
                if (Test-Path -LiteralPath $tmp) {Remove-Item -LiteralPath $tmp}
            }
        }
    }
    $revisions=@{
        'en-zh'='046f55aec303cdee3e0318604406d4df20f1e8ea'
        'zh-en'='39d480d52a9ea3065a1f117adfe4dbc55de10e6f'
    }
    $ort='onnxruntime-win-x64-1.24.2'
    Get-VerifiedComponent ort.zip "https://github.com/microsoft/onnxruntime/releases/download/v1.24.2/$ort.zip" '8e3e9c826375352e29cb2614fe44f3d7a4b0ff7b8028ad7a456af9d949a7e8b0'
    Expand-Archive -LiteralPath "$cache/ort.zip" -DestinationPath $cache -Force
    Get-VerifiedComponent Apache-2.0.txt 'https://www.apache.org/licenses/LICENSE-2.0.txt' 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30'
    Get-VerifiedComponent CC-BY-4.0.txt 'https://creativecommons.org/licenses/by/4.0/legalcode.txt' '9ba9550ad48438d0836ddab3da480b3b69ffa0aac7b7878b5a0039e7ab429411'
    foreach($line in (Get-Content engines/marian/files.sha256)) {
        $name,$bytes,$sha=$line.Split(' ')
        $direction,$leaf=$name.Split('/',2)
        if($revisions.ContainsKey($direction)){
            $remote=if($leaf.EndsWith('.onnx')){"onnx/$leaf"}else{$leaf}
            Get-VerifiedComponent $name "https://huggingface.co/Xenova/opus-mt-$direction/resolve/$($revisions[$direction])/$remote" $sha
        }
        $source=Join-Path $cache $name
        if((Get-Item -LiteralPath $source).Length -ne [int64]$bytes -or (Get-FileHash -LiteralPath $source).Hash -ne $sha){throw "Invalid $name"}
        New-Item -ItemType Directory -Force (Split-Path "$out/$name") | Out-Null
        Copy-Item -LiteralPath $source -Destination "$out/$name" -Force
    }
    Copy-Item -LiteralPath "$cache/Apache-2.0.txt","$cache/CC-BY-4.0.txt","engines/marian/NOTICE.md","engines/marian/files.sha256" -Destination $out -Force
    Copy-Item -LiteralPath "$cache/$ort/LICENSE","$cache/$ort/ThirdPartyNotices.txt","$cache/$ort/Privacy.md" -Destination "$out/$ort" -Force
    $flags=@('--locked')
    if($Offline){$flags+='--offline'}
    & cargo build --manifest-path engines/marian/Cargo.toml --release @flags
    if($LASTEXITCODE){throw "Failed to build Marian engine"}
    Copy-Item -LiteralPath engines/marian/target/release/fb_marian.dll -Destination "target/$Profile/fb_marian.dll" -Force
    if($Profile -eq 'release'){$flags+='--release'}
    & cargo build --workspace @flags
    if($LASTEXITCODE){throw "Failed to build desktop workspace"}
    Write-Output "Prepared offline runtime at target/$Profile"
} finally {Pop-Location}

