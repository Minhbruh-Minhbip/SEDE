#!/usr/bin/env bash
# Builds the pure-Rust Spine processing core as WebAssembly (`spine_toolkit.wasm`)
# and copies it to both `gui/spine_toolkit.wasm` and `web/spine_toolkit.wasm`.
# UI assets (`index.html`, `styles.css`, `app.js`, `gpu-renderer.js`) stay pure HTML/CSS/JS.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${TARGET_DIR:-target/wasm}"

cd "$REPO_ROOT"

if ! rustup target list --installed | grep -q '^wasm32-unknown-unknown$'; then
  echo "Installing Rust target wasm32-unknown-unknown..."
  rustup target add wasm32-unknown-unknown
fi

echo "Compiling spine_toolkit Rust core to wasm32-unknown-unknown (wasm-release)..."
cargo rustc --target-dir "$TARGET_DIR" --lib --target wasm32-unknown-unknown \
  --no-default-features --features wasm --profile wasm-release --crate-type cdylib

RAW_WASM="$REPO_ROOT/$TARGET_DIR/wasm32-unknown-unknown/wasm-release/spine_toolkit.wasm"
GUI_OUT="$REPO_ROOT/gui/spine_toolkit.wasm"
WEB_OUT="$REPO_ROOT/web/spine_toolkit.wasm"

if [[ "${SKIP_OPT:-0}" != "1" ]] && command -v wasm-opt >/dev/null 2>&1; then
  echo "Optimizing Wasm binary with wasm-opt -Os..."
  wasm-opt -Os \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-mutable-globals \
    "$RAW_WASM" -o "$GUI_OUT"
else
  cp "$RAW_WASM" "$GUI_OUT"
fi

mkdir -p "$(dirname "$WEB_OUT")"
cp "$GUI_OUT" "$WEB_OUT"

SIZE_KB=$(awk "BEGIN { printf \"%.1f\", $(wc -c < "$GUI_OUT") / 1024 }")
echo "Built spine_toolkit.wasm (${SIZE_KB} KB) -> gui/spine_toolkit.wasm & web/spine_toolkit.wasm"
