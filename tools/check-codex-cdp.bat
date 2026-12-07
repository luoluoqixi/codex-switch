@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check-codex-cdp.ps1" %*
echo.
pause
