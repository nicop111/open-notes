# Sourced (Git Bash or MSYS2) before building the desktop client on Windows – by the justfile's
# windows recipes and build-windows.sh. GTK 4 / libadwaita come from MSYS2's UCRT64 environment,
# Rust from rustup's GNU toolchain (desktop/README.md, "Windows").

MSYS2_ROOT=${MSYS2_ROOT:-/c/msys64}
UCRT64="$MSYS2_ROOT/ucrt64"
if [ ! -x "$UCRT64/bin/gcc.exe" ]; then
    echo "MSYS2 with GTK 4 is missing – see desktop/README.md, \"Windows\"" >&2
    return 1 2>/dev/null || exit 1
fi
export PATH="$UCRT64/bin:$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable-x86_64-pc-windows-gnu}
# SQLCipher (opennotes-store) links MSYS2's OpenSSL.
OPENSSL_DIR=$(cygpath -m "$UCRT64")
export OPENSSL_DIR
# The rustc wrapper of .cargo/config.toml (scripts/rustc-remap.sh) is a shell script Windows
# can't start: an empty wrapper turns it off, and the same path remapping goes into RUSTFLAGS.
export RUSTC_WRAPPER=
_root=$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/../.." && pwd -W)
RUSTFLAGS="--remap-path-prefix=$(cygpath -w "$HOME")=/home/user"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$(cygpath -w "${RUSTUP_HOME:-$HOME/.rustup}")=/rustup"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}")=/cargo"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$(cygpath -w "$_root")=/open-notes"
export RUSTFLAGS
unset _root
# Microsoft Defender blocks MinGW binaries built with the workspace's release profile
# (size-optimized, fat LTO, stripped) as Trojan:Win64/CobaltStrike.AMCS!MTB – a heuristic
# (desktop/README.md, "Windows"). Release builds on Windows use opt-level 2 without LTO and
# stripping instead, which passes.
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_STRIP=false
