#!/usr/bin/env bash
# Runs the desktop app on Linux against the local dev server (`just serve`). Dev only.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .dev
cargo build -q -p library-node
export LIBRARY_GATEWAY_URL="${LIBRARY_GATEWAY_URL:-http://127.0.0.1:8080}"
# Development disks (WSL, most laptops in a hackathon) are not encrypted; the debug node may sync anyway.
export LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK=1
export LIBRARY_DATA_DIR="${LIBRARY_DATA_DIR:-$PWD/.dev/node-data}"
export LIBRARY_DEV_KEYCHAIN_FILE="${LIBRARY_DEV_KEYCHAIN_FILE:-$PWD/.dev/keychain.json}"
export LIBRARY_ASK_MODEL="${LIBRARY_ASK_MODEL:-kiro:claude-haiku-5.5}"
cd apps/desktop
exec pnpm dev
