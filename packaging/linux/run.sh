#!/usr/bin/env sh
# Запуск Rust Minecraft core из релизного архива.
# Скрипт лежит рядом с бинарником mc-server; server.toml создаётся при первом запуске.
set -eu

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd "$ROOT"

if [ ! -x "$ROOT/mc-server" ]; then
    echo "mc-server not found in $ROOT" >&2
    exit 1
fi

if [ "$#" -eq 0 ]; then
    exec "$ROOT/mc-server" --config "$ROOT/server.toml"
else
    exec "$ROOT/mc-server" "$@"
fi
