#!/bin/bash
# Build on Apple Silicon. The desktop binary binds to the signed TUN helper.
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
[[ -z "${VERGE_BIN:-}" ]] || fail "Unset VERGE_BIN. The Mac client must be built against its signed helper."
target=${CARGO_TARGET_DIR:-"$root/target"}
[[ "$target" == /* ]] || target="$PWD/$target"
release="$target/${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}release"
version=$(/usr/bin/awk -F '"' '/^version[[:space:]]*=/ { print $2; exit }' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected a numeric x.y.z package version."

mkdir -p "$out"
stage=$(mktemp -d "$out/.verge-slint.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/$name"
macos="$app/Contents/MacOS"
resources="$app/Contents/Resources"
mkdir -p "$macos" "$resources"
python3 "$root/extension/package.py" --bundle "$resources/extensions"

# Sign only the staged copy. Cargo's output must stay intact for future builds.
unset VERGE_TUN_HELPER_SHA256
(cd "$root" && CARGO_TARGET_DIR="$target" cargo build --release --locked --bin verge-tun)
require_arm64 "$release/verge-tun"
helper="$macos/verge-tun"
/usr/bin/install -m 755 "$release/verge-tun" "$helper"
/usr/bin/codesign --force --sign - --timestamp=none --identifier io.vergeslint.desktop.tun "$helper"
/usr/bin/codesign --verify --strict "$helper"
helper_digest() {
    /usr/bin/shasum -a 256 < "$helper" | /usr/bin/awk '{print $1}'
}
digest=$(helper_digest)
[[ "$digest" =~ ^[0-9a-f]{64}$ ]] || fail "Invalid helper digest."
(cd "$root" && CARGO_TARGET_DIR="$target" VERGE_TUN_HELPER_SHA256="$digest" \
    cargo build --release --locked --bin verge-slint)
require_arm64 "$release/verge-slint"
/usr/bin/install -m 755 "$release/verge-slint" "$macos/verge-slint"
/usr/bin/install -m 755 "$core" "$macos/verge-mihomo"
/usr/bin/install -m 644 "$root/assets/icon.icns" "$resources/icon.icns"
/usr/bin/install -m 644 "$root/LICENSE" "$resources/LICENSE"
mkdir -p "$resources/examples"
/usr/bin/install -m 644 "$root/examples/local.yaml" "$resources/examples/local.yaml"
if [[ -f "$root/README.md" ]]; then
    /usr/bin/install -m 644 "$root/README.md" "$resources/README.md"
    /usr/bin/install -m 644 "$root/README.zh-CN.md" "$resources/README.zh-CN.md"
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>io.vergeslint.desktop</string>
    <key>CFBundleName</key><string>$product</string>
    <key>CFBundleDisplayName</key><string>$product</string>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>zh-Hans</string></array>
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
[[ "$(helper_digest)" == "$digest" ]] || fail "The signed helper changed after the client build."
LC_ALL=C /usr/bin/grep -aFq "$digest" "$macos/verge-slint" || fail "Missing embedded helper digest."
mv "$app" "$destination"
printf '%s\n' "$destination"
