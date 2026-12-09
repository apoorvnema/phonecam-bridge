<#
.SYNOPSIS
  Portable PhoneCam Bridge: register (or remove) the "PhoneCam Bridge" camera. Needs admin, once.

.DESCRIPTION
  Copies vcam\phonecam_bridge_vcam.dll to "%ProgramFiles%\PhoneCam Bridge\camera\" (a place the
  Windows Frame Server service can read) and registers it with regsvr32.
    register-camera.ps1              # register
    register-camera.ps1 -Unregister  # remove
  Works with the Windows PowerShell 5.1 that ships with Windows.
#>
param([switch]$Unregister)

$ErrorActionPreference = "Stop"
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $a = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"")
    if ($Unregister) { $a += "-Unregister" }
    $p = Start-Process powershell.exe -Verb RunAs -Wait -PassThru -ArgumentList $a
    exit $p.ExitCode
}

try {
    $dir = Join-Path $env:ProgramFiles "PhoneCam Bridge\camera"
    $target = Join-Path $dir "phonecam_bridge_vcam.dll"

    # Frame Server keeps the DLL loaded; Windows restarts it when an app opens a camera.
    foreach ($svc in "FrameServerMonitor", "FrameServer") {
        $s = Get-Service $svc -ErrorAction SilentlyContinue
        if ($s -and $s.Status -eq "Running") { Stop-Service $svc -Force }
    }

    if ($Unregister) {
        if (Test-Path $target) {
            Start-Process regsvr32.exe -ArgumentList "/s", "/u", "`"$target`"" -Wait | Out-Null
            Remove-Item $dir -Recurse -Force
        }
        Write-Host "The PhoneCam Bridge camera was removed."
    } else {
        $source = Join-Path $PSScriptRoot "vcam\phonecam_bridge_vcam.dll"
        if (-not (Test-Path $source)) { throw "Not found: $source" }
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item $source $target -Force
        $r = Start-Process regsvr32.exe -ArgumentList "/s", "`"$target`"" -Wait -PassThru
        if ($r.ExitCode -ne 0) { throw "regsvr32 failed with exit code $($r.ExitCode)" }
        Write-Host "The PhoneCam Bridge camera is registered. You can start phonecam-bridge.exe now."
    }
    Start-Sleep 3
    exit 0
}
catch {
    Write-Host "ERROR: $_"
    Read-Host "Press Enter to close"
    exit 1
}
