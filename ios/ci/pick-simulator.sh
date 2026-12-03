#!/usr/bin/env bash
# Prints the UDID of an available iPhone simulator on the newest iOS runtime, 26 or newer. It names no model, so it
# works with whatever simulators the build machine's image has.
set -euo pipefail

udid=$(xcrun simctl list devices available -j | jq -r '
  [ .devices | to_entries[]
    | select(.key | test("SimRuntime\\.iOS-[0-9]"))
    | { v: (.key | capture("iOS-(?<v>[0-9-]+)$").v | split("-") | map(tonumber)), devices: .value } ]
  | map(select(.v[0] >= 26))
  | sort_by(.v) | reverse
  | map(.devices[] | select(.name | startswith("iPhone")) | .udid)
  | first // empty')

if [ -z "$udid" ]; then
  echo "no iPhone simulator on iOS 26 or newer" >&2
  exit 1
fi
echo "$udid"
