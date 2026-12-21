# ReelSignal Rust rewrite

## Baseline at c45bcd3

| Area | macOS release | Linux release |
| --- | --- | --- |
| Entry point | Xcode's ReelSignal scheme or an installed menu bar app | Application launcher and AppIndicator tray |
| Panel | Transient popover, playback card, 64 × 96 poster, elapsed progress with remaining time, settings gear, status footer, quit | GTK panel with the same playback and settings roles, anchored where the compositor supports it |
| Connections | Trakt browser OAuth with PKCE, Plex server/token/username, Jellyfin Quick Connect or password | Same Swift provider engine, driven by a GTK front end |
| Selection | Automatic chooses Plex, Jellyfin, then Trakt. An explicit selection shares only that connected source. | Same |
| Presence | Discord desktop IPC, separate movie/TV IDs, localized titles and art, progress and provider links, clear on pause/exit | Same, with native and sandboxed Discord socket discovery |
| Artwork | TMDB film/season posters, episode stills and localized names, OMDb IMDb movie ratings with TMDB score fallback | Same, with the bundled TMDB credential supplied by the launcher |
| Settings | Provider connections, selected source, metadata keys, custom Discord IDs, sharing, login item, updates and bounded diagnostics | Same roles, with XDG login and log locations |
| Updates | Daily/manual release checks, Sparkle signed installation in configured packages, browser fallback | Daily/manual release checks, verified packaged updates and browser fallback |

The checked-in [menu screenshot](images/menu-bar.png) defines the playback panel's size, content and visual hierarchy. The [Discord screenshot](images/discord-presence.png) shows the output for active TV playback. The Swift app and Linux launcher remain in the checkout as the parity reference.

## Build and run the Rust app

The Rust engine owns provider sign-in, playback polling, metadata, Discord IPC, preferences, and credential storage. Tauri supplies the platform WebView and the Windows tray integration. Rust uses native AppKit on macOS and the StatusNotifier protocol on Linux. The workspace keeps its lockfile and the WebView uses checked-in assets.

From the repository root, use Rust 1.97 or later:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
node --test rust/desktop/tests/ui.test.mjs
cargo run --locked -p reelsignal --features custom-protocol
```

Launch with `-- --show` to open the panel immediately. Use `-- --demo` for the playback fixture or `-- --demo-idle` for the connected idle state. On macOS, click the menu-bar icon after launch. On Linux, add `--tray-only` to either fixture to start with the panel closed and exercise the tray entry point. Fixture mode uses the sample in the checked-in menu screenshot and runs without loading the credential vault, polling providers, publishing Discord activity, registering login items, or checking GitHub releases.

For packaged builds, run the following commands from `rust/desktop` using Node.js and the Tauri CLI. Packages are written under the workspace's `target` directory.

| Platform | Prerequisites | Local bundle command |
| --- | --- | --- |
| macOS 14+ | Xcode command-line tools | `npx --yes @tauri-apps/cli@2 build --bundles app,dmg -- --locked` |
| macOS universal | Xcode command-line tools and both Rust macOS architecture targets | `npx --yes @tauri-apps/cli@2 build --target universal-apple-darwin --bundles app,dmg -- --locked` |
| Windows | Visual Studio C++ Build Tools with the Windows SDK, Rust MSVC target, Microsoft Edge WebView2 | `npx --yes @tauri-apps/cli@2 build --bundles nsis -- --locked` |
| Debian 12+ and Ubuntu | GTK 3, WebKitGTK 4.1, Ayatana AppIndicator, D-Bus and an unlocked Secret Service keyring | `npx --yes @tauri-apps/cli@2 build --bundles deb,appimage -- --locked` |
| Fedora | GTK 3, WebKitGTK 4.1, GTK layer-shell, D-Bus and an unlocked Secret Service keyring | `npx --yes @tauri-apps/cli@2 build --bundles rpm -- --locked` |

Debian/Ubuntu developers can install the native build libraries with `sudo apt install build-essential libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev`. The [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) cover equivalent packages for other distributions. On Linux, start the installed app and click the ReelSignal tray icon to toggle the popout. Quit is in the playback footer. The desktop must provide a StatusNotifier tray host. Placement uses the coordinates sent by that host. On Wayland the compact surface uses version 4 or newer of the layer-shell protocol. If the tray host supplies no coordinates, layer-shell placement uses the top-right area of the primary output, as in the GTK reference. Compositors without compatible layer-shell choose the ordinary window's position.

Use an installed bundle for browser callback testing. It registers `reelsignal://trakt`. Trakt uses the existing public client and the provider's [authorization code flow with PKCE](https://developer.trakt.tv/docs/authentication-oauth). The **Advanced** connection settings accept another public client with the same registered redirect URI.

## Settings and updates

- Open **Settings → Connections** to connect a playback service. ReelSignal uses Keychain on macOS, Credential Manager on Windows and Secret Service on Linux.
- For local artwork, add a TMDB credential in Settings. To supply default artwork access in packaged builds, provide the existing release build variable `REELSIGNAL_TMDB_KEY`. A user key takes precedence. An OMDb key is optional.
- ReelSignal checks for updates at startup and daily. It can install updates when configured with a Tauri updater public key and a matching signed asset for its platform. Signed release builds use a local Tauri configuration override with `bundle.createUpdaterArtifacts` enabled and `plugins.updater.pubkey` set. The release must include the generated signatures and a compatible `latest.json` manifest. Installation requires the signed version to match the offered version. Without signed assets, ReelSignal opens the release download for a compatible platform package. See [Tauri updater configuration](https://v2.tauri.app/plugin/updater/).
- The Xcode scheme and prior Linux installer target the reference implementations. They can still be used to compare existing release behavior.

## Local verification

- **macOS 26.6.2, Apple Silicon.** Built the application bundle and opened a fixture copy with its own bundle identifier through macOS Launch Services. Compared the rendered 720 × 508 fixture with the 722 × 512 reference. The poster, progress, status footer and controls follow the reference. The WebView uses its own typography and material rendering. Opened Settings, expanded Connections, read the fixture log, returned with Escape and quit the fixture. Local playback capture is in `target/reelsignal-smoke/macos-playback.png`.
- **Debian 12, ARM64.** Built the desktop binary and passed the Rust tests inside the local Debian container. Launched the GTK/WebKit fixture under Xvfb and exercised Settings, Connections and Escape. The observed panel heights were 265, 313, 472 and 265 pixels respectively. Built and inspected an ARM64 Debian package in `target/reelsignal-smoke/ReelSignal-linux-arm64.deb`. Its desktop entry includes the URL argument and the Trakt scheme handler. The Xvfb smoke test covered the panel and keyboard behavior. A physical tray host and Wayland placement remain unverified.
- **Windows x64.** Cross-built the complete `x86_64-pc-windows-msvc` binary with `cargo-xwin` and inspected it as an x86-64 PE32+ executable. Built an unsigned NSIS x64 debug installer with NSIS 3.11. The installer and standalone debug executable are in `target/reelsignal-smoke/ReelSignal-windows-x64-setup.exe` and `target/reelsignal-smoke/ReelSignal-windows-x64.exe`. The cross-linker reported missing Microsoft debug symbols. No native Windows session was available to exercise WebView2, the tray, browser callbacks or named-pipe connections.
- **Regression checks.** Passed the Rust playback, provider, Discord IPC, metadata and log rotation tests on macOS and Debian. Passed strict Rust Clippy and formatting on macOS, JavaScript syntax and both UI contract tests, and the original Swift/Linux fixture suite. These runs used test credentials and fixtures. Live provider sign-in, signed production update installation, Intel macOS and x86-64 Linux runtime were outside the local smoke tests.

## Local implementation commits

| Commit | Scope |
| --- | --- |
| `a79125e` | Reference inventory and Rust playback model |
| `9026cb5` | Trakt, Plex and Jellyfin provider clients |
| `e806003` | Discord transport and artwork and ratings |
| `ad9686b` | Polling, preferences and credential vault |
| `160b0a6` | Desktop app and platform integration |
| `2c36362` | Preferences navigation regression and visual refinements |
| `f9bdb01` | Debian tray dependency metadata |


## macOS menu-bar verification

The macOS branch uses an AppKit status item with the system `play.tv` symbol. Rust hosts the shared WebView inside a transient `NSPopover`, with the status button as the anchor. AppKit provides the arrow, material and menu-bar appearance. The panel shows Trakt and Discord alongside any connected Plex or Jellyfin services. Linux and Windows use their existing tray entry points.

The debug fixture has a separate bundle identifier and no Trakt URL registration. Build it from `rust/desktop`:

```sh
npx --yes @tauri-apps/cli@2 build --debug --bundles app \
  --config '{"productName":"ReelSignal Rust Fixture","identifier":"org.valhalladev.ReelSignal.RustFixture","plugins":{"deep-link":{"desktop":{"schemes":[]}}}}' \
  -- --locked
```

Open **ReelSignal Rust Fixture.app**, then click its menu-bar symbol. The packaged fixture uses sample data by default. Passing `--demo-idle` selects the idle state. The local signed test copy is `target/macos-parity/ReelSignal Rust Fixture.app`.

On the MacBook's Retina display, native mouse clicks opened and toggled the Rust popover and opened the Swift reference at the same menu-bar location. The Rust icon and the already open popover moved together from x=909 to x=823 points when the menu bar reflowed. The popover stayed at y=28 points, just under the icon. A click on a verified blank test window dismissed the popover. Settings and Connections showed the expected fixture statuses. The test used isolated data and the Mac's current dark appearance.

The side-by-side evidence is in `target/macos-parity/retina-comparison.png`. It includes the status items and equivalent idle, playback and Connections states. The Mac formatting and strict Clippy checks, Rust tests, and both UI contract tests passed. The Debian ARM64 build, tests and X11 panel smoke passed. Windows x64 cross-compilation passed. Native Windows and Wayland runtime tests were outside this follow-up.

The native status item and popover are in `d0c8867`. The Mac appearance, fixture and service-status changes are in `faca0ec`.

## Linux tray verification

The ARM64 Debian package was exercised under Xvfb with a local StatusNotifier watcher. The watcher received registration, confirmed the item advertised no menu and called the same primary activation method a desktop tray uses. The 360-pixel-wide panel opened at the supplied top-right coordinates, toggled closed and reopened. Playback, Settings and expanded Connections measured 244, 313 and 472 pixels high. Escape returned to the playback size, moving focus to an outside window dismissed the panel, and Quit in the footer exited the fixture. The Fedora 44 ARM64 container installed the RPM and resolved its runtime libraries. The two placement unit tests, twelve engine tests, four UI tests and the macOS build check also passed.

## Short-display tray verification

The Fedora KDE 45 ARM64 guest ran the binary extracted from the test RPM in demo mode at 1280 × 960 and 150% scale. Real primary clicks on the Plasma Wayland bottom tray opened Home centered over the icon. Settings and expanded Connections grew upward while the lower controls stayed above the dock. With enough sections expanded to exceed the available height, scrolling reached Launch at Login. A bare desktop click dismissed Connections, reopening displayed compact Home, and Quit removed the fixture tray icon. The guest's original mode was restored.

The final rebuild adds a short focus settling period to the fallback window path used by X11. The final Debian package passed the 1280 × 410 Xvfb tray watcher test. Home and Settings measured 244 and 313 pixels high, and the expanded Settings panel was capped at 378 pixels. The bottom edge stayed fixed on resize. Reopening after a tray toggle or outside dismissal returned to the Home height, and Quit exited.

The macOS build and Windows x64 cross-check passed. Native macOS and Windows reopen behavior, COSMIC Wayland, and multiple physical outputs were outside this follow-up's live test.
