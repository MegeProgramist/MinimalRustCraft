#!/usr/bin/env bash
# Установка оригинального Geyser Standalone с официального сервера GeyserMC
# в эту папку (geyser/geyser.jar) + подготовка geyser/config.yml.
#
# Использование:
#   geyser/install.sh
#   GEYSER_JAR=/path/to/Geyser-Standalone.jar geyser/install.sh  # локальный jar
#   FORCE_DOWNLOAD=1 geyser/install.sh                           # переустановить
#
# Для запуска Geyser нужна Java 21+ (ядро остаётся на Rust).

set -euo pipefail

GEYSER_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
JAR="$GEYSER_DIR/geyser.jar"
CONFIG="$GEYSER_DIR/config.yml"
EXAMPLE="$GEYSER_DIR/config.example.yml"

if [[ ! -f "$CONFIG" && -f "$EXAMPLE" ]]; then
    cp "$EXAMPLE" "$CONFIG"
    echo "[geyser] создан $CONFIG"
fi

if [[ -n "${GEYSER_JAR:-}" ]]; then
    if [[ ! -f "$GEYSER_JAR" ]]; then
        echo "GEYSER_JAR не найден: $GEYSER_JAR" >&2
        exit 1
    fi
    cp "$GEYSER_JAR" "$JAR"
    echo "[geyser] скопирован локальный jar в $JAR"
    exit 0
fi

if [[ -f "$JAR" && "${FORCE_DOWNLOAD:-0}" != "1" ]]; then
    echo "[geyser] $JAR уже установлен (FORCE_DOWNLOAD=1 — переустановить)."
    exit 0
fi

URL="https://download.geysermc.org/v2/projects/geyser/versions/latest/builds/latest/downloads/standalone"
TMP="$JAR.part"
rm -f "$TMP"

echo "[geyser] скачивание оригинального Geyser Standalone с download.geysermc.org..."
if ! curl -4 -fL --retry 5 --retry-delay 2 -C - -o "$TMP" "$URL"; then
    echo "[geyser] не удалось скачать Geyser. Проверьте интернет или скачайте" >&2
    echo "         Geyser-Standalone.jar вручную и запустите:" >&2
    echo "         GEYSER_JAR=/path/to/Geyser-Standalone.jar $0" >&2
    rm -f "$TMP"
    exit 1
fi

if command -v unzip >/dev/null 2>&1; then
    if ! unzip -tq "$TMP" >/dev/null 2>&1; then
        echo "[geyser] скачанный файл повреждён; повторите позже или укажите GEYSER_JAR" >&2
        rm -f "$TMP"
        exit 1
    fi
elif [[ "$(head -c 4 "$TMP" | od -An -tx1 | tr -d ' \n')" != "504b0304" ]]; then
    echo "[geyser] скачанный файл не похож на jar; повторите позже или укажите GEYSER_JAR" >&2
    rm -f "$TMP"
    exit 1
fi

mv "$TMP" "$JAR"
chmod 644 "$JAR" 2>/dev/null || true
echo "[geyser] готово: $JAR"
echo "[geyser] теперь запустите run.sh (Linux) или run.bat (Windows)"
