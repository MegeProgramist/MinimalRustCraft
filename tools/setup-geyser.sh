#!/usr/bin/env bash
# Скачивает Geyser Standalone (официальный jar) в geyser/geyser.jar
# и подготавливает geyser/config.yml из config.example.yml.
#
# Использование:
#   tools/setup-geyser.sh
#   GEYSER_JAR=/path/to/Geyser-Standalone.jar tools/setup-geyser.sh  # взять локальный jar
#
# Для запуска Geyser нужен Java 21+ (скрипт run.sh ищет java в PATH или в $GEYSER_JAVA).

set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
GEYSER_DIR="$ROOT/geyser"
JAR="$GEYSER_DIR/geyser.jar"
CONFIG="$GEYSER_DIR/config.yml"
EXAMPLE="$GEYSER_DIR/config.example.yml"

mkdir -p "$GEYSER_DIR"

if [[ ! -f "$CONFIG" ]]; then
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
    echo "[geyser] $JAR уже существует (FORCE_DOWNLOAD=1 для перезагрузки)"
    exit 0
fi

echo "[geyser] скачивание Geyser Standalone с download.geysermc.org..."
TMP="$JAR.part"
rm -f "$TMP"
if ! curl -4 -L --retry 5 --retry-all-errors --retry-delay 2 -C - \
    -o "$TMP" \
    "https://download.geysermc.org/v2/projects/geyser/versions/latest/builds/latest/downloads/standalone"; then
    echo "[geyser] не удалось скачать Geyser. Скачайте Geyser-Standalone вручную" >&2
    echo "         и запустите: GEYSER_JAR=/path/to/Geyser-Standalone.jar tools/setup-geyser.sh" >&2
    rm -f "$TMP"
    exit 1
fi
if ! unzip -tq "$TMP" >/dev/null 2>&1; then
    echo "[geyser] скачанный файл повреждён; повторите позже или укажите GEYSER_JAR" >&2
    rm -f "$TMP"
    exit 1
fi
mv "$TMP" "$JAR"
echo "[geyser] готово: $JAR"
