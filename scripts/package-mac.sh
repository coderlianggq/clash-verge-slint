#!/bin/bash
# Build on Apple Silicon, or set VERGE_BIN to package a prebuilt arm64 executable.
# VERGE_MIHOMO must point to a local, uncompressed arm64 Mihomo executable.
set -euo pipefail

fail() { printf 'Packaging failed: %s\n' "$*" >&2; exit 1; }
[[ $(uname -s) == Darwin ]] || fail "Run this script on macOS."
root=$(cd "$(dirname "$0")/.." && pwd -P)
out=${OUT_DIR:-"$root/dist"}
[[ "$out" == /* ]] || out="$PWD/$out"
product='Clash Verge Slint'
name="$product.app"
destination="$out/$name"
[[ ! -e "$destination" && ! -L "$destination" ]] || fail "$destination exists. Choose another OUT_DIR."

require_arm64() {
    [[ -f "$1" ]] || fail "Missing executable: $1"
    /usr/bin/lipo "$1" -verify_arch arm64 || fail "Expected a macOS arm64 executable: $1"
}

core=${VERGE_MIHOMO:-}
[[ -n "$core" ]] || fail "Set VERGE_MIHOMO to a local Mihomo executable."
[[ "$core" == /* ]] || core="$PWD/$core"
require_arm64 "$core"
binary=${VERGE_BIN:-}
if [[ -z "$binary" ]]; then
    target=${CARGO_TARGET_DIR:-"$root/target"}
    [[ "$target" == /* ]] || target="$PWD/$target"
    (cd "$root" && CARGO_TARGET_DIR="$target" cargo build --release --locked)
    binary="$target/${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}release/verge-slint"
fi
[[ "$binary" == /* ]] || binary="$PWD/$binary"
require_arm64 "$binary"
version=$(/usr/bin/awk -F '"' '/^version[[:space:]]*=/ { print $2; exit }' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected a numeric x.y.z package version."

mkdir -p "$out"
stage=$(mktemp -d "$out/.verge-slint.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/$name"
macos="$app/Contents/MacOS"
resources="$app/Contents/Resources"
mkdir -p "$macos" "$resources"
/usr/bin/install -m 755 "$binary" "$macos/verge-slint"
/usr/bin/install -m 755 "$core" "$macos/verge-mihomo"
/usr/bin/install -m 644 "$root/assets/icon.icns" "$resources/icon.icns"
/usr/bin/install -m 644 "$root/LICENSE" "$resources/LICENSE"
mkdir -p "$resources/examples"
/usr/bin/install -m 644 "$root/examples/local.yaml" "$resources/examples/local.yaml"
if [[ -f "$root/README.md" ]]; then
    /usr/bin/install -m 644 "$root/README.md" "$resources/README.md"
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>io.vergeslint.desktop</string>
    <key>CFBundleName</key><string>$product</string>
    <key>CFBundleDisplayName</key><string>$product</string>
    <key>CFBundleExecutable</key><string>verge-slint</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleIconFile</key><string>icon.icns</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
/usr/bin/plutil -lint "$app/Contents/Info.plist"
# Sign nested code first. Ad-hoc signatures are for local use only.
/usr/bin/codesign --force --sign - --timestamp=none --identifier io.vergeslint.desktop.mihomo "$macos/verge-mihomo"
/usr/bin/codesign --force --sign - --timestamp=none "$app"
/usr/bin/codesign --verify --deep --strict --verbose=2 "$app"
mv "$app" "$destination"
printf '%s\n' "$destination"
