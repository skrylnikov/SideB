#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target
work=$(mktemp -d "$PWD/target/sparkle.XXXXXX")
trap 'rm -rf "$work"' EXIT
archive=target/Sparkle-2.11.1.tar.xz
if [[ ! -f $archive ]]; then
  curl -fsSL --retry 3 "https://github.com/sparkle-project/Sparkle/releases/download/2.11.1/${archive##*/}" -o "$work/archive"
  mv "$work/archive" "$archive"
fi
echo "d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98  $archive" | shasum -a 256 -c -
tools=${1:-"$work/tools"}
mkdir "$tools"
tar xf "$archive" -C "$tools"

cargo build --release --locked --example sparkle_smoke
app="$work/Smoke.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Frameworks"
ditto "$tools/Sparkle.framework" "$contents/Frameworks/Sparkle.framework"
cp target/release/libSideBAudio.dylib "$contents/Frameworks/"
cp target/release/examples/sparkle_smoke "$contents/MacOS/Smoke"
plist="$contents/Info.plist"
cp Info.plist "$plist"
plutil -replace CFBundleExecutable -string Smoke "$plist"
plutil -replace CFBundleIdentifier -string dev.dskr.sideb.sparkle-smoke "$plist"
plutil -insert SUFeedURL -string https://example.invalid/appcast.xml "$plist"
plutil -insert SUPublicEDKey -string AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= "$plist"
plutil -insert SUEnableAutomaticChecks -bool NO "$plist"
plutil -insert SURequireSignedFeed -bool YES "$plist"
plutil -insert SURequireFeedBundleIdentifier -bool YES "$plist"
plutil -insert SUVerifyUpdateBeforeExtraction -bool YES "$plist"
codesign --force --sign - "$app"
"$contents/MacOS/Smoke"
