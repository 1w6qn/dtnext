@echo off
setlocal
pushd "%~dp0"
pwsh.exe -NoLogo -NoProfile -STA -File "%~dp0scripts\start-gui.ps1" %*
if errorlevel 1 pause
popd
