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
  <p><strong>macOS 14+</strong> · Apple Silicon &amp; Intel &nbsp; | &nbsp; <strong>Linux</strong> · x64 &amp; ARM64</p>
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

ReelSignal also supports custom Discord application IDs, a custom TMDB key and update checks on macOS and Linux.

<a id="installation"></a>

## 🛠️ Installation

Download the latest build from [GitHub Releases](https://github.com/Valhalla-Development/ReelSignal/releases/latest). Discord's desktop app needs to be running in the same session as ReelSignal.

### macOS

1. Download the **universal DMG** for Apple Silicon and Intel Macs.
2. Open it and drag **ReelSignal** into **Applications**.
3. Launch ReelSignal and click its icon in the menu bar.

ReelSignal is not notarised by Apple. If macOS blocks it on the first launch, open **System Settings → Privacy & Security** and use **Open Anyway** for ReelSignal.

### Linux

Choose the archive for your machine: **x64** for Intel or AMD, or **arm64** for 64-bit ARM. The Linux release is tested on Debian and Ubuntu-based systems and needs a desktop with a system tray or AppIndicator support. Wayland dropdown placement depends on desktop support for layer shell.

Extract the archive, open the extracted folder in a terminal and run:

```sh
./install.sh
```

On Debian and Ubuntu, the installer checks for missing dependencies and installs them if needed. It will ask for your password when administrator access is required. On other distributions, install the equivalent GTK 3, Python GObject, AppIndicator, SVG, curl and XDG packages with your package manager.

Launch **ReelSignal** from your application menu, then open it from the panel. The installer also registers the browser callback used by Trakt sign-in. The Wayland dropdown library is included in release builds.

<a id="connect-a-service"></a>

## 🔗 Connect a Service

Open **Settings → Connections** and connect your playback service.

| Service | What you'll need |
| --- | --- |
| **Trakt** | Sign in through your browser and use a player that scrobbles playback to Trakt. |
| **Plex** | Enter your server address, Plex username and Plex token. |
| **Jellyfin** | Enter your server address and connect using Quick Connect or your Jellyfin username and password. |

Start a film or episode, keep Discord open and enable **Share on Discord** in ReelSignal's settings. The menu shows the current playback and connection status. If you connect more than one service, **Presence Source** lets you select one or use **Automatic**, which checks Plex, Jellyfin and then Trakt for active playback.

<a id="artwork-and-ratings"></a>

## 🎨 Artwork and Ratings

Release builds include TMDB access for artwork, so a separate key is not required for posters. You can use your own TMDB key in **Settings → Artwork and Ratings** if you prefer.

For movies, ReelSignal uses the IMDb rating when OMDb provides one. Add your own [OMDb API key](https://www.omdbapi.com/apikey.aspx) in the same settings to enable that lookup. If OMDb is unavailable or has no rating, ReelSignal uses the TMDB score when available and labels it **TMDB**.

## 🔄 Updates

ReelSignal checks for updates automatically and notifies you when one is available. You can also select **Check for Updates** in Settings. On Linux, use **Install Update** when it appears. If an update cannot be verified or installed, ReelSignal offers the download instead.

## 🔧 Troubleshooting

- **No Discord activity:** Make sure Discord's desktop app is open in the same session, **Share on Discord** is enabled, and your selected source is connected and playing something.
- **Trakt shows nothing:** Confirm that your player is scrobbling to the Trakt account connected to ReelSignal.
- **No artwork or rating:** Open **Settings → View Log** to see which metadata lookup succeeded or failed. The viewer has current and previous logs, each capped at 512 KiB.
- **No Linux panel icon:** Check that your desktop provides a system tray or AppIndicator support.

<a id="build-from-source"></a>

## 💻 Build from Source

The Rust desktop app targets macOS, Windows and Linux. See the [Rust build and verification guide](docs/rust-rewrite.md) for dependencies, platform bundles and the account-free fixture. To launch the Rust tray app from this checkout:

```sh
cargo run --locked -p reelsignal --features custom-protocol
```

The Swift/Xcode app and Python/GTK launcher below remain available as references for comparing the Rust version. The release installation instructions above describe the existing published builds.

### Swift macOS reference

Open `ReelSignal.xcodeproj` in Xcode, select the **ReelSignal** scheme and **My Mac**, then run the project. The app appears in the menu bar. A local build can use your own TMDB key in Settings.

### Swift and GTK Linux reference

Build the engine with Swift 6.1 or later:

```sh
swift build -c release --static-swift-stdlib
```

See [Linux/README.md](Linux/README.md) for packaging details and Linux dependencies.

Run the project checks from the repository root:

```sh
Tests/run.sh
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
