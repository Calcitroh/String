#!/usr/bin/env bash
# screenshots.sh <app> <out-dir> <udid>: every screen in dark appearance, Home and Now Playing in light appearance,
# Home at the largest text size, and the launch screen caught in light appearance, all on the made-up library; then pairing with a stand-in for String on the PC (fake-hub.py) from a
# fresh install, the library it sends, changes made on the phone, and the phone with String gone. Every picture must be
# dark (check-dark.py runs on them next).
set -euo pipefail
app=$1
out=$2
udid=$3
routes="home albums artists songs liked playlist album nowplaying queue search settings pair addtoplaylist newplaylist stats week"

here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"
bundle=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")

# shot <file> <launch arguments...>: opens the app fresh and saves the screen once it has drawn. A picture of the
# black launch screen is small (about 70 KB, where every drawn screen is over 100 KB), so a small one means the app
# was still starting on this slower machine: wait and take it again, up to four times. With `seen` (a pattern) and
# `in_log` (a file) set, it first waits up to a minute for the app to have done that much: the next shot restarts the
# app, and would cut off a request still on its way.
shot() {
  local file=$1
  shift
  xcrun simctl launch --terminate-running-process "$udid" "$bundle" "$@" > /dev/null
  if [ -n "${seen:-}" ]; then
    for _ in $(seq 1 300); do
      grep -q "$seen" "$in_log" 2> /dev/null && break
      sleep 0.2
    done
  fi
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

xcrun simctl ui "$udid" appearance dark
xcrun simctl ui "$udid" content_size large
# The keyboard's one-time tip ("Speed up your typing...") would cover the New playlist prompt.
keyboard=com.apple.keyboard.preferences
xcrun simctl spawn "$udid" defaults write "$keyboard" DidShowContinuousPathIntroduction -bool true || true
for route in $routes; do
  shot "dark-$route.png" -screen "$route" -library sample
done
# A TestFlight build 80 days old: Home warns that it stops working soon.
shot dark-home-expiring.png -screen home -library sample -build-date "$(date -u -v-80d +%Y-%m-%d)"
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
# A real phone reaches String and Navidrome at the PC's Tailscale address (100.64.0.0/10). App Transport Security let
# 127.0.0.1 through but stopped such an address on a real iPhone, so the stand-ins listen on one, added to loopback.
tailnet=100.101.102.103
sudo ifconfig lo0 alias "$tailnet" up
port=47533
python3 "$here/fake-hub.py" "$here/../StringTests/Fixtures/snapshot-v1.json" "$port" --host "$tailnet" \
  > "$out/../fake-hub.log" 2>&1 &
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
# What the iPhone's Camera does with String's QR code: opens its link in the app, which pairs and fetches. Handed
# over at launch: iOS asks "Open in String?" before it passes a link from simctl openurl, and no script can answer.
seen="GET /v1/snapshot" in_log="$out/../fake-hub.log" \
  shot hub-paired-home.png -open "string-phone://pair?h=$tailnet&p=$port&c=ABCD2345"
shot hub-paired-library.png -screen albums
seen='"POST /v1/lyrics HTTP/1.1" 200' in_log="$out/../fake-hub.log" shot hub-lyrics.png -screen lyrics
grep -q '"POST /v1/lyrics HTTP/1.1" 200' "$out/../fake-hub.log" || { echo "the phone never received lyrics"; exit 1; }
shot hub-settings.png -screen settings
grep -q "POST /v1/pair" "$out/../fake-hub.log" || { echo "the phone never asked to pair"; cat "$out/../fake-hub.log"; exit 1; }
grep -q '"GET /v1/snapshot HTTP/1.1" 304' "$out/../fake-hub.log" || { echo "the phone never got a 304"; cat "$out/../fake-hub.log"; exit 1; }
# The songs come over from a stand-in for Navidrome (two made-up tones for the two songs it has), with the login
# handed over at launch as Settings would keep it. Settings then counts them on the phone.
nd_port=47534
python3 "$here/fake-navidrome.py" "$here/../StringTests/Fixtures/tones" "$nd_port" "$tailnet" \
  > "$out/../fake-navidrome.log" 2>&1 &
navidrome=$!
trap 'kill "$hub" "$navidrome" 2> /dev/null || true' EXIT
for _ in $(seq 1 150); do
  grep -q "listening on" "$out/../fake-navidrome.log" 2> /dev/null && break
  sleep 0.2
done
grep -q "listening on" "$out/../fake-navidrome.log" || { echo "the fake Navidrome didn't start"; cat "$out/../fake-navidrome.log"; exit 1; }
shot hub-songs-home.png -navidrome "$tailnet:$nd_port" listener made-up-password
for _ in $(seq 1 100); do
  [ "$(grep -c 'GET /rest/download' "$out/../fake-navidrome.log")" -ge 2 ] && break
  sleep 0.2
done
for id in nd0001 nd0007; do
  grep -q "GET /rest/download?.*id=$id" "$out/../fake-navidrome.log" || { echo "the phone never fetched $id"; cat "$out/../fake-navidrome.log"; exit 1; }
done
sleep 2
shot hub-songs-settings.png -screen settings
# Each profile keeps its songs in a folder of its own (songs/profiles/<profile>/songs.json).
kept="$(xcrun simctl get_app_container "$udid" "$bundle" data)/Library/Application Support/String/songs"
python3 -c '
import json, pathlib, sys
counts = [len(json.load(open(p))) for p in pathlib.Path(sys.argv[1]).rglob("songs.json")]
n = max(counts, default=0)
print(f"{n} songs kept on the phone")
sys.exit(n != 2)' "$kept" || { echo "the phone didn't keep both songs"; find "$kept" -name songs.json -exec cat {} \; 2> /dev/null; exit 1; }
kill "$navidrome"
wait "$navidrome" 2> /dev/null || true
# Playing from the songs on the phone: the first songs in the library aren't on it, so they're skipped with a note;
# then the mini player, and Now Playing.
shot hub-playing-home.png -play
shot hub-playing-now.png -play -screen nowplaying
# Changes made on the phone: a like and a new playlist with two songs. The stand-in starts again as a String whose
# switch for them is off, so they stay on the phone and show (Liked has the new like first); it notes what came in.
kill "$hub"
wait "$hub" 2> /dev/null || true
changes="$out/../hub-changes.jsonl"
python3 "$here/fake-hub.py" "$here/../StringTests/Fixtures/snapshot-v1.json" "$port" --host "$tailnet" \
  --hold-changes --changes "$changes" > "$out/../fake-hub-held.log" 2>&1 &
hub=$!
trap 'kill "$hub" 2> /dev/null || true' EXIT
for _ in $(seq 1 150); do
  grep -q "listening on" "$out/../fake-hub-held.log" 2> /dev/null && break
  sleep 0.2
done
grep -q "listening on" "$out/../fake-hub-held.log" || {
  echo "the fake hub didn't start again"
  cat "$out/../fake-hub-held.log"
  exit 1
}
shot hub-changes-liked.png -try-changes -screen liked
shot hub-changes-playlist.png -screen playlist -playlist "Road trip"
python3 - "$changes" << 'EOF' || { echo "the phone didn't send its changes"; cat "$changes" 2> /dev/null; exit 1; }
import json
import sys

kinds = {}
for line in open(sys.argv[1], encoding="utf-8"):
    for change in json.loads(line)["changes"]:
        kinds[change["seq"]] = change["kind"]
sent = sorted(kinds.values())
print("changes the phone sent:", ", ".join(sent))
sys.exit(not ("like" in sent and "newPlaylist" in sent and sent.count("add") >= 2))
EOF
# String closed: the phone keeps its copy, and the changes for String, and says so.
kill "$hub"
wait "$hub" 2> /dev/null || true
shot hub-away-home.png
shot hub-away-lyrics.png -screen lyrics
