@echo off
setlocal
where pwsh >nul 2>nul
if errorlevel 1 (
    echo PowerShell 7 ^(pwsh^) was not found.
    pause
    exit /b 1
)
pushd "%~dp0"
pwsh -NoLogo -NoProfile -File "%~dp0scripts\start-gpui.ps1" -History %*
set "exitCode=%errorlevel%"
popd
if not "%exitCode%"=="0" pause
exit /b %exitCode%
