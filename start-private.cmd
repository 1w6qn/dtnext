@echo off
setlocal

where pwsh >nul 2>nul
if errorlevel 1 (
    echo PowerShell 7 ^(pwsh^) was not found.
    echo Install PowerShell 7 and run this script again.
    pause
    exit /b 1
)

pushd "%~dp0"
pwsh -NoProfile -File "%~dp0scripts\start-client.ps1" -Mode Private %*
set "exitCode=%errorlevel%"
popd
if not "%exitCode%"=="0" pause
exit /b %exitCode%
