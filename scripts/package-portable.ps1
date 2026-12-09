<#
.SYNOPSIS
  Builds the portable zip from an existing release build (run `npm run bundle` in app/ first).
.EXAMPLE
  scripts\package-portable.ps1 -Version 0.2.0
#>
param([Parameter(Mandatory)][string]$Version, [string]$OutDir = "dist-release")

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$release = Join-Path $root "target\release"
$name = "PhoneCam-Bridge_${Version}_x64-portable"
$out = Join-Path $root $OutDir
$stage = Join-Path $out $name

if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null

# The app looks for its resources next to the exe, like in the installed layout.
Copy-Item (Join-Path $release "phonecam-bridge.exe") $stage
foreach ($d in "companion", "adb", "vcam") {
    $src = Join-Path $release $d
    if (-not (Test-Path $src)) { throw "Missing ${src}: run 'npm run bundle' in app/ first" }
    Copy-Item $src (Join-Path $stage $d) -Recurse
}
Copy-Item (Join-Path $PSScriptRoot "portable\*") $stage

$zip = Join-Path $out "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "Wrote $zip"
