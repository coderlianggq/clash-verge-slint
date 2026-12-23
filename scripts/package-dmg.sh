#!/bin/bash
# macOS, Command Line Tools, dmgbuild 1.6.5. Run package-mac.sh first.
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd -P)
out=${OUT_DIR:-"$scripts/../dist"}
[[ "$out" = /* ]] || out="$PWD/$out"
product='Clash Verge Slint'
app="$out/$product.app"
codesign --verify --deep --strict "$app"
for binary in verge-slint verge-mihomo verge-tun; do
    test -x "$app/Contents/MacOS/$binary"
    lipo "$app/Contents/MacOS/$binary" -verify_arch arm64
done
version=$(/usr/bin/awk -F '"' '/^version[[:space:]]*=/ { print $2; exit }' "$scripts/../Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
plist="$app/Contents/Info.plist"
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")" == "$version" ]] || {
    echo "Bundle version differs from Cargo.toml. Rebuild the app first." >&2
    exit 1
}
name="${product// /-}-$version-macOS-arm64.dmg"
[[ ! -e "$out/$name" ]] || { echo "$name already exists" >&2; exit 1; }
stage=$(mktemp -d "$out/.dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT
swift "$scripts/dmg-layout.swift" "$stage/background.tiff"
dmgbuild --no-hidpi -s "$scripts/dmg-settings.py" -D "app=$app" -D "artwork=$stage/background.tiff" \
    "$product" "$stage/$name"
hdiutil verify "$stage/$name"
mv "$stage/$name" "$out/$name"
printf '%s\n' "$out/$name"
