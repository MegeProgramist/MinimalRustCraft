@echo off
setlocal
cd /d "%~dp0"

if not exist "%~dp0mc-server.exe" (
    echo mc-server.exe not found in %~dp0
    pause
    exit /b 1
)

if "%~1"=="" (
    "%~dp0mc-server.exe" --config "%~dp0server.toml"
) else (
    "%~dp0mc-server.exe" %*
)
set "EXITCODE=%ERRORLEVEL%"

if not "%EXITCODE%"=="0" (
    echo Server exited with code %EXITCODE%.
    pause
)
exit /b %EXITCODE%
