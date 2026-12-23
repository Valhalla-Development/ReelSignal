#!/bin/bash
set -euo pipefail

app="$1"
dmg="$2"
label="$3"
scripts="$(cd "$(dirname "$0")" && pwd)"

python3 - "$scripts" "$app" "$dmg" "$label" <<'PY'
import pathlib
import subprocess
import sys
import tempfile

scripts, app, image = (pathlib.Path(value).resolve() for value in sys.argv[1:4])
label = sys.argv[4]
image.parent.mkdir(parents=True, exist_ok=True)

def run(*args):
    subprocess.run(args, check=True)

with tempfile.TemporaryDirectory() as directory:
    work = pathlib.Path(directory)
    background = work / "Background.png"
    retina = work / "Background@2x.png"
    run("swift", scripts / "DMGBackground.swift", background, "1", label)
    run("swift", scripts / "DMGBackground.swift", retina, "2", label)
    run("sips", "-s", "dpiWidth", "144", "-s", "dpiHeight", "144", retina)
    run(sys.executable, "-m", "venv", work / "venv")
    run(work / "venv/bin/python", "-m", "pip", "install", "--quiet", "dmgbuild==1.6.7")
    run(work / "venv/bin/dmgbuild", "-s", scripts / "dmg-settings.py",
        "-D", f"app={app}", "-D", f"background={background}", "ReelSignal", image)
    run("hdiutil", "verify", "-quiet", image)

    mount = work / "mount"
    mount.mkdir()
    run("hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-mountpoint", mount, image)
    try:
        assert (mount / "Applications").readlink() == pathlib.Path("/Applications")
        assert (mount / ".DS_Store").is_file()
        assert (mount / ".background.tiff").is_file()
        run("codesign", "--verify", "--strict", mount / app.name)
    finally:
        run("hdiutil", "detach", "-quiet", mount)
PY
