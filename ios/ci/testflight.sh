#!/usr/bin/env bash
# testflight.sh: archives String for iPhone for real iPhones and, with SHIP=true, has Apple sign it and uploads it to
# TestFlight. Run by .github/workflows/testflight.yml from the repository root, after build-decoder.sh.
#
# The repository is public, so this log is too, and the signing certificate carries the membership holder's legal
# name. So: no `set -x`, nothing here prints a secret, and every Apple tool runs under quiet.py, which keeps the
# tool's output on the build machine and shows only a done line or blanked error lines. Nothing is kept as an
# artifact.
#
# Environment: SHIP (true or false), BUILD_NUMBER, RUNNER_TEMP, and with SHIP=true the secrets ASC_KEY (the API
# key file's text), ASC_KEY_ID, ASC_ISSUER_ID, APPLE_TEAM_ID, STRING_BUNDLE_ID and SIGNER_NAME. SIGNER_NAME is the
# name on the signing certificate, needed only to blank it out: in an individual membership Xcode's errors can name
# the team, which is that name, with nothing in front of it that a pattern could catch.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
temp=${RUNNER_TEMP:?}
ship=${SHIP:-false}
build=${BUILD_NUMBER:?}

if [ "$ship" = true ]; then
  missing=()
  for name in ASC_KEY ASC_KEY_ID ASC_ISSUER_ID APPLE_TEAM_ID STRING_BUNDLE_ID SIGNER_NAME; do
    value=${!name:-}
    [ -n "${value//[[:space:]]/}" ] || missing+=("$name")
  done
  if [ ${#missing[@]} -gt 0 ]; then
    echo "Missing secrets: ${missing[*]}"
    exit 1
  fi
  # GitHub already hides secrets' values; these two are hidden again in case a tool prints them changed.
  echo "::add-mask::$APPLE_TEAM_ID"
  echo "::add-mask::$STRING_BUNDLE_ID"
  bundle=$STRING_BUNDLE_ID
  team=$APPLE_TEAM_ID
else
  # The dry run (a push): no secrets, the development bundle id.
  bundle=app.string.phone.dev
  team=
fi

# The build's own settings, on this machine only (Local.xcconfig is never committed). The team goes only into the
# export options: the archive isn't signed.
cat > ios/Config/Local.xcconfig << EOF
STRING_BUNDLE_ID = $bundle
CURRENT_PROJECT_VERSION = $build
STRING_BUILD_DATE = $(date -u +%Y-%m-%dT%H:%M:%SZ)
EOF
(cd ios && xcodegen generate --quiet)

archive="$temp/String.xcarchive"
# Built without signing: the export below has Apple sign it, so no certificate is made on this machine.
python3 "$here/quiet.py" --log "$temp/archive.log" --done "Archived build $build" -- \
  xcodebuild archive -project ios/StringPhone.xcodeproj -scheme StringPhone -configuration Release \
  -destination generic/platform=iOS -archivePath "$archive" CODE_SIGNING_ALLOWED=NO
python3 "$here/check-privacy.py" "$archive/Products/Applications/StringPhone.app"

if [ "$ship" != true ]; then
  echo "Dry run: nothing signed or uploaded."
  exit 0
fi

# The API key, readable by this user only, and gone when this script ends, however it ends.
keys="$temp/key"
trap 'rm -rf "$keys"' EXIT
mkdir -p "$keys"
chmod 700 "$keys"
key="$keys/AuthKey_$ASC_KEY_ID.p8"
(umask 077 && printf '%s\n' "$ASC_KEY" > "$key")

# Signed by Apple with the team's cloud-managed distribution certificate, then uploaded for internal testers only.
options="$temp/ExportOptions.plist"
plutil -create xml1 "$options"
plutil -insert method -string app-store-connect "$options"
plutil -insert destination -string upload "$options"
plutil -insert signingStyle -string automatic "$options"
plutil -insert teamID -string "$team" "$options"
plutil -insert manageAppVersionAndBuildNumber -bool NO "$options"
plutil -insert uploadSymbols -bool YES "$options"
plutil -insert testFlightInternalTestingOnly -bool YES "$options"
python3 "$here/quiet.py" --log "$temp/export.log" \
  --done "Uploaded build $build to TestFlight. Apple processes it next; TestFlight offers it within the hour." -- \
  xcodebuild -exportArchive -archivePath "$archive" -exportOptionsPlist "$options" -exportPath "$temp/export" \
  -allowProvisioningUpdates -authenticationKeyPath "$key" -authenticationKeyID "$ASC_KEY_ID" \
  -authenticationKeyIssuerID "$ASC_ISSUER_ID"
