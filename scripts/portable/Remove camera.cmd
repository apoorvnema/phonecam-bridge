@echo off
rem Removes the "PhoneCam Bridge" camera registered by "Register camera.cmd" (asks for admin).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0register-camera.ps1" -Unregister
