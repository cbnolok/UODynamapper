#!/bin/sh
set -eu

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
exec python3 "$ROOT_DIR/scripts/uddconv/uddconv.py" ec-gumps \
    --ecdir "${UO_EC_CLIENT_DIR:-}" \
    --output-dir "${UDD_PACKAGE_DIR:-$HOME/test/uddp}" \
    "$@"
