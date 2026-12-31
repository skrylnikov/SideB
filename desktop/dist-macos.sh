#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
[[ $(uname -m) == arm64 ]]
mkdir -p target/dist
work=$(mktemp -d "$PWD/target/dist-work.XXXXXX")
trap 'rm -rf "$work"' EXIT
export SIDEB_STAGE="$work/image"
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$HOME=/build"
account=dev.dskr.sideb.desktop
version=$(plutil -extract CFBundleShortVersionString raw Info.plist)
name="SideB-$version-macos-arm64"
case ${1:-preview} in
  preview)
    unset SIDEB_IDENTITY
    name="$name-local"
    bash sparkle.sh ;;
  signed)
    : "${SIDEB_NOTARY_PROFILE:?}" "${SIDEB_IDENTITY:?}"
    [[ $SIDEB_IDENTITY == "Developer ID Application: "* ]]
    [[ -z $(git status --porcelain) && -z $(git -C ../../SiftMesh status --porcelain) ]] ||
      { echo "Commit changes in SideB and SiftMesh before signing" >&2; exit 1; }
    revision=$(git rev-parse HEAD)
    [[ $(git -C ../../SiftMesh rev-parse HEAD) == "$(awk '/^  SIFTMESH_REV:/ {print $2}' ../.github/workflows/ci.yml)" ]]
    command -v fpcalc
    export SIDEB_SPARKLE="$work/sparkle"
    bash sparkle.sh "$SIDEB_SPARKLE"
    export SIDEB_PUBLIC_KEY=ZRJvwDYfC2PddovYERVl4YfN1nIZhTu9OQdxNTTo2sY=
    [[ $("$SIDEB_SPARKLE/bin/generate_keys" --account "$account" -p) == "$SIDEB_PUBLIC_KEY" ]] ;;
  *) echo "Use preview or signed" >&2; exit 1 ;;
esac
cargo test --release --locked
(cd .. && cargo build --locked --release --manifest-path ../SiftMesh/Cargo.toml --bin siftmesh-node --bin siftmesh-library)
bash macos.sh release
app="$SIDEB_STAGE/SideB.app"
python3 ../tests/local_core.py "$app"
codesign --verify --deep --strict "$app"
mkdir "$work/out"
cd "$work/out"
notarize() {
  xcrun notarytool submit "$1" --keychain-profile "$SIDEB_NOTARY_PROFILE" --wait
  xcrun stapler staple "$2"
  xcrun stapler validate "$2"
}
if [[ -n ${SIDEB_IDENTITY:-} ]]; then
  ditto -c -k --keepParent "$app" "$work/submit.zip"
  notarize "$work/submit.zip" "$app"
  spctl --assess --type execute "$app"
else
  codesign -dv "$app" 2>&1 | grep 'Signature=adhoc'
  if plutil -extract SUFeedURL raw "$app/Contents/Info.plist" 2>/dev/null; then exit 1; fi
fi
ditto -c -k --keepParent "$app" "$name.zip"
ln -s /Applications "$SIDEB_STAGE/Applications"
hdiutil create -quiet -volname SideB -srcfolder "$SIDEB_STAGE" -format UDZO "$name.dmg"
if [[ -n ${SIDEB_IDENTITY:-} ]]; then
  codesign --timestamp --sign "$SIDEB_IDENTITY" "$name.dmg"
  notarize "$name.dmg" "$name.dmg"
  mkdir "$work/feed"
  cp "$name.zip" "$work/feed/"
  prefix="https://github.com/skrylnikov/SideB/releases/download/desktop-v$version/"
  tools="$SIDEB_SPARKLE/bin"
  "$tools/generate_appcast" --account "$account" --download-url-prefix "$prefix" "$work/feed"
  cp "$work/feed/appcast.xml" .
  "$tools/sign_update" --account "$account" --verify appcast.xml
  xml() { xmllint --xpath "string(/rss/channel/item/$1)" appcast.xml; }
  [[ $(xml 'enclosure/@url') == "$prefix$name.zip" ]]
  [[ $(xml '*[local-name()="version"]') == "$(plutil -extract CFBundleVersion raw "$app/Contents/Info.plist")" ]]
  "$tools/sign_update" --account "$account" --verify "$name.zip" "$(xml 'enclosure/@*[local-name()="edSignature"]')"
fi
hdiutil verify -quiet "$name.dmg"
unzip -tq "$name.zip"
shasum -a 256 "$name.zip" "$name.dmg" > "$name.sha256"
if [[ -n ${SIDEB_IDENTITY:-} ]]; then
  shasum -a 256 appcast.xml "$name.sha256" > "$revision.checks"
fi
dest="../../dist/$name"
mkdir -p "$dest"
mv ./* "$dest/"
ls -lh "$dest"
