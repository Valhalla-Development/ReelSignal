"""Check package and manifest routing without invoking a native bundler."""
import hashlib
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

import assemble


class ReleaseAssemblyTests(unittest.TestCase):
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
            assemble.write_manifest(folder, version, assets)
        (root / "darwin-universal" / f"ReelSignal-v{version}-darwin-universal.dmg").write_bytes(b"dmg")
        return names

    def test_universal_archive_is_shared_by_both_architectures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "packages"
            names = self.make_packages(source)
            dest = root / "dist"
            assemble.merge(SimpleNamespace(input=source, output=dest))
            manifest = json.loads((dest / "latest.json").read_text())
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


if __name__ == "__main__":
    unittest.main()
