<div align="center">
  <img id="top" src="website/assets/icon.png" width="112" alt="ReelSignal icon">
  <h1>ReelSignal</h1>
  <p>Show what you're watching on Discord with artwork, ratings and playback progress.</p>
  <p><a href="https://reelsignal.valhalladev.org/"><img src="docs/images/download.svg" width="276" alt="Download ReelSignal from the official website"></a></p>
  <p>
    <a href="https://discord.gg/Q3ZhdRJ"><img src="https://img.shields.io/discord/495602800802398212.svg?colorB=5865F2&amp;logo=discord&amp;logoColor=white&amp;style=for-the-badge" alt="Discord"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/stargazers"><img src="https://img.shields.io/github/stars/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=yellow" alt="Stars"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/network/members"><img src="https://img.shields.io/github/forks/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=orange" alt="Forks"></a>
    <a href="https://github.com/Valhalla-Development/ReelSignal/issues"><img src="https://img.shields.io/github/issues/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=red" alt="Issues"></a>
    <a href="https://reelsignal.valhalladev.org/"><img src="https://img.shields.io/github/v/release/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=5865F2" alt="Latest release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/github/license/Valhalla-Development/ReelSignal?style=for-the-badge&amp;color=blue" alt="GPL-3.0 licence"></a>
  </p>
  <p><strong>macOS 14+</strong> · Apple Silicon &amp; Intel &nbsp; | &nbsp; <strong>Windows 11</strong> · x64 &amp; ARM64 &nbsp; | &nbsp; <strong>Linux</strong> · x64 &amp; ARM64</p>
  <p><a href="#install">Installation</a> · <a href="#connect-a-playback-service">Connections</a> · <a href="#discord-appearance-and-privacy">Discord &amp; privacy</a> · <a href="#updates">Updates</a> · <a href="#development">Development</a></p>
</div>

---

ReelSignal runs in the menu bar or system tray and updates Discord as playback changes.

<table>
  <tr>
    <td align="center"><strong>In ReelSignal</strong></td>
    <td align="center"><strong>On Discord</strong></td>
  </tr>
  <tr>
    <td align="center"><img src="website/assets/playback.png" width="386" alt="ReelSignal showing the active episode and playback progress"></td>
    <td align="center"><img src="website/assets/discord.png" width="348" alt="The same episode displayed in Discord Rich Presence"></td>
  </tr>
</table>

## Install

**[Download from the ReelSignal website](https://reelsignal.valhalladev.org/).** Use the arrow beside Download to choose a different platform or processor. If the site cannot load the installers, open [GitHub Releases](https://github.com/Valhalla-Development/ReelSignal/releases) and choose the file for your system under Assets.

| Platform | Package | Installation |
| --- | --- | --- |
| macOS 14+, Apple Silicon or Intel | Universal DMG | Open the DMG and drag ReelSignal into Applications. |
| Windows 11, ARM64 or x64 | EXE | Run the installer, then launch ReelSignal from Start. Microsoft Edge WebView2 is required. |
| Debian 12+ and compatible distributions, ARM64 or x64 | DEB | Open with your package installer or run `sudo apt install ./<filename>.deb`. |
| Fedora and compatible RPM distributions, ARM64 or x64 | RPM | Open with your package installer or run `sudo dnf install ./<filename>.rpm`. |
| Other compatible Linux desktops, ARM64 or x64 | AppImage | Make the file executable and run it. |

The Linux app needs WebKitGTK 4.1, a compatible desktop tray with a StatusNotifier host, and an unlocked Secret Service keyring. Wayland placement depends on the compositor and tray host. See the [Linux notes](docs/rust-rewrite.md#native-acceptance). macOS and Windows releases are not Apple-notarized or Windows Authenticode-signed; download only from the official project and check the published SHA-256 checksums.

## Connect a playback service

1. Launch ReelSignal and Discord desktop on the same computer. Click the ReelSignal icon in the menu bar or system tray.
2. Select **Set Up ReelSignal → Choose Playback Source**, or open **Settings → Connections**. To check playback privately first, turn off **Settings → General → Share on Discord** before connecting.
3. Click **Connect** beside your service. Start a movie or episode and check that the title appears in ReelSignal.
4. Open **Setup Guide** to check playback and Discord separately. Choose **Finish Setup** to dismiss the prompt. You can reopen the guide in **Settings → General**.

| Service | Setup |
| --- | --- |
| Trakt | Sign in through your browser or scan the QR code. Your player must scrobble to that account. |
| Nuvio | Choose your playback device, click **Connect**, then **Copy Link**. Paste the link into Nuvio to install the private tracking add-on. [Nuvio setup and troubleshooting](docs/nuvio-prototype.md). |
| Jellyfin | Select your server. Approve the Quick Connect code in a signed-in Jellyfin client or choose **Username and password**. |
| Plex | Sign in through your browser, select your server and click **Connect to Server**. **Advanced connection** accepts a server URL, username and token. |
| Emby | Select your server and sign in to the account whose playback you want to share. |
| Kodi | Connect to the web interface on a Kodi installation you control. ReelSignal only reads playback. |

For Jellyfin, Emby and Kodi, choose a server you recognise under **Discovered servers**. If it is missing, use **Search Again** or enter its **Server URL**. Use HTTPS for remote servers. For local HTTP, enter the private IP address and port, such as `http://192.168.1.20:8096`.

To remove a saved connection, choose **Disconnect** and confirm beside the service. Press **Esc** or choose **Cancel** to keep it. For Nuvio, open **Manage** first. Confirming revokes the private link.

### Which playback appears on Discord?

**Settings → Connections → Presence Source** defaults to **Automatic**. ReelSignal takes the first playing or paused session in your priority order. The default order is Nuvio, Plex, Jellyfin, Emby, Kodi and Trakt, so a paused Plex session can take priority over a playing Jellyfin session.

Expand **Automatic priority** below **Presence Source**. Use the up and down buttons to reorder services. Turn on **Prefer playing over paused** to check playing sessions first, then paused sessions in the same order. **Show paused playback on Discord** controls whether the selected paused session is shared.

**Reset to defaults** restores the original order and turns off **Prefer playing over paused** in the editor. Choose **Save** to apply your changes or **Cancel** to discard them. If a change selects a different title, an **Until next title** snooze can end. Timed snoozes keep their original end time.

Choose a service manually to keep it selected even when disconnected. You can edit the priority while a service is pinned. The saved order takes effect when you return to **Automatic**. For Plex, Jellyfin and Emby, use **Playback device** to limit detection to one player or select **Any device**. Trakt alone cannot reliably distinguish a pause from a stop.

If the wrong title appears or Discord shows nothing, expand **Playback help** at the top of **Settings → Connections**. Choose a service to see which sources report playback, why ReelSignal selected one and which settings to check. The guide links to the relevant device, sharing and Discord controls.

## Discord appearance and privacy

- Choose System, Midnight, Daylight or Glass in **Settings → General**. Glass is available on supported macOS setups. The app supports English, Spanish, French and Vietnamese, with system-language detection.
- Use **Share on Discord** to switch sharing off. Click the Discord status at the bottom of the playback panel to snooze for 30 minutes, an hour, or until the next title.
- The panel shows **Paused** when playback stops temporarily. If you hide paused playback, the lock and **Discord · Private** indicate that ReelSignal is withholding the paused activity.
- **Settings → Advanced → Discord Presence** lets you preview the outgoing activity, test the connection and hide episode names, ratings or playback time. Discord controls the rendering of your profile.
- For direct TMDB lookups, open **Settings → General → Artwork and Ratings** to add or replace your [TMDB v3 API key or v4 read token](https://www.themoviedb.org/settings/api). Builds that include a TMDB default can use it when this field is blank.
- The [Movier candidate](docs/movier.md) loads artwork and ratings automatically using its bundled TMDB credential. You can add or clear a personal [TMDB key or read token](https://www.themoviedb.org/settings/api) under **Settings → General → Artwork and Ratings**. Valhalla forwards the optional credential to TMDB for lookups. Hosted availability is pending verification.
- Want your own Discord application names and icons? Follow the [custom Discord applications guide](docs/custom-discord-apps.md).

ReelSignal connects directly to your chosen services and sends presence through the local Discord client. See [privacy and data handling](docs/privacy.md) for what is stored and shared, including local credential storage and diagnostic logs.

## Updates

Official signed release builds check for updates at launch and every 24 hours. To check manually, open **Settings → Advanced → Check for Updates**.

- macOS, Windows and AppImage: **Install and Relaunch**.
- DEB and RPM: **Download Verified Package**. Quit ReelSignal, install the downloaded package with your package manager, then reopen it.

Updater signatures are verified before installation. The updater follows stable GitHub releases; prerelease and isolated development builds may require manual installation.

**Upgrading from the original Swift app?** Quit and remove the old macOS application, then manually install the Rust version from the official website. The old updater cannot perform this migration. Previous Linux users must also install the new release manually. Reconnect playback services after installation.

## Development

For common support questions, see the [website FAQ](https://reelsignal.valhalladev.org/#faq).

See the [build and verification guide](docs/rust-rewrite.md) for local builds, dependencies, testing and release packaging. Report problems on [GitHub Issues](https://github.com/Valhalla-Development/ReelSignal/issues) or join the Discord community.

ReelSignal is licensed under [GPL-3.0](LICENSE). It uses the [TMDB](https://www.themoviedb.org/) API but is not endorsed or certified by TMDB. See **Settings → Advanced → Credits** for attribution.

Reel Signal uses Trakt but is not endorsed or certified by Trakt.
