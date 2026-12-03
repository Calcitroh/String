#!/usr/bin/env bash
# screenshots.sh <app> <out-dir> <udid>: opens the app on each screen in dark and light appearance and saves a
# picture of each, then catches the launch screen in light appearance. Every picture must be dark.
set -euo pipefail
app=$1
out=$2
udid=$3

mkdir -p "$out"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"
bundle=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")

for appearance in dark light; do
  xcrun simctl ui "$udid" appearance "$appearance"
  for screen in home about; do
    xcrun simctl launch --terminate-running-process "$udid" "$bundle" -screen "$screen"
    sleep 6
    xcrun simctl io "$udid" screenshot "$out/$appearance-$screen.png"
  done
done

# The moment it opens, still in light appearance: the launch screen must not be white.
xcrun simctl terminate "$udid" "$bundle" || true
xcrun simctl launch "$udid" "$bundle"
sleep 0.3
xcrun simctl io "$udid" screenshot "$out/light-launch.png"
