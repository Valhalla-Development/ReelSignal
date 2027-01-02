"use strict";

const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
let snapshot;
let page = "home";
let activeTab = "general";
const tabs = [...document.querySelectorAll('[role="tab"]')];
let nuvio = { phase: "disconnected", link: null };
let nuvioDetailsOpen = false;
let nuvioBusy = false;
let nuvioNetworks;
let nuvioScanning = false;
let height;
let quickWasVisible = false;
const pending = new Set();
const errors = { Trakt: "trakt-error", Plex: "plex-error", Jellyfin: "jellyfin-error", Emby: "emby-error", Kodi: "kodi-error" };
const localErrors = {};
const metadataForm = $("metadata-form");
const tmdbField = metadataForm.elements.tmdb;
const metadataSave = metadataForm.querySelector("button");
let tmdbEdited = false;
const savedKeyMask = "••••••••";
const rows = new Map([...document.querySelectorAll("[data-service]")].map((row) => [row.dataset.service, row]));

document.body.dataset.os = /Windows/i.test(navigator.userAgent) ? "windows" :
  /Macintosh/i.test(navigator.userAgent) ? "macos" : "linux";
const macos = document.body.dataset.os === "macos";
const systemDark = window.matchMedia("(prefers-color-scheme: dark)");
const reduceTransparency = window.matchMedia("(prefers-reduced-transparency: reduce)");
const highContrast = window.matchMedia("(prefers-contrast: more), (forced-colors: active)");
let nativeGlass = false;

// Unit VM fixtures can load panel.js without the browser's translation catalogue.
const localizer = typeof ReelI18n === "undefined" ? null : ReelI18n;
let uiLanguage = "en";
let displayedVersion;
const staticStrings = localizer?.collect(document) || [];
const literalActivityIds = new Set(["title", "subtitle", "episode-detail", "discord-preview-app", "discord-preview-details", "discord-preview-state", "discord-preview-image", "discord-preview-time", "log-text", "quick-code"]);
const t = (value) => localizer?.translate(uiLanguage, value) ?? value;

function applyUiLanguage(choice) {
  const preferred = [snapshot?.system_locale, ...(navigator.languages || [navigator.language || "en"])].filter(Boolean);
  const language = localizer?.resolve(choice, preferred) || "en";
  if (uiLanguage === language) return;
  closeDisconnect();
  uiLanguage = language;
  document.documentElement.lang = language;
  localizer?.apply(staticStrings, language);
  text("heading", { home: "ReelSignal", settings: "Settings", log: "Diagnostic Log" }[page]);
  if (displayedVersion) text("footer-version", t("Version") + " " + displayedVersion);
}


function appearanceState(appearance, osDark, nativeGlass, reduceTransparency, highContrast) {
  const dark = appearance === "midnight" || (appearance !== "daylight" && osDark);
  return {
    palette: dark ? "dark" : "light",
    glass: appearance === "glass" && nativeGlass && !reduceTransparency && !highContrast,
  };
}

function appearance() {
  const selection = snapshot?.settings.appearance || "system";
  const state = appearanceState(selection, systemDark.matches, nativeGlass,
    reduceTransparency.matches, highContrast.matches);
  document.documentElement.dataset.palette = state.palette;
  document.documentElement.dataset.glass = String(state.glass);
}

function refreshNativeGlass() {
  if (!macos) return;
  void invoke("native_glass_available").then((available) => {
    nativeGlass = available;
    appearance();
  }).catch(() => {});
}

for (const preference of [systemDark, reduceTransparency, highContrast]) {
  preference.addEventListener("change", () => {
    appearance();
    refreshNativeGlass();
  });
}
appearance();
refreshNativeGlass();

void invoke("app_version").then((version) => {
  displayedVersion = version;
  text("footer-version", t("Version") + " " + version);
});

function send(action, values = {}) {
  return invoke("perform", { action: { action, ...values } });
}

function text(id, value) {
  const element = $(id);
  const label = literalActivityIds.has(id) ? value : t(value);
  if (element.textContent !== label) element.textContent = label;
}

function notice(id, content) {
  text(id, content || "");
  $(id).hidden = !content;
}

const feedbackTimers = new Map();
function feedback(id, message = "", outcome = "") {
  clearTimeout(feedbackTimers.get(id));
  feedbackTimers.delete(id);
  const status = $(id);
  const button = $(status.dataset.button);
  status.dataset.outcome = outcome;
  // Success and pending feedback reuse the existing button, so the popover
  // keeps exactly the same height and the live region still announces details.
  status.dataset.visible = String(Boolean(message) && outcome !== "success" && outcome !== "pending");
  text(id, message);
  text(status.dataset.button, outcome === "success" ? status.dataset.successLabel :
    outcome === "pending" ? "Checking…" : status.dataset.defaultLabel);
  button.dataset.feedback = outcome;
  if (outcome === "success") {
    feedbackTimers.set(id, setTimeout(() => feedback(id), 4500));
  }
}

function renderTraktDevice() {
  const prompt = snapshot.trakt_device;
  const active = Boolean(prompt);
  const busy = pending.has("Trakt");
  $("trakt-device-prompt").hidden = !active;
  $("trakt-browser-sign-in").disabled = busy || (snapshot.signing_in && !active);
  $("trakt-qr-sign-in").disabled = busy || active;
  $("trakt-device-open").disabled = busy;
  text("trakt-browser-sign-in", snapshot.signing_in && !active ? "Waiting for browser…" : "Sign In to Trakt");
  text("trakt-qr-sign-in", active ? "Waiting for approval…" : "Sign In with QR Code");
  $("trakt-device-code").textContent = prompt?.user_code ?? "";
  if (!active) return;
  const canvas = $("trakt-device-qr");
  if (canvas.dataset.url === prompt.verification_url) return;
  const size = prompt.qr_size;
  const modules = prompt.qr_modules;
  if (!Number.isInteger(size) || size < 21 || size > 177 || modules.length !== size * size) return;
  const scale = 4, quiet = 4;
  canvas.width = canvas.height = (size + quiet * 2) * scale;
  const context = canvas.getContext("2d");
  context.imageSmoothingEnabled = false;
  context.fillStyle = "#ffffff";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = "#000000";
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      if (modules[y * size + x]) context.fillRect((x + quiet) * scale, (y + quiet) * scale, scale, scale);
    }
  }
  canvas.dataset.url = prompt.verification_url;
}

function values(form) {
  return Object.fromEntries(new FormData(form));
}

function panelHeight() {
  const bounds = $("shell").getBoundingClientRect();
  // The OS may cap the viewport at the work area. Measure the active page's
  // natural height too, or the window cannot grow again from a short idle view.
  const scroller = $(page === "log" ? "log-viewer" : page);
  const overflow = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
  return Math.min(560, Math.ceil(bounds.height + overflow) + (macos ? 0 : 1));
}

function sizePanel() {
  const next = panelHeight();
  if (next !== height) {
    height = next;
    void invoke("resize_panel", { height }).catch(console.error);
  }
}

function selectTab(name, focus = false) {
  closeDisconnect();
  if (name !== "connections") showNuvioLink(false);
  activeTab = name;
  for (const tab of tabs) {
    const panel = tab.getAttribute("aria-controls");
    const selected = panel === name;
    tab.setAttribute("aria-selected", selected ? "true" : "false");
    tab.tabIndex = selected ? 0 : -1;
    $(panel).hidden = !selected;
    if (selected && focus) tab.focus({ preventScroll: true });
  }
  $("settings").scrollTop = 0;
  if (page === "settings" && name === "general") void syncLogin(null);
  if (page === "settings" && name !== "general" && snapshot && !$("settings").inert) {
    // Fetch the tab's native status immediately instead of waiting for a poll.
    void refresh();
  }
}

function navigate(view, tab = "general") {
  closeDisconnect();
  if (page === "log" && view !== "log") clearLog();
  const enteringSettings = page === "home" && view === "settings";
  if (view !== "settings") showNuvioLink(false);
  if (view === "settings" && page !== "settings") {
    nuvioDetailsOpen = false;
    $("nuvio-pairing").hidden = true;
    $("nuvio-form").hidden = true;
  }
  page = view;
  $("home").hidden = view !== "home";
  $("settings").hidden = view !== "settings";
  $("log-viewer").hidden = view !== "log";
  $("wordmark").toggleAttribute("hidden", view !== "home");
  $("settings-button").hidden = view !== "home";
  $("back-button").hidden = view === "home";
  text("heading", { home: "ReelSignal", settings: "Settings", log: "Diagnostic Log" }[view]);
  $("panel-footer").dataset.page = view;
  $("footer-version").hidden = view === "home";
  if (view === "settings") selectTab(tab, true);
  notice("home-error", "");
  notice("settings-error", "");
  if (enteringSettings && snapshot) loadApplicationIds();
}

function loadApplicationIds() {
  $("ids-form").elements.movie.value = snapshot.settings.movie_id;
  $("ids-form").elements.series.value = snapshot.settings.series_id;
  $("trakt-client").value = snapshot.settings.trakt_client;
}

function status(button, service, label) {
  button.dataset.status = service;
  button.querySelector("span").textContent = t(label);
  const state = service.replace("SignedOut", "Signed out");
  const description = t(label) + statusSuffix(t(state));
  button.setAttribute("aria-label", description);
  button.title = description;
}

function statusSuffix(state) {
  return state ? " · " + state : "";
}

function discordDetail(state, now = Date.now()) {
  if (state.discord !== "Unavailable") return t(state.discord);
  if (state.discord_retry_at == null) {
    return t(state.discord_issue || "Open Discord desktop to connect.");
  }
  const seconds = Math.ceil((state.discord_retry_at - now) / 1000);
  return seconds > 0 ? t("Retry in") + " " + seconds + "s" : t("Retrying…");
}

function snoozeDetail(state, now = Date.now()) {
  const snooze = state.settings.snooze;
  if (!snooze) return "";
  if (snooze.kind === "timed") {
    const seconds = Math.ceil((snooze.until * 1000 - now) / 1000);
    return seconds > 0 ? timeLabel(seconds) + " " + t("remaining") : t("Ending snooze…");
  }
  return t(state.snooze_needs_resume ? "End snooze to share after restart" : "Until the next title");
}

function renderDiscord() {
  if (!snapshot) return;
  const badge = $("discord-status");
  const detail = discordDetail(snapshot);
  const snooze = snoozeDetail(snapshot);
  const paused = snapshot.playback?.paused_at != null && !snapshot.settings.show_paused;
  const title = t(!snapshot.settings.sharing ? "Discord paused" : snooze ? "Discord snoozed" :
    paused ? "Discord · Private" : "Discord");
  $("snooze-form").hidden = Boolean(snooze) || !snapshot.settings.sharing || snapshot.demo;
  $("resume-sharing").hidden = !snooze || snapshot.demo;
  const warning = snapshot.discord === "Unavailable";
  badge.dataset.status = snapshot.discord === "Unavailable" || (!paused && !snooze && snapshot.settings.sharing)
    ? snapshot.discord : "Private";
  const labelText = snapshot.settings.sharing && snapshot.settings.snooze?.kind === "timed"
    ? t("Discord snoozed") + " · " + snooze.replace(" " + t("remaining"), "")
    : title;
  const badgeLabel = badge.querySelector("span");
  if (badgeLabel.textContent !== labelText) badgeLabel.textContent = labelText;
  const description = [title, paused && snapshot.settings.sharing && !snooze ? t("Paused playback is hidden.") : "",
    snooze, t(snapshot.discord_issue), detail].filter(Boolean);
  const label = [...new Set(description)].join(" · ");
  if (badge.title !== label) badge.title = label;
  if (badge.getAttribute("aria-label") !== label) badge.setAttribute("aria-label", label);
  $("home-discord-warning").hidden = !warning;
  text("home-discord-detail", warning ? detail : "");
  $("discord-connection-card").dataset.status = snapshot.discord;
  text("discord-connection-state", label);
}

// Translate only app-generated tracking placeholders, not genuine titles or the
// Discord payload. Source/title matching prevents unrelated movie names changing.
function displayPlaybackTitle(item, metadata) {
  if (!metadata?.title && item.source === "Nuvio") {
    const fallback = (item.content.kind === "episode" ? "Series on " : "Movie on ") + item.source;
    if (item.title === fallback) return t(fallback);
  }
  return item.title;
}

function playbackConnected(services, selected) {
  return selected ? Boolean(services[selected]?.connected)
    : Object.values(services).some((service) => service.connected);
}

function needsNuvioState({ playback, settings, services }) {
  if (playback) return false;
  if (settings.source) return settings.source === "Nuvio";
  return !Object.entries(services).some(([name, service]) => name !== "Nuvio" && service.connected);
}

function displayedSource(state) {
  const { playback, settings, services } = state;
  if (playback || settings.source) return playback?.source ?? settings.source;
  // The idle prompt and its shortcut must describe the same provider, even
  // if a previous sign-in attempt left another service with an error.
  if (needsNuvioState(state) && nuvio.phase !== "disconnected") return "Nuvio";
  return settings.source_priority?.find(source => services[source]?.issue) ??
    (settings.source_priority || ["Plex", "Jellyfin", "Emby", "Kodi", "Trakt"]).find(service => services[service]?.connected) ??
    Object.keys(services).find(service => services[service].connected) ??
    (nuvio.phase !== "disconnected" ? "Nuvio" : undefined);
}

function playback() {
  const { playback: item, metadata, message, services, settings, demo } = snapshot;
  $("playing").hidden = !item;
  $("clear-playback").disabled = !item || Boolean(demo);
  $("idle").hidden = Boolean(item);
  const waiting = ["waiting_for_install", "waiting_for_playback", "paired_idle"].includes(nuvio.phase);
  const hasConnectedService = playbackConnected(services, settings.source);
  const pendingNuvio = needsNuvioState(snapshot) && (waiting || nuvio.phase === "unavailable");
  const source = displayedSource(snapshot);
  const unavailable = services[source]?.status === "Unavailable";
  const firstRun = !demo && settings.setup_dismissed === false && !hasConnectedService && !pendingNuvio && !unavailable;
  $("connect-source").hidden = firstRun || (!pendingNuvio && hasConnectedService && !unavailable);
  text("connect-source", pendingNuvio ? "Manage Nuvio" : unavailable ? "Playback help" : "Connect a playback service");
  text("idle-text", pendingNuvio ? {
    waiting_for_install: "Finish Nuvio setup",
    waiting_for_playback: "Waiting for Nuvio playback",
    paired_idle: "Waiting for Nuvio playback",
    unavailable: "Nuvio receiver unavailable",
  }[nuvio.phase] : firstRun ? "Connect a playback service" : message);
  notice("idle-hint", firstRun ? (settings.sharing ? "Share what you watch with friends on Discord." :
    "Sharing is off. ReelSignal is not sending activity to Discord.") :
    !pendingNuvio && hasConnectedService && !unavailable && message === "Nothing playing" ? "Start a movie or episode in your player." : "");
  const sourceState = pendingNuvio
    ? (waiting ? "Checking" : "Unavailable")
    : (services[source]?.status ?? "SignedOut");
  status($("source-status"), sourceState, source || "Playback");
  const symbols = { Connected: "tv-outline", Checking: "status-clock", Unavailable: "status-offline", SignedOut: "link" };
  $("idle-icon").setAttribute("href", "#" + (symbols[sourceState] ?? symbols.SignedOut));
  renderDiscord();

  if (item) {
    notice("home-artwork-issue", !snapshot.managed_metadata && !demo && snapshot.tmdb_configured === false
      ? "Add a TMDB credential in Settings for title, artwork and ratings."
      : "");
    const { content } = item;
    const displayTitle = displayPlaybackTitle(item, metadata);
    $("playing").setAttribute("data-paused", String(item.paused_at != null));
    text("watch-state", item.paused_at == null ? "Now watching" : "Paused");
    text("title", displayTitle);
    const type = content.kind === "episode" ? "S" + content.season + " E" + content.number : t("Movie");
    const rating = content.kind === "movie" && metadata.rating && ("★ " + metadata.rating.value.toFixed(1));
    text("subtitle", [item.year, type, item.source, rating].filter(Boolean).join(" · "));
    const episode = content.kind === "episode" ? content.title : "";
    notice("episode-detail", episode);
    const fullTitle = [displayTitle, type, episode].filter(Boolean).join(" · ");
    $("active-link").title = fullTitle;
    $("active-link").setAttribute("aria-label", t(item.paused_at == null ? "Now watching" : "Paused") + " · " +
      t("Open") + " " + fullTitle + " " + t("on") + " " + item.source);
    renderPoster(demo ? "assets/fixture-poster.png" : metadata.poster);
    clock();
  }
}

function sharpPortrait(width, height, frameWidth, frameHeight, scale) {
  if (!frameWidth || !frameHeight || width <= 0 || height <= width) return false;
  const enlargement = Math.min(frameWidth / width, frameHeight / height) * scale;
  return enlargement <= 1;
}

function refreshPoster() {
  const image = $("poster-image");
  const frame = image.parentElement;
  if (!frame?.clientWidth || !frame.clientHeight) return;
  image.hidden = !sharpPortrait(image.naturalWidth, image.naturalHeight,
    frame.clientWidth, frame.clientHeight, window.devicePixelRatio || 1);
}

function renderPoster(path) {
  const image = $("poster-image");
  if ((image.getAttribute("src") ?? "") === (path ?? "")) {
    refreshPoster();
    return;
  }
  image.hidden = true;
  if (path) image.src = path;
  else image.removeAttribute("src");
}

function timeLabel(value) {
  const seconds = Math.floor(Math.max(0, value));
  const minutes = Math.floor(seconds / 60);
  const tail = String(seconds % 60).padStart(2, "0");
  return minutes < 60 ? minutes + ":" + tail :
    Math.floor(minutes / 60) + ":" + String(minutes % 60).padStart(2, "0") + ":" + tail;
}

function clock() {
  const current = snapshot?.playback;
  if (!current) return;
  const duration = Math.max(1, current.end - current.start);
  const elapsed = Math.min(duration, Math.max(0, current.paused_at ?? (Date.now() / 1000 - current.start)));
  const progress = $("played");
  progress.value = elapsed / duration;
  const position = timeLabel(elapsed);
  const length = timeLabel(duration);
  text("elapsed", position);
  text("duration", length);
  progress.setAttribute("aria-valuetext", position + " " + t("of") + " " + length);
}

function renderPlexServers(discovered) {
  const select = $("plex-server");
  const signature = JSON.stringify([uiLanguage, discovered]);
  if (select.dataset.options === signature) return;
  const previous = select.value;
  const options = discovered.map(server => new Option(server.name, server.id));
  if (discovered.length > 1 || (previous && !discovered.some(server => server.id === previous))) {
    options.unshift(new Option(t("Choose a server"), ""));
  }
  select.replaceChildren(...options);
  if (discovered.some(server => server.id === previous)) select.value = previous;
  select.dataset.options = signature;
}

function preferences() {
  const { services, settings, tmdb_saved: saved, quick_code: quick, startup_issue: issue, demo } = snapshot;
  $("source-picker").hidden = false;
  if (!pendingChoices.has("select-source")) $("select-source").value = settings.source || "";
  renderPriority();
  renderVisibility();
  $("discord-test").disabled = demo || discordTesting;
  renderPresencePreview();
  const playerConnected = playbackConnected(services, settings.source);
  $("first-run-setup").hidden = demo || settings.setup_dismissed !== false;
  $("setup-finish").hidden = demo || settings.setup_dismissed !== false;
  text("open-setup", playerConnected ? "Setup Guide" : "Set Up ReelSignal");
  text("skip-setup", playerConnected ? "Finish Setup" : "Skip");
  const received = Boolean(snapshot.playback);
  const linked = snapshot.discord === "Connected";
  text("setup-playback-step", received ? "✓" : "1");
  text("setup-discord-step", linked ? "✓" : "2");
  $("setup-playback-step").classList.toggle("complete", received);
  $("setup-discord-step").classList.toggle("complete", linked);
  $("setup-connect").classList.toggle("primary", !playerConnected);
  $("setup-finish").classList.toggle("primary", playerConnected && linked);
  $("setup-finish").classList.toggle("text-button", !playerConnected || !linked);
  text("setup-discord-state", snapshot.discord === "Connected"
    ? "Discord desktop connected." : "Open Discord desktop in this session.");
  text("setup-playback-state", snapshot.playback
    ? "ReelSignal has received playback." : playerConnected
      ? "Start playback in your connected service." : "Connect one of your playback services.");
  applyUiLanguage(settings.ui_language);
  if (!pendingChoices.has("ui-language")) $("ui-language").value = settings.ui_language || "system";
  if (!pendingChoices.has("appearance")) $("appearance").value = settings.appearance || "system";
  appearance();
  if (!pendingChoices.has("sharing")) $("sharing").checked = settings.sharing;
  if (!pendingChoices.has("show-paused")) $("show-paused").checked = settings.show_paused;
  applyCatalogueSettings(snapshot);
  refreshTmdbField(saved);
  renderNuvio();
  if (disconnectSource && (demo || (disconnectSource !== "Nuvio" && !services[disconnectSource].connected))) closeDisconnect();
  if (services.Trakt.connected) $("trakt-form").hidden = true;
  renderTraktDevice();
  const discovered = snapshot.plex_servers || [];
  renderPlexServers(discovered);
  $("plex-server-form").hidden = discovered.length === 0;
  $("plex-sign-in").hidden = discovered.length > 0;
  $("plex-sign-in").disabled = snapshot.plex_signing_in || pending.has("Plex");
  $("plex-legacy-sign-in").disabled = snapshot.plex_signing_in || pending.has("Plex");
  text("plex-sign-in", snapshot.plex_signing_in ? "Waiting for browser…" : "Sign In to Plex");
  if (services.Plex.connected && !$("plex-setup").hidden) closePlexSetup();
  $("quick-instructions").hidden = !quick;
  text("jellyfin-submit", $("jellyfin-method").value === "password" ? "Sign In to Jellyfin" : "Get Quick Connect Code");
  text("quick-code", quick || "");
  if (quick && !quickWasVisible) $("jellyfin-form").hidden = true;
  quickWasVisible = Boolean(quick);
  notice("app-issue", issue);
  notice("artwork-issue", snapshot.managed_metadata
    ? snapshot.metadata_access?.issue || snapshot.metadata.artwork_issue
    : snapshot.tmdb_configured === false && !demo
    ? "Add a TMDB credential for artwork and ratings. Playback works without it."
    : snapshot.metadata.artwork_issue);
  for (const [name, row] of rows) {
    const service = services[name];
    const waiting = (name === "Trakt" && snapshot.signing_in) ||
      (name === "Plex" && snapshot.plex_signing_in);
    const status = row.querySelector(".provider-status");
    status.dataset.status = service.status;
    status.textContent = t(waiting ? (name === "Trakt" && snapshot.trakt_device ? "Waiting for approval" : "Waiting for browser") : service.status.replace("SignedOut", "Signed out"));
    const button = row.querySelector(".connection");
    const editing = name === "Plex" && !$("plex-setup").hidden ||
      name === "Trakt" && !$("trakt-form").hidden || name === "Jellyfin" && quick ||
      name === "Jellyfin" && !$("jellyfin-form").hidden || name === "Emby" && !$("emby-form").hidden || name === "Kodi" && !$("kodi-form").hidden;
    button.textContent = t(pending.has(name) ? "Working…" :
      service.connected ? "Disconnect" : editing || waiting ? "Cancel" : "Connect");
    button.setAttribute("aria-label", button.textContent + " · " + name);
    if (service.connected) {
      // A browser approval can complete after a previous attempt failed.
      if (button.hasAttribute("aria-expanded")) delete localErrors[name];
      button.removeAttribute("aria-expanded");
    } else button.setAttribute("aria-expanded", String(Boolean(editing)));
    button.disabled = pending.has(name) || demo;
    // Inert keeps the submitted destination and credentials together without
    // excluding any of the controls from FormData.
    const setup = $(name === "Plex" ? "plex-setup" : name.toLowerCase() + "-form");
    setup.inert = button.disabled;
    if (pending.has(name)) setup.setAttribute("aria-busy", "true");
    else setup.removeAttribute("aria-busy");
    const issue = name === "Trakt" ? snapshot.trakt_issue : name === "Jellyfin" ? snapshot.jellyfin_issue : null;
    notice(errors[name], localErrors[name] || issue || service.issue);
  }
  for (const name of ["Plex", "Jellyfin", "Emby"]) {
    const id = name.toLowerCase();
    const filter = $(id + "-device-filter");
    const select = $(id + "-device");
    const selected = settings.device_filters?.[name] || "";
    const choices = snapshot.playback_devices?.[name] || [];
    filter.hidden = !services[name].connected;
    select.disabled = demo || pending.has(name);
    if (pendingChoices.has(select.id)) continue;
    const options = [{id: "", name: "Any device", localize: true}, ...choices];
    if (selected && !choices.some((choice) => choice.id === selected)) {
      options.push({id: selected, name: "Selected device (offline)", localize: true});
    }
    const signature = JSON.stringify([uiLanguage, options]);
    if (select.dataset.options !== signature) {
      select.dataset.options = signature;
      select.replaceChildren(...options.map((choice) => new Option(choice.localize ? t(choice.name) : choice.name, choice.id)));
    }
    if (select.value !== selected) select.value = selected;
  }
}

let discordTesting = false;

function previewClock(timestamps) {
  const meter = $("discord-preview-progress");
  const duration = Math.max(1, timestamps.end - timestamps.start);
  const elapsed = Math.min(duration, Math.max(0, Date.now() / 1000 - timestamps.start));
  meter.value = elapsed / duration;
  const label = timeLabel(elapsed) + " / " + timeLabel(duration);
  meter.setAttribute("aria-valuetext", label);
  text("discord-preview-time", label);
}

function renderPresencePreview() {
  const preview = snapshot.discord_preview;
  $("discord-preview-card").hidden = !preview;
  const muted = !snapshot.settings.sharing || snapshot.settings.snooze ||
    (snapshot.playback?.paused_at != null && !snapshot.settings.show_paused);
  text("discord-preview-status", preview ?
    (snapshot.discord === "Connected" ? "Activity sent to Discord" : "Activity ready · Discord unavailable")
    : muted ? "Sharing is paused." : "Start playback to preview the Discord activity.");
  if (!preview) return;
  const activity = preview.activity;
  const art = activity.assets.large_image;
  const image = $("discord-preview-art");
  const source = art === "reelsignal_playback" ? "assets/discord-playback.png" :
    art?.startsWith("https://image.tmdb.org/") ? art : "";
  image.hidden = !source;
  if (source && image.getAttribute("src") !== source) image.setAttribute("src", source);
  text("discord-preview-app", (activity.type === 3 ? "Watching " : "") + preview.application);
  text("discord-preview-details", activity.details);
  notice("discord-preview-state", activity.state);
  const timestamps = activity.timestamps;
  $("discord-preview-progress").hidden = !timestamps;
  $("discord-preview-time").hidden = !timestamps;
  if (timestamps) previewClock(timestamps);
  else text("discord-preview-time", "");
  const small = $("discord-preview-small-art");
  const smallSource = activity.assets.small_image === "pause" ? "assets/discord-pause.png" :
    activity.assets.small_image?.startsWith("https://image.tmdb.org/") ? activity.assets.small_image : "";
  small.hidden = !smallSource;
  if (smallSource && small.getAttribute("src") !== smallSource) small.src = smallSource;
  $("discord-preview-artwork").hidden = !source && !smallSource;
  notice("discord-preview-image", activity.assets.small_text);
  const buttons = $("discord-preview-buttons");
  const entries = activity.buttons || [];
  buttons.hidden = entries.length === 0;
  const labels = entries.map((entry) => entry.label);
  if (buttons.dataset.labels !== JSON.stringify(labels)) {
    buttons.dataset.labels = JSON.stringify(labels);
    buttons.replaceChildren(...labels.map((label, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = label;
      button.addEventListener("click", () => void act(() => invoke("open_presence_link", { index })));
      return button;
    }));
  }
}

let refreshInFlight;
let lastUpdate;
function refresh(poll = false) {
  if (!refreshInFlight) {
    refreshInFlight = readPanelState(poll).finally(() => { refreshInFlight = undefined; });
  }
  return refreshInFlight;
}

async function readPanelState(poll = false) {
  const opening = lastOpenRequest;
  try {
    // Update the controls and their click handlers' state in the same turn.
    // Receiver status may wait on discovery or a pairing operation.
    const next = await invoke("snapshot");
    if (!next.settings_ready || opening !== lastOpenRequest) return;
    const first = !snapshot || $("settings").inert;
    // Reconcile controls after every action, even a rejected save. An
    // unchanged background poll only needs to advance visible clocks.
    const changed = first || !poll || JSON.stringify(snapshot) !== JSON.stringify(next);
    if (changed) {
      snapshot = next;
      if (first && page === "settings") loadApplicationIds();
      $("settings").inert = false;
      applyUiLanguage(snapshot.settings.ui_language);
      playback();
      preferences();
    } else {
      if (page === "home" && snapshot.playback && snapshot.playback.paused_at == null) clock();
      if (snapshot.discord_retry_at != null || snapshot.settings.snooze?.kind === "timed") renderDiscord();
      const timestamps = snapshot.discord_preview?.activity.timestamps;
      if (timestamps && page === "settings" && activeTab === "advanced" && $("discord-preview").open) {
        previewClock(timestamps);
      }
    }
    const connections = page === "settings" && activeTab === "connections";
    if (!snapshot.demo && !nuvioBusy && (connections || (page === "home" && needsNuvioState(snapshot)))) {
      const previous = nuvio;
      const receiver = await invoke("nuvio_status");
      // A completed pairing change replaces this object. An older status
      // request must never put a revoked private link back in the panel.
      if (opening !== lastOpenRequest || previous !== nuvio || nuvioBusy) return;
      if (JSON.stringify(previous) !== JSON.stringify(receiver)) {
        nuvio = receiver;
        if (["waiting_for_install", "waiting_for_playback"].includes(previous.phase) && ["connected", "paired_idle"].includes(nuvio.phase)) nuvioDetailsOpen = false;
        if (disconnectSource === "Nuvio" && (!nuvioDetailsOpen || previous.link !== nuvio.link || nuvio.phase === "disconnected")) closeDisconnect();
        renderNuvio();
        if (!snapshot.playback && previous.phase !== nuvio.phase) playback();
      }
    }
    if (page !== "settings" || activeTab !== "advanced") return;
    const update = await invoke("status");
    if (opening !== lastOpenRequest) return;
    if (!changed && JSON.stringify(lastUpdate) === JSON.stringify(update)) return;
    lastUpdate = update;
    $("update-check").disabled = update.checking || update.installing || snapshot.demo;
    $("update-install").hidden = !update.available;
    $("update-install").disabled = update.checking || update.installing || snapshot.demo;
    text("update-check", update.checking ? "Checking…" : "Check for Updates");
    text("update-install", update.installing ? "Working…" :
      update.manual ? "Download Verified Package" : "Install and Relaunch");
    text("update-message", update.message);
  } catch (error) {
    if (opening !== lastOpenRequest) return;
    notice(page === "home" ? "home-error" : "settings-error", String(error));
  }
}

// Disabling an active form can leave keyboard focus on the document. Restore
// it only if the user has stayed with this card in this panel presentation.
function providerFocus(row, errorId) {
  const opening = lastOpenRequest;
  const card = row.closest("article");
  const hadFocus = card.contains(document.activeElement);
  return () => {
    if (opening !== lastOpenRequest || page !== "settings" || activeTab !== "connections") return;
    const lostFocus = document.activeElement === document.body;
    if (!lostFocus && !card.contains(document.activeElement)) return;
    if (hadFocus && (lostFocus || !document.activeElement.getClientRects().length)) {
      row.querySelector(".connection").focus();
    }
    if (!$(errorId).hidden) $(errorId).scrollIntoView({ block: "nearest" });
  };
}

async function act(work, provider) {
  let restoreFocus;
  if (provider) {
    if (!snapshot || snapshot.demo || pending.has(provider)) return false;
    restoreFocus = providerFocus(rows.get(provider), errors[provider]);
    pending.add(provider);
    delete localErrors[provider];
    preferences();
  } else {
    notice("settings-error", "");
  }
  let succeeded = false;
  try {
    await work();
    succeeded = true;
  } catch (error) {
    if (provider) localErrors[provider] = String(error);
    else notice(page === "home" ? "home-error" : "settings-error", String(error));
  } finally {
    if (refreshInFlight) await refreshInFlight;
    await refresh();
    if (provider) {
      pending.delete(provider);
      preferences();
      restoreFocus();
    }
  }
  return succeeded;
}

// Discovery runs separately from sign-in and never overwrites an entered server URL.
const mediaDiscovery = new Map();
async function discoverMedia(source, form) {
  if (mediaDiscovery.get(source)) return;
  mediaDiscovery.set(source, true);
  const status = form.querySelector("[data-discovery-status]");
  const picker = form.querySelector("[data-discovery-picker]");
  const select = form.querySelector("[data-discovery-select]");
  const search = form.querySelector("[data-discovery-search]");
  search.disabled = true;
  picker.hidden = true;
  status.textContent = t("Looking for servers on your local network…");
  try {
    const servers = await invoke("discover_media_servers", { source });
    const previous = select.value;
    select.replaceChildren(new Option(t("Choose a server"), ""), ...servers.map(server =>
      new Option(server.name + " (" + server.address + ")", server.address)));
    if (previous && form.elements.server.value === previous && servers.some(server => server.address === previous)) {
      select.value = previous;
    }
    picker.hidden = !servers.length;
    status.textContent = servers.length ? t("Discovered servers") + " · " + servers.length :
      t("No servers found. Enter the server URL manually.");
  } catch {
    status.textContent = t("No servers found. Enter the server URL manually.");
  } finally {
    mediaDiscovery.delete(source);
    search.disabled = false;
  }
}
for (const source of ["Plex", "Jellyfin", "Emby", "Kodi"]) {
  const form = $(source.toLowerCase() + "-form");
  form.elements?.server?.addEventListener("input", () => {
    // Never reuse a masked credential after editing its destination.
    form.elements[source === "Plex" ? "token" : "password"].value = "";
    const picker = form.querySelector("[data-discovery-select]");
    if (picker && picker.value !== form.elements.server.value) picker.value = "";
  });
}

for (const source of ["Jellyfin", "Emby", "Kodi"]) {
  const form = $(source.toLowerCase() + "-form");
  form.querySelector?.("[data-discovery-select]")?.addEventListener?.("change", (event) => {
    const address = event.currentTarget.value;
    if (!address || address === form.elements.server.value) return;
    form.elements.password.value = "";
    form.elements.server.value = address;
  });
  form.querySelector?.("[data-discovery-search]")?.addEventListener?.("click", () => void discoverMedia(source, form));
}

function closePlexSetup() {
  $("plex-setup").hidden = true;
  $("plex-manual").open = false;
  $("plex-form").reset();
}

let disconnectSource;
function disconnectButton(source) {
  return source === "Nuvio" ? $("nuvio-stop") : rows.get(source).querySelector(".connection");
}

function closeDisconnect(restoreFocus = false) {
  if (!disconnectSource) return;
  const button = disconnectButton(disconnectSource);
  disconnectSource = undefined;
  $("disconnect-confirm").hidden = true;
  if (restoreFocus) button.focus();
}

function askDisconnect(source) {
  if (disconnectSource === source) return closeDisconnect(true);
  if (source === "Nuvio") showNuvioLink(false);
  disconnectSource = source;
  const button = disconnectButton(source);
  const group = $("disconnect-confirm");
  text("disconnect-title", t("Disconnect") + " · " + source);
  text("disconnect-detail", source === "Nuvio"
    ? "This revokes the private link. To reconnect, install a new link in Nuvio."
    : "ReelSignal will forget this connection. You’ll need to set it up again to reconnect.");
  button.closest("article").append(group);
  group.hidden = false;
  $("disconnect-cancel").focus();
  group.scrollIntoView({ block: "nearest" });
}

for (const [source, row] of rows) {
  row.querySelector(".connection").addEventListener("click", () => {
    if (!snapshot || snapshot.demo || pending.has(source)) return;
    if (snapshot.services[source].connected) {
      askDisconnect(source);
      return;
    }
    closeDisconnect();
    if (source === "Trakt") {
      const form = $("trakt-form");
      delete localErrors.Trakt;
      form.hidden = snapshot.signing_in || !form.hidden;
      if (snapshot.signing_in) void act(() => send("cancel_trakt"), source);
      if (!form.hidden) form.querySelector("button").focus();
      preferences();
      return;
    }
    if (source === "Plex") {
      const setup = $("plex-setup");
      delete localErrors.Plex;
      if (!setup.hidden || snapshot.plex_signing_in) {
        closePlexSetup();
        void act(() => send("cancel_plex_pin"), source);
      } else {
        setup.hidden = false;
        $($("plex-sign-in").hidden ? "plex-server" : "plex-sign-in").focus();
      }
      preferences();
      return;
    }
    const form = $(source.toLowerCase() + "-form");
    delete localErrors[source];
    if (source === "Jellyfin" && snapshot.quick_code) {
      void act(() => send("cancel_jellyfin"), source);
      return;
    }
    form.hidden = !form.hidden;
    if (form.hidden) form.querySelector("[type=password]").value = "";
    else {
      form.elements.server.focus();
      void discoverMedia(source, form);
    }
    preferences();
  });
}

$("trakt-form").addEventListener("submit", (event) => {
  event.preventDefault();
  if (!pending.has("Trakt") && (!snapshot.signing_in || snapshot.trakt_device)) {
    void act(() => send("trakt", { client: $("trakt-client").value }), "Trakt");
  }
});
$("trakt-qr-sign-in").addEventListener("click", () => {
  if (!pending.has("Trakt") && !snapshot.trakt_device) {
    void act(() => send("trakt_device", { client: $("trakt-client").value }), "Trakt");
  }
});
$("trakt-device-open").addEventListener("click", () => void act(() => send("trakt_device_page"), "Trakt"));

$("plex-sign-in").addEventListener("click", () => void act(() => send("plex_pin"), "Plex"));
$("plex-legacy-sign-in").addEventListener("click", () => void act(() => send("plex_pin", { legacy: true }), "Plex"));
$("plex-server-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const server = $("plex-server").value;
  if (server) void act(() => send("plex_select", { server }), "Plex");
});
$("plex-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  if (await act(() => send("plex", values(form)), "Plex")) {
    closePlexSetup();
    preferences();
  }
});

$("kodi-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  if (await act(() => send("kodi", values(form)), "Kodi")) {
    form.reset();
    form.hidden = true;
    preferences();
  }
});

$("emby-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  if (await act(() => send("emby", values(form)), "Emby")) {
    form.reset();
    form.hidden = true;
    preferences();
  }
});

$("jellyfin-method").addEventListener("change", () => {
  const usePassword = $("jellyfin-method").value === "password";
  $("jellyfin-password").hidden = !usePassword;
  const fields = $("jellyfin-form").elements;
  fields.username.required = fields.password.required = usePassword;
  if (!usePassword) fields.password.value = "";
  text("jellyfin-submit", usePassword ? "Sign In to Jellyfin" : "Get Quick Connect Code");
});

$("jellyfin-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  const { server, method, username, password } = values(form);
  if (method === "quick") {
    await act(() => send("jellyfin_quick", { server }), "Jellyfin");
  } else if (await act(() => send("jellyfin_password", { server, username, password }), "Jellyfin")) {
    form.elements.password.value = "";
    form.hidden = true;
    preferences();
  }
});

function nuvioGuidance(phase, rejection) {
  if (phase !== "unavailable" && phase !== "disconnected") {
    if (rejection === "MissingEpisode") return "Nuvio sent an incomplete episode. Check season and episode numbers in the player.";
    if (rejection === "InvalidEvent") return "Nuvio sent an unsupported event. Try a movie or episode with an IMDb ID.";
  }
  // A restored receiver may never have seen an installation request. Only a
  // playback event confirms that the client is sending activity.
  return {
    waiting_for_install: "Copy the private link into Nuvio’s tracking add-ons on the selected device. Keep both devices on the same network.",
    waiting_for_playback: "Check that ReelSignal is enabled in Nuvio’s tracking add-ons. Start a title or pause and resume.",
    paired_idle: "Nuvio has sent a playback event. Start a title to check for new activity.",
    connected: "ReelSignal has received playback from Nuvio.",
    unavailable: "Check the local network and firewall. ReelSignal retries automatically. Disconnecting revokes the link.",
    disconnected: "Choose the device running Nuvio and install the private add-on link on that device.",
  }[phase] ?? "Checking playback…";
}

function showNuvioLink(show) {
  const visible = Boolean(show && nuvio.link && !nuvioBusy && !$("nuvio-pairing").hidden);
  $("nuvio-private").hidden = !visible;
  $("nuvio-link").value = visible ? nuvio.link : "";
  $("nuvio-reveal").setAttribute("aria-expanded", String(visible));
  text("nuvio-reveal", visible ? "Hide Link" : "Show Link");
}

function renderNuvio() {
  const running = nuvio.phase !== "disconnected";
  const button = $("nuvio-connect");
  $("nuvio-row").hidden = snapshot.demo;
  button.textContent = t(running ? "Manage" : nuvioDetailsOpen ? "Cancel" : "Connect");
  button.setAttribute("aria-label", button.textContent + " · Nuvio");
  button.setAttribute("aria-expanded", String(nuvioDetailsOpen));
  button.disabled = nuvioBusy || snapshot.demo;
  $("nuvio-form").hidden = !nuvioDetailsOpen || running;
  $("nuvio-form").inert = nuvioBusy;
  $("nuvio-pairing").hidden = !nuvioDetailsOpen || !running;
  $("nuvio-state").dataset.status = nuvio.phase === "connected" ? "Connected" :
    nuvio.phase === "unavailable" ? "Unavailable" : "Checking";
  text("nuvio-state", {
    disconnected: "Not connected",
    waiting_for_install: "Waiting for installation",
    waiting_for_playback: "Waiting for approval or playback",
    paired_idle: "Waiting for playback",
    unavailable: "Receiver unavailable",
    connected: "Connected",
  }[nuvio.phase]);
  notice("nuvio-receiver-issue", nuvio.issue);
  notice("nuvio-address-warning", nuvio.fixed_addresses && running ?
    "An IP address is in use. If it changes, reconnect Nuvio." : "");
  text("nuvio-next", nuvioGuidance(nuvio.phase, snapshot.nuvio_rejection));
  const field = $("nuvio-link");
  if (!nuvioDetailsOpen || !running || nuvioBusy || field.value !== nuvio.link) showNuvioLink(false);
  else text("nuvio-reveal", "Hide Link");
  $("nuvio-copy").disabled = !nuvio.link || nuvioBusy;
  $("nuvio-reveal").disabled = !nuvio.link || nuvioBusy;
  renderPlaybackHelp();
}

function fillOptions(select, choices, emptyLabel) {
  select.replaceChildren();
  if (emptyLabel) select.add(new Option(t(emptyLabel), ""));
  const counts = new Map();
  for (const { name } of choices) counts.set(name, (counts.get(name) ?? 0) + 1);
  for (const choice of choices) {
    const detail = counts.get(choice.name) > 1 ? choice.address : choice.kind;
    const label = detail ? choice.name + " (" + detail + ")" : choice.name;
    select.add(new Option(label, choice.address));
  }
}

let nuvioChoice;

function selectedNuvioSettings() {
  const localFallback = $("nuvio-interface").value;
  const tvFallback = $("nuvio-device").value;
  const device = nuvioNetworks?.devices.find((item) =>
    item.interface === localFallback && item.address === tvFallback);
  const host = nuvioNetworks?.host_hint?.address === localFallback ? nuvioNetworks.host_hint.hostname : null;
  return { local: host || localFallback, tv: device?.hostname || tvFallback,
    localFallback, tvFallback };
}

function suggestNuvioAddresses() {
  if (!nuvioNetworks) return;
  const form = $("nuvio-form");
  const { local, tv } = selectedNuvioSettings();
  for (const [input, suggestion] of [[form.elements.local, local], [form.elements.tv, tv]]) {
    // Prefill Advanced with the same verified suggestions used by Connect,
    // without overwriting an intentionally edited address.
    if (!input.dataset.edited && (!input.value || input.value === input.dataset.suggested)) {
      input.value = suggestion;
      input.dataset.suggested = suggestion;
    }
  }
}

function syncNuvioStart() {
  const { local, tv } = $("nuvio-form").elements;
  const manual = $("nuvio-manual").open;
  const ready = manual ? local.value.trim() && tv.value.trim() : $("nuvio-device").value;
  // While discovery is pending, only a fully manual pair is independent of
  // the previous scan's suggestions.
  const independent = manual && local.dataset.edited && tv.dataset.edited;
  $("nuvio-start").disabled = nuvioBusy || !ready || (nuvioScanning && !independent);
}

function selectNuvioInterface() {
  if (!nuvioNetworks) return;
  const address = $("nuvio-interface").value;
  const device = $("nuvio-device");
  const devices = nuvioNetworks.devices.filter(item => item.interface === address);
  // Suggest a sole device initially. If a rescan replaces it, require an
  // explicit selection even when only one device remains on the network.
  if (nuvioChoice === undefined && devices.length === 1) nuvioChoice = devices[0];
  const previous = nuvioChoice && devices.find(item => item.interface === nuvioChoice.interface &&
    item.address === nuvioChoice.address && item.name === nuvioChoice.name && item.hostname === nuvioChoice.hostname);
  fillOptions(device, devices, devices.length === 1 && previous ? "" : "Choose a playback device");
  if (previous) device.value = previous.address;
  $("nuvio-device-choice").hidden = devices.length === 0;
  suggestNuvioAddresses();
  syncNuvioStart();
  text("nuvio-discovery", devices.length ? "" : "No supported playback devices found on this network. Enter the address in Advanced network setup.");
}

async function discoverNuvio() {
  if (nuvioScanning) return;
  nuvioScanning = true;
  $("nuvio-search-again").disabled = true;
  syncNuvioStart();
  text("nuvio-discovery", "Looking for playback devices on your local network…");
  try {
    nuvioNetworks = await invoke("nuvio_network");
    const interfaces = nuvioNetworks.interfaces;
    const select = $("nuvio-interface");
    const previous = select.value;
    fillOptions(select, interfaces, "");
    const usableNetwork = interfaces.find((network) =>
      nuvioNetworks.devices.some((device) => device.interface === network.address));
    // Preserve a previously selected network when it is still available.
    if (interfaces.some(network => network.address === previous)) select.value = previous;
    else if (usableNetwork) select.value = usableNetwork.address;
    $("nuvio-interface-choice").hidden = interfaces.length < 2;
    selectNuvioInterface();
  } catch {
    nuvioNetworks = { interfaces: [], devices: [] };
    fillOptions($("nuvio-interface"), [], "");
    $("nuvio-interface-choice").hidden = true;
    selectNuvioInterface();
    $("nuvio-manual").open = true;
    text("nuvio-discovery", "Discovery is unavailable. Enter both addresses in Advanced network setup.");
  } finally {
    nuvioScanning = false;
    $("nuvio-search-again").disabled = false;
    syncNuvioStart();
  }
}

$("nuvio-connect").addEventListener("click", (event) => {
  closeDisconnect();
  nuvioDetailsOpen = !nuvioDetailsOpen;
  notice("nuvio-error", "");
  renderNuvio();
  if (nuvioDetailsOpen && nuvio.phase === "disconnected" && event.isTrusted) void discoverNuvio();
});
$("nuvio-search-again").addEventListener("click", () => void discoverNuvio());
$("nuvio-interface").addEventListener("change", () => {
  nuvioChoice = undefined;
  selectNuvioInterface();
});
$("nuvio-device").addEventListener("change", () => {
  nuvioChoice = nuvioNetworks.devices.find(item => item.interface === $("nuvio-interface").value &&
    item.address === $("nuvio-device").value) ?? null;
  suggestNuvioAddresses();
  syncNuvioStart();
});
$("nuvio-manual").addEventListener("toggle", syncNuvioStart);
$("nuvio-form").addEventListener("input", ({ target }) => {
  if (target.name !== "local" && target.name !== "tv") return;
  // Clearing a suggestion is also a manual edit. A pending scan should
  // leave it empty until the user decides to enter another address.
  target.dataset.edited = "true";
  syncNuvioStart();
});

$("nuvio-copy").addEventListener("click", async () => {
  const link = nuvio.link;
  const generation = visibilityGeneration;
  const current = () => link && link === nuvio.link && generation === visibilityGeneration &&
    !nuvioBusy && !$("nuvio-pairing").hidden && page === "settings" && activeTab === "connections";
  if (!current()) return;
  let copied = false;
  try {
    await navigator.clipboard.writeText(link);
    copied = true;
  } catch {
    if (!current()) return;
    // Supply the value only to this copy command. Even a visually hidden
    // input can announce the private link through assistive technology.
    const onCopy = event => {
      event.preventDefault();
      if (event.clipboardData) {
        event.clipboardData.setData("text/plain", link);
        copied = true;
      }
    };
    document.addEventListener("copy", onCopy, { once: true });
    try {
      copied = document.execCommand("copy") && copied;
    } catch {
      copied = false;
    } finally {
      document.removeEventListener("copy", onCopy);
    }
  }
  if (current()) feedback("nuvio-copy-result",
    copied ? "Private link copied." : "Choose Show Link and copy the link manually.", copied ? "success" : "");
});
$("nuvio-reveal").addEventListener("click", () => {
  showNuvioLink($("nuvio-private").hidden);
  if (!$("nuvio-private").hidden) $("nuvio-link").select();
});

async function changeReceiver(button, work) {
  if (nuvioBusy) return;
  const restoreFocus = providerFocus($("nuvio-row"), "nuvio-error");
  nuvioBusy = true;
  button.disabled = true;
  notice("nuvio-error", "");
  renderNuvio();
  try {
    await work();
    nuvio = await invoke("nuvio_status");
  } catch (error) {
    notice("nuvio-error", String(error));
  } finally {
    if (refreshInFlight) await refreshInFlight;
    await refresh();
    nuvioBusy = false;
    button.disabled = false;
    renderNuvio();
    syncNuvioStart();
    restoreFocus();
  }
}

$("nuvio-form").addEventListener("submit", (event) => {
  event.preventDefault();
  syncNuvioStart();
  if ($("nuvio-start").disabled) return;
  const form = event.currentTarget;
  const settings = $("nuvio-manual").open ? values(form) : selectedNuvioSettings();
  void changeReceiver($("nuvio-start"), () => invoke("start_nuvio", settings));
});
$("nuvio-stop").addEventListener("click", () => askDisconnect("Nuvio"));
$("disconnect-cancel").addEventListener("click", () => closeDisconnect(true));
$("disconnect-accept").addEventListener("click", () => {
  const source = disconnectSource;
  if (!source || !snapshot || snapshot.demo) return;
  closeDisconnect(true);
  if (source !== "Nuvio") {
    if (snapshot.services[source].connected) void act(() => send("disconnect", { source }), source);
    return;
  }
  if (!nuvioDetailsOpen || nuvio.phase === "disconnected") return;
  void changeReceiver($("nuvio-stop"), async () => {
    await invoke("stop_nuvio");
    feedback("nuvio-copy-result", "");
    const form = $("nuvio-form");
    form.reset();
    nuvioChoice = undefined;
    for (const field of [form.elements.local, form.elements.tv]) delete field.dataset.edited;
    nuvioDetailsOpen = false;
  });
});

function applyCatalogueSettings(state) {
  const managed = !!state.managed_metadata;
  $("tmdb-policy").hidden = !managed;
  $("metadata-unlock").hidden = !managed || state.metadata_access?.phase !== "locked";
  $("tmdb-default").hidden = !managed || !state.tmdb_saved;
  $("tmdb-default").disabled = tmdbField.disabled;
  $("diagnostics-include-media").parentElement.hidden = managed;
}

$("metadata-unlock").addEventListener("click", () => {
  if (!snapshot?.managed_metadata || snapshot.metadata_access?.phase !== "locked") return;
  void act(() => send("metadata", { tmdb: null }));
});

$("tmdb-default").addEventListener("click", () => {
  if (!snapshot?.managed_metadata || tmdbField.disabled) return;
  tmdbField.value = "";
  tmdbEdited = true;
  metadataSave.disabled = false;
  return saveMetadata();
});

function refreshTmdbField(saved) {
  const value = saved ? savedKeyMask : "";
  if (!tmdbEdited && tmdbField.value !== value) tmdbField.value = value;
}

tmdbField.addEventListener("focus", () => {
  if (tmdbField.value === savedKeyMask && !tmdbEdited) tmdbField.select();
});
tmdbField.addEventListener("input", () => {
  // The field receives only a status mask. Typing replaces the entire stored value.
  if (!tmdbEdited) tmdbField.value = tmdbField.value.replaceAll("•", "");
  tmdbEdited = true;
  metadataSave.disabled = false;
});

metadataForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  await saveMetadata();
});
async function saveMetadata() {
  if (!tmdbEdited || metadataSave.disabled || tmdbField.disabled) return;
  const tmdb = tmdbField.value.trim();
  metadataSave.disabled = true;
  tmdbField.disabled = true;
  $("tmdb-default").disabled = true;
  try {
    await act(() => send("metadata", { tmdb }));
  } finally {
    tmdbEdited = false;
    tmdbField.disabled = false;
    refreshTmdbField(snapshot?.tmdb_saved);
    if (snapshot?.managed_metadata) applyCatalogueSettings(snapshot);
  }
}

$("ids-form").addEventListener("submit", (event) => {
  event.preventDefault();
  void act(() => send("discord_ids", values(event.currentTarget)));
});

let logRevision = 0;
let copyRevision = 0;
let selectedReport = false;

function resetCopy() {
  copyRevision++;
  $("copy-diagnostics").disabled = false;
  feedback("diagnostics-result");
}

function clearLog() {
  logRevision++;
  selectedReport = false;
  resetCopy();
  $("diagnostics-include-media").checked = false;
  text("log-text", "");
}

async function loadLog() {
  const request = ++logRevision;
  selectedReport = false;
  resetCopy();
  $("log-viewer").scrollTop = 0;
  text("log-text", t("Loading log…"));
  try {
    const log = await send("read_log", { previous: $("log-file").value === "previous" });
    if (request === logRevision) text("log-text", log || t("No entries"));
  } catch (error) {
    if (request === logRevision) text("log-text", String(error));
  }
}
$("open-setup").addEventListener("click", () => {
  navigate("settings", "general");
  $("setup-guide").open = true;
  $("setup-guide").querySelector("summary").focus();
});
$("skip-setup").addEventListener("click", () => void act(() => send("dismiss_setup")));
$("setup-finish").addEventListener("click", () => void act(async () => {
  await send("dismiss_setup");
  $("setup-guide").open = false;
  if (page === "settings" && activeTab === "general") $("setup-guide").querySelector("summary").focus();
}));
$("setup-connect").addEventListener("click", () => navigate("settings", "connections"));
$("setup-test-discord").addEventListener("click", () => {
  navigate("settings", "advanced");
  $("discord-preview").open = true;
  $("discord-test").focus();
});
$("view-log").addEventListener("click", () => {
  $("diagnostics-include-media").checked = false;
  navigate("log");
  $("log-file").focus({ preventScroll: true });
  void loadLog();
});
$("log-file").addEventListener("change", loadLog);
$("reload-log").addEventListener("click", loadLog);
$("open-log-directory").addEventListener("click", async () => {
  const revision = logRevision;
  try {
    await invoke("open_log_directory");
  } catch (error) {
    if (revision === logRevision) feedback("diagnostics-result", String(error), "error");
  }
});
$("diagnostics-include-media").addEventListener("change", () => {
  // Invalidate pending exports and clear any previously selected fallback.
  if (selectedReport) void loadLog();
  else resetCopy();
});
$("copy-diagnostics").addEventListener("click", async () => {
  const revision = ++copyRevision;
  $("copy-diagnostics").disabled = true;
  try {
    const includeMedia = !snapshot?.managed_metadata && $("diagnostics-include-media").checked;
    const report = await send("export_diagnostics", { include_media: includeMedia });
    if (!report || revision !== copyRevision) return;
    try {
      await navigator.clipboard.writeText(report);
      if (revision !== copyRevision) return;
      feedback("diagnostics-result", includeMedia ? "Diagnostics with viewing history copied." : "Redacted diagnostics copied.", "success");
    } catch {
      if (revision !== copyRevision) return;
      logRevision++;
      selectedReport = true;
      const log = $("log-text");
      log.textContent = report;
      const range = document.createRange();
      range.selectNodeContents(log);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      feedback("diagnostics-result", includeMedia ? "Diagnostics with viewing history selected. Use your system Copy command." : "Redacted diagnostics selected. Use your system Copy command.");
    }
  } catch (error) {
    if (revision === copyRevision) feedback("diagnostics-result", String(error), "error");
  } finally {
    if (revision === copyRevision) $("copy-diagnostics").disabled = false;
  }
});
const defaultPriority = ["Nuvio", "Plex", "Jellyfin", "Emby", "Kodi", "Trakt"];
const sharingLinks = {
  sharing: ["Share on Discord", "general", "sharing"],
  paused: ["Show paused playback on Discord", "general", "show-paused"],
  snooze: ["Snooze sharing", "connections", "discord-connection-card"],
  ids: ["Discord Application IDs", "advanced", "application-ids"],
  discord: ["Discord Presence", "advanced", "discord-preview"],
};

function renderPlaybackHelp() {
  if (!snapshot || !$("playback-help").open) return;
  const help = playbackHelp(snapshot, nuvio.phase, $("help-provider").value);
  const reports = help.reports.map(([name, state]) => name + " · " + t(state));
  text("help-reports", reports.join(" / ") || "Nothing playing");
  text("help-selected", t("Presence Source") + " · " + (help.chosen || t("Automatic")));
  text("help-reason", help.reason);
  text("help-source", help.manual ? "Presence Source" : "Automatic priority");
  text("help-provider-step", [help.source, t(help.step)].filter(Boolean).join(" · "));
  $("help-provider-link").hidden = !help.source || snapshot.demo;
  text("help-provider-link", help.target === "device" ? "Playback device" :
    help.target === "source" ? "Presence Source" : t("Connection settings") + statusSuffix(help.source));
  text("help-discord", help.discord);
  $("help-discord-link").hidden = !help.destination;
  text("help-discord-link", sharingLinks[help.destination]?.[0] ?? "");
}

function focusHelpTarget(tab, target) {
  // Move focus without clicking a control that might disconnect a provider,
  // start an external sign-in or change a privacy preference.
  if (activeTab !== tab) selectTab(tab);
  if (target.tagName === "DETAILS") {
    target.open = true;
    // The toggle event is deferred. A shortcut can return focus to the
    // editor before WebKit has cleared the preceding save's busy state.
    if (target.id === "priority-editor") renderPriority();
    target = target.querySelector("summary");
  }
  target.focus();
  target.scrollIntoView({ block: "nearest" });
}

$("playback-help").addEventListener("toggle", renderPlaybackHelp);
$("help-provider").addEventListener("change", renderPlaybackHelp);
$("help-source").addEventListener("click", () => {
  focusHelpTarget("connections", $(snapshot.settings.source ? "select-source" : "priority-editor"));
});
$("help-provider-link").addEventListener("click", () => {
  const { source, target } = playbackHelp(snapshot, nuvio.phase, $("help-provider").value);
  if (!source || snapshot.demo) return;
  if (target === "source") return focusHelpTarget("connections", $("select-source"));
  if (target === "device") return focusHelpTarget("connections", $(source.toLowerCase() + "-device"));
  const card = (source === "Nuvio" ? $("nuvio-row") : rows.get(source)).closest("article");
  card.tabIndex = -1;
  focusHelpTarget("connections", card);
});
$("help-discord-link").addEventListener("click", () => {
  const { destination } = playbackHelp(snapshot, nuvio.phase, $("help-provider").value);
  const link = sharingLinks[destination];
  if (link) focusHelpTarget(link[1], $(link[2]));
});

let priorityDraft;
let savingPriority = false;

function savedPriority() {
  return {
    order: snapshot.settings.source_priority ?? defaultPriority,
    prefer_playing: Boolean(snapshot.settings.prefer_playing),
  };
}

function renderPriority() {
  if (!snapshot || !$("priority-editor").open) return;
  const saved = savedPriority();
  const current = priorityDraft ?? saved;
  const list = $("priority-list");
  const signature = JSON.stringify([current.order, uiLanguage, savingPriority]);
  // A provider update must not replace the button under a keyboard user's focus.
  if (list.dataset.signature !== signature) {
    list.dataset.signature = signature;
    list.replaceChildren(...current.order.map((name, index) => {
      const row = document.createElement("li");
      const controls = document.createElement("div");
      controls.className = "action-row";
      const provider = document.createElement("span");
      provider.textContent = name;
      controls.append(provider);
      for (const step of [-1, 1]) {
        const move = document.createElement("button");
        const direction = t(step < 0 ? "Move up" : "Move down");
        move.type = "button";
        move.textContent = step < 0 ? "↑" : "↓";
        move.title = direction;
        move.setAttribute("aria-label", name + " · " + direction);
        move.disabled = savingPriority || !current.order[index + step];
        move.addEventListener("click", () => movePriority(index, step));
        controls.append(move);
      }
      row.append(controls);
      return row;
    }));
  }
  text("priority-hint", snapshot.settings.source
    ? "This order only applies when Presence Source is Automatic."
    : "Move your preferred services to the top. Save to apply.");
  $("prefer-playing").checked = current.prefer_playing;
  text("priority-rule", current.prefer_playing
    ? "Use the first playing service. If none are playing, use the first paused service."
    : "Use the first service with playback, even if paused.");
  $("priority-warning").hidden = Boolean(snapshot.settings.source) ||
    snapshot.settings.snooze?.kind !== "until_next_title" || snapshot.snooze_needs_resume;
  for (const id of ["prefer-playing", "priority-reset", "priority-cancel"]) $(id).disabled = savingPriority;
  $("priority-save").disabled = savingPriority || JSON.stringify(current) === JSON.stringify(saved);
}

// Reordering is a draft. Publishing every intermediate move could switch
// titles on Discord or end an until-next-title snooze before the user saves.
function movePriority(index, step) {
  if (savingPriority) return;
  const current = priorityDraft ?? savedPriority();
  const order = [...current.order];
  const next = index + step;
  if (!order[next]) return;
  [order[index], order[next]] = [order[next], order[index]];
  priorityDraft = { ...current, order };
  renderPriority();
  const buttons = $("priority-list").children[next].querySelectorAll("button");
  const preferred = buttons[step < 0 ? 0 : 1];
  (preferred.disabled ? buttons[step < 0 ? 1 : 0] : preferred).focus();
  text("priority-result", order[next] + " · " + t("Position") + " " + (next + 1) + " / " + order.length);
}

$("priority-editor").addEventListener("toggle", renderPriority);
$("prefer-playing").addEventListener("change", event => {
  priorityDraft = { ...(priorityDraft ?? savedPriority()), prefer_playing: event.target.checked };
  text("priority-result", "");
  renderPriority();
});
$("priority-reset").addEventListener("click", () => {
  priorityDraft = { order: defaultPriority, prefer_playing: false };
  text("priority-result", "Default order restored in the editor.");
  renderPriority();
});
function closePriority() {
  priorityDraft = undefined;
  text("priority-result", "");
  const editor = $("priority-editor");
  const returnFocus = editor.open && page === "settings" && activeTab === "connections";
  editor.open = false;
  if (returnFocus) editor.querySelector("summary").focus();
}
$("priority-cancel").addEventListener("click", closePriority);
$("priority-save").addEventListener("click", async () => {
  if (!priorityDraft || savingPriority) return;
  const draft = priorityDraft;
  savingPriority = true;
  renderPriority();
  const saved = await act(() => send("source_priority", draft));
  savingPriority = false;
  if (draft === priorityDraft) {
    if (saved) closePriority();
    else text("priority-result", "Could not save priority. Your edits are still here.");
  }
  renderPriority();
});

// A poll or an unrelated action can complete before a save. Keep each
// control's latest intent visible until its own write and readback finish.
const pendingChoices = new Map();
async function saveChoice(id, action, values) {
  const pending = pendingChoices.has(id);
  pendingChoices.set(id, values);
  if (pending) return;
  try {
    while (pendingChoices.get(id)) {
      await act(async () => {
        while (pendingChoices.get(id)) {
          const next = pendingChoices.get(id);
          pendingChoices.set(id, null);
          await send(action, next);
        }
      });
    }
  } finally {
    pendingChoices.delete(id);
    if (snapshot && !$("settings").inert) preferences();
  }
}

$("select-source").addEventListener("change", () => void saveChoice("select-source", "source", {
  source: $("select-source").value || null,
}));
for (const source of ["Plex", "Jellyfin", "Emby"]) {
  const select = $(source.toLowerCase() + "-device");
  select.addEventListener("change", () => void saveChoice(select.id, "playback_device", {
    source, device: select.value || null,
  }));
}
const visibilityFields = Object.entries({
  hide_episode_name: $("discord-hide-episode"),
  hide_rating: $("discord-hide-rating"),
  hide_progress: $("discord-hide-progress"),
});
let savingVisibility = false;
let queuedVisibility;

function renderVisibility() {
  if (savingVisibility) return;
  for (const [key, field] of visibilityFields) {
    field.checked = Boolean(snapshot.settings.presence_visibility?.[key]);
    field.disabled = snapshot.demo;
  }
}

// Each write replaces all three privacy choices. Keep local edits across
// background snapshots and send the latest choices after each write completes.
async function saveVisibility() {
  queuedVisibility = Object.fromEntries(visibilityFields.map(([key, field]) => [key, field.checked]));
  if (savingVisibility) return;
  savingVisibility = true;
  try {
    while (queuedVisibility) {
      const visibility = queuedVisibility;
      queuedVisibility = null;
      await act(() => send("discord_visibility", { visibility }));
    }
  } finally {
    savingVisibility = false;
    renderVisibility();
  }
}
for (const [, field] of visibilityFields) field.addEventListener("change", saveVisibility);

$("discord-test").addEventListener("click", async () => {
  if (discordTesting) return;
  discordTesting = true;
  $("discord-test").disabled = true;
  feedback("discord-test-result", "Checking Discord…", "pending");
  try {
    const message = await invoke("test_discord");
    feedback("discord-test-result", "✓ " + message, "success");
  } catch (error) {
    feedback("discord-test-result", String(error), "error");
  } finally {
    discordTesting = false;
    $("discord-test").disabled = snapshot.demo;
    await refresh();
  }
});
$("snooze-form").addEventListener("submit", (event) => {
  event.preventDefault();
  void act(() => send("snooze", { duration: event.currentTarget.elements.duration.value }));
});
$("resume-sharing").addEventListener("click", () => void act(() => send("resume_sharing")));
$("ui-language").addEventListener("change", () => {
  void saveChoice("ui-language", "ui_language", { language: $("ui-language").value });
});
$("appearance").addEventListener("change", () => {
  refreshNativeGlass();
  void saveChoice("appearance", "appearance", { appearance: $("appearance").value });
});
$("show-paused").addEventListener("change", () => void saveChoice("show-paused", "show_paused", { enabled: $("show-paused").checked }));
$("sharing").addEventListener("change", () => void saveChoice("sharing", "share", { enabled: $("sharing").checked }));
async function syncLogin(desired) {
  const toggle = $("login");
  // Returning to General during a registration change must not start a
  // second read that can overwrite the user's choice when it resolves.
  if (toggle.disabled) return;
  toggle.disabled = true;
  try {
    toggle.checked = await invoke("autostart", { enabled: desired });
    toggle.indeterminate = false;
    if (desired !== null) {
      notice("settings-error", toggle.checked === desired ? "" : "Launch at Login registration did not change.");
    }
  } catch (error) {
    toggle.indeterminate = true;
    if (desired !== null) {
      try {
        toggle.checked = await invoke("autostart", { enabled: null });
        toggle.indeterminate = false;
      } catch {
        // The current registration is still unknown.
      }
    }
    notice("settings-error", String(error));
  } finally {
    toggle.disabled = false;
  }
}
$("login").addEventListener("change", () => syncLogin($("login").checked));
$("update-check").addEventListener("click", () => void act(() => invoke("check")));
$("update-install").addEventListener("click", () => void act(() => invoke("install")));
$("clear-playback").addEventListener("click", () => void act(() => send("clear_playback")));
$("active-link").addEventListener("click", () => void act(() => invoke("active_link")));
$("poster-image").addEventListener("load", refreshPoster);
$("poster-image").addEventListener("error", refreshPoster);
new ResizeObserver(refreshPoster).observe($("poster-image").parentElement);
$("settings-button").addEventListener("click", () => navigate("settings"));
// Keep the start of an expanded group and its first action together. A
// background status change must never pull the user away from another form.
function revealGroup(group) {
  const bounds = group.getBoundingClientRect();
  const viewport = $("settings").getBoundingClientRect();
  const tabsBottom = document.querySelector(".settings-tabs").getBoundingClientRect().bottom;
  if (bounds.top < Math.max(tabsBottom, viewport.top) || bounds.bottom > viewport.bottom) {
    group.scrollIntoView({ block: "start" });
  }
}
$("settings").addEventListener("click", (event) => {
  const connection = event.target.closest('.connection[aria-expanded="true"]');
  if (connection) {
    revealGroup(connection.closest("article"));
    return;
  }
  const details = event.target.closest("summary")?.parentElement;
  if (!details || details.open) return;
  requestAnimationFrame(() => {
    if (!details.open || !details.getClientRects().length) return;
    revealGroup(details);
  });
});
function back() {
  if (page === "log") {
    navigate("settings", "advanced");
    $("view-log").focus();
  } else {
    navigate("home");
    $("settings-button").focus();
  }
}
$("back-button").addEventListener("click", back);
function showConnection() {
  const source = snapshot && displayedSource(snapshot);
  navigate("settings", "connections");
  const button = source === "Nuvio" ? $("nuvio-connect") : rows.get(source)?.querySelector(".connection");
  button?.focus();
}
$("connect-source").addEventListener("click", () => {
  const source = snapshot && displayedSource(snapshot);
  if (source && source !== "Nuvio" && snapshot.services[source]?.status === "Unavailable") {
    navigate("settings", "connections");
    $("help-provider").value = source;
    focusHelpTarget("connections", $("playback-help"));
    renderPlaybackHelp();
  } else showConnection();
});
$("source-status").addEventListener("click", showConnection);
$("discord-status").addEventListener("click", () => {
  navigate("settings", "connections");
  $("discord-connection-card").focus();
});
$("quit").addEventListener("click", () => void invoke("quit"));
document.addEventListener("keydown", (event) => {
  if (event.defaultPrevented || event.isComposing) return;
  if (event.key === "Escape") {
    if (disconnectSource) closeDisconnect(true);
    else if (page === "home") void invoke("hide_panel");
    else back();
  }
  if (event.key === "," && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    navigate("settings", page === "settings" ? activeTab : "general");
  }
});
for (const [index, tab] of tabs.entries()) {
  tab.addEventListener("click", () => selectTab(tab.getAttribute("aria-controls")));
  tab.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.isComposing) return;
    const target = {
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      ArrowRight: (index + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    selectTab(tabs[target].getAttribute("aria-controls"), true);
  });
}
let lastOpenRequest;
window.reelSignalPrepareOpen = (request) => {
  if (request === lastOpenRequest) return;
  lastOpenRequest = request;
  $("help-provider").value = "";
  priorityDraft = undefined;
  text("priority-result", "");
  refreshNativeGlass();
  // Finish the view change while hidden. Native code waits for this measured height before showing.
  if (document.body.dataset.os === "linux") window.scrollTo?.(0, 0);
  $("home").scrollTop = 0;
  $("settings").scrollTop = 0;
  $("log-viewer").scrollTop = 0;
  for (const section of $("settings").querySelectorAll("details[open]")) section.open = false;
  if (page !== "home") navigate("home");
  selectTab("general");
  // Wait for current privacy settings and playback on every presentation.
  $("settings").inert = true;
  $("discord-preview-card").hidden = true;
  $("playing").hidden = true;
  $("idle").hidden = false;
  $("connect-source").hidden = true;
  $("idle-hint").hidden = true;
  $("first-run-setup").hidden = true;
  $("idle-icon").setAttribute("href", "#status-clock");
  text("idle-text", "Checking playback…");
  $("home-discord-warning").hidden = true;
  status($("source-status"), "Checking", "Playback");
  status($("discord-status"), "Checking", "Discord");
  if (refreshInFlight) void refreshInFlight.then(refresh);
  else void refresh();
  height = panelHeight();
  void invoke("present_panel", { request, height }).catch(console.error);
};
const panelSizeObserver = new ResizeObserver(sizePanel);
panelSizeObserver.observe($("shell"));
// Observe content, not only the viewport-capped shell, so playback/warnings can grow Home.
for (const id of ["playing", "idle", "first-run-setup", "home-discord-warning", "home-error",
  "general", "connections", "advanced", "app-issue", "settings-error", "log-text"]) panelSizeObserver.observe($(id));
let refreshTimer;
let visibilityGeneration = 0;
window.reelSignalPanelVisibility = (visible) => {
  const generation = ++visibilityGeneration;
  if (refreshTimer !== undefined) clearTimeout(refreshTimer);
  refreshTimer = undefined;
  if (!visible) {
    if (page === "log") clearLog();
    showNuvioLink(false);
    return;
  }
  if (!macos && page === "home") $("shell").focus({ preventScroll: true });
  const tick = async () => {
    if (generation !== visibilityGeneration) return;
    await refresh(true);
    if (generation === visibilityGeneration) refreshTimer = setTimeout(tick, 850);
  };
  refreshTimer = setTimeout(tick, 850);
};
void invoke("panel_ready");
