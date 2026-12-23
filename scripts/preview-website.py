"""Serve the static landing page and explicitly selected test artifacts on localhost."""
from argparse import ArgumentParser
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
from pathlib import Path
from urllib.parse import quote, unquote, urlparse

parser = ArgumentParser()
parser.add_argument("--packages", type=Path, required=True)
parser.add_argument("--tag", required=True)
parser.add_argument("--port", type=int, default=8766)
parser.add_argument("--universal", type=Path)
args = parser.parse_args()
root = Path(__file__).resolve().parents[1] / "website"
packages = args.packages.resolve()
suffixes = [
    "-windows-aarch64-nsis.exe", "-windows-x86_64-nsis.exe",
    *[f"-linux-{arch}-{kind}.{extension}" for arch in ("x86_64", "aarch64")
      for kind, extension in (("deb", "deb"), ("rpm", "rpm"), ("appimage", "AppImage"))],
]
files = {f"ReelSignal-{args.tag}{suffix}": packages / f"ReelSignal-{args.tag}{suffix}" for suffix in suffixes}
if not all(path.is_file() and path.resolve().parent == packages for path in files.values()):
    parser.error("The package directory must contain all eight Windows and Linux installers.")
if args.universal:
    universal = args.universal.resolve()
    expected = f"ReelSignal-{args.tag}-darwin-universal.dmg"
    if universal.name != expected:
        parser.error("Universal Mac installer must match the selected release tag.")
    files[expected] = universal
origin = f"http://127.0.0.1:{args.port}"


def release_manifest():
    return json.dumps({
        "tag_name": args.tag, "local_preview": True, "prerelease": True,
        "assets": [{"name": name, "browser_download_url": f"{origin}/preview-downloads/{quote(name)}"}
                   for name, path in files.items() if path.is_file()],
    }).encode()


class PreviewHandler(SimpleHTTPRequestHandler):
    def send_head(self):
        path = urlparse(self.path).path
        if path == "/preview-release.json":
            manifest = release_manifest()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(manifest)))
            self.end_headers()
            return BytesIO(manifest)
        if path.startswith("/preview-downloads/"):
            name = unquote(path.removeprefix("/preview-downloads/"))
            if name not in files or not files[name].is_file():
                self.send_error(404)
                return None
            handle = files[name].open("rb")
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{name}"')
            self.send_header("Content-Length", str(files[name].stat().st_size))
            self.end_headers()
            return handle
        return super().send_head()


with ThreadingHTTPServer(("127.0.0.1", args.port), partial(PreviewHandler, directory=str(root))) as server:
    server.serve_forever()
