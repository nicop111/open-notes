#!/bin/sh
# Builds the WebAssembly bindings for Node and runs the shared test vectors against them.
# Needs: rustup target wasm32-unknown-unknown, wasm-bindgen-cli (same version as in Cargo.lock), node.
set -e
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
cargo build -q -p opennotes-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target nodejs --out-dir target/wasm-node target/wasm32-unknown-unknown/release/opennotes_wasm.wasm
node core/opennotes-wasm/tests/vectors.mjs "$root/target/wasm-node/opennotes_wasm.js"
