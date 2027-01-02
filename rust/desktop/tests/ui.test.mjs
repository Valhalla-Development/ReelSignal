import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { createContext as vmCreateContext, runInContext } from "node:vm";
const createContext = (values = {}) => vmCreateContext({ t: (value) => value, ...values });

const html = await readFile(new URL("../ui/index.html", import.meta.url), "utf8");
const guide = await readFile(new URL("../ui/playback-help.js", import.meta.url), "utf8");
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


test("diagnostics keep viewing history opt-in and reset when reopened", () => {
  const checkbox = html.match(/<input id="diagnostics-include-media"[^>]*>/)[0];
  assert.match(checkbox, /type="checkbox"/);
  assert.doesNotMatch(checkbox, /\bchecked\b/);
  assert.match(script, /"diagnostics-include-media"\)\.checked = false/);
  assert.match(script, /send\("export_diagnostics", \{ include_media: includeMedia \}\)/);
});

function guideFixture() {
  const context = createContext({});
  const providers = script.match(/const defaultPriority = .*?;/)[0];
  const receiver = script.match(/function nuvioGuidance\([\s\S]*?\n\}/)[0];
  runInContext([providers, receiver, guide].join("\n"), context);
  const state = {
    settings: {source:null, sharing:true, show_paused:false, device_filters:{}},
    services: Object.fromEntries([...runInContext("defaultPriority", context)].map(name =>
      [name, {status:"SignedOut", connected:false}])),
    discord:"Connected", active_sources:{},
  };
  return {state, read: (name, phase = "disconnected") =>
    JSON.parse(JSON.stringify(context.playbackHelp(state, phase, name)))};
}

test("local guide never includes viewing history, device names, codes or raw provider errors", () => {
  const {state, read} = guideFixture();
  const secret = "fixture-sensitive";
  const raw = "http://192.168.0.2/" + secret;
  Object.assign(state, {
    message:secret, startup_issue:raw, discord_issue:raw, trakt_issue:secret, quick_code:secret,
    metadata:{title:secret}, playback:{source:"Plex", title:secret, link:raw, imdb:"tt1234567"},
    active_sources:{Plex:"Playing", [raw]:"Paused", Trakt:secret},
    plex_servers:[{name:secret, id:raw}], playback_devices:{Emby:[{name:secret,id:raw}]},
    signing_in:true, trakt_device:{code:secret, verification_url:raw},
  });
  state.settings.source_priority = [raw, ...Object.keys(state.services)];
  state.settings.device_filters.Emby = secret;
  state.services.Emby = {status:"Connected", connected:true};
  state.services.Kodi = {status:"Unavailable", issue:raw};
  const before = JSON.stringify(state);
  for (const name of [...Object.keys(state.services), raw, undefined]) {
    const help = read(name);
    assert.doesNotMatch(JSON.stringify(help), /fixture-sensitive|192\.168|tt1234567|http:/);
    assert.deepEqual(help.reports, [["Plex","Playing"]]);
  }
  assert.equal(JSON.stringify(state), before);
});

test("provider help distinguishes pending authorization, outages, filters and authenticated rejections", () => {
  const {state, read} = guideFixture();
  for (const name of Object.keys(state.services)) assert.ok(read(name).step.includes(name));
  state.plex_signing_in = true;
  assert.match(read("Plex").step, /browser/);
  state.plex_signing_in = false;
  state.plex_servers = [{}];
  assert.match(read("Plex").step, /Connect to Server/);
  state.quick_code = "fixture";
  assert.match(read("Jellyfin").step, /Approve/);
  state.signing_in = true;
  assert.match(read("Trakt").step, /browser/);
  state.trakt_device = {};
  assert.match(read("Trakt").step, /QR/);
  state.signing_in = false;
  state.trakt_issue = "Trakt authorization expired. Sign in again.";
  assert.match(read("Trakt").step, /expired/);
  state.services.Kodi = {connected:true, status:"Unavailable"};
  assert.match(read("Kodi").step, /reachable/);
  state.services.Kodi.issue = "Kodi did not authorize access. Check the connection in Settings.";
  assert.match(read("Kodi").step, /permissions/);
  state.services.Emby = {status:"Connected", connected:true};
  state.settings.device_filters.Emby = "fixture";
  assert.equal(read("Emby").target, "device");
  assert.doesNotMatch(read("Emby").step, /offline/i);
  state.nuvio_rejection = "MissingEpisode";
  assert.match(read("Nuvio","waiting_for_playback").step, /episode numbers/);
  state.nuvio_rejection = "InvalidEvent";
  assert.match(read("Nuvio","paired_idle").step, /unsupported event/);
  assert.match(read("Nuvio","unavailable").step, /network/);
});

test("guide explains manual pins, priority, playing preference and paused fallback without choosing a new source", () => {
  const {state, read} = guideFixture();
  assert.match(read().reason, /waiting/);
  state.active_sources = {Kodi:"Playing", Plex:"Paused"};
  state.playback = {source:"Plex", paused_at:0};
  assert.deepEqual(read().reports, [["Plex","Paused"],["Kodi","Playing"]]);
  assert.match(read().reason, /including pauses/);
  state.settings.prefer_playing = true;
  state.playback = {source:"Kodi"};
  assert.match(read().reason, /first playing/);
  state.services.Plex = {status:"Connected", connected:true};
  assert.equal(read("Plex").target, "source");
  state.active_sources = {Plex:"Paused"};
  state.playback = {source:"Plex", paused_at:0};
  assert.match(read().reason, /first paused/);
  state.settings.source = "Trakt";
  state.playback = null;
  assert.equal(read().chosen, "Trakt");
  assert.match(read().reason, /Manual/);
  assert.equal(read("Plex").target, "source");
});

test("sharing guidance prioritizes privacy and does not treat a Discord socket as proof of publication", () => {
  const {state, read} = guideFixture();
  assert.match(read().discord, /Start playback/);
  Object.assign(state, {playback:{source:"Plex", paused_at:0}, discord:"Unavailable"});
  state.settings.sharing = false;
  state.settings.snooze = {kind:"until_next_title"};
  assert.equal(read().destination, "sharing");
  state.settings.sharing = true;
  state.snooze_needs_resume = true;
  assert.match(read().discord, /after restart/);
  state.settings.snooze = null;
  assert.equal(read().destination, "paused");
  state.settings.show_paused = true;
  assert.equal(read().destination, "ids");
  state.discord_retry_at = 5;
  assert.match(read().discord, /retry/);
  state.demo = true;
  assert.match(read().discord, /Demo/);
});

test("artwork settings have one masked TMDB field and one save action", () => {
  const form = html.match(/<form id="metadata-form">([\s\S]*?)<\/form>/)[1];
  assert.deepEqual([...form.matchAll(/<input name="([^"]+)" type="password"/g)].map((match) => match[1]), ["tmdb"]);
  assert.equal([...form.matchAll(/<button type="submit"/g)].length, 1);
  assert.doesNotMatch(form, /type="checkbox"|Remove saved/);
});

test("the TMDB override stays masked until edited and clears without exposing a saved value", async () => {
  function element(properties = {}) {
    return {
      handlers: {},
      parentElement: {},
      value: "",
      addEventListener(name, listener) { this.handlers[name] = listener; },
      select() { this.selected = true; },
      ...properties,
    };
  }
  const tmdb = element();
  const save = element({ disabled: true });
  const form = element({ elements: { tmdb }, querySelector: () => save });
  const submitted = [];

  const controls = new Map();
  const context = createContext({
    document: {
      body: { dataset: {} },
      documentElement: { dataset: {} },
      getElementById(id) {
        if (id === "metadata-form") return form;
        if (!controls.has(id)) controls.set(id, element());
        return controls.get(id);
      },
      querySelectorAll: () => [],
      addEventListener() {},
    },
    navigator: { userAgent: "Linux" },
    ResizeObserver: class { observe() {} },
    setInterval() {},
    window: { matchMedia: () => ({ matches: false, addEventListener() {} }), __TAURI__: { core: { invoke(action, parameters) {
      if (action === "panel_ready") return;
      if (action === "app_version") return Promise.resolve("test");
      if (action === "snapshot") return new Promise(() => {});
      const values = { ...parameters.action };
      submitted.push(values);
      if (values.tmdb !== null) context.saved = Boolean(values.tmdb);
    } } } },
    saved: true,
  });
  runInContext(script, context);
  runInContext("snapshot = {get tmdb_saved() { return saved; }}; refreshTmdbField(saved); act = async (work) => { await work(); return true; };", context);

  await form.handlers.submit({ preventDefault() {} });
  assert.equal(submitted.length, 0);
  assert.match(tmdb.value, /^•+$/);
  tmdb.handlers.focus.call(tmdb);
  assert.equal(tmdb.selected, true);
  tmdb.value = tmdb.value.slice(1) + "fixture-tmdb";
  tmdb.handlers.input();
  runInContext("refreshTmdbField(saved)", context);
  assert.equal(tmdb.value, "fixture-tmdb");
  await form.handlers.submit({ preventDefault() {} });
  assert.deepEqual(submitted[0], { action: "metadata", tmdb: "fixture-tmdb" });
  assert.match(tmdb.value, /^•+$/);

  tmdb.value = "";
  tmdb.handlers.input();
  await form.handlers.submit({ preventDefault() {} });
  assert.deepEqual(submitted[1], { action: "metadata", tmdb: "" });
  assert.equal(tmdb.value, "");
  runInContext("saved = true; refreshTmdbField(saved)", context);
  assert.match(tmdb.value, /^•+$/);
  runInContext("snapshot.managed_metadata = true; applyCatalogueSettings(snapshot)", context);
  assert.equal(controls.get("tmdb-policy").hidden, false);
  assert.equal(controls.get("tmdb-default").hidden, false);
  await runInContext("saveMetadata()", context);
  assert.equal(submitted.length, 2);
  tmdb.value = "personal-fixture";
  tmdb.handlers.input();
  await form.handlers.submit({preventDefault() {} });
  assert.deepEqual(submitted[2], { action: "metadata", tmdb: "personal-fixture" });
  assert.match(tmdb.value, /^•+$/);
  await controls.get("tmdb-default").handlers.click();
  assert.deepEqual(submitted[3], { action: "metadata", tmdb: "" });
  assert.equal(tmdb.value, "");
  assert.equal(controls.get("tmdb-default").hidden, true);
  runInContext('snapshot.metadata_access = { phase: "locked" }; applyCatalogueSettings(snapshot)', context);
  assert.equal(controls.get("metadata-unlock").hidden, false);
  await controls.get("metadata-unlock").handlers.click();
  assert.deepEqual(submitted.pop(), { action: "metadata", tmdb: null });
});

test("a new native presentation resets navigation before reporting the Home size", async () => {
  const sections = [{ open: true }, { open: true }];
  const elements = new Map();
  const messages = [];
  const element = (id) => {
    if (!elements.has(id)) {
      elements.set(id, {
        hidden: id !== "home",
        dataset: {},
        focus() {},
        attributes: {},
        setAttribute(name, value) { this.attributes[name] = value; },
        getAttribute(name) { return this.attributes[name]; },
        value: "fixture",
        handlers: {},
        addEventListener(name, listener) { this.handlers[name] = listener; },
        toggleAttribute() {},
        querySelector: () => ({}),
        querySelectorAll: () => sections,
      });
    }
    return elements.get(id);
  };
  element("metadata-form").elements = { tmdb: element("tmdb") };
  element("diagnostics-result").dataset = {button:"copy-diagnostics", defaultLabel:"Copy Diagnostics"};
  const tabs = ["general", "connections", "advanced"].map((id) => {
    const tab = element("tab-" + id);
    tab.setAttribute("aria-controls", id);
    return tab;
  });
  element("shell").getBoundingClientRect = () => ({ height: element("home").hidden ? 470 : 243 });
  for (const id of ["home", "settings", "log-viewer"]) {
    element(id).scrollHeight = element(id).clientHeight = 120;
  }
  const context = createContext({
    document: {
      body: { dataset: {} },
      documentElement: { dataset: {} },
      getElementById: element,
      querySelectorAll: (selector) => selector === '[role="tab"]' ? tabs : [],
      addEventListener() {},
    },
    navigator: { userAgent: "Linux" },
    ResizeObserver: class { observe() {} },
    clearTimeout,
    setInterval() {},
    window: { matchMedia: () => ({ matches: false, addEventListener() {} }), __TAURI__: { core: { async invoke(command, args) {
      if (command === "snapshot") return new Promise(() => {});
      if (command === "present_panel") {
        assert.equal(element("home").hidden, false);
        assert.equal(element("settings").hidden, true);
        assert.equal(element("log-viewer").hidden, true);
      }
      messages.push([command, args]);
    } } } },
  });
  runInContext(script, context);
  element("nuvio-pairing").hidden = false;
  runInContext("nuvioDetailsOpen = true; navigate('settings', 'connections')", context);
  assert.equal(element("nuvio-pairing").hidden, true);
  assert.equal(element("settings").hidden, false);
  assert.equal(element("connections").hidden, false);
  tabs[1].handlers.keydown({ key: "ArrowRight", preventDefault() {} });
  assert.equal(element("advanced").hidden, false);
  assert.equal(tabs[2].getAttribute("aria-selected"), "true");

  element("playing").hidden = false;
  element("settings").inert = false;
  element("discord-preview-card").hidden = false;
  runInContext("window.reelSignalPrepareOpen(1)", context);
  assert.equal(element("playing").hidden, true);
  assert.equal(element("settings").inert, true);
  assert.equal(element("discord-preview-card").hidden, true);
  assert.equal(element("idle-text").textContent, "Checking playback…");
  assert.equal(tabs[0].getAttribute("aria-selected"), "true");
  assert.ok(sections.every((section) => !section.open));
  assert.equal(element("tmdb").value, "fixture");
  assert.equal(messages.at(-1)[0], "present_panel");
  assert.equal(messages.at(-1)[1].height, 244);

  runInContext("navigate('log'); window.reelSignalPrepareOpen(1)", context);
  assert.equal(element("log-viewer").hidden, false);
  runInContext("window.reelSignalPrepareOpen(2)", context);
  assert.equal(messages.at(-1)[1].request, 2);
  assert.equal(messages.at(-1)[1].height, 244);
});

test("hidden panel has no refresh timer and a closed in-flight tick cannot reschedule", async () => {
  const timers = new Map();
  let next = 0;
  let refreshes = 0;
  let finish;
  const context = createContext({
    window: {},
    page: "home", macos: false, $: () => ({ focus() {} }),
    showNuvioLink(show) { assert.equal(show, false); },
    setTimeout(fn) { timers.set(++next, fn); return next; },
    clearTimeout(id) { timers.delete(id); },
    clock() {},
    renderDiscord() {},
    refresh() {
      refreshes++;
      return new Promise((resolve) => { finish = resolve; });
    },
  });
  runInContext(script.slice(script.indexOf("let refreshTimer;"), script.indexOf('void invoke("panel_ready");')), context);
  assert.equal(timers.size, 0);
  runInContext("window.reelSignalPanelVisibility(true)", context);
  assert.equal(timers.size, 1);
  const [[id, callback]] = timers;
  timers.delete(id);
  const ticking = callback();
  assert.equal(refreshes, 1);
  runInContext("window.reelSignalPanelVisibility(false)", context);
  finish();
  await ticking;
  assert.equal(timers.size, 0);
});

test("Appearance follows the system, honors explicit palettes, and supports a solid fallback", () => {
  const testContext = createContext({});
  const fn = script.match(/function appearanceState\([\s\S]*?\n\}/)[0];
  runInContext(fn, testContext);
  for (const [args, expected] of [
    [["system", true, true, false, false], ["dark", false]],
    [["daylight", true, true, false, false], ["light", false]],
    [["midnight", false, true, false, false], ["dark", false]],
    [["glass", false, true, false, false], ["light", true]],
    [["glass", true, true, true, false], ["dark", false]],
    [["glass", true, true, false, true], ["dark", false]],
    [["glass", false, false, false, false], ["light", false]],
  ]) {
    const result = runInContext("appearanceState(..." + JSON.stringify(args) + ")", testContext);
    assert.deepEqual([result.palette, result.glass], expected);
  }
});

test("Launch at Login serializes reads and writes and reconciles a failed change", async () => {
  const requests = [];
  const messages = [];
  const toggle = { addEventListener(event, fn) { this[event] = fn; } };
  const context = createContext({
    $: () => toggle, notice: (_, message) => messages.push(message),
    invoke(command, { enabled }) {
      assert.equal(command, "autostart");
      return new Promise((resolve, reject) => requests.push({enabled, resolve, reject}));
    },
  });
  runInContext(script.slice(script.indexOf("async function syncLogin"), script.indexOf('$("update-check").addEventListener')), context);
  const read = () => runInContext("syncLogin(null)", context);
  const loading = read();
  assert.equal(toggle.disabled, true);
  await read();
  assert.equal(requests.length, 1);
  requests[0].resolve(false);
  await loading;
  assert.equal(toggle.disabled, false);
  toggle.checked = true;
  const writing = toggle.change();
  await read();
  assert.deepEqual(requests.map(item => item.enabled), [null, true]);
  requests[1].reject("Registration failed");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(toggle.disabled, true);
  assert.equal(requests[2].enabled, null);
  requests[2].resolve(false);
  await writing;
  assert.equal(toggle.checked, false);
  assert.equal(toggle.indeterminate, false);
  assert.equal(toggle.disabled, false);
  assert.deepEqual(messages, ["Registration failed"]);
  const unavailable = read();
  requests[3].reject("Read failed");
  await unavailable;
  assert.equal(toggle.indeterminate, true);
  assert.equal(toggle.disabled, false);
});

test("Discord countdown follows the real deadline and clears on recovery", () => {
  const detail = script.match(/function discordDetail\([\s\S]*?\n}/)[0];
  const context = createContext({
    state: { discord: "Unavailable", discord_issue: "Open Discord.", discord_retry_at: 11000 },
  });
  runInContext(detail, context);
  assert.equal(runInContext("discordDetail(state, 1000)", context), "Retry in 10s");
  assert.equal(runInContext("discordDetail(state, 10001)", context), "Retry in 1s");
  assert.equal(runInContext("discordDetail(state, 11000)", context), "Retrying…");
  assert.equal(runInContext("state.discord_retry_at = null; discordDetail(state, 11000)", context), "Open Discord.");
  assert.equal(runInContext("state.discord = 'Connected'; discordDetail(state, 11000)", context), "Connected");
});

test("rapid privacy edits survive stale refreshes and reconcile after a failed save", async () => {
  const fields = new Map();
  const element = id => {
    if (!fields.has(id)) fields.set(id, {
      checked: false, disabled: true,
      addEventListener(name, handler) { this[name] = handler; },
    });
    return fields.get(id);
  };
  const requests = [];
  const settings = { presence_visibility: { hide_rating: true } };
  const context = createContext({
    $: element, snapshot: { settings, demo: false },
    send(action, { visibility }) {
      assert.equal(action, "discord_visibility");
      return new Promise(resolve => requests.push({ visibility: { ...visibility }, resolve }));
    },
    async act(work) {
      const saved = await work();
      if (saved) settings.presence_visibility = saved;
      runInContext("renderVisibility()", context);
    },
  });
  runInContext(script.slice(script.indexOf("const visibilityFields ="), script.indexOf('$("discord-test").addEventListener')), context);
  runInContext("renderVisibility()", context);
  const episode = element("discord-hide-episode");
  const rating = element("discord-hide-rating");
  const progress = element("discord-hide-progress");
  assert.equal(rating.checked, true);
  assert.equal(episode.disabled, false);
  episode.checked = true;
  const saving = episode.change();
  runInContext("renderVisibility()", context);
  assert.equal(episode.checked, true);
  progress.checked = true;
  await progress.change();
  assert.equal(requests.length, 1);
  requests[0].resolve(requests[0].visibility);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(requests[1].visibility, { hide_episode_name: true, hide_rating: true, hide_progress: true });
  requests[1].resolve(requests[1].visibility);
  await saving;
  assert.equal(progress.checked, true);
  rating.checked = false;
  const failed = rating.change();
  requests[2].resolve(null);
  await failed;
  assert.equal(rating.checked, true);
});

test("movie subtitle formats both supported rating sources consistently", () => {
  const text = {};
  const fixture = createContext({
    snapshot: {
      playback: { source: "Plex", content: { kind: "movie" }, title: "Fixture", year: 2016 },
      metadata: { rating: { value: 7.8, tmdb: false } },
      services: { Plex: { connected: true, status: "Connected" } },
      settings: {},
    },
    macos: false,
    nuvio: { phase: "disconnected" },
    $: () => ({ setAttribute() {}, removeAttribute() {} }),
    status() {},
    text: (id, value) => { text[id] = value; },
    renderDiscord() {},
    clock() {},
    notice() {},
    renderPoster() {},
  });
  runInContext(script.match(/function displayPlaybackTitle\(item, metadata\) \{[\s\S]*?\n\}/)[0], fixture);
  runInContext(script.match(/function playbackConnected\([\s\S]*?function playback\(\) \{[\s\S]*?\n\}/)[0], fixture);
  for (const tmdb of [false, true]) {
    fixture.snapshot.metadata.rating.tmdb = tmdb;
    runInContext("playback()", fixture);
    assert.equal(text.subtitle, "2016 · Movie · Plex · ★ 7.8");
  }
});

test("Credits displays the bundled TMDB logo and API notice", async () => {
  const credits = html.match(/<details id="credits"[^>]*>([\s\S]*?)<\/details>/)[1];
  assert.match(credits, /src="assets\/tmdb\.svg"[^>]*alt="The Movie Database"/);
  assert.match(credits, /This product uses the TMDB API but is not endorsed or certified by TMDB\./);
  const logo = await readFile(new URL("../ui/assets/tmdb.svg", import.meta.url), "utf8");
  assert.match(logo, /<svg\b/);
});

test("active source wins on macOS for Nuvio alone or alongside other providers", () => {
  const badge = {};
  const connect = {};
  const nuvio = { connected: true, status: "Connected" };
  const fixture = createContext({
    snapshot: {
      playback: { source: "Nuvio", content: { kind: "episode", season: 1, number: 2 }, title: "Fixture" },
      metadata: {}, services: { Nuvio: nuvio }, settings: {},
    },
    macos: true,
    nuvio: { phase: "disconnected" },
    $: (id) => id === "source-status" ? badge : id === "connect-source" ? connect : { setAttribute() {} },
    status: (target, state, label) => Object.assign(target, { state, label }),
    text() {}, notice() {}, renderDiscord() {}, renderPoster() {}, clock() {},
  });
  runInContext(script.match(/function displayPlaybackTitle\(item, metadata\) \{[\s\S]*?\n\}/)[0], fixture);
  runInContext(script.match(/function playbackConnected\([\s\S]*?function playback\(\) \{[\s\S]*?\n\}/)[0], fixture);
  for (const services of [{ Nuvio: nuvio }, { Nuvio: nuvio, Trakt: nuvio, Plex: nuvio }]) {
    fixture.snapshot.services = services;
    runInContext("playback()", fixture);
    assert.deepEqual(badge, { state: "Connected", label: "Nuvio" });
  }
  fixture.snapshot.playback.source = "Plex";
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "Connected", label: "Plex" });
  fixture.snapshot.playback = null;
  fixture.snapshot.services = { Trakt: { status: "SignedOut", connected: false } };
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "SignedOut", label: "Playback" });
  fixture.nuvio.phase = "waiting_for_playback";
  fixture.snapshot.services.Plex = {status:"Unavailable", connected:false, issue:"Sign-in failed"};
  fixture.snapshot.settings.source_priority = ["Plex", "Nuvio", "Trakt"];
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "Checking", label: "Nuvio" });
  assert.equal(runInContext("displayedSource(snapshot)", fixture), "Nuvio");
  delete fixture.snapshot.settings.source_priority;
  fixture.nuvio.phase = "paired_idle";
  fixture.snapshot.services = { Nuvio: nuvio };
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "Checking", label: "Nuvio" });
  fixture.snapshot.services = { Trakt: { status: "SignedOut", connected: false }, Nuvio: nuvio };
  fixture.snapshot.settings.source = "Trakt";
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "SignedOut", label: "Trakt" });
  assert.equal(connect.hidden, false);
  fixture.snapshot.settings.source = null;
  fixture.snapshot.services.Plex = nuvio;
  runInContext("playback()", fixture);
  assert.equal(connect.hidden, true);
  fixture.snapshot.settings.source = "Nuvio";
  runInContext("playback()", fixture);
  assert.deepEqual(badge, { state: "Checking", label: "Nuvio" });
});

test("idle shortcut follows custom priority while playback and manual choices take precedence", () => {
  const context = createContext({
    nuvio: {phase:"disconnected"},
    state: {settings:{source_priority:["Kodi", "Plex"]}, services:{Plex:{connected:true}, Kodi:{connected:true}}},
  });
  runInContext(script.slice(script.indexOf("function needsNuvioState"), script.indexOf("function playback()")), context);
  const selected = () => runInContext("displayedSource(state)", context);
  assert.equal(selected(), "Kodi");
  context.state.services.Plex.issue = "unavailable";
  assert.equal(selected(), "Plex");
  context.state.settings.source = "Kodi";
  assert.equal(selected(), "Kodi");
  context.state.settings.source = null;
  context.state.playback = {source:"Plex"};
  assert.equal(selected(), "Plex");
});

test("priority save serializes one complete draft and does not close a reopened editor", async () => {
  const nodes = {};
  const writes = [];
  let finish;
  const context = createContext({
    $: id => nodes[id] ??= {addEventListener(event, fn) { this[event] = fn; }},
    snapshot: {settings:{source:"Plex"}}, text() {},
    act: work => work(), send(action, payload) {
      writes.push(JSON.parse(JSON.stringify({action, ...payload})));
      return new Promise(resolve => { finish = resolve; });
    },
  });
  runInContext(script.slice(script.indexOf("const defaultPriority ="), script.indexOf('$("select-source").addEventListener')), context);
  nodes["priority-reset"].click();
  nodes["prefer-playing"].change({target:{checked:true}});
  assert.equal(writes.length, 0);
  const first = nodes["priority-save"].click();
  await nodes["priority-save"].click();
  assert.deepEqual(writes, [{action:"source_priority", order:["Nuvio","Plex","Jellyfin","Emby","Kodi","Trakt"], prefer_playing:true}]);
  runInContext("priorityDraft = undefined", context);
  finish(true);
  await first;
  assert.equal(context.snapshot.settings.source, "Plex");
  assert.equal(runInContext("savingPriority", context), false);
});

test("Nuvio presents a Connect button and keeps the bundled official icon", async () => {
  assert.match(html, /id="nuvio-row">\s*<img src="assets\/nuvio\.png" alt=""><div><strong>Nuvio<\/strong>/);
  assert.match(html, /id="nuvio-connect"[^>]*>Connect<\/button>/);
  assert.doesNotMatch(html, /Tracking Add-ons and enable ReelSignal/);
  const form = html.split('id="nuvio-form"')[1].split("</form>")[0];
  assert.doesNotMatch(form, /type="checkbox"/);
  assert.match(form, /type="submit"[^>]*>Connect<\/button>/);
  const icon = await readFile(new URL("../ui/assets/nuvio.png", import.meta.url));
  assert.equal(icon.subarray(1, 4).toString(), "PNG");
});

test("Nuvio explains each phase and only reveals the current private link on request", () => {
  const nodes = new Map();
  const element = (id) => {
    if (!nodes.has(id)) nodes.set(id, { dataset: {}, setAttribute() {} });
    return nodes.get(id);
  };
  const fixture = createContext({
    $: element, snapshot: {}, nuvioDetailsOpen: true, nuvioBusy: false, renderPlaybackHelp() {},
    notice() {},
    text: (id, value) => { element(id).textContent = value; },
  });
  runInContext(script.slice(script.indexOf("function nuvioGuidance"), script.indexOf("function fillOptions")), fixture);
  const steps = new Set();
  for (const [phase, label] of [
    ["disconnected", "Not connected"],
    ["waiting_for_install", "Waiting for installation"],
    ["waiting_for_playback", "Waiting for approval or playback"],
    ["paired_idle", "Waiting for playback"],
    ["connected", "Connected"],
  ]) {
    fixture.nuvio = { phase, link: phase === "disconnected" ? null : "http://fixture.invalid/manifest.json" };
    runInContext("renderNuvio()", fixture);
    assert.equal(element("nuvio-state").textContent, label);
    assert.equal(element("nuvio-connect").textContent, phase === "disconnected" ? "Cancel" : "Manage");
    assert.equal(element("nuvio-link").value, "");
    assert.equal(element("nuvio-private").hidden, true);
    steps.add(element("nuvio-next").textContent);
  }
  assert.equal(steps.size, 5);
  runInContext("showNuvioLink(true)", fixture);
  assert.equal(element("nuvio-link").value, fixture.nuvio.link);
  fixture.nuvio.link = "http://replacement.invalid/manifest.json";
  runInContext("renderNuvio()", fixture);
  assert.equal(element("nuvio-link").value, "");
  assert.equal(element("nuvio-private").hidden, true);
});

test("copying a Nuvio link works while hidden and never exposes a revoked link on fallback", async () => {
  const copied = [];
  const hooks = {};
  let copyHandler;
  const ctx = createContext({
    visibilityGeneration: 1,
    page: "settings", activeTab: "connections", nuvioBusy: false, nuvio: {link: "fixture"},
    $: id => ({hidden:false, addEventListener(event, fn) { hooks[id] = fn; }}),
    navigator: {clipboard: { async writeText(link) { copied.push(link); }}},
    document: {
      addEventListener(name, handler) { assert.equal(name, "copy"); copyHandler = handler; },
      removeEventListener(name, handler) { assert.equal(copyHandler, handler); copyHandler = undefined; },
      execCommand(name) {
        assert.equal(name, "copy");
        copyHandler({preventDefault() {}, clipboardData:{setData(type, link) {
          assert.equal(type, "text/plain");
          copied.push(link);
        }}});
        return true;
      },
    },
    feedback() {},
  });
  runInContext(script.slice(script.indexOf('$("nuvio-copy").addEventListener'), script.indexOf("async function changeReceiver")), ctx);
  await hooks["nuvio-copy"]();
  assert.deepEqual(copied, ["fixture"]);
  ctx.navigator.clipboard = undefined;
  await hooks["nuvio-copy"]();
  assert.deepEqual(copied, ["fixture", "fixture"]);
  assert.equal(copyHandler, undefined);
  ctx.navigator.clipboard = {async writeText() { ctx.visibilityGeneration++; throw new Error("panel hidden"); }};
  await hooks["nuvio-copy"]();
  ctx.navigator.clipboard.writeText = async () => { ctx.nuvio.link = null; throw new Error("clipboard unavailable"); };
  await hooks["nuvio-copy"]();
  assert.deepEqual(copied, ["fixture", "fixture"]);
});

test("Clear Playback is first in General and disabled without active playback", () => {
  const played = [];
  const button = { addEventListener(name, callback) { this[name] = callback; } };
  const fixture = createContext({ $: () => button, act: work => work(), send: action => played.push(action) });
  runInContext(script.match(/\$\("clear-playback"\)\.addEventListener\([^\n]+/)[0], fixture);
  button.click();
  assert.deepEqual(played, ["clear_playback"]);
  const general = html.split('id="general"')[1].split('id="connections"')[0];
  assert.match(general.match(/<(button|input|select)\b[^>]*>/)[0], /id="clear-playback"[^>]*disabled/);
  assert.doesNotMatch(html.split('id="playing"')[1].split('id="idle"')[0], /clear-playback/);
  runInContext(script.match(/\$\("clear-playback"\)\.disabled = [^;]+;/)[0], Object.assign(fixture, { item: null, demo: false }));
  assert.equal(button.disabled, true);
  runInContext(script.match(/\$\("clear-playback"\)\.disabled = [^;]+;/)[0], Object.assign(fixture, { item: {}, demo: false }));
  assert.equal(button.disabled, false);
  runInContext(script.match(/\$\("clear-playback"\)\.disabled = [^;]+;/)[0], Object.assign(fixture, { item: {}, demo: true }));
  assert.equal(button.disabled, true);
});

test("Home only shows portrait artwork that can render at native pixel density", () => {
  const fixture = createContext({});
  runInContext(script.match(/function sharpPortrait\([\s\S]*?\n\}/)[0], fixture);
  for (const [width, height, scale, expected] of [
    [500, 750, 2, true], [128, 192, 2, true], [60, 90, 1, true],
    [60, 90, 2, false], [750, 500, 1, false], [0, 0, 2, false],
  ]) {
    assert.equal(runInContext(`sharpPortrait(${width}, ${height}, 60, 90, ${scale})`, fixture), expected);
  }
  assert.doesNotMatch(html, /backdrop-image|cinema-art/);
  assert.equal((html.match(/id="poster-image"/g) || []).length, 1);
});

test("timed Discord snooze shows seconds and survives panel reopening", () => {
  const context = createContext({});
  for (const name of ["timeLabel", "snoozeDetail"]) {
    const declaration = script.match(new RegExp("function " + name + "\\([\\s\\S]*?\\n\\}"))[0];
    runInContext(declaration, context);
  }
  assert.equal(runInContext("snoozeDetail({ settings: { snooze: {kind: 'timed', until: 4000} } }, 400000)", context), "1:00:00 remaining");
  assert.equal(runInContext("snoozeDetail({ settings: { snooze: {kind: 'timed', until: 4000} } }, 400999)", context), "1:00:00 remaining");
  assert.equal(runInContext("snoozeDetail({ settings: { snooze: {kind: 'timed', until: 4000} } }, 401000)", context), "59:59 remaining");
  assert.equal(runInContext("snoozeDetail({ settings: { snooze: {kind: 'timed', until: 4000} } }, 4000000)", context), "Ending snooze…");
});

test("temporary feedback reuses the action button, then clears without leaving a visible row", () => {
  const nodes = {
    result: { textContent: "", dataset: { button: "action", defaultLabel: "Test Connection", successLabel: "✓ Connected" } },
    action: { textContent: "Test Connection", dataset: {} },
  };
  const timers = new Map();
  let next = 0;
  const context = createContext({
    $: (id) => nodes[id],
    text: (id, value) => { nodes[id].textContent = value; },
    clearTimeout: (id) => timers.delete(id),
    setTimeout: (fn, delay) => { assert.equal(delay, 4500); timers.set(++next, fn); return next; },
  });
  const definition = script.match(/const feedbackTimers = new Map\(\);[\s\S]*?(?=\nfunction values\()/)[0];
  runInContext(definition, context);
  runInContext('feedback("result", "Checking Discord…", "pending")', context);
  assert.equal(nodes.action.textContent, "Checking…");
  assert.equal(nodes.result.dataset.visible, "false");
  runInContext('feedback("result", "Discord desktop replied.", "success")', context);
  assert.equal(nodes.action.textContent, "✓ Connected");
  assert.equal(nodes.result.textContent, "Discord desktop replied.");
  assert.equal(nodes.result.dataset.visible, "false");
  assert.equal(timers.size, 1);
  [...timers.values()][0]();
  assert.equal(nodes.action.textContent, "Test Connection");
  assert.equal(nodes.result.textContent, "");
  assert.equal(nodes.result.dataset.visible, "false");
  assert.equal(timers.size, 0);
  runInContext('feedback("result", "Could not connect to Discord.", "error")', context);
  assert.equal(nodes.result.dataset.visible, "true");
  assert.equal(nodes.result.textContent, "Could not connect to Discord.");
  assert.equal(timers.size, 0);
});

test("language selection follows supported system preferences and falls back safely", async () => {
  const catalogue = await readFile(new URL("../ui/i18n.js", import.meta.url), "utf8");
  const context = createContext();
  runInContext(catalogue, context);
  assert.equal(runInContext('ReelI18n.resolve("system", ["es-ES", "en-GB"])', context), "es");
  assert.equal(runInContext('ReelI18n.resolve("system", ["vi-VN", "en-US"])', context), "vi");
  assert.equal(runInContext('ReelI18n.resolve("en", ["vi-VN"])', context), "en");
  assert.equal(runInContext('ReelI18n.resolve("vi", ["en-US"])', context), "vi");
  assert.equal(runInContext('ReelI18n.translate("vi", "Test Connection")', context), "Kiểm tra kết nối");
  assert.equal(runInContext('ReelI18n.translate("vi", "Sign In with QR Code")', context), "Đăng nhập bằng mã QR");
  assert.match(script, /snapshot\?\.system_locale/);
  assert.equal(runInContext('ReelI18n.resolve("system", ["ar-EG", "fr-FR"])', context), "fr");
  assert.equal(runInContext('ReelI18n.resolve("system", ["ja-JP"])', context), "en");
  assert.equal(runInContext('ReelI18n.resolve("en", ["fr-FR"])', context), "en");
  assert.equal(runInContext('ReelI18n.translate("es","Connect")', context), "Conectar");
  assert.equal(runInContext('ReelI18n.translate("fr","Test Connection")', context), "Tester la connexion");
  assert.equal(runInContext('ReelI18n.translate("fr","Unrecognised provider error")', context), "Unrecognised provider error");
  assert.match(script, /literalActivityIds = new Set\(\["title", "subtitle", "episode-detail", "discord-preview-app"/);
  assert.match(script, /literalActivityIds\.has\(id\) \? value : t\(value\)/);
});

test("translation catalogue covers all locales and composed backend messages", async () => {
  const catalogue = await readFile(new URL("../ui/i18n.js", import.meta.url), "utf8");
  const context = createContext();
  runInContext(catalogue, context);
  const parseCatalogue = source => JSON.parse(source.split("const entries = ")[1].split(/;\r?\n/)[0]);
  const strings = parseCatalogue(catalogue);
  for (const [, message] of guide.matchAll(/"([A-Z][^"\n]+[.…])"/g)) {
    assert.ok(strings[message], "Missing playback help translation for " + message);
  }
  const unix = catalogue.replace(/\r\n/g, "\n");
  assert.deepEqual(parseCatalogue(unix), strings);
  assert.deepEqual(parseCatalogue(unix.replace(/\n/g, "\r\n")), strings);
  for (const [key, translations] of Object.entries(strings)) {
    assert.equal(translations.length, 3, key);
    assert.ok(translations.every(Boolean), key);
    const placeholders = value => [...value.matchAll(/\{(\w+)\}/g)].map(m=>m[1]).sort();
    for (const value of translations) assert.deepEqual(placeholders(value), placeholders(key), key);
  }
  const samples = [
    "Signed updates are unavailable in this build.",
    "You’re up to date",
    "Version 1.0.0-rc.2 is available.",
    "TMDB returned HTTP 429 Too Many Requests.",
    "TMDB rejected this credential. Your settings were kept.",
    "Could not reach Trakt. Check your connection and try again.",
    "Could not open the browser for Plex sign-in.",
    "Verified package saved in Downloads. Quit ReelSignal, run sudo apt install ./ReelSignal-v1.0.0-linux-x86_64-deb.deb from Downloads, then reopen ReelSignal.",
    "Could not read the saved Nuvio pairing.",
    "Discord desktop is unavailable.",
  ];
  const translate = (language, message) => runInContext(`ReelI18n.translate(${JSON.stringify(language)}, ${JSON.stringify(message)})`, context);
  for (const language of ["es", "fr", "vi"]) {
    for (const sample of samples) assert.notEqual(translate(language, sample), sample, `${language}: ${sample}`);
    assert.ok(translate(language, samples[2]).includes("1.0.0-rc.2"));
    assert.ok(translate(language, samples[3]).includes("TMDB"));
    assert.ok(translate(language, samples[7]).includes("sudo apt install ./ReelSignal-v1.0.0-linux-x86_64-deb.deb"));
    assert.equal(translate(language,"Trakt"), "Trakt");
    assert.equal(translate(language,"Discord"), "Discord");
    assert.equal(translate(language,"Unknown provider-specific error"), "Unknown provider-specific error");
  }
  assert.equal(translate("vi", samples[0]), "Bản dựng này không hỗ trợ cập nhật có chữ ký.");
  assert.equal(translate("en",samples[2]), samples[2]);
  assert.equal(translate("vi", "Movie on Nuvio"), "Phim lẻ trên Nuvio");
  const fn = script.match(/function displayPlaybackTitle\(item, metadata\) \{[\s\S]*?\n\}/)[0];
  const titles = createContext({ t: value => translate("vi", value) });
  runInContext(fn, titles);
  assert.equal(runInContext('displayPlaybackTitle({source:"Nuvio",title:"Movie on Nuvio",content:{kind:"movie"}}, {})',titles), "Phim lẻ trên Nuvio");
  assert.equal(runInContext('displayPlaybackTitle({source:"Nuvio",title:"Movie on Nuvio",content:{kind:"movie"}}, {title:"Movie on Nuvio"})',titles), "Movie on Nuvio");
});

test("Nuvio suggests discovered hostnames in Advanced without overwriting manual edits", () => {
  const local = { value: "", dataset: {} };
  const tv = { value: "", dataset: {} };
  const elements = {
    "nuvio-form": { elements: { local, tv } },
    "nuvio-interface": { value: "10.42.0.10" },
    "nuvio-device": { value: "10.42.0.20" },
  };
  const context = createContext({
    $: (id) => elements[id],
    nuvioNetworks: {
      host_hint: { address: "10.42.0.10", hostname: "computer.local" },
      devices: [{ interface: "10.42.0.10", address: "10.42.0.20", hostname: "tv.local" }],
    },
  });
  runInContext(script.match(/function selectedNuvioSettings\(\) \{[\s\S]*?(?=\nfunction syncNuvioStart)/)[0], context);
  const automatic = runInContext("selectedNuvioSettings()", context);
  assert.equal(automatic.local, "computer.local");
  assert.equal(automatic.tv, "tv.local");
  assert.equal(automatic.localFallback, "10.42.0.10");
  assert.equal(automatic.tvFallback, "10.42.0.20");
  runInContext("suggestNuvioAddresses()", context);
  assert.equal(local.value, "computer.local");
  assert.equal(tv.value, "tv.local");
  tv.value = "10.42.0.33";
  const updated = { interface: "10.42.0.10", address: "10.42.0.20", hostname: "other-tv.local" };
  context.nuvioNetworks.devices = [updated];
  runInContext("suggestNuvioAddresses()", context);
  assert.equal(tv.value, "10.42.0.33");
  context.nuvioNetworks.host_hint = null;
  context.nuvioNetworks.devices[0].hostname = null;
  const ipFallback = runInContext("selectedNuvioSettings()", context);
  assert.equal(ipFallback.local, "10.42.0.10");
  assert.equal(ipFallback.tv, "10.42.0.20");
  assert.match(script, /const settings = \$\("nuvio-manual"\)\.open \? values\(form\) : selectedNuvioSettings\(\)/);
});

test("Nuvio can search again without overlapping requests or overwriting manual addresses", async () => {
  assert.match(html, /id="nuvio-search-again"[^>]*type="button"[^>]*>Search Again<\/button>/);
  const local = { value: "", dataset: {} };
  const tv = { value: "10.42.0.33", dataset: {} };
  const select = () => ({
    value: "", options: [],
    replaceChildren() { this.options = []; this.value = ""; },
    add(option) { if (!this.options.length) this.value = option.value; this.options.push(option); },
  });
  const nodes = {
    "nuvio-form": { elements: { local, tv } },
    "nuvio-interface": select(), "nuvio-device": select(),
    "nuvio-interface-choice": {}, "nuvio-device-choice": {},
    "nuvio-start": {}, "nuvio-manual": { open: false },
    "nuvio-search-again": {}, "nuvio-discovery": {},
  };
  let resolve, calls = 0;
  const context = createContext({
    $: id => nodes[id], nuvioScanning: false, nuvioBusy: false,
    text: (id, value) => { nodes[id].textContent = value; },
    invoke: () => { calls++; return new Promise(r => { resolve = r; }); },
    Option: class { constructor(label, value) { this.label = label; this.value = value; } },
  });
  runInContext("let nuvioNetworks;\n" + script.slice(script.indexOf("function fillOptions"), script.indexOf('$("nuvio-connect").addEventListener')), context);
  const network = { name: "Ethernet", address: "10.42.0.10" };
  const first = runInContext("discoverNuvio()", context);
  assert.equal(nodes["nuvio-search-again"].disabled, true);
  await runInContext("discoverNuvio()", context);
  assert.equal(calls, 1);
  resolve({ interfaces: [network], devices: [] });
  await first;
  assert.equal(nodes["nuvio-search-again"].disabled, false);
  assert.match(nodes["nuvio-discovery"].textContent, /No supported playback devices/);
  const second = runInContext("discoverNuvio()", context);
  resolve({ interfaces: [network], devices: [{ name: "TV", address: "10.42.0.20", interface: network.address }] });
  await second;
  assert.equal(calls, 2);
  assert.equal(nodes["nuvio-device"].value, "10.42.0.20");
  assert.equal(nodes["nuvio-start"].disabled, false);
  assert.equal(tv.value, "10.42.0.33");
  const replacement = { name: "Den", address: "10.42.0.20", interface: network.address };
  for (const devices of [[replacement], [replacement], [replacement, {...replacement, address: "10.42.0.21"}]]) {
    const scan = runInContext("discoverNuvio()", context);
    resolve({interfaces:[network], devices});
    await scan;
    assert.equal(nodes["nuvio-device"].value, "");
    assert.equal(nodes["nuvio-start"].disabled, true);
  }
  const labels = nodes["nuvio-device"].options.map(item => item.label);
  assert.deepEqual(labels, ["Choose a playback device", "Den (10.42.0.20)", "Den (10.42.0.21)"]);
  for (const node of Object.values(nodes)) {
    node.addEventListener = function (name, handler) { this[name] = handler; };
  }
  runInContext(script.slice(script.indexOf('$("nuvio-interface").addEventListener'), script.indexOf('$("nuvio-copy").addEventListener')), context);
  nodes["nuvio-device"].value = replacement.address;
  nodes["nuvio-device"].change();
  assert.equal(nodes["nuvio-start"].disabled, false);
  const scan = runInContext("discoverNuvio()", context);
  nodes["nuvio-manual"].open = true;
  tv.value = "";
  tv.name = "tv";
  nodes["nuvio-form"].input({ target: tv });
  resolve({interfaces:[network], devices:[replacement]});
  await scan;
  assert.equal(nodes["nuvio-device"].value, replacement.address);
  assert.equal(tv.value, "");
  assert.equal(nodes["nuvio-start"].disabled, true);
  tv.value = "playback.local";
  nodes["nuvio-form"].input({ target: tv });
  assert.equal(nodes["nuvio-start"].disabled, false);
  const pending = runInContext("discoverNuvio()", context);
  assert.equal(nodes["nuvio-start"].disabled, true, "An old interface suggestion must wait for the rescan");
  local.name = "local";
  local.value = "computer.local";
  nodes["nuvio-form"].input({ target: local });
  assert.equal(nodes["nuvio-start"].disabled, false, "Fully manual addresses do not depend on discovery");
  resolve({ interfaces: [], devices: [] });
  await pending;
  assert.equal(local.value, "computer.local");
  assert.equal(tv.value, "playback.local");
  assert.equal(nodes["nuvio-start"].disabled, false);
});

test("automatic server discovery leaves manual address unchanged and is single-flight", async () => {
  const code = script.match(/const mediaDiscovery = new Map\(\);[\s\S]*?\n\}/)[0];
  const elements = new Map();
  const status = { textContent: "" };
  const picker = { hidden: true };
  const select = { replaceChildren(...children) { this.children = children; } };
  const search = { disabled: false };
  elements.set("[data-discovery-status]", status);
  elements.set("[data-discovery-picker]", picker);
  elements.set("[data-discovery-select]", select);
  elements.set("[data-discovery-search]", search);
  const form = { elements: { server: { value: "https://manual.example" } }, querySelector: (selector) => elements.get(selector) };
  let resolve, calls = 0;
  const context = createContext({
    form,
    invoke(name, args) {
      assert.equal(name, "discover_media_servers");
      assert.equal(args.source, "Jellyfin");
      calls++;
      return new Promise(done => { resolve = done; });
    },
    Option: class { constructor(label, value) { Object.assign(this, {label, value}); } },
  });
  runInContext(code, context);
  const initial = runInContext("discoverMedia('Jellyfin', form)", context);
  await runInContext("discoverMedia('Jellyfin', form)", context);
  assert.equal(calls, 1);
  assert.equal(search.disabled, true);
  resolve([{name: "Living room", address: "http://192.168.0.10:8096/"}]);
  await initial;
  assert.equal(form.elements.server.value, "https://manual.example");
  assert.equal(select.children[1].value, "http://192.168.0.10:8096/");
  assert.equal(status.textContent, "Discovered servers · 1");
  assert.equal(picker.hidden, false);
  assert.equal(search.disabled, false);
  select.value = form.elements.server.value = select.children[1].value;
  const rescan = runInContext("discoverMedia('Jellyfin', form)", context);
  resolve([{name: "Living room", address: "http://192.168.0.10:8096/"}]);
  await rescan;
  assert.equal(select.value, form.elements.server.value);
});

test("multiple Plex servers need an explicit choice that survives renames and reordering", () => {
  const select = { value: "", dataset: {}, replaceChildren(...options) {
    this.options = options;
    this.value = options[0]?.value ?? "";
  } };
  const context = createContext({
    $: () => select, uiLanguage: "en",
    Option: class { constructor(label, value) { Object.assign(this, {label, value}); } },
  });
  runInContext(script.match(/function renderPlexServers\([\s\S]*?\n\}/)[0], context);
  const first = {name:"First", id:"first"};
  const second = {name:"Second", id:"second"};
  context.renderPlexServers([first, second]);
  assert.equal(select.value, "");
  assert.match(html, /<select id="plex-server" required/);
  select.value = second.id;
  context.renderPlexServers([{...second, name:"New name"}, first]);
  assert.equal(select.value, second.id);
  assert.equal(select.options[1].label, "New name");
  context.renderPlexServers([first]);
  assert.equal(select.value, "");
});

test("connection actions reject duplicate submissions through the final refresh", async () => {
  const pending = new Set();
  let release, finish;
  let attempts = 0;
  const context = createContext({
    pending, localErrors: {}, refreshInFlight: null, snapshot: {},
    rows: new Map(), errors: {}, providerFocus: () => () => {},
    preferences() {}, refresh: () => new Promise(resolve => { finish = resolve; }),
    connect: () => { attempts++; return new Promise(resolve => { release = resolve; }); },
  });
  runInContext(script.match(/async function act\([\s\S]*?\n\}/)[0], context);
  const submit = () => runInContext("act(connect, 'Jellyfin')", context);
  const first = submit();
  void submit();
  assert.equal(attempts, 1);
  release();
  await new Promise(resolve => setImmediate(resolve));
  void submit();
  assert.equal(attempts, 1);
  finish();
  assert.equal(await first, true);
  assert.equal(pending.size, 0);
});

test("switching servers or leaving Jellyfin password sign-in clears the old password", () => {
  const form = {
    elements: { server: { value: "https://first.example" }, username: {}, password: { value: "fixture" } },
    querySelector: () => ({ addEventListener(name, handler) { form[name] = handler; } }),
  };
  const method = { value: "quick", addEventListener(name, handler) { this[name] = handler; } };
  const context = createContext({ $: id => id === "jellyfin-method" ? method : form, text() {} });
  runInContext(script.slice(script.indexOf('for (const source of ["Jellyfin", "Emby", "Kodi"])'), script.indexOf('for (const [source, row] of rows)')), context);
  form.change({ currentTarget: { value: "https://second.example" } });
  assert.equal(form.elements.server.value, "https://second.example");
  assert.equal(form.elements.password.value, "");
  form.elements.password.value = "fixture";
  form.change({ currentTarget: { value: "https://second.example" } });
  assert.equal(form.elements.password.value, "fixture");
  runInContext(script.slice(script.indexOf('$("jellyfin-method").addEventListener'), script.indexOf('$("jellyfin-form").addEventListener')), context);
  method.value = "password";
  method.change();
  assert.equal(form.elements.username.required, true);
  assert.equal(form.elements.password.required, true);
  method.value = "quick";
  method.change();
  assert.equal(form.elements.password.value, "");
  assert.equal(form.elements.username.required, false);
  assert.equal(form.elements.password.required, false);
});

test("editing a server by hand clears masked credentials and outdated discovery selections", () => {
  const forms = new Map();
  for (const name of ["plex", "jellyfin", "emby", "kodi"]) {
    const server = { value: "https://new.example", addEventListener(event, fn) { this[event] = fn; } };
    const picker = name === "plex" ? null : { value: "https://old.example" };
    const field = name === "plex" ? "token" : "password";
    forms.set(name + "-form", {
      elements: { server, [field]: { value: "fixture" } },
      querySelector: () => picker,
    });
  }
  const context = createContext({ $: id => forms.get(id) });
  runInContext(script.slice(script.indexOf('for (const source of ["Plex", "Jellyfin", "Emby", "Kodi"])'),
    script.indexOf('for (const source of ["Jellyfin", "Emby", "Kodi"])')), context);
  for (const form of forms.values()) {
    form.elements.server.input();
    assert.equal((form.elements.token ?? form.elements.password).value, "");
    assert.ok(!form.querySelector()?.value);
  }
});

test("startup defaults and responses from a previous opening cannot replace saved privacy controls", async () => {
  const panel = { inert: true };
  const context = createContext({
    snapshot: undefined, lastOpenRequest: 1, page: "home",
    $: () => panel,
    invoke: async () => ({ settings_ready: false }),
    notice(id, error) { assert.fail(error); },
  });
  runInContext(script.match(/async function readPanelState\([\s\S]*?\n\}/)[0], context);
  await runInContext("readPanelState()", context);
  assert.equal(context.snapshot, undefined);
  context.invoke = async () => ({ settings_ready: true });
  const stale = runInContext("readPanelState()", context);
  context.lastOpenRequest++;
  await stale;
  assert.equal(context.snapshot, undefined);
  assert.equal(panel.inert, true);
});

test("provider controls agree with the snapshot even while Nuvio status is pending", async () => {
  let finish;
  const button = { label: "Cancel" };
  const context = createContext({
    snapshot: { services: { Trakt: { connected: false } } },
    nuvio: { phase: "disconnected" }, button, lastOpenRequest: 1, activeTab:"connections", nuvioBusy:false,
    invoke(command) {
      if (command === "snapshot") return { settings_ready: true, services: { Trakt: { connected: true } }, settings: {} };
      if (command === "nuvio_status") return new Promise(resolve => { finish = resolve; });
      return { checking: false, installing: false };
    },
    applyUiLanguage() {}, playback() {}, renderNuvio() {}, text() {}, $: () => ({}),
    notice(id, error) { assert.fail(error); }, page: "settings",
  });
  runInContext(`function preferences() {
    button.label = snapshot.services.Trakt.connected ? "Disconnect" : "Cancel";
  }` + script.match(/async function readPanelState\([\s\S]*?\n\}/)[0], context);
  const reading = runInContext("readPanelState()", context);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(button.label, "Disconnect");
  finish({ phase: "disconnected" });
  await reading;
});

test("a delayed receiver status cannot restore a private link after disconnect or reopen", async () => {
  for (const reopened of [false, true]) {
    let finish;
    const context = createContext({
      snapshot: {}, nuvio: { phase: "disconnected", link: null }, lastOpenRequest: 1,
      activeTab:"connections", nuvioBusy:false,
      invoke(command) {
        if (command === "snapshot") return { settings_ready: true, settings: {} };
        if (command === "nuvio_status") return new Promise(resolve => { finish = resolve; });
        return {};
      },
      preferences() {}, applyUiLanguage() {}, playback() {}, renderNuvio() {}, text() {}, $: () => ({}),
      notice(id, error) { assert.fail(error); }, page: "settings",
    });
    runInContext(script.match(/async function readPanelState\([\s\S]*?\n\}/)[0], context);
    const reading = runInContext("readPanelState()", context);
    await new Promise(resolve => setImmediate(resolve));
    if (reopened) context.lastOpenRequest++;
    else context.nuvio = { phase: "disconnected", link: null };
    finish({ phase: "waiting_for_install", link: "http://fixture.invalid/manifest.json" });
    await reading;
    assert.equal(context.nuvio.link, null);
  }
});

test("polls only read visible native state and keep live clocks without resetting controls", async () => {
  const calls = [];
  const renders = [];
  const state = { settings_ready: true, services: {}, settings: {}, playback: null };
  const nodes = { settings: { inert: true }, "discord-preview": { open: true } };
  const context = createContext({
    snapshot: undefined, lastOpenRequest: 1, page: "home", activeTab: "general",
    nuvio: { phase: "disconnected" }, nuvioBusy: false,
    $: id => nodes[id] ??= {},
    invoke(command) {
      calls.push(command);
      if (command === "snapshot") return JSON.parse(JSON.stringify(state));
      if (command === "nuvio_status") return { phase: "disconnected" };
      if (command === "status") return { message: "Fixture" };
      assert.fail(command);
    },
    preferences: () => renders.push("preferences"), playback: () => renders.push("playback"),
    clock: () => renders.push("clock"), previewClock: () => renders.push("preview"),
    renderDiscord: () => renders.push("discord"), renderNuvio: () => renders.push("nuvio"),
    applyUiLanguage() {}, text() {}, notice(id, error) { assert.fail(error); },
  });
  runInContext(script.match(/function needsNuvioState\([\s\S]*?\n\}/)[0] +
    script.slice(script.indexOf("let refreshInFlight;"), script.indexOf("async function act(")), context);
  const refresh = async (poll = true) => {
    calls.length = renders.length = 0;
    await runInContext("refresh(" + poll + ")", context);
  };
  await refresh();
  assert.equal(nodes.settings.inert, false);
  assert.deepEqual(calls, ["snapshot", "nuvio_status"]);
  assert.deepEqual(renders, ["playback", "preferences"]);
  await refresh();
  assert.deepEqual(renders, []);
  state.settings.source = "Plex";
  await refresh();
  assert.deepEqual(calls, ["snapshot"]);
  state.playback = { paused_at: null };
  await refresh();
  await refresh();
  assert.deepEqual(calls, ["snapshot"]);
  assert.deepEqual(renders, ["clock"]);
  state.playback.paused_at = 1;
  state.settings.snooze = {kind:"timed", until:999999};
  await refresh();
  await refresh();
  assert.deepEqual(renders, ["discord"]);
  await refresh(false);
  assert.deepEqual(renders, ["playback", "preferences"]);
  context.page = "settings";
  context.activeTab = "connections";
  await refresh();
  assert.deepEqual(calls, ["snapshot", "nuvio_status"]);
  context.nuvioBusy = true;
  await refresh();
  assert.deepEqual(calls, ["snapshot"]);
  context.activeTab = "advanced";
  state.settings.snooze = null;
  state.discord_preview = {activity: {timestamps: {start: 1, end: 42}}};
  await refresh();
  await refresh();
  assert.deepEqual(calls, ["snapshot", "status"]);
  assert.deepEqual(renders, ["preview"]);
  nodes["discord-preview"].open = false;
  await refresh();
  assert.deepEqual(renders, []);
});
