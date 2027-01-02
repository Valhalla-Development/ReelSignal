# Build and verify ReelSignal

The Rust workspace implements provider connections, metadata, Discord IPC, account settings and native tray behavior. Tauri hosts the shared WebView. macOS uses an AppKit status item and transient popover, Windows uses the notification area, and Linux uses StatusNotifier.

## Run locally

Use Rust 1.97 or later and Node.js. From the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
node --test rust/desktop/tests/ui.test.mjs
cargo run --locked -p reelsignal --features custom-protocol
```

Use `-- --demo` for a sample playing title or `-- --demo-idle` for the idle fixture. These modes skip the credential vault, provider polling, Discord writes, login registration and release checks. Use `-- --show` for immediate display when debugging. For tray acceptance, start the app and open it through the actual status item.

## Bundle the application

Use a pinned Tauri CLI from `rust/desktop`. Bundles are written under the workspace's `target` directory. See the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/).

| Platform | Build dependencies | Local bundle command |
| --- | --- | --- |
| macOS 14+ | Xcode command-line tools, both Rust targets, Python 3 | `npx --yes @tauri-apps/cli@2.13.1 build --target universal-apple-darwin --bundles app -- --locked` |
| Windows 11 | Visual Studio C++ Build Tools, Windows SDK, MSVC Rust target, WebView2 | `npx --yes @tauri-apps/cli@2.13.1 build --bundles nsis -- --locked` |
| Linux | GTK 3, WebKitGTK 4.1, Ayatana AppIndicator, D-Bus, distribution package tools | `npx --yes @tauri-apps/cli@2.13.1 build --bundles deb,rpm,appimage -- --locked` |

On Debian, the native build packages include `build-essential`, `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libxdo-dev` and `libdbus-1-dev`. The release workflow creates one universal Apple Silicon and Intel Mac package and separate ARM64 and x64 Windows and Linux packages. The macOS release assembler builds the branded drag-to-Applications DMG with the original high-resolution background. The build-time packaging script uses Swift only to render the artwork; the application is Rust. Use the matching `--target` when cross-building. A cross-compiled binary still needs its native runtime check.

The release assembler selects platform and package-format assets, validates Windows NSIS payload headers, normalizes Debian prerelease versions before signing, and checks RPM metadata. Run `python3 scripts/release/assemble.py validate` from the repository root. The manually triggered test workflow uses throwaway signing material. A publish run requires explicit release authorization and matching `TAURI_SIGNING_PRIVATE_KEY` and `REELSIGNAL_TAURI_UPDATE_PUBLIC_KEY`. `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` is used for an encrypted key. The updater verifies a version-bound signature independently of OS trust. The [hosted metadata build](movier.md) requires the scoped `REELSIGNAL_MOVIER_KEY` Actions secret and the hosted acceptance flag. Test packages use a disposable fixture. Published builds retain their existing metadata path until rollout. Keep local personal credentials out of artifacts. The public updater key is a repository variable and the private key is an Actions secret; preserve that key for future releases. Do not reuse the legacy Sparkle key or test keys. The stable update feed is `releases/latest/download/latest.json`; prereleases must be installed manually until a stable release is available. The updater signature is separate from macOS notarization and Windows Authenticode signing.

## Isolate a native Mac fixture

From `rust/desktop`:

```sh
npx --yes @tauri-apps/cli@2.13.1 build --debug --bundles app \
  --config '{"productName":"ReelSignal Rust Fixture","identifier":"org.valhalladev.ReelSignal.RustFixture","plugins":{"deep-link":{"desktop":{"schemes":[]}}}}' \
  -- --locked
```

Open the bundle and click its stock `play.tv` status symbol. This debug identifier selects the account-free fixture. A local ad hoc signature can be verified with `codesign --verify --deep --strict`. Keep the app and bundle identity separate from the currently paired profile.

For normal auth acceptance, install an app that registers `reelsignal://trakt`. Use a synthetic callback fixture for state, cancellation and positioning regressions. Keep real account login on the test device.

## Native acceptance

- **macOS:** Click the menu-bar icon. Check anchor, dismiss, reopen Home, Settings, appearance and keyboard navigation. On an isolated pair of signed candidate builds, check same-version and newer-version update results, relaunch and preferences retention.
- **Windows:** Extract the NSIS payload and check that its architecture matches the installer and its PE subsystem is Windows GUI. On Windows, launch from Start, check that no console opens and test the tray and Trakt browser return both from the visible tray and with the icon in overflow. Test a signed two-version NSIS upgrade with an isolated profile.
- **Linux:** Check real primary tray activation, outside dismissal, short-screen scrolling and Quit. Plasma Wayland bottom-panel behavior and Debian Xvfb tray activation were exercised on earlier builds. Check COSMIC and other tray hosts separately. For each advertised architecture verify DEB and RPM through the package manager and verify AppImage through its own update path. Confirm Discord and the Vesktop Flatpak fallback without a compatibility symlink.
- **Playback:** Check current and next title, explicit pause, resume, stop, Discord restart, sharing off, snooze and source selection. Trakt alone does not report an authoritative pause. Use a provider fixture when real credentials are unavailable.
- **Updates:** Check current, newer, missing or incompatible asset, service failure and invalid signature. Record detection, installation, relaunch and retained settings separately. Release signing, hosted CI and any unrun native tests need their own evidence.

The historical Swift and original Linux reference remains available at the `v0.1.12` tag.
