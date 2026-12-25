#!/usr/bin/env bash
# Runs inside the CI emulator: native tests, then the release app itself.
set -euxo pipefail

gradle -p android connectedDebugAndroidTest

# Screenshots the screen test left behind.
mkdir -p screens
adb pull /sdcard/Download/kabs-screens/. screens/ || true

pkg=io.github.engkappo.kabs
adb install -r android/app/build/outputs/apk/release/app-release.apk
adb shell appops set --uid "$pkg" MANAGE_EXTERNAL_STORAGE allow

work=$(mktemp -d)
printf 'hello from CI\n' > "$work/notes.txt"
(cd "$work" && zip -q demo.zip notes.txt)
adb push "$work/demo.zip" /sdcard/Download/demo.zip
adb push "$work/notes.txt" /sdcard/Download/notes.txt

adb logcat -c
adb shell am start -W -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/files.png

adb shell am force-stop "$pkg"
adb shell am start -W -a android.intent.action.VIEW \
  -d file:///sdcard/Download/demo.zip -t application/zip -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/archive.png

# The same screen in Arabic.
adb shell cmd locale set-app-locales "$pkg" --locales ar
adb shell am force-stop "$pkg"
adb shell am start -W -a android.intent.action.VIEW \
  -d file:///sdcard/Download/demo.zip -t application/zip -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/arabic.png

adb logcat -d > screens/logcat.txt
if grep -E "FATAL EXCEPTION|UnsatisfiedLinkError" screens/logcat.txt; then exit 1; fi
adb shell pidof "$pkg"
