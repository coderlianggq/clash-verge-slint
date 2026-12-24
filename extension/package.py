"""Build reproducible, self-contained browser companion packages (stdlib only)."""
import argparse
import json
from pathlib import Path
import re
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
VERSION = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
FILES = ("worker.js", "popup.js", "popup.css", "popup.html")
TARGETS = ("Chromium", "Firefox")


def manifest(firefox):
    config = {
        "manifest_version": 3,
        "name": "Clash Verge Slint · Time Zone",
        "version": VERSION,
        "description": "__MSG_description__",
        "default_locale": "en",
        "icons": {"32": "32x32.png", "128": "128x128.png"},
        "action": {"default_popup": "popup.html", "default_title": "Clash Verge Slint"},
        "incognito": "not_allowed",
        "permissions": ["tabs", "webNavigation", "storage", "alarms"],
        "host_permissions": ["http://127.0.0.1/*"],
    }
    if firefox:
        config["permissions"].append("scripting")
        config["host_permissions"].extend(["https://*/*", "http://*/*"])
        config["background"] = {"scripts": ["firefox.js", "worker.js"]}
        config["browser_specific_settings"] = {"gecko": {
            "id": "timezone@clash-verge-slint.local",
            "strict_min_version": "140.0",
            "data_collection_permissions": {"required": ["browsingActivity"]},
        }}
    else:
        config["minimum_chrome_version"] = "125"
        config["permissions"].append("debugger")
        config["background"] = {"service_worker": "chromium.js"}
    return config


def encode(obj):
    return (json.dumps(obj, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def contents(platform):
    firefox = platform == "Firefox"
    items = {name: (HERE / name).read_bytes() for name in FILES + (platform.lower() + ".js",)}
    items["manifest.json"] = encode(manifest(firefox))
    for size in (32, 128):
        name = f"{size}x{size}.png"
        items[name] = (ROOT / "assets" / name).read_bytes()
    for locale, message in [
        ("en", "Use the main page's proxy exit for " +
         ("default date formatting in Firefox." if firefox else "time zone emulation in Chromium.")),
        ("zh_CN", "根据主页面的实际代理出口" +
         ("调整 Firefox 网页的日期显示。" if firefox else "调整 Chromium 标签页时区。")),
    ]:
        items[f"_locales/{locale}/messages.json"] = encode({"description": {"message": message}})
    return items


def archive_path(out, platform):
    return out / f"Clash-Verge-Slint-{VERSION}-{platform}.zip"


def verify_zip(archive, items):
    with ZipFile(archive) as z:
        if sorted(z.namelist()) != sorted(items):
            raise ValueError(f"Unexpected archive contents: {archive}")
        for name, data in items.items():
            if z.read(name) != data:
                raise ValueError(f"Incorrect file in {archive}: {name}")


def pack(out, platform):
    out.mkdir(parents=True, exist_ok=True)
    archive = archive_path(out, platform)
    items = contents(platform)
    with ZipFile(archive, "w") as z:
        for name, data in sorted(items.items()):
            z.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
    verify_zip(archive, items)
    print(archive)


def bundle(root):
    # Only create a new staging tree. Never merge into a browser's live files.
    root.mkdir(parents=True, exist_ok=False)
    for platform in TARGETS:
        for name, data in contents(platform).items():
            path = root / platform / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)


def verify_bundle(root, out):
    # The release ZIPs come from a separate job. Compare both the ZIPs and the
    # files extracted from each finished desktop installer to the same source.
    expected = {}
    for platform in TARGETS:
        items = contents(platform)
        verify_zip(archive_path(out, platform), items)
        expected.update({f"{platform}/{name}": data for name, data in items.items()})
    actual = set()
    for path in root.rglob("*"):
        if path.is_symlink():
            raise ValueError(f"Unexpected symlink in extension bundle: {path}")
        if path.is_file():
            actual.add(path.relative_to(root).as_posix())
    if actual != expected.keys():
        raise ValueError(f"Missing or extra files in {root}: {sorted(actual ^ expected.keys())}")
    for name, data in expected.items():
        if (root / name).read_bytes() != data:
            raise ValueError(f"Incorrect bundled file: {root / name}")
    print(f"Verified {len(expected)} bundled extension files in {root}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "dist", help="Release ZIP directory")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--bundle", type=Path, help="Stage both unpacked extensions in a new directory")
    mode.add_argument("--verify-bundle", type=Path, help="Check installed extensions against the release ZIPs")
    args = parser.parse_args()
    if args.bundle:
        bundle(args.bundle)
    elif args.verify_bundle:
        verify_bundle(args.verify_bundle, args.out)
    else:
        for target in TARGETS:
            pack(args.out, target)
