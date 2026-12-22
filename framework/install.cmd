@echo off
rem Installs parley on Windows, from cmd or by a double-click. It runs the latest release's
rem install.ps1 and passes its own arguments on, such as -NoPath.
setlocal
set "code="
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference = 'Stop'; [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([ScriptBlock]::Create((Invoke-RestMethod 'https://github.com/fivetime/parley/releases/latest/download/install.ps1'))) %*"
set "code=%ERRORLEVEL%"
rem A window opened by a double-click would close before its result is read. Explorer runs
rem cmd.exe /c ""FILE" ", with a space at the end that other callers do not write.
if /i "%CMDCMDLINE:"=%"=="%ComSpec% /c %~f0 " pause
exit /b %code%
