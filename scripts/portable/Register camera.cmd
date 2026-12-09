@echo off
rem One-time setup for the portable app: registers the "PhoneCam Bridge" camera (asks for admin).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0register-camera.ps1"
