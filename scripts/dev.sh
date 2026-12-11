#!/usr/bin/env bash
# Start the desktop app in development: Vite dev server + the Tauri app (debug build).
# Set CARGO_MIRROR=rsproxy to fetch crates through rsproxy.cn (much faster from mainland China).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo_args=()
if [[ "${CARGO_MIRROR:-}" == "rsproxy" ]]; then
  cargo_args=(--config 'source.crates-io.replace-with="rsproxy"' --config 'source.rsproxy.registry="sparse+https://rsproxy.cn/index/"')
fi

(cd app && pnpm install --silent)
(cd app && pnpm dev) &
vite=$!
trap 'kill $vite 2>/dev/null' EXIT

cargo build -p prisjam-app "${cargo_args[@]}"
./target/debug/prisjam-app
