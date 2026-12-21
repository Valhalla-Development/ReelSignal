import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { createContext, runInContext } from "node:vm";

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


test("metadata settings use two password fields and one save button", () => {
  const form = html.match(/<form id="metadata-form">([\s\S]*?)<\/form>/)[1];
  assert.deepEqual([...form.matchAll(/<input name="([^"]+)" type="password"/g)].map((match) => match[1]), ["omdb", "tmdb"]);
  assert.equal([...form.matchAll(/<button\b/g)].length, 1);
  assert.doesNotMatch(form, /type="checkbox"|Remove saved/);
});

test("metadata edits preserve untouched keys and allow clearing an edited field", async () => {
  function element(properties = {}) {
    return {
      handlers: {},
      value: "",
      addEventListener(name, listener) { this.handlers[name] = listener; },
      select() { this.selected = true; },
      ...properties,
    };
  }
  const omdb = element();
  const tmdb = element();
  const save = element({ disabled: true });
  const form = element({ elements: { omdb, tmdb }, querySelector: () => save });
  const submitted = [];
  const keys = [true, true];
  const context = createContext({
    document: {
      body: { dataset: {} },
      getElementById: (id) => id === "metadata-form" ? form : element(),
      querySelectorAll: () => [],
      addEventListener() {},
    },
    navigator: { userAgent: "Linux" },
    ResizeObserver: class { observe() {} },
    setInterval() {},
    window: { __TAURI__: { core: { invoke(action, parameters) {
      if (action === "snapshot") return new Promise(() => {});
      const values = { ...parameters.action };
      submitted.push(values);
      for (const [index, name] of ["omdb", "tmdb"].entries()) {
        if (values[name] !== null) keys[index] = Boolean(values[name]);
      }
    } } } },
    keys,
  });
  runInContext(script, context);
  runInContext("snapshot = { keys }; refreshMetadataFields(keys); act = async (work) => { await work(); return true; };", context);

  await form.handlers.submit({ preventDefault() {} });
  assert.equal(submitted.length, 0);
  assert.match(tmdb.value, /^•+$/);
  tmdb.handlers.focus.call(tmdb);
  assert.equal(tmdb.selected, true);
  tmdb.value = tmdb.value.slice(1) + "fixture-tmdb";
  tmdb.handlers.input();
  runInContext("refreshMetadataFields(keys)", context);
  assert.equal(tmdb.value, "fixture-tmdb");
  await form.handlers.submit({ preventDefault() {} });
  assert.deepEqual(submitted[0], { action: "metadata", omdb: null, tmdb: "fixture-tmdb" });
  assert.match(tmdb.value, /^•+$/);

  omdb.value = "";
  omdb.handlers.input();
  await form.handlers.submit({ preventDefault() {} });
  assert.deepEqual(submitted[1], { action: "metadata", omdb: "", tmdb: null });
  assert.equal(omdb.value, "");
  assert.match(tmdb.value, /^•+$/);
});
