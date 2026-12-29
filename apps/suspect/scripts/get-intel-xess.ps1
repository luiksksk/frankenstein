# Fetches Intel's XeSS files (upscaling and frame generation, about 75 MB to download) from Intel's own GitHub (the release
# of the XeSS SDK, github.com/intel/xess) into a folder: <To>, by default %LOCALAPPDATA%\suspect-native\intel-xess, where
# the game looks for them (`suspect-native get-xess`, and the offer at a start, run this with -To). They are Intel's, under
# Intel's licence (saved beside them: read it); this repository does not carry them, so each person gets them from Intel
# directly. The archive and each file of it are checked against the SHA-256 of the release; one that differs is not kept.
param(
    [string]$To = '',
    # For tests only: an archive on the disk instead of Intel's (its files are checked as Intel's are).
    [string]$Archive = ''
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$bin = if ($To) { $To } else { Join-Path $env:LOCALAPPDATA 'suspect-native\intel-xess' }
$url = 'https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip'
$sum = '88B8A373F30E33F3558A77A93E634F11B8132FC3047EA1A8EDEEAD32B8471990'
# What is taken from it, under its name here: where it lies in the archive, and its SHA-256.
$files = [ordered]@{
    'libxess.dll'              = @('bin/libxess.dll', '251659DD84A3E84DE67C886A4186E01F3ECA49B00641906FE38BB6B807E5D5B7')
    'libxess_fg.dll'           = @('bin/libxess_fg.dll', 'EC5E0C65E075570C6EDE72618BB666D0BE0C2E10B2EA9762C0FE8CB8E375AB27')
    'libxell.dll'              = @('bin/libxell.dll', 'D2030DCD694FDA8F2EC7E044B13E6DB8F0B56D4BA9113A5EFAD334E3F3DED8C7')
    'LICENSE.txt'              = @('LICENSE.txt', '784BE42C39A4A4D03CF85D88E15E59D75828FCA773CE45B8DBFFFBD7EAF208DF')
    'third-party-programs.txt' = @('third-party-programs.txt', 'E8D8899DBFC4DE0E8CA25560BE9358E03C1405D7C956D20A1838C3C709B9B51C')
}

# (Not Get-FileHash: it is missing where the caller's module path names another PowerShell's modules.)
function Get-Sum([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $from = [IO.File]::OpenRead($Path)
    try { ([BitConverter]::ToString($sha.ComputeHash($from))).Replace('-', '') } finally { $from.Dispose(); $sha.Dispose() }
}

New-Item -ItemType Directory -Force $bin | Out-Null
$bin = (Resolve-Path -LiteralPath $bin).ProviderPath
$lacks = @($files.Keys | Where-Object { $at = Join-Path $bin $_; -not (Test-Path -LiteralPath $at) -or (Get-Sum $at) -ne $files[$_][1] })
if ($lacks.Count -eq 0) {
    Write-Host "Intel's XeSS files are already there: $bin"
    exit 0
}
$zip = Join-Path $bin 'XeSS_SDK.zip.part'
try {
    if ($Archive) {
        Copy-Item -LiteralPath $Archive $zip -Force
    } else {
        Write-Host "Intel XeSS 3.0.2 (upscaling and frame generation), from github.com/intel/xess (about 75 MB):"
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            & curl.exe --connect-timeout 20 --retry 2 --location --fail --show-error --progress-bar --output $zip $url
            if ($LASTEXITCODE -ne 0) { throw "could not get $url" }
        } else {
            Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
        }
        $is = Get-Sum $zip
        if ($is -ne $sum) { throw "the archive is not Intel's release this build was made for (SHA-256 $is); not kept" }
    }
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $opened = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($name in $lacks) {
            $member, $want = $files[$name]
            $entry = $opened.GetEntry($member)
            if (-not $entry) { throw "$member is not in the archive" }
            $part = Join-Path $bin "$name.part"
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $part, $true)
            $is = Get-Sum $part
            if ($is -ne $want) {
                Remove-Item -LiteralPath $part -Force
                throw "$name is not the file this build was made for (SHA-256 $is); not kept"
            }
            Move-Item -LiteralPath $part (Join-Path $bin $name) -Force
            Write-Host "  $name"
        }
    } finally { $opened.Dispose() }
} catch {
    Write-Host "  $($_.Exception.Message)"
    exit 1
} finally {
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
}
Write-Host "  licence: $(Join-Path $bin 'LICENSE.txt')"
Write-Host ''
Write-Host "Done: $bin"
