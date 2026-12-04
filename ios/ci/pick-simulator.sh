#!/usr/bin/env bash
# Prints the UDID of the simulator to test and photograph on: an "iPhone 17" on the newest iOS 26+ runtime that has
# one (the person's own phone), else any iPhone there. Its name goes to stderr, for the log.
set -euo pipefail

devices=$(xcrun simctl list devices available -j)

# pick <name>: "<udid> <name>" of the first match on the newest runtime, iOS 26 or newer; an empty name takes any
# iPhone.
pick() {
  jq -r --arg want "$1" '
    [ .devices | to_entries[]
      | select(.key | test("SimRuntime\\.iOS-[0-9]"))
      | { v: (.key | capture("iOS-(?<v>[0-9-]+)$").v | split("-") | map(tonumber)), devices: .value } ]
    | map(select(.v[0] >= 26))
    | sort_by(.v) | reverse
    | map(.devices[] | select(if $want == "" then (.name | startswith("iPhone")) else .name == $want end)
          | "\(.udid) \(.name)")
    | first // empty' <<< "$devices"
}

line=$(pick "iPhone 17")
if [ -z "$line" ]; then
  line=$(pick "")
fi
if [ -z "$line" ]; then
  echo "no iPhone simulator on iOS 26 or newer" >&2
  exit 1
fi
echo "simulator: ${line#* }" >&2
echo "${line%% *}"
