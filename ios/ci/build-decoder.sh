#!/usr/bin/env bash
# build-decoder.sh: builds String's decoder (native/string-phone-audio) for iPhones and both kinds of simulator, and
# puts it together as ios/build/StringPhoneAudio.xcframework for the app to link. Run on the build machine only; the
# framework is never committed.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
# native/rust-toolchain.toml names String's Windows toolchain; here the Mac's own stable one builds.
export RUSTUP_TOOLCHAIN=stable
targets="aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios"
rustup target add $targets
cd "$root/native"
for target in $targets; do
  cargo build --release -p string-phone-audio --target "$target"
done
out="$root/ios/build"
mkdir -p "$out/decoder-sim"
lipo -create \
  target/aarch64-apple-ios-sim/release/libstring_phone_audio.a \
  target/x86_64-apple-ios/release/libstring_phone_audio.a \
  -output "$out/decoder-sim/libstring_phone_audio.a"
headers="$root/native/string-phone-audio/include"
rm -rf "$out/StringPhoneAudio.xcframework"
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libstring_phone_audio.a -headers "$headers" \
  -library "$out/decoder-sim/libstring_phone_audio.a" -headers "$headers" \
  -output "$out/StringPhoneAudio.xcframework"
