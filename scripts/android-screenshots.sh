#!/usr/bin/env bash
# README screenshots of the Android app with the demo notes of the desktop's readme_shots.
#
#   scripts/android-screenshots.sh <demo backup .zip> <out dir>
#
# Expects a booted emulator with the debug app and its androidTest APK installed (see
# `just android-screenshots`, which does all of it on a separate AVD). Imports the backup through
# the ScreenshotSetup instrumentation, then walks through the app and saves PNGs.
set -euo pipefail

backup=$1
out=$2
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb="$sdk/platform-tools/adb"
pkg=com.example.opennotes
mkdir -p "$out"

# Clean status bar: 9:41, full signal and battery, no notifications.
demo() { "$adb" shell am broadcast -a com.android.systemui.demo -e command "$@" >/dev/null; }
# Sent again before every shot: on a freshly wiped device the first-boot setup resets the
# demo settings after a while, and switching the night mode can reset the bar.
status_bar() {
    "$adb" shell settings put global sysui_demo_allowed 1
    "$adb" shell settings put global sysui_tuner_demo_on 1
    demo enter
    demo clock -e hhmm 0941
    demo network -e wifi show -e level 4 -e fully true -e mobile hide
    demo battery -e level 100 -e plugged false
    demo notifications -e visible false
    demo status -e location hide -e alarm hide -e volume hide -e bluetooth hide
}

setup() {
    "$adb" shell am force-stop $pkg
    # adb shell hands the words to the device's shell: quote each one (no ' in the values).
    local args="" a
    for a in "$@"; do args+=" '$a'"; done
    "$adb" shell "am instrument -w -e screenshots true$args \
        -e class $pkg.ScreenshotSetup $pkg.test/androidx.test.runner.AndroidJUnitRunner" |
        grep -q 'OK (1 test)' || { echo "ScreenshotSetup failed" >&2; exit 1; }
}
launch() {
    "$adb" shell am force-stop $pkg
    "$adb" shell monkey -p $pkg -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1
    sleep 3
}
# Taps the last view whose text (or content description) is exactly $1 (section headings come
# before the rows of the same name).
tap() {
    "$adb" shell uiautomator dump /sdcard/ui.xml >/dev/null
    local bounds
    bounds=$("$adb" exec-out cat /sdcard/ui.xml | python3 -c '
import re, sys
want = sys.argv[1]
hits = []
for node in re.findall(r"<node [^>]*>", sys.stdin.read()):
    attrs = dict(re.findall(r"([\w-]+)=\"([^\"]*)\"", node))
    if want in (attrs.get("text"), attrs.get("content-desc")):
        x1, y1, x2, y2 = map(int, re.findall(r"\d+", attrs["bounds"]))
        hits.append(f"{(x1 + x2) // 2} {(y1 + y2) // 2}")
print(hits[-1] if hits else "")
' "$1")
    [ -n "$bounds" ] || { echo "not on screen: $1" >&2; exit 1; }
    "$adb" shell input tap $bounds
    sleep 1.5
}
shot() {
    status_bar
    sleep 1.5
    "$adb" exec-out screencap -p >"$out/$1.png"
    echo "$out/$1.png"
}

"$adb" push "$backup" /data/local/tmp/demo-backup.zip >/dev/null
"$adb" shell chmod 644 /data/local/tmp/demo-backup.zip
# Import only once: a second import is harmless (newer wins) but slow.
if [ ! -e "$out/.imported" ]; then
    setup -e backup /data/local/tmp/demo-backup.zip -e theme Light -e color amber -e layout List
    touch "$out/.imported"
fi

if [ ! -e "$out/.clips" ]; then
    setup -e clips "Gate B12, boarding 10:40|https://example.org/tickets/lisbon-may|Apartment door code 4711, 3rd floor left"
    touch "$out/.clips"
fi

# One color theme per shot (the collage shows all five), one of them dark.
setup -e theme Light -e color amber -e layout List
launch
shot android-folders

setup -e theme Light -e color forest
launch
tap "All Notes"
tap "Trip to Lisbon"
shot android-note

# The system in dark mode too, so the status bar icons turn light.
"$adb" shell cmd uimode night yes >/dev/null
setup -e theme Dark -e color ocean
launch
tap "Study"
tap "Physics revision"
shot android-formulas
"$adb" shell cmd uimode night no >/dev/null

setup -e theme Light -e color lavender
launch
tap "All Notes"
shot android-list

setup -e theme Light -e color rose
launch
tap "Clipboard"
shot android-clipboard

setup -e theme Light -e color amber -e layout List
demo exit
