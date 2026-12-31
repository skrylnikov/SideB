#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
profile=${1:-debug}
[[ $profile == debug || $profile == release ]]
if [[ -z ${SIDEB_STAGE:-} ]]; then unset SIDEB_IDENTITY; fi
(cd .. && cargo build --locked --profile "${profile/debug/dev}")
cargo build --locked --profile "${profile/debug/dev}"
stage=${SIDEB_STAGE:-$(mktemp -d target/package.XXXXXX)}
app="$stage/SideB.app"
icons=target/SideB.iconset
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
cp target/"$profile"/sideb-desktop "$app/Contents/MacOS/SideB"
mkdir -p "$app/Contents/Frameworks"
cp target/"$profile"/libSideBAudio.dylib "$app/Contents/Frameworks/"
cp ../ios/SideB/OpusLicenses.txt "$app/Contents/Resources/"
plist="$app/Contents/Info.plist"
cp Info.plist "$plist"
version=$(plutil -extract CFBundleShortVersionString raw "$plist")
grep -Fxq "version = \"$version\"" Cargo.toml
../.venv-index/bin/python bundle.py "$app" "$profile"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [[ $scale == 2 ]]; then suffix="@2x"; fi
    sips -Z $((size*scale)) ../ios/SideB/Assets.xcassets/AppIcon.appiconset/SideB.png \
      --out "$icons/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/SideB.icns"
if [[ -n ${SIDEB_IDENTITY:-} ]]; then
  [[ $profile == release && -n ${SIDEB_STAGE:-} ]]
  fw="$app/Contents/Frameworks/Sparkle.framework"
  ditto "$SIDEB_SPARKLE/Sparkle.framework" "$fw"
  cp "$SIDEB_SPARKLE/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE.txt"
  plutil -insert SUPublicEDKey -string "$SIDEB_PUBLIC_KEY" "$plist"
  plutil -insert SUFeedURL -string https://github.com/skrylnikov/SideB/releases/download/desktop-updates/appcast.xml "$plist"
  for key in SUEnableAutomaticChecks SURequireSignedFeed SURequireFeedBundleIdentifier SUVerifyUpdateBeforeExtraction; do
    plutil -insert "$key" -bool YES "$plist"
  done
  plutil -insert SUAllowsAutomaticUpdates -bool NO "$plist"
  base="$fw/Versions/B"
  for item in "$base"/XPCServices/*.xpc "$base/Autoupdate" "$base/Updater.app" "$fw" "$app"; do
    codesign --force --timestamp --options runtime --sign "$SIDEB_IDENTITY" "$item"
  done
else
  codesign --force --sign - "$app"
fi
codesign --verify --deep --strict "$app"
if [[ -n ${SIDEB_STAGE:-} ]]; then exit 0; fi

if [[ -d target/SideB.app ]]; then
  mv target/SideB.app "$stage/previous.app"
fi
mv "$app" target/SideB.app
codesign --verify --deep --strict target/SideB.app
echo "$PWD/target/SideB.app"
