import base64
import gzip
import glob
from pathlib import Path
import sys

script = Path(sys.argv[1])
names = ("libgtk-layer-shell.so.0", "GtkLayerShell-0.1.typelib")
assets = {}
for name in names:
    matches = glob.glob("/usr/lib/**/" + name, recursive=True)
    if not matches:
        raise SystemExit(f"Missing Linux release dependency: {name}")
    assets[name] = base64.b64encode(gzip.compress(Path(matches[0]).read_bytes(), mtime=0)).decode()
source = script.read_text()
marker = "BUNDLED_LAYER_SHELL = None"
if source.count(marker) != 1:
    raise SystemExit("Could not find the layer shell bundle marker")
script.write_text(source.replace(marker, "BUNDLED_LAYER_SHELL = " + repr(assets), 1))
