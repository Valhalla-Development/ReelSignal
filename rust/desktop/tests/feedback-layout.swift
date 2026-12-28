import AppKit
import WebKit
@MainActor final class Check: NSObject, WKNavigationDelegate {
    func webView(_ view: WKWebView, didFinish navigation: WKNavigation!) {
        Task { @MainActor in
            do {
                let result = try await view.callAsyncJavaScript("""
                const section = document.getElementById('settings');
                const root = document.scrollingElement;
                const tests = [];
                const cases = [
                  ['connections', 'nuvio-copy-result', 'nuvio-pairing'],
                  ['advanced', 'discord-test-result', null],
                  ['log', 'diagnostics-result', null]
                ];
                for (const language of ['en','es','fr','vi']) {
                  applyUiLanguage(language);
                  if (document.documentElement.lang !== language) throw new Error('locale did not update');
                  for (const palette of ['light','dark']) {
                    for (const glass of ['false','true']) {
                      for (const [tab, id, pairing] of cases) {
                        navigate(tab === 'log' ? 'log' : 'settings', tab);
                        document.documentElement.dataset.palette = palette;
                        document.documentElement.dataset.glass = glass;
                        if (tab === 'advanced') document.getElementById('discord-preview').open = true;
                        if (pairing) {
                          document.getElementById(pairing).hidden = false;
                        }
                        const scroller = tab === 'log' ? document.getElementById('log-viewer') : section;
                        const status = document.getElementById(id);
                        const button = document.getElementById(status.dataset.button);
                        const geometry = () => [scroller.scrollHeight, document.getElementById('shell').getBoundingClientRect().height, button.getBoundingClientRect().height];
                        feedback(id);
                        const before = geometry();
                        if (getComputedStyle(status).position !== 'absolute') throw new Error(id+' reserves empty space');
                        feedback(id, 'Checking…', 'pending');
                        const pending = geometry();
                        feedback(id, 'Operation succeeded.', 'success');
                        const success = geometry();
                        feedback(id);
                        const cleared = geometry();
                        if (JSON.stringify(before) !== JSON.stringify(pending) || JSON.stringify(before) !== JSON.stringify(success) || JSON.stringify(before) !== JSON.stringify(cleared)) {
                          throw new Error(JSON.stringify({palette, glass, id, before, pending, success, cleared}));
                        }
                        feedback(id, 'A meaningful error message', 'error');
                        if (getComputedStyle(status).position !== 'static') throw new Error(id+' error hidden');
                        feedback(id);
                        window.scrollTo(0, 500);
                        if (root.scrollTop !== 0 || document.querySelector('footer').getBoundingClientRect().bottom > innerHeight) throw new Error(JSON.stringify({id,rootTop:root.scrollTop,footer:document.querySelector('footer').getBoundingClientRect().bottom,innerHeight,shell:document.getElementById('shell').getBoundingClientRect().height,section:scroller.getBoundingClientRect().height}));
                        tests.push(language+' '+palette+' '+glass+' '+id+' OK');
                      }
                    }
                  }
                }
                return tests.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(result ?? "")
                view.setFrameSize(NSSize(width: 360, height: 160))
                let home = try await view.callAsyncJavaScript("""
                navigate('home');
                const section = document.getElementById('home');
                const root = document.scrollingElement;
                const footer = document.querySelector('footer');
                const playing = document.getElementById('playing');
                const warning = document.getElementById('home-artwork-issue');
                document.getElementById('idle').hidden = true;
                playing.hidden = false;
                document.getElementById('title').textContent = 'Movie on Nuvio';
                document.getElementById('subtitle').textContent = 'Movie · Nuvio';
                document.getElementById('elapsed').textContent = '1:23';
                document.getElementById('duration').textContent = '2:15:00';
                const cases = [];
                for (const language of ['en','es','fr','vi']) {
                  applyUiLanguage(language);
                  for (const palette of ['light','dark']) {
                    document.documentElement.dataset.palette = palette;
                    warning.hidden = true;
                    const compactHeight = panelHeight();
                    warning.hidden = false;
                    warning.textContent = t('Add a TMDB credential in Settings for title, artwork and ratings.');
                    const desired = panelHeight();
                    if (desired <= compactHeight || desired <= innerHeight) throw new Error(JSON.stringify({language,palette,desired,compactHeight,innerHeight}));
                    if (section.scrollHeight <= section.clientHeight || footer.getBoundingClientRect().bottom > innerHeight + 1) throw new Error('Home has no usable scroll area or footer is clipped');
                    section.scrollTop = section.scrollHeight;
                    const progressBottom = document.querySelector('.progress').getBoundingClientRect().bottom;
                    if (section.scrollTop === 0 || progressBottom > section.getBoundingClientRect().bottom + 1 || root.scrollTop !== 0) throw new Error('Playback progress cannot be reached without moving the document');
                    section.scrollTop = 0;
                    cases.push(language+' '+palette+' capped Home OK');
                  }
                }
                return cases.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(home ?? "")
                view.setFrameSize(NSSize(width: 360, height: 330))
                let device = try await view.callAsyncJavaScript("""
                navigate('settings','connections');
                document.getElementById('trakt-form').hidden = false;
                const fixture = {user_code:'ABCD1234', verification_url:'https://auth.trakt.tv/activate',qr_size:21, qr_modules:Array(441).fill(true)};
                snapshot = {signing_in:true, trakt_device:fixture};
                const canvas = document.getElementById('trakt-device-qr');
                const prompt = document.getElementById('trakt-device-prompt');
                const results = [];
                for (const palette of ['light','dark']) {
                  document.documentElement.dataset.palette = palette;
                  renderTraktDevice();
                  if (prompt.hidden || canvas.width !== 116 || canvas.height !== 116 || document.getElementById('trakt-device-code').textContent !== 'ABCD1234') throw new Error('QR prompt is not visible');
                  const context = canvas.getContext('2d');
                  if (context.getImageData(0,0,1,1).data[0] !== 255 || context.getImageData(16,16,1,1).data[0] !== 0) throw new Error('QR quiet zone or modules are wrong');
                  const scroller = document.getElementById('settings');
                  scroller.scrollTop = 0;
                  document.getElementById('trakt-device-open').scrollIntoView({block:'end'});
                  if (document.getElementById('trakt-device-open').getBoundingClientRect().bottom > scroller.getBoundingClientRect().bottom + 1 || document.querySelector('footer').getBoundingClientRect().bottom > innerHeight + 1) throw new Error('QR activation control or footer clipped');
                  if (!document.getElementById('trakt-qr-sign-in').disabled || document.getElementById('trakt-browser-sign-in').disabled) throw new Error('Cannot switch authorization method');
                  results.push(palette+' QR prompt and scroll OK');
                }
                snapshot = {signing_in:false, trakt_device:null};
                renderTraktDevice();
                if (!prompt.hidden || document.getElementById('trakt-qr-sign-in').disabled) throw new Error('QR prompt not cleared after cancel');
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(device ?? "")
                let statuses = try await view.callAsyncJavaScript("""
                snapshot = {settings:{sharing:true, snooze:null,movie_id:'fixture',series_id:'fixture',trakt_client:''}, discord:'Connected',discord_issue:null, discord_retry_at:null, demo:false};
                navigate('settings','general');
                const cases = [['en','Connected','Signed updates are unavailable in this build.'],['es','Conectado','Las actualizaciones firmadas no están disponibles en esta versión.'],['fr','Connecté','Les mises à jour signées ne sont pas disponibles dans cette version.'],['vi','Đã kết nối','Bản dựng này không hỗ trợ cập nhật có chữ ký.']];
                const results = [];
                for (const [language,connected,update] of cases) {
                  applyUiLanguage(language);
                  renderDiscord();
                  text('update-message','Signed updates are unavailable in this build.');
                  if (document.getElementById('discord-connection-state').textContent !== 'Discord · '+connected) throw new Error('Discord status not localized: '+language);
                  if (document.getElementById('discord-status').title !== 'Discord · '+connected) throw new Error('Discord tooltip not localized: '+language);
                  if (document.getElementById('update-message').textContent !== update) throw new Error('Update message not localized: '+language);
                  results.push(language+' Discord status and signed update notice OK');
                }
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(statuses ?? "")
                let polling = try await view.callAsyncJavaScript("""
                const calls = [];
                const service = {status: "SignedOut", connected: false};
                const state = {
                  settings_ready: true, settings: {sharing:true, ui_language:"en", movie_id:"", series_id:"", trakt_client:""},
                  services: Object.fromEntries(["Trakt","Jellyfin","Plex","Emby","Kodi","Nuvio"].map(name => [name, service])),
                  discord:"Connected", metadata:{}, keys:[false,false], message:"Nothing playing", demo:false
                };
                window.fixtureInvoke = async name => {
                  calls.push(name);
                  if (name === "snapshot") return JSON.parse(JSON.stringify(state));
                  if (name === "nuvio_status") return {phase:"disconnected", link:null};
                  if (name === "status") return {checking:false, installing:false, available:false, message:""};
                  return false;
                };
                navigate("home");
                const results = [];
                const measure = async label => {
                  await refresh();
                  calls.length = 0;
                  let changes = 0;
                  const observer = new MutationObserver(records => { changes += records.length; });
                  observer.observe(document.documentElement, {attributes:true, childList:true, subtree:true, characterData:true});
                  for (let i = 0; i < 5; i++) await refresh(true);
                  changes += observer.takeRecords().length;
                  observer.disconnect();
                  results.push(label + " · " + calls.length + " native calls, " + changes + " DOM mutations across five polls OK");
                  const expectedCalls = label === "Idle" ? 10 : 5;
                  if (calls.length !== expectedCalls || changes > (label === "Playing" ? 15 : 0)) throw new Error(results.at(-1));
                  if (document.getElementById("home-error").textContent) throw new Error(document.getElementById("home-error").textContent);
                };
                await measure("Idle");
                const start = Math.floor(Date.now()/1000) - 120;
                state.playback = {source:"Plex", content:{kind:"movie"}, title:"Fixture", start, end:start+7200};
                await measure("Playing");
                state.playback.paused_at = 120;
                await measure("Paused");
                if ($("watch-state").textContent !== "Paused" || $("discord-status").dataset.status !== "Private") throw new Error("Hidden pause appeared to be shared");
                state.settings.show_paused = true;
                await refresh();
                if ($("discord-status").dataset.status !== "Connected") throw new Error("Resume pause sharing did not restore connection");
                results.push("Paused playback and Discord visibility are distinct OK");
                const item = state.playback;
                item.title = "The Woman in the House Across the Street from the Girl in the Window";
                item.content = {kind:"episode", season:4, number:118, title:"Les extraordinaires aventures de la famille Wiśniewska-Kowalczyk"};
                await refresh();
                for (const value of [item.title, item.content.title, "S4 E118"]) {
                  if (!$("active-link").title.includes(value) || !$("active-link").getAttribute("aria-label").includes(value)) throw new Error("Clipped title unavailable");
                }
                results.push("Full long titles available by tooltip and accessible name OK");
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(polling ?? "")
                let connections = try await view.callAsyncJavaScript("""
                const previous = window.fixtureInvoke;
                const actions = [];
                window.fixtureInvoke = async (name, args) => {
                  if (name === "discover_media_servers") return [{name:"Test", address:"https://fixture.invalid/"}];
                  if (name === "perform") actions.push(args);
                  return previous(name);
                };
                document.getElementById("trakt-form").hidden = true;
                document.getElementById("source-status").click();
                await refresh();
                if (document.activeElement !== document.querySelector('[data-service=Plex] .connection')) throw new Error("Source shortcut missed the active provider");
                const results = ["Source shortcut focused its provider OK"];
                const buttons = document.querySelectorAll(".service .connection");
                if (buttons.length !== 6) throw new Error("Missing connection action");
                for (const language of ["en","es","fr","vi"]) {
                  applyUiLanguage(language);
                  preferences();
                  for (const button of buttons) {
                    const provider = button.closest("article").getAttribute("aria-label");
                    if (!button.getAttribute("aria-label").includes(provider) || !button.getAttribute("aria-label").includes(t("Connect"))) throw new Error("Missing localized action for "+provider);
                    if (!document.getElementById(button.getAttribute("aria-describedby"))) throw new Error("Missing connection status");
                    if (!button.getAttribute("aria-controls").split(" ").every(id => document.getElementById(id))) throw new Error("Missing controlled form");
                  }
                  results.push(language+" provider names and status descriptions OK");
                }
                for (const provider of ["Jellyfin","Emby","Kodi"]) {
                  const button = document.querySelector('[data-service='+provider+'] .connection');
                  button.click();
                  await Promise.resolve();
                  const form = document.getElementById(provider.toLowerCase()+"-form");
                  const picker = form.querySelector("[data-discovery-select]");
                  if (button.getAttribute("aria-expanded") !== "true" || document.activeElement !== form.elements.server) throw new Error("Server entry focus lost");
                  if (!(form.elements.server.compareDocumentPosition(picker) & Node.DOCUMENT_POSITION_FOLLOWING)) throw new Error("Unreachable discovery picker");
                  if (picker.value || form.elements.server.value || picker.options.length !== 2) throw new Error("Unexpected server selection");
                  picker.value = "https://fixture.invalid/";
                  picker.dispatchEvent(new Event("change"));
                  await discoverMedia(provider, form);
                  if (picker.value !== "https://fixture.invalid/" || picker.value !== form.elements.server.value || actions.length) throw new Error("Server choice changed or submitted during search");
                  button.click();
                  if (!form.hidden || button.getAttribute("aria-expanded") !== "false") throw new Error("Form did not collapse");
                  results.push(provider+" discovery preserves keyboard focus and explicit choice OK");
                }
                const network = {name:"Ethernet",address:"10.42.0.10"};
                const device = {name:"Den",address:"10.42.0.20",interface:network.address};
                let devices = [device];
                window.fixtureInvoke = async name => {
                  if (name !== "nuvio_network") throw new Error("Unexpected setup call "+name);
                  return {interfaces:[network], devices};
                };
                document.getElementById("nuvio-connect").click();
                const picker = document.getElementById("nuvio-device");
                const start = document.getElementById("nuvio-start");
                await discoverNuvio();
                if (start.disabled || picker.value !== device.address) throw new Error("Sole Nuvio suggestion missing");
                results.push("Nuvio suggests a single device without pairing OK");
                devices = [{...device, name:"Living room"}];
                await discoverNuvio();
                if (!start.disabled || picker.value) throw new Error("Nuvio silently chose a replacement");
                devices.push({...devices[0],address:"10.42.0.21"});
                await discoverNuvio();
                if (picker.options[1].text === picker.options[2].text) throw new Error("Nuvio duplicate devices indistinguishable");
                picker.value = devices[1].address;
                picker.dispatchEvent(new Event("change"));
                await discoverNuvio();
                if (start.disabled || picker.value !== devices[1].address) throw new Error("Lost explicit Nuvio selection");
                results.push("Nuvio replacement and duplicate device selection OK");
                document.getElementById("nuvio-manual").open = true;
                const field = document.getElementById("nuvio-form").elements.tv;
                field.value = "";
                field.dispatchEvent(new Event("input", {bubbles:true}));
                await discoverNuvio();
                if (!start.disabled || field.value) throw new Error("Nuvio restored an intentionally cleared field");
                results.push("Nuvio manual edits survive rescan OK");
                nuvio = {phase:"waiting_for_install", link:"http://fixture.invalid/manifest.json"};
                renderNuvio();
                const link = document.getElementById("nuvio-link");
                const reveal = document.getElementById("nuvio-reveal");
                if (link.value || reveal.getAttribute("aria-expanded") !== "false") throw new Error("Private link displayed by default");
                reveal.click();
                if (link.value !== nuvio.link || reveal.getAttribute("aria-expanded") !== "true") throw new Error("Cannot reveal link");
                selectTab("advanced");
                if (link.value || !document.getElementById("nuvio-private").hidden) throw new Error("Link survived tab change");
                results.push("Nuvio private link disclosure and clearing OK");
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(connections ?? "")
                let priority = try await view.callAsyncJavaScript("""
                const state = JSON.parse(JSON.stringify(snapshot));
                const initial = ["Nuvio", "Plex", "Jellyfin", "Emby", "Kodi", "Trakt"];
                Object.assign(state.settings, {source:"Kodi", source_priority:initial, prefer_playing:false});
                const writes = [], results = [];
                let fail = false;
                window.fixtureInvoke = async (name, args) => {
                  if (name === "snapshot") return JSON.parse(JSON.stringify(state));
                  if (name === "nuvio_status") return {phase:"disconnected"};
                  if (name === "perform") {
                    const change = args.action;
                    if (change.action !== "source_priority") throw new Error("Unexpected change");
                    writes.push(change);
                    if (fail) throw new Error("Fixture save failed");
                    state.settings.source_priority = change.order;
                    state.settings.prefer_playing = change.prefer_playing;
                  }
                  return {};
                };
                navigate("settings","connections");
                await refresh();
                const editor = $("priority-editor"), list = $("priority-list");
                const names = () => [...list.querySelectorAll("span")].map(node => node.textContent).join(",");
                const open = () => { editor.open = true; editor.dispatchEvent(new Event("toggle")); };
                const save = async () => {
                  $("priority-save").click();
                  for (let i = 0; savingPriority && i < 20; i++) await new Promise(done => setTimeout(done, 0));
                  if (savingPriority) throw new Error("Save did not finish");
                };
                open();
                for (const language of ["en","es","fr","vi"]) {
                  state.settings.ui_language = language;
                  await refresh();
                  if (list.children.length !== 6 || names() !== initial.join(",")) throw new Error("Unexpected priority order");
                  const moves = list.querySelectorAll("button");
                  if (!moves[0].disabled || !moves[11].disabled || moves[2].getAttribute("aria-label") !== "Plex · " + t("Move up")) throw new Error("Incorrect accessible names or boundaries");
                  if ($("settings").scrollWidth > $("settings").clientWidth + 1) throw new Error("Priority overflow "+language);
                  results.push(language+" priority labels, boundaries and width OK");
                }
                const up = list.querySelectorAll("button")[2];
                up.focus();
                up.click();
                $("prefer-playing").click();
                const moved = document.activeElement;
                if (moved !== list.querySelectorAll("button")[1]) throw new Error("Focus lost moving to the top");
                await refresh();
                if (document.activeElement !== moved || !names().startsWith("Plex,Nuvio") || writes.length || !$("prefer-playing").checked) throw new Error("Draft lost on refresh");
                results.push("Keyboard focus and unsaved priorities survive a poll OK");
                await save();
                if (editor.open || document.activeElement !== editor.querySelector("summary") || state.settings.source !== "Kodi" || writes.length !== 1 || !state.settings.prefer_playing) throw new Error("Save affected manual source or lost focus");
                open();
                $("priority-reset").click();
                if (names() !== initial.join(",") || $("prefer-playing").checked) throw new Error("Reset did not restore defaults");
                $("priority-cancel").click();
                open();
                if (writes.length !== 1 || !names().startsWith("Plex,Nuvio") || !$("prefer-playing").checked) throw new Error("Cancel saved a reset");
                results.push("Priority save, reset, cancel and manual source isolation OK");
                Object.assign(state.settings, {source:null, snooze:{kind:"until_next_title"}});
                await refresh();
                if ($("priority-warning").hidden) throw new Error("Missing title snooze warning");
                $("priority-reset").click();
                fail = true;
                await save();
                if (!editor.open || $("priority-save").disabled || names() !== initial.join(",") || !$("priority-result").textContent) throw new Error("Lost draft after failure");
                fail = false;
                await save();
                if (editor.open || state.settings.source_priority.join(",") !== initial.join(",") || state.settings.prefer_playing) throw new Error("Reset retry failed");
                results.push("Snooze warning, failed priority save and retry OK");
                $("playback-help").open = true;
                $("help-source").click();
                if (!editor.open || $("priority-reset").disabled || $("priority-cancel").disabled) throw new Error("Priority controls still busy after reopening");
                $("priority-cancel").click();
                results.push("Priority shortcut immediately usable after saving OK");
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(priority ?? "")
                let guidance = try await view.callAsyncJavaScript("""
                const state = JSON.parse(JSON.stringify(snapshot));
                const results = [], commands = [];
                Object.assign(state, {
                  playback:{source:"Plex",title:"hidden-fixture",content:{kind:"movie"},paused_at:0,start:10,end:7210},
                  active_sources:{Plex:"Paused",Kodi:"Playing"}, message:"hidden-fixture",
                  playback_devices:{Emby:[{id:"hidden-fixture",name:"hidden-fixture"}]},
                });
                state.services.Emby = state.services.Plex = state.services.Kodi = {connected:true,status:"Connected"};
                Object.assign(state.settings, {device_filters:{Emby:"hidden-fixture"},snooze:null,source:null,sharing:true,show_paused:false});
                window.fixtureInvoke = async (name, args) => {
                  commands.push(name === "autostart" && args.enabled !== null ? "login-write" : name);
                  if (name === "snapshot") return JSON.parse(JSON.stringify(state));
                  if (name === "nuvio_status") return {phase:"waiting_for_playback",link:"http://fixture.invalid/hidden-fixture"};
                  if (name === "status") return {checking:false,installing:false,available:false,message:""};
                  if (name === "autostart") return false;
                  throw new Error("Unexpected guide command "+name);
                };
                const help = $("playback-help"), picker = $("help-provider");
                const choose = name => { picker.value = name; picker.dispatchEvent(new Event("change")); };
                help.open = true;
                help.dispatchEvent(new Event("toggle"));
                for (const language of ["en","es","fr","vi"]) {
                  state.settings.ui_language = language;
                  await refresh();
                  const count = commands.length;
                  for (const name of defaultPriority) {
                    choose(name);
                    if (!$("help-provider-step").textContent.startsWith(name+" · ")) throw new Error("No guide for "+name);
                    if (/hidden-fixture|fixture.invalid/.test(help.textContent)) throw new Error("Private data in help");
                    if ($("settings").scrollWidth > $("settings").clientWidth + 1) throw new Error("Guide overflow "+language);
                  }
                  if (commands.length !== count || help.querySelector("summary").textContent !== t("Playback help")) throw new Error("Guide triggered a command or lost localization");
                  if ($("help-reports").textContent !== "Plex · "+t("Paused")+" / Kodi · "+t("Playing")) throw new Error("Competing reports missing");
                  results.push(language+" six private provider guides with no extra commands OK");
                }
                choose("Emby");
                $("help-provider-link").click();
                if (document.activeElement !== $("emby-device")) throw new Error("Filter shortcut missed");
                choose("Kodi");
                $("help-provider-link").click();
                if (document.activeElement !== $("select-source")) throw new Error("Manual source shortcut missed");
                choose("Nuvio");
                $("help-provider-link").click();
                if (document.activeElement !== $("nuvio-row").closest("article") || $("nuvio-link").value) throw new Error("Unsafe provider focus");
                $("help-source").click();
                if (document.activeElement !== $("priority-editor").querySelector("summary")) throw new Error("Priority editor shortcut missed");
                results.push("Provider, device, source and priority shortcuts move focus safely OK");
                $("help-discord-link").click();
                if (document.activeElement !== $("show-paused") || $("show-paused").checked) throw new Error("Changed pause setting");
                Object.assign(state, {discord:"Unavailable", discord_retry_at:null});
                state.settings.show_paused = true;
                selectTab("connections");
                await refresh();
                $("help-discord-link").click();
                if (document.activeElement !== $("application-ids").querySelector("summary")) throw new Error("Application ID shortcut missed");
                if (commands.some(name => !["snapshot","status","nuvio_status","autostart"].includes(name))) throw new Error("Unexpected commands "+commands);
                results.push("Discord and pause guidance leaves controls unchanged OK");
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(guidance ?? "")
                let onboarding = try await view.callAsyncJavaScript("""
                const state = JSON.parse(JSON.stringify(snapshot));
                Object.assign(state.settings, {setup_dismissed:false, sharing:false, source:"Plex", ui_language:"en"});
                state.services.Plex = {connected:false, status:"SignedOut"};
                Object.assign(state, {playback:null, demo:false, discord:"Unavailable"});
                window.fixtureInvoke = async name => name === "snapshot" ? JSON.parse(JSON.stringify(state)) : name === "nuvio_status" ? {phase:"disconnected"} : false;
                navigate("home");
                await refresh();
                if ($("first-run-setup").hidden || !$("connect-source").hidden || !$("idle-hint").textContent.includes("off")) throw new Error("First run must respect privacy");
                $("open-setup").click();
                if (!$("setup-guide").open || document.activeElement !== $("setup-guide").querySelector("summary") || $("sharing").checked) throw new Error("Setup entry point");
                $("setup-connect").click();
                if (activeTab !== "connections") throw new Error("Guide connection target");
                await refresh();
                state.services.Plex = {connected:true, status:"Connected"};
                state.discord = "Connected";
                await refresh();
                back();
                if ($("skip-setup").textContent !== "Finish Setup" || $("setup-playback-step").classList.contains("complete") || !$("setup-discord-step").classList.contains("complete")) throw new Error("Setup marked ready before playback");
                return "Setup shows current progress, honors privacy and opens Connections OK";
                """, arguments: [:], in: nil, contentWorld: .page)
                print(onboarding ?? "")
                view.setFrameSize(NSSize(width: 360, height: 560))
                let connectionLayout = try await view.callAsyncJavaScript("""
                const state = JSON.parse(JSON.stringify(snapshot));
                for (const name of defaultPriority) state.services[name] = {connected:false, status:"SignedOut"};
                Object.assign(state, {quick_code:null, signing_in:false, plex_servers:[], plex_signing_in:false, trakt_issue:null, jellyfin_issue:null});
                window.fixtureInvoke = async name => {
                  if (name === "snapshot") return structuredClone(state);
                  if (name === "nuvio_status") return {phase:"disconnected"};
                  if (name === "discover_media_servers") return [{name:"Salon", address:"https://fixture.invalid"}];
                };
                for (const details of $("settings").querySelectorAll("details[open]")) details.open = false;
                navigate("settings","connections");
                await refresh();
                const cards = [...document.querySelectorAll(".provider-card")];
                const visible = node => node.getBoundingClientRect().bottom <= $("panel-footer").getBoundingClientRect().top;
                if (!visible($("source-picker")) || cards.length !== 6 || !cards.every(visible)) throw new Error("Connection choices do not fit a standard panel");
                const kodi = rows.get("Kodi").querySelector(".connection");
                kodi.click();
                await Promise.resolve();
                if (!visible($("kodi-form")) || kodi.getBoundingClientRect().top < document.querySelector(".settings-tabs").getBoundingClientRect().bottom) throw new Error("Opening the last provider clipped its form or Cancel");
                kodi.click();
                const button = rows.get("Jellyfin").querySelector(".connection");
                button.click();
                await Promise.resolve();
                const form = $("jellyfin-form");
                if (document.activeElement !== form.elements.server || form.elements.server.clientWidth < 270 || form.querySelector("[data-discovery-picker]").hidden) throw new Error("Connection form focus or field width");
                $("jellyfin-method").value = "password";
                $("jellyfin-method").dispatchEvent(new Event("change"));
                state.settings.ui_language = "fr";
                await refresh();
                if ($("jellyfin-submit").textContent !== t("Sign In to Jellyfin") || !form.elements.password.required) throw new Error("Password method lost on language change");
                button.click();
                return "All six providers and source controls fit. Localized Jellyfin form retains method OK";
                """, arguments: [:], in: nil, contentWorld: .page)
                print(connectionLayout ?? "")
                let safety = try await view.callAsyncJavaScript("""
                const results = [], actions = [];
                const state = structuredClone(snapshot);
                state.services.Emby = {connected:true, status:"Connected"};
                state.settings.ui_language = "en";
                let receiver = { phase:"connected", link:"https://fixture.invalid/" };
                let finish;
                window.fixtureInvoke = async (name, args) => {
                  if (name === "snapshot") return structuredClone(state);
                  if (name === "nuvio_status") return structuredClone(receiver);
                  if (name === "stop_nuvio") {
                    actions.push("revoke");
                    receiver = {phase:"disconnected"};
                  }
                  if (name === "perform") {
                    actions.push(args.action.action);
                    if (args.action.action === "disconnect") state.services[args.action.source] = {connected:false, status:"SignedOut"};
                    if (args.action.action === "emby") {
                      if (args.action.server !== "https://fixture.invalid") throw new Error("Missing destination");
                      await new Promise(resolve => { finish = resolve; });
                      throw "Try again";
                    }
                  }
                  if (name === "discover_media_servers") return [];
                };
                const settle = async () => {
                  for (let n = 0; n < 20 && (pending.size || nuvioBusy); n++) await new Promise(resolve=>setTimeout(resolve, 1));
                  if (pending.size || nuvioBusy) throw new Error("Action did not settle");
                };
                await refresh();
                const button = rows.get("Emby").querySelector(".connection");
                button.click();
                if (document.activeElement !== $("disconnect-cancel") || $("disconnect-confirm").hidden || actions.length) throw new Error("Unsafe disconnect default");
                document.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}));
                if (!$("disconnect-confirm").hidden || document.activeElement !== button || page !== "settings" || actions.length) throw new Error("Disconnect Escape");
                button.click();
                selectTab("general");
                $("disconnect-accept").click();
                if (actions.length || !$("disconnect-confirm").hidden) throw new Error("Stale confirmation");
                selectTab("connections");
                await refresh();
                button.click();
                $("disconnect-accept").click();
                $("disconnect-accept").click();
                await settle();
                if (actions.join() !== "disconnect" || document.activeElement !== button || button.textContent !== "Connect") throw new Error("Disconnect was repeated or focus lost");
                results.push("Disconnect requires confirmation, cancels on Escape and restores keyboard focus OK");
                button.click();
                const form = $("emby-form");
                form.elements.server.value = "https://fixture.invalid";
                form.dispatchEvent(new Event("submit", {cancelable:true}));
                if (!finish || !form.inert || !button.disabled || $("plex-setup").inert) throw new Error("Busy form allowed edits or lost server");
                finish();
                await settle();
                if (form.inert || button.disabled || form.hidden || $("emby-error").textContent !== "Try again" || actions.join() !== "disconnect,emby") throw new Error("Failed sign-in did not restore the form");
                button.click();
                results.push("Provider submission protects the active form and retains input for retry OK");
                $("nuvio-connect").click();
                $("nuvio-reveal").click();
                if (!$("nuvio-link").value) throw new Error("Expected visible fixture pairing");
                $("nuvio-stop").click();
                if ($("nuvio-link").value) throw new Error("Confirmation left pairing visible");
                if (!$("disconnect-detail").textContent.includes("private link") || $("disconnect-detail").textContent.includes("fixture")) throw new Error("Revocation disclosure");
                receiver.link = "https://fixture.invalid/changed";
                await refresh();
                $("disconnect-accept").click();
                if (!$("disconnect-confirm").hidden || actions.includes("revoke")) throw new Error("Revoked different pairing");
                $("nuvio-stop").click();
                $("disconnect-accept").click();
                await settle();
                if (actions.join() !== "disconnect,emby,revoke" || document.activeElement !== $("nuvio-connect")) throw new Error("Receiver focus or revocation failed "+actions.join()+" "+document.activeElement.tagName+" "+document.activeElement.id+" "+nuvio.phase);
                results.push("Nuvio confirms only the current link and restores focus after revocation OK");
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(safety ?? "")
                let navigation = try await view.callAsyncJavaScript("""
                const state = structuredClone(snapshot);
                const reads = [], exports = [], copies = [], checks = [];
                Object.defineProperty(navigator,"clipboard",{configurable:true, value:{writeText:async value => {copies.push(value); throw new Error("Fixture clipboard unavailable");}}});
                window.fixtureInvoke = async (name, args) => {
                  if (name === "snapshot") return structuredClone(state);
                  if (name === "status") return {message:"Fixture", checking:false, installing:false};
                  if (name === "perform" && args.action.action === "read_log") return new Promise(resolve=>reads.push(resolve));
                  if (name === "perform" && args.action.action === "export_diagnostics") return new Promise(resolve=>exports.push(resolve));
                };
                const wait = () => new Promise(resolve=>setTimeout(resolve, 0));
                selectTab("advanced", true);
                await refresh();
                const draft = $("ids-form").elements.movie;
                $("application-ids").open = true;
                draft.value = "123456";
                draft.focus();
                const key = (key, options={}) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key,cancelable:true,bubbles:true,...options}));
                key("Escape",{isComposing:true});
                if (page !== "settings" || document.activeElement !== draft) throw new Error("IME Escape navigated away");
                key(",",{ctrlKey:true});
                if (draft.value !== "123456" || document.activeElement !== $("tab-advanced")) throw new Error("Settings shortcut lost edits");
                key("ArrowLeft");
                if (document.activeElement !== $("tab-connections")) throw new Error("Tab navigation");
                key("End");
                await refresh();
                $("view-log").click();
                if (document.activeElement !== $("log-file") || $("diagnostics-include-media").checked) throw new Error("Diagnostic entry focus or opt-in");
                $("log-file").value = "previous";
                $("log-file").dispatchEvent(new Event("change"));
                reads[1]("Previous");
                await wait();
                reads[0]("Current");
                await wait();
                if ($("log-text").textContent !== "Previous") throw new Error("Older log replaced the user's selection");
                checks.push("Log selection ignores out-of-order responses OK");
                $("diagnostics-include-media").click();
                $("copy-diagnostics").click();
                $("diagnostics-include-media").click();
                exports[0]("Cancelled");
                await wait();
                if (copies.length || $("log-text").textContent !== "Previous") throw new Error("Cancelled report reached clipboard");
                $("diagnostics-include-media").click();
                $("copy-diagnostics").click();
                exports[1]("Selected");
                await wait();
                if (copies.join() !== "Selected" || getSelection().toString() !== "Selected") throw new Error("Report fallback missing");
                $("diagnostics-include-media").click();
                if ($("log-text").textContent === "Selected") throw new Error("Stale report after opt-out");
                $("copy-diagnostics").click();
                key("Escape");
                reads[2]("Do not show");
                exports[2]("Do not copy");
                await wait();
                if ($("log-text").textContent || copies.length !== 1 || $("diagnostics-include-media").checked) throw new Error("Log retained stale report on exit");
                checks.push("Revoking history or leaving diagnostics cancels pending exports and clears the fallback OK");
                if (draft.value !== "123456" || document.activeElement !== $("view-log")) throw new Error("Log return lost draft or focus");
                checks.push("Composing, Settings shortcut, tab navigation and log return preserve drafts and focus OK");
                delete navigator.clipboard;
                return checks.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(navigation ?? "")
                view.setFrameSize(NSSize(width: 320, height: 350))
                let stress = try await view.callAsyncJavaScript("""
                const results = [];
                const state = structuredClone(snapshot), start = Math.floor(Date.now()/1000)-45;
                const long = "L’épisode 🎬 語 한국어 أحداث ".repeat(6) + "X".repeat(90);
                state.playback = {source:"Plex", title:long, content:{kind:"episode", season:504, number:1234, title:long}, start, end:start+35000};
                state.settings.snooze = {kind:"timed", until:start+1800};
                state.settings.sharing = true;
                state.services.Plex = {connected:true, status:"Unavailable", issue:long};
                state.playback_devices = {Plex:[{id:"long",name:long}]};
                state.settings.device_filters = {Plex:"long"};
                state.discord = "Unavailable";
                state.discord_issue = long;
                state.settings.setup_dismissed = false;
                state.discord_preview = {application:long,activity:{type:3,details:long,state:long,assets:{large_image:"fixture"}}};
                const update = {message:long, available:true, manual:true};
                window.fixtureInvoke = async name => {
                  if (name === "snapshot") return structuredClone(state);
                  if (name === "status") return update;
                  if (name === "nuvio_status") return {phase:"disconnected"};
                };
                const geometry = id => $(id).getBoundingClientRect();
                const verify = id => {
                  const box = $(id);
                  if (box.scrollWidth > box.clientWidth+1 || document.scrollingElement.scrollWidth > innerWidth+1) {
                    const bad = [...box.querySelectorAll("*")].filter(e=> e.getBoundingClientRect().right>innerWidth || (e.clientWidth && e.scrollWidth > e.clientWidth+1 && !e.matches("input,select"))).slice(0,7);
                    throw new Error([os,lang,scale,id,"width",box.scrollWidth,box.clientWidth,...bad.map(e=>(e.id||e.className||e.tagName)+":"+e.scrollWidth+"/"+e.clientWidth)].join(" "));
                  }
                  if (geometry("panel-footer").bottom > innerHeight+1 || document.scrollingElement.scrollTop || box.clientHeight < 25)
                    throw new Error([os,lang,scale,id,"height",innerHeight,geometry("panel-footer").bottom,box.clientHeight].join(" "));
                };
                for (const details of $("settings").querySelectorAll("details")) details.open = true;
                $("jellyfin-form").hidden = $("kodi-form").hidden = $("emby-form").hidden = false;
                let os,lang,scale;
                for (os of ["macos","windows","linux"]) {
                  document.body.dataset.os = os;
                  for (lang of ["en","es","fr","vi"]) {
                    state.settings.ui_language = lang;
                    state.settings.appearance = lang === "vi" || lang === "fr" ? "daylight" : "midnight";
                    for (scale of [1,2]) {
                      document.documentElement.style.fontSize = scale*13 + "px";
                      navigate("home");
                      await refresh();
                      verify("home");
                      for (const tab of ["general","connections","advanced"]) {
                        navigate("settings",tab);
                        await refresh();
                        if (tab === "connections") { renderPriority(); renderPlaybackHelp(); }
                        verify("settings");
                        const target = $(tab === "general" ? "ui-language" : tab === "connections" ? "jellyfin-submit" : "view-log");
                        target.focus();
                        target.scrollIntoView({block:"nearest"});
                        const rect = target.getBoundingClientRect();
                        const tabsBottom = document.querySelector(".settings-tabs").getBoundingClientRect().bottom;
                        if (rect.top < tabsBottom-1 || rect.bottom > geometry("panel-footer").top+1) throw new Error([os,lang,scale,target.id,"clipped",rect.top,rect.bottom,tabsBottom,geometry("panel-footer").top].join(" "));
                      }
                      notice("settings-error",long);
                      if (geometry("settings-error").bottom > geometry("panel-footer").top || !geometry("settings-error").height) throw new Error("Cannot see error");
                      verify("settings");
                      navigate("log");
                      text("log-text",long);
                      verify("log-viewer");
                    }
                    results.push(os+" "+lang+" · compact panel at 100% and 200% text across all pages OK");
                  }
                }
                document.documentElement.style.fontSize = "";
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(stress ?? "")
                view.setFrameSize(NSSize(width: 360, height: 160))
                let styleFile = URL(fileURLWithPath: CommandLine.arguments[1]).deletingLastPathComponent().appendingPathComponent("panel.css")
                let style = try String(contentsOf: styleFile, encoding: .utf8)
                let compact = try await view.callAsyncJavaScript("""
                document.body.dataset.os = "macos";
                navigate("settings","advanced");
                await refresh();
                const toolbar = document.querySelector(".toolbar");
                const viewer = $("view-log");
                viewer.focus();
                viewer.scrollIntoView({block:"nearest"});
                const row = viewer.getBoundingClientRect();
                if (row.top < toolbar.getBoundingClientRect().bottom || row.bottom > $("panel-footer").getBoundingClientRect().top || innerHeight !== 160) throw new Error("Very short viewport lost the diagnostics action");
                const result = ["Short viewport releases sticky tabs and keeps focused actions in view OK"];
                // Exercise both media states locally without changing the host's accessibility settings.
                const sheet = document.createElement("style");
                sheet.textContent = style;
                document.head.append(sheet);
                document.querySelector('link[rel="stylesheet"]').disabled = true;
                const rules = [...sheet.sheet.cssRules];
                const motion = rules.find(rule=>rule.conditionText?.includes("prefers-reduced-motion"));
                const contrast = rules.find(rule=>rule.conditionText?.includes("prefers-contrast"));
                if (!motion || !contrast) throw new Error("Missing accessibility queries");
                motion.media.mediaText = "not all";
                contrast.media.mediaText = "all";
                navigate("settings","general");
                const toggle = $("sharing");
                if (getComputedStyle(toggle,"::before").transitionDuration !== "0s" || getComputedStyle(toggle).outlineStyle !== "solid") throw new Error("Reduced motion or contrast fallback missing");
                const before = panelHeight();
                motion.media.mediaText = "all";
                if (getComputedStyle(toggle,"::before").transitionProperty !== "transform") throw new Error("Unexpected motion");
                toggle.checked = !toggle.checked;
                if (before !== panelHeight()) throw new Error("Switch changed native height");
                result.push("Reduced motion and high contrast rules, stable switch geometry OK");
                return result.join('\\n');
                """, arguments: ["style":style], in: nil, contentWorld: .page)
                print(compact ?? "")
                view.setFrameSize(NSSize(width: 360, height: 560))
                let pendingEdits = try await view.callAsyncJavaScript("""
                const state = structuredClone(snapshot);
                const checks = [], writes = [];
                Object.assign(state.settings,{sharing:true, show_paused:true, ui_language:"en",source:null,device_filters:{}});
                state.playback = null;
                state.services.Plex = {status:"Connected",connected:true};
                state.playback_devices = {Plex:[{name:"First",id:"a"},{name:"Second",id:"b"}]};
                let fail = false, release;
                window.fixtureInvoke = async (name,args) => {
                  if (name === "snapshot") return structuredClone(state);
                  if (name === "nuvio_status") return {phase:"disconnected"};
                  if (name !== "perform") return false;
                  const cmd = args.action;
                  writes.push(cmd);
                  if (writes.length === 1) await new Promise(resolve=>release=resolve);
                  if (fail) throw "Fixture settings unavailable";
                  if (cmd.action === "share") state.settings.sharing = cmd.enabled;
                  if (cmd.action === "source") state.settings.source = cmd.source;
                  if (cmd.action === "playback_device") state.settings.device_filters.Plex = cmd.device;
                };
                const settle = async () => {
                  for (let i=0;i<40 && (pendingChoices.size || refreshInFlight);i++) await new Promise(resolve=>setTimeout(resolve,1));
                  if (pendingChoices.size || refreshInFlight) throw new Error("Pending controls did not settle");
                };
                navigate("settings","general");
                await refresh();
                $("sharing").click();
                state.message = "Another provider changed";
                await refresh(true);
                if ($("sharing").checked) throw new Error("An unrelated poll reversed the pending privacy choice");
                for (let i=0;i<100;i++) $("sharing").click();
                if (writes.length !== 1) throw new Error("Overlapping privacy writes");
                release();
                await settle();
                if (writes.length > 2 || state.settings.sharing || $("sharing").checked) throw new Error("Wrong final privacy choice");
                checks.push("A delayed privacy save survives polling and 100 rapid changes OK");
                const choose = (id, value) => { $(id).value = value; $(id).dispatchEvent(new Event("change")); };
                selectTab("connections");
                await refresh();
                writes.length = 0;
                choose("select-source","Plex");
                choose("select-source","Kodi");
                choose("select-source","Emby");
                choose("plex-device","b");
                await refresh();
                if ($("select-source").value !== "Emby" || $("plex-device").value !== "b") throw new Error("Pending selection reset");
                release();
                await settle();
                if (state.settings.source !== "Emby" || state.settings.device_filters.Plex !== "b") throw new Error("Selection race");
                fail = true;
                choose("select-source","Plex");
                await settle();
                if ($("settings-error").hidden || $("select-source").value !== "Emby") throw new Error("Failed save did not restore confirmed choice");
                checks.push("Manual source and player selection settle independently and roll back on failure OK");
                return checks.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(pendingEdits ?? "")
                let rapidLifecycle = try await view.callAsyncJavaScript("""
                const state = structuredClone(snapshot);
                state.settings.setup_dismissed = true;
                state.settings.sharing = false;
                state.playback = null;
                state.message = "Nothing playing";
                let release, snapshots = 0;
                window.fixtureInvoke = async name => {
                  if (name === "snapshot") {
                    if (++snapshots === 1) return new Promise(resolve=>release=resolve);
                    return structuredClone(state);
                  }
                  if (name === "nuvio_status") return {phase:"disconnected"};
                };
                const late = refresh(true);
                for(let i=1;i<=100;i++) {
                  window.reelSignalPrepareOpen(5000+i);
                  window.reelSignalPanelVisibility(true);
                  window.reelSignalPanelVisibility(false);
                  if (refreshTimer !== undefined || !$("settings").inert || !$("playing").hidden) throw new Error("Visible before fresh snapshot");
                }
                const older = structuredClone(state);
                older.settings.sharing = true;
                older.playback = {title:"Stale", source:"Plex",content:{kind:"movie"},start:1,end:100};
                release(older);
                await late;
                await refresh();
                if (snapshots > 3 || snapshot.settings.sharing || !$("playing").hidden || refreshTimer !== undefined || !$("settings").hidden)
                  throw new Error("Stale presentation or repeated requests after hiding "+snapshots);
                return "100 rapid hide and reopen cycles coalesce pending snapshots and leave no timer OK";
                """, arguments: [:], in: nil, contentWorld: .page)
                print(rapidLifecycle ?? "")
                exit(0)
            } catch { print(error); exit(1) }
        }
    }
}
MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.prohibited)
    let config = WKWebViewConfiguration()
    config.websiteDataStore = .nonPersistent()
    config.userContentController.addUserScript(WKUserScript(source: "window.fixtureInvoke=async name=>name==='app_version'?'test':false;window.__TAURI__={core:{invoke:(...args)=>window.fixtureInvoke(...args)}};", injectionTime: .atDocumentStart, forMainFrameOnly: true))
    let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 360, height: 330), configuration: config)
    let check = Check()
    view.navigationDelegate = check
    let file = URL(fileURLWithPath: CommandLine.arguments[1])
    view.loadFileURL(file, allowingReadAccessTo: file.deletingLastPathComponent())
    DispatchQueue.main.asyncAfter(deadline: .now() + 15) { exit(2) }
    withExtendedLifetime((view, check)) { app.run() }
}
