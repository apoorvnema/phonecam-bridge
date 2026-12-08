<#
.SYNOPSIS
  Downloads the pinned Android platform-tools and puts adb in third_party/adb/ (Windows).
.DESCRIPTION
  The release bundles this adb (ADR 0008: nothing else to install). The download is checked
  against a pinned SHA-256 (cross-checked with the SHA-1 in Google's repository2-3.xml).
  To update: change $Version and $Sha256 together.
#>
$ErrorActionPreference = 'Stop'
$Version = '37.0.4'
$Sha256  = '03970b47fa3fa4115287c1ed1a47226bbee4d7af467abf42b31ddcdbac02722a'
$Url     = "https://dl.google.com/android/repository/platform-tools_r$Version-win.zip"

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'third_party\adb'
$stamp = Join-Path $dest 'VERSION'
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
