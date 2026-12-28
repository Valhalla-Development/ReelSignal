"""Check package and manifest routing without invoking a native bundler."""
import hashlib
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import assemble


class ReleaseAssemblyTests(unittest.TestCase):
    def test_appimage_machine_must_match_the_target_before_signing(self):
        for arch, machine in (("x86_64", 0x3E), ("aarch64", 0xB7)):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                platform = f"linux-{arch}"
                folder = root / "appimage"
                folder.mkdir()
                source = folder / f"ReelSignal_{assemble.version()}_fixture.AppImage"
                header = bytearray(64)
                header[:7] = b"\x7fELF\x02\x01\x01"
                header[8:11] = b"AI\x02"
                header[18:20] = machine.to_bytes(2, "little")
                source.write_bytes(header)
                assemble.verify_appimage(source, arch)
                wrong = header.copy()
                wrong[18:20] = (0xB7 if arch == "x86_64" else 0x3E).to_bytes(2, "little")
                for index, payload in enumerate((wrong, header[:20], bytes(64), header.replace(b"AI", b"__"))):
                    source.write_bytes(payload)
                    args = SimpleNamespace(platform=platform, bundle=root, output=root / str(index))
                    with patch.dict(assemble.TARGETS, {platform: ("appimage.AppImage",)}), patch.object(assemble, "cli") as signer:
                        with self.assertRaisesRegex(ValueError, "AppImage"):
                            assemble.stage(args)
                        signer.assert_not_called()

    def make_packages(self, root):
        version = assemble.version()
        names = assemble.expected_update_names(version)
        for target, name in names.items():
            folder = root / ("darwin-universal" if target.startswith("darwin-") else target)
            folder.mkdir(parents=True, exist_ok=True)
            (folder / name).write_bytes(name.encode())
            (folder / f"{name}.sig").write_text("signature")
            manifest = folder / "latest.json"
            assets = json.loads(manifest.read_text())["platforms"] if manifest.exists() else {}
            assets[target] = {
                "url": f"{assemble.RELEASES}/download/v{version}/{name}",
                "signature": "signature",
            }
            if target.startswith("darwin-"):
                (folder / f"ReelSignal-v{version}-darwin-universal.dmg").write_bytes(b"dmg")
            assemble.write_manifest(folder, version, assets, staged=True)
        return names

    def test_universal_archive_is_shared_by_both_architectures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "packages"
            names = self.make_packages(source)
            dest = root / "dist"
            assemble.merge(SimpleNamespace(input=source, output=dest))
            manifest = json.loads((dest / "latest.json").read_text())
            self.assertEqual(set(manifest), {"version", "platforms"})
            self.assertEqual(manifest["platforms"]["darwin-aarch64"], manifest["platforms"]["darwin-x86_64"])
            self.assertEqual(len(set(names.values())), 9)
            self.assertEqual(len(list(dest.glob("*.dmg"))), 1)
            self.assertEqual(len(list(dest.glob("*.app.tar.gz"))), 1)
            for line in (dest / "SHA256SUMS").read_text().splitlines():
                sha, name = line.split("  ", 1)
                self.assertEqual(sha, hashlib.sha256((dest / name).read_bytes()).hexdigest())

    def test_duplicate_or_misplaced_dmg_cannot_replace_the_universal_installer(self):
        for duplicate in (True, False):
            with self.subTest(duplicate=duplicate), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = root / "packages"
                self.make_packages(source)
                mac = next((source / "darwin-universal").glob("*.dmg"))
                other = source / "windows-x86_64-nsis" / mac.name
                if duplicate:
                    other.write_bytes(b"wrong package")
                else:
                    mac.rename(other)
                with self.assertRaisesRegex(ValueError, "universal DMG"):
                    assemble.merge(SimpleNamespace(input=source, output=root / "dist"))
                self.assertFalse((root / "dist" / mac.name).exists())

    def test_wrong_architecture_archive_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "packages"
            self.make_packages(source)
            manifest = source / "darwin-universal" / "latest.json"
            data = json.loads(manifest.read_text())
            data["platforms"]["darwin-aarch64"]["url"] = data["platforms"]["darwin-aarch64"]["url"].replace("universal", "x86_64")
            manifest.write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError, "Invalid updater filename"):
                assemble.merge(SimpleNamespace(input=source, output=root / "dist"))

    def test_changed_or_truncated_installers_do_not_get_new_public_checksums(self):
        for suffix in (".dmg", ".app.tar.gz", ".exe", ".AppImage", ".deb", ".rpm"):
            with self.subTest(suffix=suffix), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = root / "packages"
                self.make_packages(source)
                asset = next(source.glob(f"*/*{suffix}"))
                asset.write_bytes(b"" if suffix == ".exe" else b"changed in transit")
                with self.assertRaisesRegex(ValueError, "Staged checksum"):
                    assemble.merge(SimpleNamespace(input=source, output=root / "dist"))
                self.assertFalse((root / "dist" / "SHA256SUMS").exists())
                self.assertFalse((root / "dist" / "latest.json").exists())


if __name__ == "__main__":
    unittest.main()
