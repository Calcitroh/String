#!/usr/bin/env bash
# screenshots.sh <app> <out-dir> <udid>: every screen in dark appearance, Home and Now Playing in light appearance,
# the heading faces on three screens, Home at the largest text size, the fonts page, and the launch screen caught in
# light appearance. Every picture must be dark (check-dark.py runs on them next).
set -euo pipefail
app=$1
out=$2
udid=$3
routes="home albums artists songs liked playlist album nowplaying queue search settings"
# The heading faces bundled so far; the fonts step adds the others.
faces="sf"

mkdir -p "$out"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"
bundle=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")

# shot <file> <launch arguments...>: opens the app fresh and saves the screen once it has settled.
shot() {
  local file=$1
  shift
  xcrun simctl launch --terminate-running-process "$udid" "$bundle" "$@" > /dev/null
  sleep 6
  xcrun simctl io "$udid" screenshot "$out/$file" > /dev/null 2>&1
  echo "shot $file"
}

xcrun simctl ui "$udid" appearance dark
xcrun simctl ui "$udid" content_size large
for route in $routes; do
  shot "dark-$route.png" -screen "$route"
done
shot fonts.png -screen fonts
for face in $faces; do
  for route in home album nowplaying; do
    shot "font-$face-$route.png" -screen "$route" -heading "$face"
  done
done
xcrun simctl ui "$udid" content_size extra-extra-extra-large
shot dark-home-xxxl.png -screen home
xcrun simctl ui "$udid" content_size large

xcrun simctl ui "$udid" appearance light
for route in home nowplaying; do
  shot "light-$route.png" -screen "$route"
done

# The moment it opens, still in light appearance: the launch screen must not be white.
xcrun simctl terminate "$udid" "$bundle" || true
xcrun simctl launch "$udid" "$bundle" > /dev/null
sleep 0.3
xcrun simctl io "$udid" screenshot "$out/light-launch.png" > /dev/null 2>&1
echo "shot light-launch.png"
