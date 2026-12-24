"""Build reproducible, self-contained browser companion packages (stdlib only)."""
import argparse
import json
from pathlib import Path
import re
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
VERSION = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (ROOT / "Cargo.toml").read_text(), re.M)[1]
FILES = ("worker.js", "popup.js", "popup.css", "popup.html")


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


def pack(out, platform):
    out.mkdir(parents=True, exist_ok=True)
    archive = out / f"Clash-Verge-Slint-{VERSION}-{platform}.zip"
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
    with ZipFile(archive, "w") as z:
        for name, data in sorted(items.items()):
            z.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
    with ZipFile(archive) as z:
        assert z.testzip() is None
        assert set(z.namelist()) == set(items)
        assert all(z.read(k) == v for k, v in items.items())
    print(archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    for target in ("Chromium", "Firefox"):
        pack(args.out, target)
