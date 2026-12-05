#!/bin/sh
# Builds the WebAssembly module and assembles the static page in web/dist.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
cd "$root"
cargo build --release --lib --target wasm32-unknown-unknown
rm -rf web/dist
mkdir -p web/dist
cp web/index.html web/style.css web/app.js web/dist/
cp "$target/wasm32-unknown-unknown/release/loamstead.wasm" web/dist/
echo "web/dist ready"
