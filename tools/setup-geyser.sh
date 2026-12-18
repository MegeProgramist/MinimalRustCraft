#!/usr/bin/env bash
# Устаревший алиас: установка оригинального Geyser теперь в geyser/install.sh.
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
exec "$ROOT/geyser/install.sh" "$@"
