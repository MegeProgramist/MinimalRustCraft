#!/usr/bin/env bash
# Запуск Rust Minecraft core (Java 26.3) + Geyser Standalone для Bedrock 1.26.70.
#
# Использование:
#   ./run.sh                      запуск с server.toml в корне проекта
#   ./run.sh /path/to/config.toml запуск с указанным конфигом
#   ./run.sh --help               аргументы напрямую передаются mc-server
#
# Bedrock-клиенты подключаются к порту 19132 (UDP/TCP) — его слушает Geyser,
# который проксирует игроков в Java-порт 25565 нашего Rust-сервера.
# Geyser ставится один раз: geyser/install.sh (или geyser/install.bat на Windows)
#
# Остановка: Ctrl+C в этом терминале.

set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

echo "[notice] Minecraft и связанные материалы принадлежат Mojang Studios / Microsoft."
echo "[notice] Проект неофициальный и не связан с Mojang Studios / Microsoft."
echo "[notice] Если это требуется, подтвердите и соблюдайте Minecraft EULA и политики Mojang/Microsoft: https://www.minecraft.net/eula"

EULA_FILE="$ROOT/eula.txt"

write_eula_file() {
    cat > "$1" <<'EOF'
# Minecraft server EULA confirmation.
# Before starting the server, read and accept the applicable agreements:
#   Minecraft EULA (Mojang):        https://www.minecraft.net/eula
#   Mojang Terms of Use:            https://www.minecraft.net/en-us/terms
#   Microsoft Services Agreement:   https://www.microsoft.com/servicesagreement
#   Microsoft Privacy Statement:    https://privacy.microsoft.com/privacystatement
#
# To confirm, change eula=false to eula=true below and start the server again.
eula=false
EOF
}

eula_accepted() {
    local line value
    while IFS= read -r line || [[ -n "$line" ]]; do
        line="${line%$'\r'}"
        line="${line#"${line%%[![:space:]]*}"}"
        [[ -z "$line" || "$line" == \#* ]] && continue
        if [[ "$line" =~ ^eula[[:space:]]*=[[:space:]]*([^[:space:]#]+) ]]; then
            value="${BASH_REMATCH[1],,}"
            [[ "$value" == "true" ]] && return 0
            return 1
        fi
    done < "$1"
    return 1
}

if [ ! -f "$EULA_FILE" ]; then
    write_eula_file "$EULA_FILE"
    echo "[run.sh] Создан $EULA_FILE"
fi

if ! eula_accepted "$EULA_FILE"; then
    echo "[run.sh] Запуск сервера остановлен: необходимо подтвердить Minecraft EULA и политики Mojang/Microsoft." >&2
    echo "[run.sh] Прочитайте соглашения:" >&2
    echo "[run.sh]   Minecraft EULA (Mojang): https://www.minecraft.net/eula" >&2
    echo "[run.sh]   Условия использования Mojang: https://www.minecraft.net/en-us/terms" >&2
    echo "[run.sh]   Microsoft Services Agreement: https://www.microsoft.com/servicesagreement" >&2
    echo "[run.sh]   Microsoft Privacy Statement: https://privacy.microsoft.com/privacystatement" >&2
    echo "[run.sh] Затем измените в файле $EULA_FILE значение eula=false на eula=true и запустите сервер снова." >&2
    exit 1
fi

BIN="$ROOT/target/x86_64-unknown-linux-musl/release/mc-server"

# Cargo/rustup из minimal-профиля не попадают в PATH автоматически.
if [[ -f "$HOME/.cargo/env" ]]; then
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
fi

needs_build=0
if [[ ! -x "$BIN" ]]; then
    needs_build=1
elif find "$ROOT/crates" "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" \
    -type f -newer "$BIN" -print -quit 2>/dev/null | grep -q .; then
    needs_build=1
fi

if [[ "$needs_build" -eq 1 ]]; then
    echo "[run.sh] Сборка release-бинарника..."
    if ! cargo build --offline --release; then
        echo "[run.sh] Офлайн-сборка не удалась, пробую обычную сборку..." >&2
        cargo build --release
    fi
fi

if [[ $# -eq 0 ]]; then
    set -- --config "$ROOT/server.toml"
elif [[ "$1" != -* ]]; then
    config="$1"
    shift
    set -- --config "$config" "$@"
fi

GEYSER_DIR="$ROOT/geyser"
GEYSER_JAR="$GEYSER_DIR/geyser.jar"
GEYSER_CONFIG="$GEYSER_DIR/config.yml"
GEYSER_EXAMPLE="$GEYSER_DIR/config.example.yml"

JAVA_BIN="${GEYSER_JAVA:-}"
if [[ -z "$JAVA_BIN" ]] && command -v java >/dev/null 2>&1; then
    JAVA_BIN="$(command -v java)"
fi

if [[ ! -f "$GEYSER_JAR" ]]; then
    echo "[run.sh] Geyser не установлен." >&2
    echo "[run.sh] Установите его скриптом geyser/install.sh (папка geyser) — он скачает оригинальный Geyser Standalone." >&2
    echo "[run.sh] Без Geyser сервер будет работать только для Java-версии игры (порт 25565)." >&2
    echo "[run.sh] Запуск mc-server (Ctrl+C — остановка)"
    exec "$BIN" "$@"
fi

if [[ -z "$JAVA_BIN" || ! -x "$JAVA_BIN" ]]; then
    echo "[run.sh] Geyser установлен, но Java 21+ не найдена. Задайте GEYSER_JAVA=/path/to/java." >&2
    echo "[run.sh] Запуск только Rust-сервера (без Bedrock-входа)." >&2
    echo "[run.sh] Запуск mc-server (Ctrl+C — остановка)"
    exec "$BIN" "$@"
fi

if [[ ! -f "$GEYSER_CONFIG" && -f "$GEYSER_EXAMPLE" ]]; then
    cp "$GEYSER_EXAMPLE" "$GEYSER_CONFIG"
    echo "[run.sh] создан $GEYSER_CONFIG"
fi

echo "[run.sh] Запуск mc-server + Geyser Standalone (Ctrl+C — остановка)"
"$BIN" "$@" < /dev/null &
SERVER_PID=$!

(
    cd "$GEYSER_DIR"
    exec "$JAVA_BIN" -Xms256M -Xmx512M -jar "$GEYSER_JAR" --nogui < /dev/null
) &
GEYSER_PID=$!

cleanup() {
    trap - INT TERM
    kill -TERM "$SERVER_PID" 2>/dev/null || true
    kill -TERM "$GEYSER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
    wait "$GEYSER_PID" 2>/dev/null || true
}
trap cleanup INT TERM

set +e
wait -n "$SERVER_PID" "$GEYSER_PID"
status=$?
set -e
cleanup
exit "$status"
