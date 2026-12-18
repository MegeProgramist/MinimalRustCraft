@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

set "JAR=%~dp0geyser.jar"
set "CONFIG=%~dp0config.yml"
set "EXAMPLE=%~dp0config.example.yml"

if not exist "%CONFIG%" if exist "%EXAMPLE%" copy /Y "%EXAMPLE%" "%CONFIG%" >nul

if not "%GEYSER_JAR%"=="" (
    if not exist "%GEYSER_JAR%" (
        echo [geyser] GEYSER_JAR не найден: %GEYSER_JAR%
        pause
        exit /b 1
    )
    copy /Y "%GEYSER_JAR%" "%JAR%" >nul
    echo [geyser] локальный jar скопирован в %JAR%
    pause
    exit /b 0
)

if exist "%JAR%" if not "%FORCE_DOWNLOAD%"=="1" (
    echo [geyser] %JAR% уже установлен ^(FORCE_DOWNLOAD=1 — переустановить^).
    pause
    exit /b 0
)

echo [geyser] скачивание оригинального Geyser Standalone с download.geysermc.org...
set "URL=https://download.geysermc.org/v2/projects/geyser/versions/latest/builds/latest/downloads/standalone"
set "TMP=%JAR%.part"
if exist "%TMP%" del /f /q "%TMP%"

curl.exe -4 -fL --retry 5 --retry-delay 2 -o "%TMP%" "%URL%"
if errorlevel 1 goto download_failed

powershell -NoProfile -Command "Add-Type -AssemblyName System.IO.Compression.FileSystem; $z=[IO.Compression.ZipFile]::OpenRead('%TMP%'); $z.Dispose()"
if errorlevel 1 goto bad_zip

move /Y "%TMP%" "%JAR%" >nul
echo [geyser] готово: %JAR%
echo [geyser] теперь запустите run.bat в папке сервера.
pause
exit /b 0

:download_failed
echo [geyser] не удалось скачать Geyser. Проверьте интернет или скачайте
echo          Geyser-Standalone.jar вручную и запустите с GEYSER_JAR=C:\path\to\Geyser-Standalone.jar
if exist "%TMP%" del /f /q "%TMP%"
pause
exit /b 1

:bad_zip
echo [geyser] скачанный файл повреждён; повторите позже или укажите GEYSER_JAR.
if exist "%TMP%" del /f /q "%TMP%"
pause
exit /b 1
