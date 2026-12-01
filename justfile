# Open Notes – the most important commands. `just` lists them, `just <recipe>` runs one.
# Rust lives in ~/.cargo/bin (rustup), the Android SDK in ~/Android/Sdk.

set shell := ["bash", "-euo", "pipefail", "-c"]

# On Windows rustup puts cargo on the PATH itself (and PATH uses ";").
export PATH := if os_family() == "windows" { env("PATH") } else { env("HOME") / ".cargo/bin:" + env("PATH") }

sdk := env("ANDROID_HOME", env("HOME") / "Android/Sdk")
adb := sdk / "platform-tools/adb"
avd := env("OPENNOTES_AVD", "Pixel_8")
gradle := "cd android && ./gradlew --max-workers=2"

# List the recipes
default: list

# List the recipes (same as plain `just`)
list:
    @just --list --unsorted

# ── Build ────────────────────────────────────────────────────────────────────

# Build everything: Rust workspace (core, desktop, server), Wasm and the Android debug APK
build: build-rust build-wasm build-android

# Build the Rust workspace in release mode (core, desktop client, server)
build-rust:
    cargo build --workspace --release

# Build the WebAssembly bindings for the (planned) web client
build-wasm:
    cargo build -p opennotes-wasm --target wasm32-unknown-unknown --release

# Build the Android debug APK (app/build/outputs/apk/debug/app-debug.apk)
build-android:
    {{gradle}} :app:assembleDebug
    cd android && ./gradlew --stop >/dev/null

# ── Test ─────────────────────────────────────────────────────────────────────

# Run every test suite: Rust (incl. the spec vectors), Wasm vectors, Android unit tests
test: test-rust test-wasm test-android

# Rust tests of the whole workspace (core reference vectors, store, sync, server, desktop)
test-rust:
    cargo test --workspace

# The spec test vectors against the WebAssembly build (needs node and wasm-bindgen-cli)
test-wasm:
    core/opennotes-wasm/test.sh

# Android unit tests (Kotlin model against the vectors, crypto, app)
test-android:
    {{gradle}} :core:test :app:testDebugUnitTest
    cd android && ./gradlew --stop >/dev/null

# Regenerate the expected values of the spec vectors from the Rust reference (review the diff!)
update-vectors:
    UPDATE_VECTORS=1 cargo test -p opennotes-core --test vectors
    git diff --stat spec/test-vectors

# Clippy for the workspace
lint:
    cargo clippy --workspace --all-targets

# ── Desktop (GTK) ────────────────────────────────────────────────────────────

# Start the desktop app (release build); pass a data dir to use a separate one
desktop data_dir="":
    {{ if data_dir == "" { "" } else { "OPENNOTES_DATA_DIR=" + data_dir } }} cargo run -p opennotes-gtk --release

# The command line client on this computer's notes (`just cli search milk`, `just cli mcp`)
cli *args:
    cargo run -q --release -p opennotes-cli -- {{args}}

# Start the desktop app as a debug build
desktop-dev:
    cargo run -p opennotes-gtk

# Screenshot tour of the real window in a headless compositor (writes PNGs to out_dir)
desktop-tour out_dir="target/tour":
    cargo build -p opennotes-gtk --example tour
    dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
        target/debug/examples/tour {{out_dir}}

# README collage of the desktop app with the demo notes (docs/screenshots/desktop.png)
desktop-screenshots:
    cargo build -p opennotes-gtk --example readme_shots
    rm -rf target/desktop-screenshots
    dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
        target/debug/examples/readme_shots target/desktop-screenshots
    python3 scripts/collage.py desktop target/desktop-screenshots docs/screenshots/desktop.png

# Print the version of builds from the current tree: v<commit date>-<hash>[-dirty] (decision 0020)
version:
    @scripts/version.sh

# Build the Debian package (target/debian/open-notes-<version>-linux-debian-<arch>.deb)
deb:
    desktop/packaging/build-deb.sh

# Build the Debian package and install it (reinstalls and allows going back: builds of one day
# are ordered by their hash, not by time)
install-deb: deb
    sudo apt install --reinstall --allow-downgrades "./target/debian/open-notes-$(scripts/version.sh)-linux-debian-$(dpkg --print-architecture).deb"

# ── Windows (the GTK desktop client: GTK from MSYS2, run just from Git Bash) ──────────────

# Start the desktop app on Windows (release build); pass a data dir (with /) to use a separate one
windows data_dir="":
    . desktop/packaging/windows-env.sh && {{ if data_dir == "" { "" } else { "OPENNOTES_DATA_DIR=" + data_dir } }} cargo run -p opennotes-gtk --release

# Tests of the desktop client's crates on Windows (core, store, sync, app layer)
test-windows:
    . desktop/packaging/windows-env.sh && cargo test -p opennotes-core -p opennotes-store -p opennotes-sync -p opennotes-app

# Portable Windows build: target/windows/open-notes-<version>-windows-x64.zip (exe + GTK DLLs)
windows-package:
    desktop/packaging/build-windows.sh

# ── Android ──────────────────────────────────────────────────────────────────

# Build the signed release APK into android/dist/ (signed with the debug keystore)
apk:
    {{gradle}} :app:assembleRelease
    cd android && ./gradlew --stop >/dev/null
    cd android && mkdir -p dist && \
        out="dist/open-notes-$(../scripts/version.sh)-android.apk" && \
        "$(ls -d {{sdk}}/build-tools/*/ | sort -V | tail -1)apksigner" sign \
            --ks ~/.android/debug.keystore --ks-pass pass:android \
            --out "$out" app/build/outputs/apk/release/app-release-unsigned.apk && \
        echo "android/$out"

# Start the Android emulator with a window (stops Gradle first: both don't fit in RAM)
emulator:
    cd android && ./gradlew --stop >/dev/null
    {{sdk}}/emulator/emulator -avd {{avd}} -no-snapshot-save >/dev/null 2>&1 &
    {{adb}} wait-for-device
    until [ "$({{adb}} shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; do sleep 2; done
    @echo "Emulator {{avd}} is up"

# Build the debug APK, start the emulator if none runs, install and open the app
android: build-android
    if ! {{adb}} get-state >/dev/null 2>&1; then just emulator; fi
    {{adb}} install -r android/app/build/outputs/apk/debug/app-debug.apk
    {{adb}} shell monkey -p com.example.opennotes -c android.intent.category.LAUNCHER 1 >/dev/null

# README collage of the Android app with the demo notes (own AVD OpenNotes_Shots, wiped each run)
android-screenshots:
    #!/usr/bin/env bash
    set -euo pipefail
    work=target/android-screenshots; rm -rf "$work"; mkdir -p "$work"
    cargo build -p opennotes-gtk --example readme_shots
    dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
        target/debug/examples/readme_shots "$work/desktop" "$work/demo-backup.zip"
    ({{gradle}} :app:assembleDebug :app:assembleDebugAndroidTest && ./gradlew --stop >/dev/null)
    avds=~/.android/avd; shots=OpenNotes_Shots
    if [ ! -e "$avds/$shots.ini" ]; then
        src=$(sed -n 's/^path=//p' "$avds/{{avd}}.ini")
        mkdir -p "$avds/$shots.avd"
        grep -vE '^(AvdId|avd.ini.displayname)=' "$src/config.ini" > "$avds/$shots.avd/config.ini"
        printf 'AvdId=%s\navd.ini.displayname=Open Notes Screenshots\n' $shots >> "$avds/$shots.avd/config.ini"
        printf 'avd.ini.encoding=UTF-8\npath=%s\npath.rel=avd/%s.avd\ntarget=android-35\n' "$avds/$shots.avd" $shots > "$avds/$shots.ini"
    fi
    {{sdk}}/emulator/emulator -avd $shots -wipe-data -no-window -no-audio -no-snapshot -no-boot-anim \
        -gpu swiftshader_indirect -memory 2048 >"$work/emulator.log" 2>&1 &
    {{adb}} wait-for-device
    until [ "$({{adb}} shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; do sleep 2; done
    {{adb}} install -r android/app/build/outputs/apk/debug/app-debug.apk
    {{adb}} install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
    scripts/android-screenshots.sh "$work/demo-backup.zip" "$work/android"
    {{adb}} shell reboot -p
    python3 scripts/collage.py android "$work/android" docs/screenshots/android.png

# Power the emulator off cleanly (killing it loses unflushed data)
emulator-off:
    {{adb}} shell reboot -p

# Show the app's log (Ctrl+C to stop)
android-log:
    {{adb}} logcat --pid=$({{adb}} shell pidof -s com.example.opennotes)

# ── Sync server ──────────────────────────────────────────────────────────────

# Run a local sync server for testing (open registration; Android reaches it via adb reverse)
server data_dir="/tmp/opennotes-server" port="18080":
    cargo build -p opennotes-server --bin opennotes-server
    -{{adb}} reverse tcp:{{port}} tcp:{{port}} 2>/dev/null
    OPENNOTES_DATA_DIR={{data_dir}} OPENNOTES_LISTEN=0.0.0.0:{{port}} OPENNOTES_REGISTRATION=open \
        target/debug/opennotes-server

# Package the server for a VPS (Docker image + compose files → server/dist/); platform e.g. linux/arm64
server-package platform="linux/amd64":
    server/package.sh {{platform}}

# ── Release ──────────────────────────────────────────────────────────────────

# Publish the current commit on GitHub: tag v<date>-<hash>, push, and a release with the APK, the
# .deb and the server package (needs a clean tree on master, docker and gh after `gh auth login`);
# the Windows installer is added by the Windows workflow on GitHub (.github/workflows)
release notes="":
    #!/usr/bin/env bash
    set -euo pipefail
    v=$(scripts/version.sh)
    case "$v" in *-dirty|unknown) echo "Commit your changes first ($v)" >&2; exit 1;; esac
    [ "$(git branch --show-current)" = master ] || { echo "Releases come from master" >&2; exit 1; }
    for tool in gh docker; do
        command -v "$tool" >/dev/null || { echo "$tool is missing" >&2; exit 1; }
    done
    gh auth status >/dev/null
    just deb apk server-package
    deb="target/debian/open-notes-$v-linux-debian-$(dpkg --print-architecture).deb"
    apk="android/dist/open-notes-$v-android.apk"
    server="server/dist/open-notes-server-$v-docker-amd64.tar.gz"
    ls "$deb" "$apk" "$server" >/dev/null
    git rev-parse -q --verify "refs/tags/$v" >/dev/null || git tag -a "$v" -m "Open Notes $v"
    git push origin master "$v"
    # With a notes file (Markdown) as the description, else GitHub's list of commits.
    if [ -n "{{notes}}" ]; then notes=(--notes-file "{{notes}}"); else notes=(--generate-notes); fi
    gh release create "$v" --title "Open Notes $v" "${notes[@]}" "$deb" "$apk" "$server"

# ── Housekeeping ─────────────────────────────────────────────────────────────

# Scan the whole git history for secrets (gitleaks)
secrets:
    gitleaks git .

# Free disk space: remove Rust debug builds and caches, keep release builds and the packages
# (.deb; on Windows the release build goes too – it only feeds the zip and installer)
clean:
    @echo "target/ before: $(du -sh target 2>/dev/null | cut -f1)"
    rm -rf target/debug target/*/debug target/tmp
    {{ if os_family() == "windows" { "rm -rf target/release target/windows/*/" } else { "true" } }}
    @echo "target/ after:  $(du -sh target 2>/dev/null | cut -f1)"

# Remove build outputs (Rust target/, Android build dirs)
clean-all:
    cargo clean
    {{gradle}} clean
    cd android && ./gradlew --stop >/dev/null
