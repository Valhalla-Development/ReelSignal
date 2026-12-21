import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

const html = await readFile(new URL("../ui/index.html", import.meta.url), "utf8");
const script = await readFile(new URL("../ui/panel.js", import.meta.url), "utf8");
const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map((match) => match[1]);

test("view controls and SVG symbols have unique IDs", () => {
  const duplicates = ids.filter((id, index) => ids.indexOf(id) !== index);
  assert.deepEqual(duplicates, []);
  for (const panel of ["home", "settings", "log-viewer"]) {
    assert.match(html, new RegExp('<section id="' + panel + '"'));
  }
});

test("literal panel script selectors resolve to markup", () => {
  for (const [, id] of script.matchAll(/\$\("([^"]+)"\)/g)) {
    assert.ok(ids.includes(id), "Missing DOM element " + id);
  }
});
