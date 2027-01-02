"""Exercise the release credential boundary using disposable test material."""

import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
NAME = "REELSIGNAL_MOVIER_KEY"


class MovierBuildTests(unittest.TestCase):
    def test_workflow_checks_before_tauri_and_limits_injection_to_build(self):
        workflow = (ROOT / ".github/workflows/release.yml").read_text()
        self.assertIn("secrets." + NAME, workflow)
        self.assertIn("secrets.REELSIGNAL_TMDB_KEY", workflow)
        self.assertIn("vars.REELSIGNAL_MOVIER_READY", workflow)
        start = workflow.index("          if [[", workflow.index("# Only the publisher"))
        end = workflow.index('          scratch="', start)
        block = textwrap.dedent(workflow[start:end])
        build = workflow.index("--features movier -- --locked")
        self.assertLess(end, build)
        self.assertLess(build, workflow.index("unset " + NAME))
        self.assertEqual(workflow.count("secrets." + NAME), 1)
        for mode, provided, allowed in [
            ("test", "", True),
            ("publish", "", False),
            ("publish", secrets.token_urlsafe(32), False),
            ("publish", "rsapp_" + secrets.token_urlsafe(32), True),
        ]:
            run = subprocess.run(
                ["bash", "-eu", "-c", block],
                env={"PATH": os.environ["PATH"], NAME: provided, "REELSIGNAL_TMDB_KEY": "d" * 32, "MODE": mode},
                capture_output=True,
            )
            self.assertEqual(run.returncode == 0, allowed)
            self.assertNotIn(b"rsapp_", run.stdout + run.stderr)
            if provided:
                self.assertNotIn(provided.encode(), run.stdout + run.stderr)

    def test_native_resource_rejects_missing_or_unscoped_credentials(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            program = path / ("check.exe" if os.name == "nt" else "check")
            subprocess.run(
                ["rustc", "--edition=2024", ROOT / "rust/core/build.rs", "-o", program],
                check=True,
            )
            # Separate output paths also catch unexpected reuse from an earlier build.
            good = "rsapp_" + secrets.token_urlsafe(32)
            for n, value in enumerate([None, "", secrets.token_urlsafe(32),
                                       good[:-1], good + " ", good[:-1] + "+", good]):
                out = path / str(n)
                out.mkdir()
                env = {k: v for k, v in os.environ.items() if k in ("PATH", "SystemRoot")}
                env.update(OUT_DIR=str(out), PROFILE="release", CARGO_FEATURE_MOVIER="1", REELSIGNAL_TMDB_KEY="d" * 32)
                if value is not None:
                    env[NAME] = value
                run = subprocess.run([program], capture_output=True, env=env)
                self.assertEqual(run.returncode == 0, value == good)
                if value:
                    self.assertNotIn(value.encode(), run.stdout + run.stderr)
                resource = out / "catalogue.bin"
                if value == good:
                    self.assertTrue(resource.read_bytes() == good.encode())
                    self.assertEqual((out / "catalogue-tmdb.bin").read_text(), "d" * 32)
                else:
                    self.assertFalse(resource.exists())

    def test_release_requires_both_credentials(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            program = path / ("check.exe" if os.name == "nt" else "check")
            subprocess.run(["rustc", "--edition=2024", ROOT / "rust/core/build.rs", "-o", program], check=True)
            for n, provider in enumerate(["", "invalid", "v3 " + "z"*33, "d"*32, "Bearer " + "e"*64]):
                out = path / str(n)
                out.mkdir()
                env = {k: v for k, v in os.environ.items() if k in ("PATH", "SystemRoot")}
                env.update(OUT_DIR=str(out), PROFILE="release", CARGO_FEATURE_MOVIER="1", REELSIGNAL_MOVIER_KEY="rsapp_" + secrets.token_urlsafe(32), REELSIGNAL_TMDB_KEY=provider)
                result = subprocess.run([program], capture_output=True, env=env)
                self.assertEqual(result.returncode == 0, n >= 3)
                if provider:
                    self.assertNotIn(provider.encode(), result.stdout + result.stderr)
