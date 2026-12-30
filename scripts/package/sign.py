#!/usr/bin/env python3
"""For a release: signs the files that the app updates itself with, and lists them in latest.json.

  sign.py VERSION FOLDER       needs rsign, and the secret key in UPDATE_KEY
  sign.py --notes VERSION      prints what CHANGELOG.md says about a version
"""
import json, os, re, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PAGE = "https://github.com/qdozaq/stopenmotion/releases"
# By the names that crates/update/src/lib.rs has for them.
FILES = {"macos": "mac.app.tar.gz", "linux-x86_64": "linux-x86_64.AppImage", "windows-x86_64": "windows-x86_64.exe"}


def notes(version):
    found = re.search(rf"^## {re.escape(version)}\b[^\n]*\n(.*?)(?=^## |\Z)", (ROOT / "CHANGELOG.md").read_text(), re.M | re.S)
    if not found:
        sys.exit(f"CHANGELOG.md has no part that is called {version}")
    return found.group(1).strip()


def sign(version, folder):
    listed = {}
    with tempfile.TemporaryDirectory() as secret:
        key = Path(secret) / "key"
        key.touch(0o600)
        key.write_text(os.environ["UPDATE_KEY"].strip() + "\n")
        for system, ending in FILES.items():
            file, signature = folder / f"stopenmotion-{version}-{ending}", Path(secret) / system
            # The app makes sure of this text as well.
            subprocess.run(["rsign", "sign", "-W", "-s", key, "-x", signature, "-c", "stopenmotion", "-t", f"stopenmotion {version} {system}", file], check=True)
            subprocess.run(["rsign", "verify", "-p", ROOT / "crates/update/update.pub", "-x", signature, file], check=True)
            listed[system] = {
                "url": f"{PAGE}/download/v{version}/{file.name}",
                "bytes": file.stat().st_size,
                "signature": signature.read_text(),
            }
    feed = {"version": version, "page": f"{PAGE}/tag/v{version}", "files": listed}
    (folder / "latest.json").write_text(json.dumps(feed, indent=2))


if sys.argv[1] == "--notes":
    print(notes(sys.argv[2]))
else:
    sign(sys.argv[1], Path(sys.argv[2]))
