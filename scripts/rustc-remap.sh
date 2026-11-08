#!/bin/sh
# rustc wrapper (set in .cargo/config.toml): rewrites machine-specific path prefixes in
# everything rustc emits (panic locations, debug info), so builds don't carry the builder's
# home directory or user name. Remove once Cargo's `trim-paths` is stable.
# rustc applies the last matching --remap-path-prefix, so the most specific must come last.
set -eu
RUSTC=$1
shift
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# Each line is put in front, so the last line here is the least specific.
set -- --remap-path-prefix="$ROOT=/open-notes" "$@"
set -- --remap-path-prefix="${CARGO_HOME:-$HOME/.cargo}=/cargo" "$@"
set -- --remap-path-prefix="${RUSTUP_HOME:-$HOME/.rustup}=/rustup" "$@"
set -- --remap-path-prefix="$HOME=/home/user" "$@"
exec "$RUSTC" "$@"
