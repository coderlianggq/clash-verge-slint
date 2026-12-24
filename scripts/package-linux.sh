#!/usr/bin/env bash
# Debian/Ubuntu amd64. Requires Python 3, dpkg-dev, binutils and desktop-file-utils.
# No privileged install hooks. The optional TUN helper runs only on request.
set -euo pipefail
export LC_ALL=C
umask 022
fail() { printf 'Packaging failed: %s\n' "$*" >&2; exit 1; }
[[ $(uname -s) == Linux ]] || fail 'Run on Debian or Ubuntu for amd64.'
for tool in python3 dpkg dpkg-deb dpkg-shlibdeps desktop-file-validate readelf; do
    command -v "$tool" >/dev/null || fail "Missing build tool: $tool"
done
[[ $(dpkg --print-architecture) == amd64 ]] || fail 'Expected an amd64 host.'

root=$(cd "$(dirname "$0")/.." && pwd -P)
out=${OUT_DIR:-"$root/dist"}
[[ "$out" == /* ]] || out="$PWD/$out"
pkg=clash-verge-slint
version=$(awk -F '"' '/^version[[:space:]]*=/ { print $2; exit }' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'Expected a numeric x.y.z package version.'
name="Clash-Verge-Slint-$version-linux-amd64.deb"
[[ ! -e "$out/$name" && ! -L "$out/$name" ]] || fail "$out/$name already exists."

core=${VERGE_MIHOMO:-}
[[ -n "$core" ]] || fail 'Set VERGE_MIHOMO to a local, uncompressed Mihomo executable.'
binary=${VERGE_BIN:-}
if [[ -z "$binary" ]]; then
    target=${CARGO_TARGET_DIR:-"$root/target"}
    [[ "$target" == /* ]] || target="$PWD/$target"
    (cd "$root" && CARGO_TARGET_DIR="$target" cargo build --release --locked)
    binary="$target/${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}release/verge-slint"
fi
helper="$(dirname -- "$binary")/verge-tun"
for path in "$binary" "$core" "$helper"; do
    [[ -s "$path" && -f "$path" ]] || fail "Missing executable: $path"
    header=$(readelf -h -- "$path") || fail "Invalid ELF file: $path"
    [[ "$header" == *ELF64* && "$header" == *X86-64* && "$header" =~ Type:[[:space:]]+(EXEC|DYN) ]] \
        || fail "Expected an x86-64 Linux executable: $path"
done

mkdir -p "$out"
stage=$(mktemp -d "$out/.clash-verge-slint.XXXXXX")
trap 'rm -rf "$stage"' EXIT
tree="$stage/root"
lib="$tree/usr/lib/$pkg"
doc="$tree/usr/share/doc/$pkg"
mkdir -p "$tree/DEBIAN" "$tree/usr/bin" "$lib" "$doc/examples" "$stage/debian"
python3 "$root/extension/package.py" --bundle "$lib/extensions"
install -m 0755 "$binary" "$lib/verge-slint"
install -m 0755 "$core" "$lib/verge-mihomo"
# dpkg-deb --root-owner-group records root:root without setuid or file capabilities.
install -m 0755 "$helper" "$lib/verge-tun"
ln -s "../lib/$pkg/verge-slint" "$tree/usr/bin/$pkg"
desktop="$tree/usr/share/applications/$pkg.desktop"
install -Dm 0644 "$root/scripts/$pkg.desktop" "$desktop"
desktop-file-validate "$desktop"
for size in 32 128; do
    dim="${size}x${size}"
    install -Dm 0644 "$root/assets/$dim.png" "$tree/usr/share/icons/hicolor/$dim/apps/$pkg.png"
done
install -m 0644 "$root/examples/local.yaml" "$doc/examples/local.yaml"
install -m 0644 "$root/README.md" "$doc/README.md"
install -m 0644 "$root/README.zh-CN.md" "$doc/README.zh-CN.md"
install -m 0644 "$root/LICENSE" "$doc/LICENSE"
cat >"$doc/copyright" <<'EOF'
Clash Verge Slint
https://github.com/coderlianggq/clash-verge-slint
Based on Clash Verge and Clash Verge Rev, with files by their contributors.
https://github.com/zzzgydi/clash-verge
https://github.com/clash-verge-rev/clash-verge-rev
Bundled Mihomo core by MetaCubeX and contributors.
https://github.com/MetaCubeX/mihomo
See README.md for the upstream sources and LICENSE for the GNU GPL version 3.
EOF

# Scan the actual ELF dependencies, skipping static binaries. D-Bus, portals,
# settings schemas and libraries loaded at runtime need explicit dependencies.
cat >"$stage/debian/control" <<EOF
Source: $pkg
Section: net
Priority: optional
Maintainer: Clash Verge Slint <22140872+coderlianggq@users.noreply.github.com>

Package: $pkg
Architecture: amd64
Description: Mihomo desktop client built with Rust and Slint
EOF
scan=()
for exe in verge-slint verge-mihomo verge-tun; do
    dynamic=$(readelf -d "$lib/$exe")
    if [[ "$dynamic" == *'(NEEDED)'* ]]; then
        scan+=("-eroot/usr/lib/$pkg/$exe")
    fi
done
deps=
if (( ${#scan[@]} )); then
    result=$(cd "$stage" && dpkg-shlibdeps -O "${scan[@]}")
    deps=$(sed -n 's/^shlibs:Depends=//p' <<<"$result")
    [[ -n "$deps" ]] || fail 'No runtime dependencies found for dynamically linked executables.'
fi
runtime='ca-certificates, dbus-user-session | dbus-x11, dconf-gsettings-backend | gsettings-backend, gsettings-desktop-schemas, xdg-desktop-portal, xdg-utils'
runtime+=', iproute2, pkexec | policykit-1'
runtime+=', libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcb1, libxrandr2, libxi6, libxcursor1, libxinerama1, libwayland-client0, libwayland-cursor0'
if [[ "$deps" != *libglib2.0-0* ]]; then
    runtime+=', libglib2.0-0 | libglib2.0-0t64'
fi
cat >"$tree/DEBIAN/control" <<EOF
Package: $pkg
Version: $version
Architecture: amd64
Section: net
Priority: optional
Maintainer: Clash Verge Slint <22140872+coderlianggq@users.noreply.github.com>
Homepage: https://github.com/coderlianggq/clash-verge-slint
Installed-Size: $(du -sk "$tree/usr" | cut -f1)
Depends: ${deps:+$deps, }$runtime
Recommends: fonts-noto-cjk, xdg-desktop-portal-gtk | xdg-desktop-portal-kde | xdg-desktop-portal-gnome, zenity
Description: Mihomo desktop client built with Rust and Slint
 Manage proxy groups, profiles and connections with a native graphical interface.
 Includes a local Mihomo core and a direct-only example profile.
EOF
(cd "$tree" && find usr -type f -print0 | sort -z | xargs -0 md5sum >DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zxz -z5 --build "$tree" "$stage/$name"
[[ $(dpkg-deb -f "$stage/$name" Version) == "$version" ]]
[[ $(dpkg-deb -f "$stage/$name" Architecture) == amd64 ]]
dpkg-deb -x "$stage/$name" "$stage/verify"
cmp "$stage/verify/usr/bin/$pkg" "$binary"
cmp "$stage/verify/usr/lib/$pkg/verge-mihomo" "$core"
cmp "$stage/verify/usr/lib/$pkg/verge-tun" "$helper"
[[ $(stat -c '%a' "$stage/verify/usr/lib/$pkg/verge-tun") == 755 ]]
mv "$stage/$name" "$out/$name"
printf '%s\n' "$out/$name"
