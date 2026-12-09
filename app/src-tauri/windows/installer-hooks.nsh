; Registers the virtual camera DLL (a COM media source loaded by Windows' Frame Server).
; The installer runs per machine (admin) so the DLL lives in Program Files, where the
; Frame Server service (LocalService) can read it. See docs/platforms/windows.md.

!macro PCB_STOP_FRAME_SERVER
  ; Frame Server keeps the DLL loaded; stop it so the file can be replaced or removed.
  ; Windows starts it again the next time an app opens a camera.
  nsExec::Exec 'sc.exe stop FrameServerMonitor'
  nsExec::Exec 'sc.exe stop FrameServer'
  Sleep 1500
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro PCB_STOP_FRAME_SERVER
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ExecWait '"$SYSDIR\regsvr32.exe" /s "$INSTDIR\vcam\phonecam_bridge_vcam.dll"' $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "The PhoneCam Bridge camera could not be registered (regsvr32 exit code $0). Apps won't see the camera until it is."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro PCB_STOP_FRAME_SERVER
  ExecWait '"$SYSDIR\regsvr32.exe" /s /u "$INSTDIR\vcam\phonecam_bridge_vcam.dll"'
!macroend
