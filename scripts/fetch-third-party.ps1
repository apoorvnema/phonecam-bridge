<#
.SYNOPSIS
  Downloads the pinned Android platform-tools (adb -> third_party/adb/) and scrcpy
  (-> third_party/scrcpy/, for "Show screen") for Windows.
.DESCRIPTION
  The release bundles this adb (ADR 0008: nothing else to install). The download is checked
  against a pinned SHA-256 (cross-checked with the SHA-1 in Google's repository2-3.xml).
  To update: change $Version and $Sha256 together.
#>
$ErrorActionPreference = 'Stop'
$ScrcpyVersion = '5.0.1'
$ScrcpySha256  = 'b12a2c4ee8be317422451fc7dcf8ee20a71b5ea7ef9ad73ddd825a25316227a5'
$Version = '37.0.4'
$Sha256  = '03970b47fa3fa4115287c1ed1a47226bbee4d7af467abf42b31ddcdbac02722a'
$Url     = "https://dl.google.com/android/repository/platform-tools_r$Version-win.zip"

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'third_party\adb'
$stamp = Join-Path $dest 'VERSION'
function Get-Scrcpy {
    # scrcpy (Apache-2.0) with its SDL/FFmpeg DLLs, without its own adb: the app points scrcpy at
    # our pinned adb (ADB env var) so two adb versions never fight over the server.
    $sDest = Join-Path $root 'third_party\scrcpy'
    $sStamp = Join-Path $sDest 'VERSION'
    if ((Test-Path $sStamp) -and ((Get-Content $sStamp) -eq $ScrcpyVersion)) {
        Write-Host "scrcpy $ScrcpyVersion already in $sDest"; return
    }
    $sUrl = "https://github.com/Genymobile/scrcpy/releases/download/v$ScrcpyVersion/scrcpy-win64-v$ScrcpyVersion.zip"
    $sTmp = Join-Path ([IO.Path]::GetTempPath()) "pcb-scrcpy-$ScrcpyVersion"
    New-Item -ItemType Directory -Force $sTmp | Out-Null
    $sZip = Join-Path $sTmp 'scrcpy.zip'
    Write-Host "Downloading $sUrl"
    Invoke-WebRequest -Uri $sUrl -OutFile $sZip -UseBasicParsing
    $got = (Get-FileHash $sZip -Algorithm SHA256).Hash.ToLower()
    if ($got -ne $ScrcpySha256) { throw "SHA-256 mismatch for $sUrl`n expected $ScrcpySha256`n got      $got" }
    Expand-Archive $sZip -DestinationPath $sTmp -Force
    $src = Join-Path $sTmp "scrcpy-win64-v$ScrcpyVersion"
    if (Test-Path $sDest) { Remove-Item $sDest -Recurse -Force }
    New-Item -ItemType Directory -Force $sDest | Out-Null
    Get-ChildItem $src -File | Where-Object { $_.Name -notmatch '^(adb\.exe|AdbWinApi\.dll|AdbWinUsbApi\.dll|.*\.bat|.*\.vbs)$' } |
        Copy-Item -Destination $sDest
    Set-Content $sStamp $ScrcpyVersion
    Remove-Item $sTmp -Recurse -Force
    Write-Host "scrcpy $ScrcpyVersion -> $sDest"
}
Get-Scrcpy

if ((Test-Path $stamp) -and ((Get-Content $stamp) -eq $Version)) {
    Write-Host "adb $Version already in $dest"; exit 0
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) "pcb-platform-tools-$Version"
New-Item -ItemType Directory -Force $tmp | Out-Null
$zip = Join-Path $tmp 'platform-tools.zip'
Write-Host "Downloading $Url"
Invoke-WebRequest -Uri $Url -OutFile $zip -UseBasicParsing
$actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $Sha256) { throw "SHA-256 mismatch for $Url`n expected $Sha256`n got      $actual" }

Expand-Archive $zip -DestinationPath $tmp -Force
New-Item -ItemType Directory -Force $dest | Out-Null
foreach ($f in 'adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll', 'NOTICE.txt') {
    Copy-Item (Join-Path $tmp "platform-tools\$f") $dest -Force
}
Set-Content $stamp $Version
Remove-Item $tmp -Recurse -Force
Write-Host "adb $Version -> $dest"
