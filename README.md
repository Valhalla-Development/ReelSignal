# ReelSignal

ReelSignal shares the movie or series you are watching on Discord. It runs quietly in the menu bar on macOS or the system tray on Windows and Linux.

[Download ReelSignal](https://reelsignal.valhalladev.org/) · [Setup guide](https://reelsignal.valhalladev.org/#setup) · [GitHub Releases](https://github.com/Valhalla-Development/ReelSignal/releases) · [Discord community](https://discord.gg/Q3ZhdRJ)

![ReelSignal showing active playback](website/assets/playback.png)

## Install

Use the download page to select the installer for your operating system and processor. You can also download the packages directly from GitHub Releases.

| Platform | Package | Installation |
| --- | --- | --- |
| macOS 14+, Apple Silicon or Intel | Universal DMG | Open the DMG and drag ReelSignal into Applications. |
| Windows 11, ARM64 or x64 | EXE | Run the installer, then launch ReelSignal from Start. Microsoft Edge WebView2 is required. |
| Debian 12+ and compatible distributions, ARM64 or x64 | DEB | Open with your package installer or run `sudo apt install ./<filename>.deb`. |
| Fedora and compatible RPM distributions, ARM64 or x64 | RPM | Open with your package installer or run `sudo dnf install ./<filename>.rpm`. |
| Other compatible Linux desktops, ARM64 or x64 | AppImage | Make the file executable and run it. |

The Linux app needs WebKitGTK 4.1, a compatible desktop tray with a StatusNotifier host, and an unlocked Secret Service keyring. Wayland placement depends on the compositor and tray host. See the [Linux notes](docs/rust-rewrite.md#native-acceptance). macOS and Windows releases are not Apple-notarized or Windows Authenticode-signed; download only from the official project and check the published SHA-256 checksums.

## Connect a playback service

Keep Discord desktop open and launch ReelSignal. Follow the first-run guide or open **Settings → Connections**. Connect a service, then start playing a movie or episode.

| Service | Setup |
| --- | --- |
| Trakt | Sign in in your browser or scan the QR code. Your player must scrobble to that account. |
| Nuvio | Choose your playback device and install the generated private add-on link in Nuvio. [Nuvio setup and troubleshooting](docs/nuvio-prototype.md). |
| Jellyfin | Use Quick Connect or sign in to your server. |
| Plex | Sign in in your browser and select your server. Advanced setup supports a server URL, username and token. |
| Emby | Enter your server URL and sign in to the account whose playback you want to share. |
| Kodi | Connect to the web interface on a Kodi installation you control. ReelSignal only reads playback. |

**Presence Source** lets you select a preferred provider; Automatic chooses a currently playing service in priority order. A manually selected source is retried if it disconnects rather than silently switching. Pause, resume and seeking update Discord when the provider reports them. Trakt alone doesn't reliably distinguish a pause from a stop.

## Discord appearance and privacy

![Example movie or series presence in Discord](website/assets/discord.png)

- Choose System, Midnight, Daylight or Glass in **Settings → General**. Glass is available on supported macOS setups. The app supports English, Spanish, French and Vietnamese, with system-language detection.
- Use **Share on Discord** to switch sharing off, or snooze for 30 minutes, an hour, or until the next title.
- **Settings → Advanced → Discord Presence** lets you preview the outgoing activity, test the connection and hide episode names, ratings or playback time. Discord controls the rendering of your profile.
- Release builds include a TMDB credential for titles, artwork, episode information and ratings. An optional [OMDb API key](https://www.omdbapi.com/apikey.aspx) prefers IMDb movie ratings where available. See [artwork and ratings setup](https://reelsignal.valhalladev.org/#setup).
- Want your own Discord application names and icons? Follow the [custom Discord applications guide](docs/custom-discord-apps.md).

ReelSignal connects directly to your chosen services and sends presence through the local Discord client. See [privacy and data handling](docs/privacy.md) for what is stored and shared, including local credential storage and diagnostic logs.

## Updates

Official signed release builds check for updates at launch and every 24 hours. To check manually, open **Settings → Advanced → Check for Updates**.

- macOS, Windows and AppImage: **Install and Relaunch**.
- DEB and RPM: **Download Verified Package**. Quit ReelSignal, install the downloaded package with your package manager, then reopen it.

Updater signatures are verified before installation. The updater follows stable GitHub releases; prerelease and isolated development builds may require manual installation. If you are upgrading from the previous Swift or Linux app, install the new release once and reconnect your services.

## Development

See the [build and verification guide](docs/rust-rewrite.md) for local builds, dependencies, testing and release packaging. Report problems on [GitHub Issues](https://github.com/Valhalla-Development/ReelSignal/issues) or join the Discord community.

ReelSignal is licensed under [GPL-3.0](LICENSE). It uses the [TMDB](https://www.themoviedb.org/) API but is not endorsed or certified by TMDB. See **Settings → Advanced → Credits** for attribution.
