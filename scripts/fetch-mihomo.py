#!/usr/bin/env python3
"""Fetch the exact upstream release archive and verify its extracted core."""
import argparse
import gzip
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

VERSION = "v1.19.35"
BASE = f"https://github.com/MetaCubeX/mihomo/releases/download/{VERSION}"
# Archive SHA-256, then binary SHA-256. The Windows binary must also match
# src/trusted_core.rs and scripts/setup-windows.nsi before service activation.
TARGETS = {
    "windows-x64": (
        f"mihomo-windows-amd64-compatible-{VERSION}.zip",
        "ef7dd4dfd66a3c0f89325b6a69a946ca0962f5419c2e35df70d64647cde5dc6a",
        "c9fd94ddd922bbf0151d046f3b3db4f4be02da9f8bfc32cf288acde0cd507f27",
    ),
    "macos-arm64": (
        f"mihomo-darwin-arm64-{VERSION}.gz",
        "82964a173f0c8741e22cf361dd9b78da1e8840c02ec0a1af6b5aa849a684aed7",
        "059cdc6ea7b10b4fdbf61be6541160a833a095f53ba1618aec3363a8c37c0f05",
    ),
    "linux-x64": (
        f"mihomo-linux-amd64-compatible-{VERSION}.gz",
        "798912cbd19709af3851cfa774870c60750f6475d78dbf3379b56c68cd81ed6f",
        "ca4825ba317d5c3bdc0822e64216c0f103fa58e4d80e1b2ee38f4e6f073526d4",
    ),
}


def verify(path, expected):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        raise SystemExit(f"SHA-256 mismatch for {path.name}")


def fetch(target, out):
    archive_name, archive_sha, core_sha = TARGETS[target]
    out.mkdir(parents=True, exist_ok=True)
    windows = target == "windows-x64"
    destination = out / ("verge-mihomo.exe" if windows else "verge-mihomo")
    if destination.exists():
        verify(destination, core_sha)
        return destination

    with tempfile.TemporaryDirectory(dir=out) as stage:
        archive = Path(stage) / archive_name
        subprocess.run([
            "curl", "--fail", "--location", "--silent", "--show-error",
            "--proto", "=https", "--proto-redir", "=https", "--retry", "4",
            "--connect-timeout", "20", "--max-time", "240",
            "--output", str(archive), f"{BASE}/{archive_name}",
        ], check=True)
        verify(archive, archive_sha)
        core = Path(stage) / destination.name
        with core.open("xb") as output:
            if windows:
                with zipfile.ZipFile(archive) as bundle:
                    with bundle.open("mihomo-windows-amd64-compatible.exe") as source:
                        shutil.copyfileobj(source, output)
            else:
                with gzip.open(archive, "rb") as source:
                    shutil.copyfileobj(source, output)
        verify(core, core_sha)
        core.chmod(0o755)
        core.replace(destination)
    return destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=TARGETS)
    parser.add_argument("--out", type=Path, default=Path("target/mihomo"))
    args = parser.parse_args()
    print(fetch(args.target, args.out.resolve()))
