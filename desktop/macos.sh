#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
(cd .. && cargo build --locked)
cargo build --locked
stage=$(mktemp -d target/package.XXXXXX)
app="$stage/SideB.app"
icons=target/SideB.iconset
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
cp target/debug/sideb-desktop "$app/Contents/MacOS/SideB"
mkdir -p "$app/Contents/Frameworks"
cp target/debug/libSideBAudio.dylib "$app/Contents/Frameworks/"
codesign --force --sign - "$app/Contents/Frameworks/libSideBAudio.dylib"
cp ../ios/SideB/OpusLicenses.txt "$app/Contents/Resources/"
../.venv-index/bin/python bundle.py "$app"
cp Info.plist "$app/Contents/"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [[ $scale == 2 ]]; then suffix="@2x"; fi
    sips -Z $((size*scale)) ../ios/SideB/Assets.xcassets/AppIcon.appiconset/SideB.png \
      --out "$icons/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/SideB.icns"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"


if [[ -d target/SideB.app ]]; then
  mv target/SideB.app "$stage/previous.app"
fi
mv "$app" target/SideB.app
codesign --verify --deep --strict target/SideB.app
echo "$PWD/target/SideB.app"
