@echo off
setlocal
pushd "%~dp0" || exit /b 1
pwsh.exe -NoLogo -NoProfile -File "%~dp0scripts\start-gpui.ps1" %*
set "result=%errorlevel%"
popd
if not "%result%"=="0" pause
exit /b %result%
