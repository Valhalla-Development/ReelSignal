# ReelSignal

ReelSignal shows what you are watching on Discord. Open its menu-bar or system-tray icon to check playback, switch sources, or pause sharing.

![ReelSignal’s General settings in its native macOS menu-bar popover](docs/images/rust-general-daylight.png)

## Install and update

Choose the package for your computer from [GitHub Releases](https://github.com/Valhalla-Development/ReelSignal/releases). Check the assets listed on the release you are opening. Rust release filenames use `aarch64` for ARM64 and `x86_64` for x64.

| Platform | Packages | Install |
| --- | --- | --- |
| macOS 14+, Apple Silicon or Intel | Universal DMG | Open the DMG, then drag ReelSignal into Applications. |
| Windows 11, ARM64 or x64 | NSIS installer | Run the matching installer, then launch ReelSignal from Start. Microsoft Edge WebView2 is required. |
| Debian 12+ or a compatible Ubuntu or Pop!_OS release, ARM64 or x64 | DEB | Run `sudo apt install ./<filename>.deb`. |
| Fedora, ARM64 or x64 | RPM | Run `sudo dnf install ./<filename>.rpm`. |
| Compatible Linux desktop, ARM64 or x64 | AppImage | Make the downloaded file executable and run it. Linux still needs a tray host and an unlocked Secret Service keyring. |

On a signed Rust build, **Settings → Advanced → Check for Updates** selects and verifies the update for the installed format and architecture. macOS, Windows and AppImage use **Install and Relaunch**. DEB and RPM use **Download Verified Package**. Quit ReelSignal, install that verified file with your package manager, then reopen the app. Local builds require their own updater key to check signed updates. Prereleases are available from the relevant release page.

See the [build and verification guide](docs/rust-rewrite.md) for local development and limitations.

## Connect a playback service

Open **Settings → Connections**. Start a film or episode in your player and leave official Discord desktop open in the same session.

| Service | Setup |
| --- | --- |
| Trakt | Sign in through the browser. Your player must scrobble to that account. |
| Plex | Use browser sign-in and choose a discovered Plex server. Advanced manual setup accepts a server URL, username and token. |
| Jellyfin | Use Quick Connect or sign in with your server username and password. |
| Emby | Enter the server URL and credentials for the account whose sessions ReelSignal should read. |
| Kodi | Enter the URL of an existing Kodi web interface you control. ReelSignal uses read-only playback queries. |

**Presence Source** can pin one provider. **Automatic** uses the first provider reporting playback in ReelSignal’s priority order. **Share on Discord** controls sharing. Click the Discord status indicator to open the timed and next-title snooze controls. The paused-playback preference applies when the provider explicitly reports a pause.

The separate Nuvio prototype is described in [the tracking add-on guide](docs/nuvio-prototype.md).

The Linux tray needs a StatusNotifier host. Wayland popover positioning depends on layer-shell support and the tray host. ReelSignal looks for the established desktop, Flatpak and Snap Discord sockets before the Vesktop Flatpak fallback. The Vesktop socket path works without a compatibility symlink. Other Vesktop packages and clients need separate validation.

## Artwork, ratings and privacy

Open **Settings → General → Artwork and Ratings**. Builds with a bundled TMDB credential can retrieve metadata and artwork without an override. OMDb is optional. Add an [OMDb key](https://www.omdbapi.com/apikey.aspx) to prefer IMDb movie ratings when available. ReelSignal otherwise uses the TMDB rating when available.

Use **Settings → Advanced → Discord Presence** to preview the fields ReelSignal sends, hide details and test the IPC connection. Discord controls how the activity is displayed in its own client. See [custom Discord applications](docs/custom-discord-apps.md) for your own application names and artwork.

ReelSignal keeps credentials in the OS credential store. Provider credentials and private server links are excluded from Discord activity. **Settings → Advanced → Diagnostic Log** shows redacted current and previous events. **Copy Diagnostics** omits account credentials, private titles and paths.

## Developer checks

```sh
cargo run --locked -p reelsignal --features custom-protocol
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
node --test rust/desktop/tests/ui.test.mjs
```

ReelSignal is licensed under [GPL-3.0](LICENSE). This product uses the [TMDB](https://www.themoviedb.org/) API but is not endorsed or certified by TMDB. Open **Settings → Advanced → Credits** for attribution.
