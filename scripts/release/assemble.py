#!/usr/bin/env python3
"""Prepare signed, installer-specific ReelSignal release assets."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib

RELEASES = "https://github.com/Valhalla-Development/ReelSignal/releases"
CLI = "@tauri-apps/cli@2.13.1"
TARGETS = {
    "darwin-universal": ("app.tar.gz",),
    "windows-aarch64": ("nsis.exe",),
    "windows-x86_64": ("nsis.exe",),
    "linux-aarch64": ("deb.deb", "rpm.rpm", "appimage.AppImage"),
    "linux-x86_64": ("deb.deb", "rpm.rpm", "appimage.AppImage"),
}


def version():
    with Path("Cargo.toml").open("rb") as source:
        current = tomllib.load(source)["workspace"]["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-(?:rc|beta|alpha)\.\d+)?", current):
        raise ValueError(f"Unsupported release version: {current}")
    return current


def cli(*arguments):
    npm = shutil.which("npx.cmd") or shutil.which("npx")
    subprocess.run([npm, "--yes", CLI, *arguments], check=True)


def validate(args):
    current = version()
    if args.tag is None:
        print(current)
        return
    if args.tag != f"v{current}":
        raise ValueError("The existing tag must match the workspace version.")
    revision = subprocess.check_output(["git", "rev-parse", f"refs/tags/{args.tag}^{{commit}}"], text=True)
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True)
    if revision != head:
        raise ValueError("The selected checkout must be the tagged commit.")
    notes = Path(args.notes)
    if notes.is_absolute() or ".." in notes.parts or not notes.is_file():
        raise ValueError("Release notes must be a repository file.")
    subprocess.run(["git", "ls-files", "--error-unmatch", "--", args.notes], check=True, stdout=subprocess.DEVNULL)
    lines = notes.read_text(encoding="utf-8").splitlines()
    if not lines or not lines[0].startswith("**[Full Changelog](") or f"## Release Notes - {args.tag}" not in lines:
        raise ValueError("Release notes must start with the Full Changelog link and include the version heading.")


def configure(args):
    key = Path(args.key).read_text(encoding="utf-8").strip() if args.key else os.environ["REELSIGNAL_TAURI_UPDATE_PUBLIC_KEY"].strip()
    if not key:
        raise ValueError("A Tauri updater public key is required.")
    config = {
        "bundle": {"createUpdaterArtifacts": args.platform.startswith("darwin-")},
        "plugins": {"updater": {"pubkey": key, "requireSignedVersion": True}},
    }
    args.output.write_text(json.dumps(config), encoding="utf-8")


def selection(root, folder, suffix):
    current = version()
    pattern = {
        "nsis": f"ReelSignal_{current}_*-setup.exe",
        "deb": f"ReelSignal_{current}_*.deb",
        "rpm": f"ReelSignal-{current}-*.rpm",
        "dmg": f"ReelSignal_{current}_*.dmg",
        "appimage": f"ReelSignal_{current}_*.AppImage",
    }.get(folder, f"*.{suffix}")
    candidates = sorted((root / folder).glob(pattern))
    if len(candidates) != 1:
        raise ValueError(f"Expected one .{suffix} under {root / folder}, found {len(candidates)}")
    return candidates[0]


def fix_debian_version(source, target, current, architecture):
    expected_arch = {"aarch64": "arm64", "x86_64": "amd64"}[architecture]
    actual_arch = subprocess.check_output(["dpkg-deb", "-f", source, "Architecture"], text=True).strip()
    if actual_arch != expected_arch:
        raise ValueError("Debian bundle architecture does not match its manifest key.")
    current_deb = current.replace("-", "~", 1)
    stable = current.split("-", 1)[0]
    subprocess.run(["dpkg", "--compare-versions", current_deb, "gt", "0.1.12"], check=True)
    if current != stable:
        subprocess.run(["dpkg", "--compare-versions", current_deb, "lt", stable], check=True)
    # Debian treats a hyphen as the package revision separator. Tilde preserves
    # prerelease ordering so the eventual stable package can upgrade the RC.
    with tempfile.TemporaryDirectory() as scratch:
        contents = Path(scratch) / "package"
        subprocess.run(["dpkg-deb", "-R", source, contents], check=True)
        control = contents / "DEBIAN/control"
        metadata = control.read_text(encoding="utf-8")
        metadata, count = re.subn(r"^Version: .+$", f"Version: {current_deb}", metadata, flags=re.MULTILINE)
        if count != 1:
            raise ValueError("The Debian package must have exactly one Version field.")
        control.write_text(metadata, encoding="utf-8")
        subprocess.run(["dpkg-deb", "--root-owner-group", "-b", contents, target], check=True)


def verify_windows_payload(installer, architecture):
    seven_zip = shutil.which("7z") or shutil.which("7z.exe") or r"C:\Program Files\7-Zip\7z.exe"
    with tempfile.TemporaryDirectory() as scratch:
        subprocess.run([seven_zip, "x", "-y", f"-o{scratch}", installer, "reelsignal.exe"], check=True, stdout=subprocess.DEVNULL)
        with (Path(scratch) / "reelsignal.exe").open("rb") as image:
            if image.read(2) != b"MZ":
                raise ValueError("The NSIS payload is not a PE executable.")
            image.seek(0x3C)
            (offset,) = struct.unpack("<I", image.read(4))
            image.seek(offset)
            if image.read(4) != b"PE\0\0":
                raise ValueError("The NSIS payload has an invalid PE header.")
            (machine,) = struct.unpack("<H", image.read(2))
            image.seek(offset + 24 + 68)
            (subsystem,) = struct.unpack("<H", image.read(2))
            expected = {"aarch64": 0xAA64, "x86_64": 0x8664}[architecture]
            if machine != expected or subsystem != 2:
                raise ValueError("The NSIS payload architecture or Windows GUI subsystem is incorrect.")


def verify_appimage(image, architecture):
    # The AppImage runtime is a little-endian ELF64 executable. Check its
    # type 2 marker and e_machine before signing it for a particular CPU.
    with image.open("rb") as source:
        header = source.read(64)
    if len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01" or header[8:11] != b"AI\x02":
        raise ValueError("Expected a type 2 ELF64 AppImage.")
    (machine,) = struct.unpack_from("<H", header, 18)
    if machine != {"aarch64": 0xB7, "x86_64": 0x3E}[architecture]:
        raise ValueError("AppImage architecture does not match its manifest key.")


def stage(args):
    current = version()
    output = args.output
    output.mkdir(parents=True, exist_ok=False)
    platforms = {}
    for format_name in TARGETS[args.platform]:
        kind, extension = format_name.split(".", 1)
        if kind == "app":
            target, folder, source_extension = args.platform, "macos", format_name
            extension = format_name
        else:
            target, folder, source_extension = f"{args.platform}-{kind}", kind, extension
        source = selection(args.bundle, folder, source_extension)
        name = f"ReelSignal-v{current}-{target}.{extension}"
        signed = output / name
        architecture = args.platform.split("-", 1)[1]
        if kind == "deb":
            fix_debian_version(source, signed, current, architecture)
        else:
            shutil.copy2(source, signed)
        if kind == "nsis":
            verify_windows_payload(signed, architecture)
        if kind == "appimage":
            verify_appimage(signed, architecture)
        if kind == "rpm":
            metadata = subprocess.check_output(["rpm", "-qp", "--qf", "%{VERSION} %{ARCH}", signed], text=True)
            if metadata != f"{current.replace('-', '~', 1)} {architecture}":
                raise ValueError("RPM version or architecture does not match the manifest.")
        signature = signed.with_name(f"{name}.sig")
        if kind == "app":
            shutil.copy2(source.with_name(source.name + ".sig"), signature)
        else:
            cli("signer", "sign", "--app-version", current, str(signed))
        asset = {
            "url": f"{RELEASES}/download/v{current}/{name}",
            "signature": signature.read_text(encoding="utf-8").strip(),
        }
        # Both macOS architectures use the same signed universal archive.
        if args.platform == "darwin-universal":
            platforms["darwin-aarch64"] = asset
            platforms["darwin-x86_64"] = asset
        else:
            platforms[target] = asset
    if args.platform.startswith("darwin-"):
        # Preserve the original branded Finder layout independently of Tauri's
        # application bundle and signed updater archive.
        subprocess.run([
            "bash", Path(__file__).resolve().parents[1] / "macos/package.sh",
            args.bundle / "macos/ReelSignal.app",
            output / f"ReelSignal-v{current}-{args.platform}.dmg",
            "Apple Silicon and Intel",
        ], check=True)
    write_manifest(output, current, platforms, staged=True)
    key = json.loads(args.config.read_text())["plugins"]["updater"]["pubkey"]
    (output / "test-pubkey").write_text(key, encoding="utf-8")


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def write_manifest(output, current, platforms, *, staged=False):
    manifest = {"version": current, "platforms": platforms}
    if staged:
        # Compare the build job's bytes with the assembled installers before
        # generating public checksums. Updater signatures are checked separately.
        manifest["checksums"] = {
            path.name: digest(path) for path in output.glob("ReelSignal-*")
            if path.suffix != ".sig"
        }
    (output / "latest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def expected_update_names(current):
    names = {}
    for platform, extensions in TARGETS.items():
        for format_name in extensions:
            kind, extension = format_name.split(".", 1)
            if platform == "darwin-universal":
                for arch in ("aarch64", "x86_64"):
                    names[f"darwin-{arch}"] = f"ReelSignal-v{current}-darwin-universal.app.tar.gz"
            else:
                target = f"{platform}-{kind}"
                names[target] = f"ReelSignal-v{current}-{target}.{extension}"
    return names


def merge(args):
    current = version()
    expected = expected_update_names(current)
    args.output.mkdir(parents=True, exist_ok=False)
    platforms = {}
    staged = {}
    universal_dmg = None
    for document in sorted(args.input.glob("*/latest.json")):
        manifest = json.loads(document.read_text(encoding="utf-8"))
        if manifest["version"] != current:
            raise ValueError("Artifact manifest version differs from the checkout.")
        for target, asset in manifest["platforms"].items():
            if target in platforms:
                raise ValueError(f"Duplicate updater target: {target}")
            name = asset["url"].rsplit("/", 1)[-1]
            if expected.get(target) != name or asset["url"] != f"{RELEASES}/download/v{current}/{name}":
                raise ValueError(f"Invalid updater filename for {target}")
            if asset["signature"] != (document.parent / f"{name}.sig").read_text().strip():
                raise ValueError(f"Signature file differs from the manifest for {target}")
            if (args.output / name).exists():
                # Both keys must come from the same universal build as the DMG.
                if (name not in staged or manifest.get("checksums", {}).get(name) != staged[name]
                        or digest(document.parent / name) != staged[name]):
                    raise ValueError("Staged checksum differs between architectures.")
                if (args.output / f"{name}.sig").read_text().strip() != asset["signature"]:
                    raise ValueError("Universal update signature differs between architectures.")
            else:
                staged[name] = manifest.get("checksums", {}).get(name)
                shutil.copy2(document.parent / name, args.output / name)
                shutil.copy2(document.parent / f"{name}.sig", args.output / f"{name}.sig")
            platforms[target] = asset
        for dmg in document.parent.glob("*.dmg"):
            if (universal_dmg is not None
                    or dmg.name != f"ReelSignal-v{current}-darwin-universal.dmg"
                    or not {"darwin-aarch64", "darwin-x86_64"} <= manifest["platforms"].keys()):
                raise ValueError("Expected one universal DMG from the macOS artifact.")
            universal_dmg = dmg
            staged[dmg.name] = manifest.get("checksums", {}).get(dmg.name)
    if platforms.keys() != expected.keys():
        raise ValueError(f"Unexpected updater targets: missing {expected.keys() - platforms.keys()}, extra {platforms.keys() - expected.keys()}")
    if universal_dmg is None:
        raise ValueError("Expected exactly one universal macOS DMG.")
    shutil.copy2(universal_dmg, args.output / universal_dmg.name)
    hashes = []
    for artifact in sorted(args.output.iterdir()):
        sha = digest(artifact)
        if artifact.name in staged and sha != staged[artifact.name]:
            raise ValueError(f"Staged checksum differs for {artifact.name}")
        hashes.append(f"{sha}  {artifact.name}")
    write_manifest(args.output, current, platforms)
    hashes.append(f"{digest(args.output / 'latest.json')}  latest.json")
    (args.output / "SHA256SUMS").write_text("\n".join(hashes) + "\n", encoding="utf-8")


def arguments():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    validate = commands.add_parser("validate")
    validate.add_argument("--tag")
    validate.add_argument("--notes")
    configure = commands.add_parser("configure")
    configure.add_argument("platform", choices=TARGETS)
    configure.add_argument("output", type=Path)
    configure.add_argument("--key")
    stage = commands.add_parser("stage")
    stage.add_argument("platform", choices=TARGETS)
    stage.add_argument("bundle", type=Path)
    stage.add_argument("config", type=Path)
    stage.add_argument("output", type=Path)
    merge = commands.add_parser("merge")
    merge.add_argument("input", type=Path)
    merge.add_argument("output", type=Path)
    return parser.parse_args()


if __name__ == "__main__":
    args = arguments()
    {"validate": validate, "configure": configure, "stage": stage, "merge": merge}[args.command](args)
