#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export GH_REPO=skrylnikov/SideB
commit=$(git rev-parse HEAD)
version=$(plutil -extract CFBundleShortVersionString raw Info.plist)
build=$(plutil -extract CFBundleVersion raw Info.plist)
tag="desktop-v$version"
name="SideB-$version-macos-arm64"
base="https://github.com/$GH_REPO/releases/download"
[[ -z $(git status --porcelain) && $(gh api "repos/$GH_REPO/commits/main" --jq .sha) == "$commit" ]] ||
  { echo "Publish from a clean checkout of GitHub main" >&2; exit 1; }
[[ $(gh run list --workflow ci.yml --commit "$commit" --branch main --limit 1 --json conclusion --jq '.[0].conclusion') == success ]] ||
  { echo "Wait for green CI on $commit" >&2; exit 1; }
cd "target/dist/$name"
shasum -a 256 -c "$commit.checks"
shasum -a 256 -c "$name.sha256"
xcrun stapler validate "$name.dmg"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
download() {
  curl -fsSL --retry 5 --retry-all-errors "$base/$1/$2" -o "$work/$2"
  cmp "$2" "$work/$2"
}
tags=$(gh api --paginate "repos/$GH_REPO/releases" --jq '.[].tag_name')
if grep -Fxq desktop-updates <<< "$tags"; then
  curl -fsSL "$base/desktop-updates/appcast.xml" -o "$work/previous.xml"
  previous=$(xmllint --xpath 'string(/rss/channel/item/*[local-name()="version"])' "$work/previous.xml")
  [[ $previous =~ ^[0-9]+$ && $build -gt $previous ]] ||
    { echo "Increase CFBundleVersion above $previous" >&2; exit 1; }
fi
minimum=$(xmllint --xpath 'string(/rss/channel/item/*[local-name()="minimumSystemVersion"])' appcast.xml)
[[ -n $minimum ]]
if ! grep -Fxq "$tag" <<< "$tags"; then
  gh release create "$tag" --target "$commit" --latest --title "SideB Desktop $version" \
    --notes "Apple Silicon · macOS $minimum+. Откройте DMG и перенесите SideB в Программы. Дальше проверяйте обновления через меню SideB." \
    "$name.zip" "$name.dmg" "$name.sha256"
fi
[[ $(gh api "repos/$GH_REPO/commits/$tag" --jq .sha) == "$commit" ]]
for file in "$name.zip" "$name.dmg" "$name.sha256"; do download "$tag" "$file"; done
if grep -Fxq desktop-updates <<< "$tags"; then
  gh release upload desktop-updates appcast.xml --clobber
else
  gh release create desktop-updates --target "$commit" --latest=false --title 'Desktop updates' \
    --notes 'Sparkle feed for SideB Desktop' appcast.xml
fi
download desktop-updates appcast.xml
