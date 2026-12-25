#!/usr/bin/env bash
# Runs inside the CI emulator: native tests, then the release app itself.
set -euxo pipefail

# A tidy status bar, so that the screenshots can go on the store page.
adb shell settings put global sysui_demo_allowed 1
demo() { adb shell am broadcast -a com.android.systemui.demo -e command "$@" >/dev/null; }
demo enter
demo clock -e hhmm 1000
demo notifications -e visible false
demo battery -e level 100 -e plugged false

gradle -p android connectedDebugAndroidTest

# The emulator can drop off adb for a moment when Gradle has finished with it.
adb reconnect offline || true
timeout 180 adb wait-for-device

# Screenshots the screen test left behind.
mkdir -p screens
adb pull /sdcard/Download/kabs-screens/. screens/ || true

pkg=io.github.engkappo.kabs
adb install -r android/app/build/outputs/apk/release/app-release.apk
adb shell appops set --uid "$pkg" MANAGE_EXTERNAL_STORAGE allow

work=$(mktemp -d)
mkdir -p "$work/trip/Photos"
head -c 2400000 /dev/urandom > "$work/trip/Photos/Harbour.jpg"
head -c 1800000 /dev/urandom > "$work/trip/Photos/Library.jpg"
head -c 310000 /dev/urandom > "$work/trip/Tickets.pdf"
printf 'Day 1: arrive and walk the corniche\n%.0s' {1..40} > "$work/trip/Itinerary.txt"
printf 'item,cost\nhotel,1200\n%.0s' {1..60} > "$work/trip/Budget.csv"
(cd "$work/trip" && zip -qr ../demo.zip .)
adb push "$work/demo.zip" "/sdcard/Download/Trip.zip"

adb logcat -c
adb shell am start -W -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/files.png

adb shell am force-stop "$pkg"
adb shell am start -W -a android.intent.action.VIEW \
  -d file:///sdcard/Download/Trip.zip -t application/zip -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/archive.png

# The same screen in Arabic.
adb shell cmd locale set-app-locales "$pkg" --locales ar
adb shell am force-stop "$pkg"
adb shell am start -W -a android.intent.action.VIEW \
  -d file:///sdcard/Download/Trip.zip -t application/zip -n "$pkg/.MainActivity"
sleep 8
adb exec-out screencap -p > screens/arabic.png

# Reading the log has failed once on a healthy run, so try a second time.
adb logcat -d > screens/logcat.txt || { sleep 5; adb logcat -d > screens/logcat.txt; }
if grep -E "FATAL EXCEPTION|UnsatisfiedLinkError" screens/logcat.txt; then exit 1; fi
adb shell pidof "$pkg"
