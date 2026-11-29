@echo off
setlocal
chcp 65001 >nul
title Stratio Local Server

powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\start-local.ps1" %*
set "EXIT_CODE=%ERRORLEVEL%"

if not "%EXIT_CODE%"=="0" (
    echo.
    echo [Stratio] Launcher exited with code %EXIT_CODE%.
    pause
)

exit /b %EXIT_CODE%
