<div align="center">
  <img id="top" src="ReelSignal/Assets.xcassets/AppIcon.appiconset/AppIcon-256.png" width="112" alt="ReelSignal icon">
  <h1>ReelSignal</h1>
  <p>Connect Trakt, Plex or Jellyfin and share what you're watching as Discord Rich Presence.</p>
  <p>
    <a href="https://discord.gg/Q3ZhdRJ"><img src="https://img.shields.io/discord/495602800802398212.svg?colorB=5865F2&amp;logo=discord&amp;logoColor=white&amp;style=for-the-badge" alt="Discord"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/stargazers"><img src="https://img.shields.io/github/stars/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=yellow" alt="Stars"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/network/members"><img src="https://img.shields.io/github/forks/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=orange" alt="Forks"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/issues"><img src="https://img.shields.io/github/issues/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=red" alt="Issues"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/releases/latest"><img src="https://img.shields.io/github/v/release/Valhalla-Development/ReelSignal?style=for-the-badge&color=5865F2" alt="Latest release"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/blob/main/LICENSE"><img src="https://img.shields.io/github/license/Valhalla-Development/ReelSignal?style=for-the-badge&color=blue" alt="GPL-3.0 licence"></a>
  </p>
  <p><strong>macOS 14+</strong> · Apple Silicon &nbsp; | &nbsp; <strong>Windows 11 and Linux</strong> · x64 &amp; ARM64</p>
  <p><a href="#installation">Installation</a> · <a href="#connect-a-service">Connections</a> · <a href="#artwork-and-ratings">Artwork &amp; ratings</a> · <a href="#build-from-source">Build from source</a></p>
</div>

---

## 🎬 ReelSignal

ReelSignal runs in your menu bar or system tray and updates your Discord activity as playback changes.

<table>
  <tr>
    <td align="center"><strong>In your menu bar</strong></td>
    <td align="center"><strong>On Discord</strong></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/menu-bar.png" width="360" alt="ReelSignal menu showing the current episode and connection status"></td>
    <td align="center"><img src="docs/images/discord-presence.png" width="360" alt="Discord activity showing the series, episode, artwork and playback progress"></td>
  </tr>
</table>

## ✨ Features

<table>
  <tr>
    <td width="50%">
      <h3>📺 Discord Rich Presence</h3>
      <p>Share films and TV shows with episode details and playback progress.</p>
    </td>
    <td width="50%">
      <h3>🔗 Multiple Connections</h3>
      <p>Connect Trakt, Plex or Jellyfin and choose which service to use.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <h3>🎨 Artwork &amp; Ratings</h3>
      <p>Show TMDB artwork and optional IMDb ratings from OMDb.</p>
    </td>
    <td width="50%">
      <h3>🖥️ Menu Bar &amp; System Tray</h3>
      <p>Check playback and connection status without opening a full window.</p>
    </td>
  </tr>
</table>

ReelSignal also supports custom Discord application IDs, custom metadata keys and signed update checks on macOS, Windows and Linux.

<a id="installation"></a>

## 🛠️ Installation

Choose the Rust package for your OS and processor from [GitHub Releases](https://github.com/Valhalla-Development/ReelSignal/releases). The filenames use `aarch64` for ARM64 and `x86_64` for x64.

| Platform | Package | Install |
| --- | --- | --- |
| macOS 14+, Apple Silicon | `darwin-aarch64.dmg` | Open the DMG, drag ReelSignal into Applications, then launch from Applications. |
| Windows 11, x64 or ARM64 | `windows-…-nsis.exe` | Run the installer, then launch ReelSignal from Start. It uses Microsoft Edge WebView2. |
| Debian 12+ and compatible Ubuntu/Pop!_OS, x64 or ARM64 | `linux-…-deb.deb` | From the download folder, install with `sudo apt install ./<filename>.deb`. |
| Fedora, x64 or ARM64 | `linux-…-rpm.rpm` | From the download folder, install with `sudo dnf install ./<filename>.rpm`. |

Click the icon in the menu bar or system tray. On Linux, use a desktop session with a StatusNotifier tray host and an unlocked Secret Service keyring. Wayland placement depends on the compositor's layer-shell support and the tray host's coordinates.

Keep official Discord desktop open in the same session. Linux tries the established desktop, Flatpak and Snap Discord sockets first, then the Vesktop Flatpak socket at `$XDG_RUNTIME_DIR/.flatpak/dev.vencord.Vesktop/xdg-run/discord-ipc-N`. The packaged app has completed a handshake and ping against that socket layout in a local fixture without a symlink. Other Vesktop distributions and other Discord clients are outside verified support.

<a id="connect-a-service"></a>

## 🔗 Connect a Service

Open **Settings → Connections** and connect your playback service.

| Service | What you'll need |
| --- | --- |
| **Trakt** | Sign in through your browser and use a player that scrobbles playback to Trakt. |
| **Plex** | Enter your server address, Plex username and Plex token. |
| **Jellyfin** | Enter your server address and connect using Quick Connect or your Jellyfin username and password. |

Start a film or episode, keep Discord open and enable **Share on Discord** in ReelSignal's settings. The menu shows the current playback and connection status. If you connect more than one service, **Presence Source** lets you select one or use **Automatic**, which checks Plex, Jellyfin and then Trakt for active playback.

The default Discord applications include the `reelsignal_playback` image for titles without a poster. A custom Discord application would need that asset uploaded separately. ReelSignal omits the large image when a custom application has no poster.

<a id="artwork-and-ratings"></a>

## 🎨 Artwork and Ratings

Release builds include TMDB access for artwork, so a separate key is not required for posters. You can use your own TMDB key in **Settings → Artwork and Ratings** if you prefer.

For movies, ReelSignal uses the IMDb rating when OMDb provides one. Add your own [OMDb API key](https://www.omdbapi.com/apikey.aspx) in the same settings to enable that lookup. If OMDb is unavailable or has no rating, ReelSignal uses the TMDB score when available. TMDB attribution appears under **Settings → Credits**.

## 🔄 Updates

ReelSignal checks for updates automatically. To check on demand, open **Settings → Check for Updates**. Signed builds select an asset for the installed package format and processor and verify its signature and version before use.

- **macOS and Windows:** Use **Install and Relaunch** to apply a matching signed update.
- **Fedora and Debian-based Linux:** Use **Download Verified Package**. ReelSignal verifies the download before saving it in Downloads. Quit ReelSignal, install the file with `dnf` or `apt` as above, then reopen it.
- Local builds without an updater public key report that signed updates are unavailable. GitHub’s stable update feed offers stable releases; use the release page for prerelease downloads.

## 🔧 Troubleshooting

- **No Discord activity:** Make sure Discord's desktop app is open in the same session, **Share on Discord** is enabled, and your selected source is connected and playing something.
- **Trakt shows nothing:** Confirm that your player is scrobbling to the Trakt account connected to ReelSignal.
- **No artwork or rating:** Open **Settings → View Log** to see which metadata lookup succeeded or failed. The viewer has current and previous logs, each capped at 512 KiB.
- **No Linux panel icon:** Check that your desktop provides a StatusNotifier tray host.

<a id="build-from-source"></a>

## 💻 Build from Source

The Rust desktop app targets macOS, Windows and Linux. See the [Rust build and verification guide](docs/rust-rewrite.md) for dependencies, platform bundles and the account-free fixture. To launch the Rust tray app from this checkout:

```sh
cargo run --locked -p reelsignal --features custom-protocol
```

Run the workspace and panel checks from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
node --test rust/desktop/tests/ui.test.mjs
```

## 🙏 Credits

ReelSignal uses [Trakt](https://trakt.tv/), [OMDb](https://www.omdbapi.com/) and [TMDB](https://www.themoviedb.org/). This product uses the TMDB API but is not endorsed or certified by TMDB.

## 📜 Licence

ReelSignal is open source under the [GNU General Public License v3.0](LICENSE).

---

<div align="center">
  <a href="https://github.com/Valhalla-Development/ReelSignal/issues">🐛 Report an issue</a> &nbsp; | &nbsp;
  <a href="https://github.com/Valhalla-Development/ReelSignal/issues">💡 Suggest a feature</a> &nbsp; | &nbsp;
  <a href="https://discord.gg/Q3ZhdRJ">💬 Join our Discord</a>
  <p><a href="#top">🔝 Back to top</a></p>
</div>
