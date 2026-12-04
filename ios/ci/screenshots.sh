#!/usr/bin/env bash
# screenshots.sh <app> <out-dir> <udid>: every screen in dark appearance, Home and Now Playing in light appearance,
# the heading faces on three screens, Home at the largest text size, the fonts page, and the launch screen caught in
# light appearance, all on the made-up library; then pairing with a stand-in for String on the PC (fake-hub.py) from a
# fresh install, the library it sends, and the phone with String gone. Every picture must be dark (check-dark.py runs
# on them next).
set -euo pipefail
app=$1
out=$2
udid=$3
routes="home albums artists songs liked playlist album nowplaying queue search settings pair"
# The heading candidates (Typeface.swift's Heading).
faces="sf barlow ddin"

here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"
bundle=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")

# shot <file> <launch arguments...>: opens the app fresh and saves the screen once it has drawn. A picture of the
# black launch screen is small (about 70 KB, where every drawn screen is over 100 KB), so a small one means the app
# was still starting on this slower machine: wait and take it again, up to four times.
shot() {
  local file=$1
  shift
  xcrun simctl launch --terminate-running-process "$udid" "$bundle" "$@" > /dev/null
  sleep 6
  local tries=0
  while :; do
    xcrun simctl io "$udid" screenshot "$out/$file" > /dev/null 2>&1
    if [ "$(stat -f %z "$out/$file")" -ge 90000 ] || [ "$tries" -ge 4 ]; then
      break
    fi
    tries=$((tries + 1))
    echo "retake $file: still on the launch screen"
    sleep 4
  done
  echo "shot $file"
}

# snap <file>: the screen as it is now, without opening the app again.
snap() {
  xcrun simctl io "$udid" screenshot "$out/$1" > /dev/null 2>&1
  echo "shot $1"
}

xcrun simctl ui "$udid" appearance dark
xcrun simctl ui "$udid" content_size large
for route in $routes; do
  shot "dark-$route.png" -screen "$route" -library sample
done
shot fonts.png -screen fonts -library sample
for face in $faces; do
  for route in home album nowplaying; do
    shot "font-$face-$route.png" -screen "$route" -heading "$face" -library sample
  done
done
xcrun simctl ui "$udid" content_size extra-extra-extra-large
shot dark-home-xxxl.png -screen home -library sample
xcrun simctl ui "$udid" content_size large

xcrun simctl ui "$udid" appearance light
for route in home nowplaying; do
  shot "light-$route.png" -screen "$route" -library sample
done

# The moment it opens, still in light appearance: the launch screen must not be white.
xcrun simctl terminate "$udid" "$bundle" || true
xcrun simctl launch "$udid" "$bundle" > /dev/null
sleep 0.3
xcrun simctl io "$udid" screenshot "$out/light-launch.png" > /dev/null 2>&1
echo "shot light-launch.png"
xcrun simctl ui "$udid" appearance dark

# Pairing, as a person does it, with a stand-in for String on the PC on this machine's loopback (the simulator shares
# it). A fresh install first: no library, no pairing (the Keychain outlives an uninstall, so it's reset too).
port=47533
python3 "$here/fake-hub.py" "$here/../StringTests/Fixtures/snapshot-v1.json" "$port" > "$out/../fake-hub.log" 2>&1 &
hub=$!
trap 'kill "$hub" 2> /dev/null || true' EXIT
for _ in $(seq 1 150); do
  grep -q "listening on" "$out/../fake-hub.log" 2> /dev/null && break
  sleep 0.2
done
grep -q "listening on" "$out/../fake-hub.log" || { echo "the fake hub didn't start"; cat "$out/../fake-hub.log"; exit 1; }
xcrun simctl uninstall "$udid" "$bundle"
xcrun simctl keychain "$udid" reset
xcrun simctl install "$udid" "$app"
shot hub-empty-home.png
shot hub-pair.png -screen pair
# What the iPhone's Camera does with String's QR code: opens its link in the app, which pairs and fetches.
xcrun simctl openurl "$udid" "string-phone://pair?h=127.0.0.1&p=$port&c=ABCD2345"
sleep 6
snap hub-paired-home.png
shot hub-paired-library.png -screen albums
shot hub-settings.png -screen settings
grep -q "POST /v1/pair" "$out/../fake-hub.log" || { echo "the phone never asked to pair"; cat "$out/../fake-hub.log"; exit 1; }
grep -q '"GET /v1/snapshot HTTP/1.1" 304' "$out/../fake-hub.log" || { echo "the phone never got a 304"; cat "$out/../fake-hub.log"; exit 1; }
# String closed: the phone keeps its copy and says so.
kill "$hub"
wait "$hub" 2> /dev/null || true
shot hub-away-home.png
