@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

if not exist "%~dp0mc-server.exe" (
    echo mc-server.exe не найден в %~dp0
    pause
    exit /b 1
)

echo [notice] Minecraft и связанные материалы принадлежат Mojang Studios / Microsoft.
echo [notice] Проект неофициальный и не связан с Mojang Studios / Microsoft.
echo [notice] Если это требуется, подтвердите и соблюдайте Minecraft EULA и политики Mojang/Microsoft: https://www.minecraft.net/eula

set "EULA_FILE=%~dp0eula.txt"

if not exist "%EULA_FILE%" (
    > "%EULA_FILE%" echo # Minecraft server EULA confirmation.
    >> "%EULA_FILE%" echo # Before starting the server, read and accept the applicable agreements:
    >> "%EULA_FILE%" echo #   Minecraft EULA - Mojang: https://www.minecraft.net/eula
    >> "%EULA_FILE%" echo #   Mojang Terms of Use: https://www.minecraft.net/en-us/terms
    >> "%EULA_FILE%" echo #   Microsoft Services Agreement: https://www.microsoft.com/servicesagreement
    >> "%EULA_FILE%" echo #   Microsoft Privacy Statement: https://privacy.microsoft.com/privacystatement
    >> "%EULA_FILE%" echo #
    >> "%EULA_FILE%" echo # To confirm, change eula=false to eula=true below and start the server again.
    >> "%EULA_FILE%" echo eula=false
    echo [run.bat] Создан %EULA_FILE%
)

set "EULA_OK=0"
for /f "usebackq tokens=1,* delims==" %%A in ("%EULA_FILE%") do (
    for /f "tokens=1" %%K in ("%%A") do (
        if /i "%%K"=="eula" (
            for /f "tokens=1" %%V in ("%%B") do (
                if /i "%%V"=="true" set "EULA_OK=1"
            )
        )
    )
)

if not "%EULA_OK%"=="1" (
    echo [run.bat] Запуск сервера остановлен: необходимо подтвердить Minecraft EULA и политики Mojang/Microsoft.
    echo [run.bat] Прочитайте соглашения:
    echo [run.bat]   Minecraft EULA ^(Mojang^): https://www.minecraft.net/eula
    echo [run.bat]   Условия использования Mojang: https://www.minecraft.net/en-us/terms
    echo [run.bat]   Microsoft Services Agreement: https://www.microsoft.com/servicesagreement
    echo [run.bat]   Microsoft Privacy Statement: https://privacy.microsoft.com/privacystatement
    echo [run.bat] Затем измените в файле %EULA_FILE% значение eula=false на eula=true и запустите сервер снова.
    pause
    exit /b 1
)

set "GEYSER_DIR=%~dp0geyser"
set "GEYSER_JAR=%GEYSER_DIR%\geyser.jar"
set "GEYSER_CONFIG=%GEYSER_DIR%\config.yml"
set "GEYSER_EXAMPLE=%GEYSER_DIR%\config.example.yml"

set "JAVA_BIN=%GEYSER_JAVA%"
if defined JAVA_BIN goto have_java
for %%I in (java.exe) do set "JAVA_BIN=%%~$PATH:I"

:have_java
if not exist "%GEYSER_JAR%" (
    echo [run.bat] Geyser не установлен.
    echo [run.bat] Установите его скриптом geyser\install.bat ^(в папке geyser^) — он скачает оригинальный Geyser Standalone.
    echo [run.bat] Без Geyser сервер будет работать только для Java-версии игры ^(порт 25565^).
    goto run_server
)
if not defined JAVA_BIN (
    echo [run.bat] Geyser установлен, но Java 21+ не найдена ^(нужна для Geyser^).
    echo [run.bat] Установите Java 21+ или задайте GEYSER_JAVA=C:\Path\To\java.exe.
    echo [run.bat] Без Java сервер будет работать только для Java-версии игры ^(порт 25565^).
    goto run_server
)

if not exist "%GEYSER_CONFIG%" if exist "%GEYSER_EXAMPLE%" copy /Y "%GEYSER_EXAMPLE%" "%GEYSER_CONFIG%" >nul

echo [run.bat] Запуск mc-server + Geyser Standalone ^(Ctrl+C — остановка^).
start "" /B /D "%GEYSER_DIR%" "%JAVA_BIN%" -Xms256M -Xmx512M -jar "%GEYSER_JAR%" --nogui
if errorlevel 1 (
    echo [run.bat] Не удалось запустить Geyser; запускаю только Rust-сервер.
    goto run_server
)

:run_server
if "%~1"=="" (
    "%~dp0mc-server.exe" --config "%~dp0server.toml"
) else (
    "%~dp0mc-server.exe" %*
)
set "EXITCODE=%ERRORLEVEL%"
call :stop_geyser

if not "%EXITCODE%"=="0" (
    echo Сервер завершился с кодом %EXITCODE%.
    pause
)
exit /b %EXITCODE%

:stop_geyser
where powershell >nul 2>nul
if errorlevel 1 exit /b 0
powershell -NoProfile -Command "Get-CimInstance Win32_Process -Filter 'Name=''java.exe''' | Where-Object { $_.CommandLine -like '*geyser.jar*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }" >nul 2>&1
exit /b 0
