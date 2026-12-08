<#
.SYNOPSIS
  Developer helper: install + register (or unregister) the virtual camera DLL. Needs admin.

.DESCRIPTION
  The release installer does this for end users. For development:
    scripts\dev-register-vcam.ps1              # copy build output, register, enable diagnostics log
    scripts\dev-register-vcam.ps1 -Unregister  # remove registration and files

  - The DLL is copied to "%ProgramFiles%\PhoneCam Bridge\dev\", a location the Frame Server
    service (LocalService) can read. A DLL inside a user folder may not be readable by it.
  - Frame Server keeps the DLL loaded, so it is stopped first to allow replacing the file.
  - Creates %ProgramData%\PhoneCamBridge\logs (writable by LocalService). Its presence turns on
    the DLL's small text log (vcam.log, capped at 1 MB). Delete the folder to turn logging off.
  - A transcript is written to %TEMP%\pcb-dev-register.log.
#>
param(
    [switch]$Unregister,
    [string]$Dll = (Join-Path $PSScriptRoot "..\native\windows-vcam\build\Release\phonecam_bridge_vcam.dll")
)

$ErrorActionPreference = "Stop"
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    $argsList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"", "-Dll", "`"$((Resolve-Path $Dll -ErrorAction SilentlyContinue) ?? $Dll)`"")
    if ($Unregister) { $argsList += "-Unregister" }
    $p = Start-Process pwsh -Verb RunAs -Wait -PassThru -ArgumentList $argsList
    Get-Content (Join-Path $env:TEMP "pcb-dev-register.log") -ErrorAction SilentlyContinue
    exit $p.ExitCode
}

Start-Transcript -Path (Join-Path $env:TEMP "pcb-dev-register.log") -Force | Out-Null
try {
    $installDir = Join-Path $env:ProgramFiles "PhoneCam Bridge\dev"
    $target = Join-Path $installDir "phonecam_bridge_vcam.dll"
    $logDir = Join-Path $env:ProgramData "PhoneCamBridge\logs"

    foreach ($svc in "FrameServerMonitor", "FrameServer") {
        if ((Get-Service $svc -ErrorAction SilentlyContinue).Status -eq "Running") {
            Write-Host "Stopping $svc"
            Stop-Service $svc -Force
        }
    }

    if ($Unregister) {
        if (Test-Path $target) {
            $r = Start-Process regsvr32.exe -ArgumentList "/s", "/u", "`"$target`"" -Wait -PassThru
            Write-Host "regsvr32 /u exit code: $($r.ExitCode)"
            Remove-Item $installDir -Recurse -Force
        }
        Write-Host "Unregistered."
        exit 0
    }

    if (-not (Test-Path $Dll)) { throw "DLL not found: $Dll (build native/windows-vcam first)" }
    New-Item -ItemType Directory -Force $installDir | Out-Null
    Copy-Item $Dll $target -Force
    # regsvr32 is a GUI app: wait for it explicitly to get a real exit code.
    $r = Start-Process regsvr32.exe -ArgumentList "/s", "`"$target`"" -Wait -PassThru
    if ($r.ExitCode -ne 0) { throw "regsvr32 failed with exit code $($r.ExitCode)" }
    Write-Host "Registered $target"

    New-Item -ItemType Directory -Force $logDir | Out-Null
    # LocalService (S-1-5-19) may write the log; interactive users may read it.
    & icacls.exe $logDir /grant "*S-1-5-19:(OI)(CI)M" "*S-1-5-4:(OI)(CI)R" | Out-Null
    Write-Host "Diagnostics log folder: $logDir"
    exit 0
}
catch {
    Write-Host "ERROR: $_"
    exit 1
}
finally {
    Stop-Transcript | Out-Null
}
