<div align="center">
  <img src="./ReelSignal/Assets.xcassets/AppIcon.appiconset/AppIcon-256.png" width="112" height="112" alt="">
  <h1>ReelSignal</h1>
  <p>A native Mac menu bar app for Trakt, Plex, and Jellyfin.</p>
  <p><strong>macOS 14+</strong> &nbsp;·&nbsp; Apple Silicon &amp; Intel &nbsp;·&nbsp; <strong>Linux</strong> (planned)</p>
  <p><a href="#in-progress">In progress</a> &nbsp;·&nbsp; <a href="#getting-started">Getting started</a> &nbsp;·&nbsp; <a href="#build-from-source">Build from source</a></p>
</div>

---

## In progress

ReelSignal is a working pre-release. You can connect a service and share what you’re watching on Discord today. We’re still testing and refining the app before its first public release. More documentation and screenshots are coming soon.

## Getting started

Download the DMG from [Releases](https://github.com/Valhalla-Development/ReelSignal/releases), open it, and drag ReelSignal into **Applications**.

1. Launch ReelSignal and click its **TV icon** in the Mac menu bar.
2. Open **Settings → Connections** and connect the service you watch through.
3. Open Discord on the same Mac, start playback, and turn on **Share on Discord** in ReelSignal. The menu shows the current title, remaining time, and connection status.

| Connection | What you need |
| :--- | :--- |
| **Trakt** | Sign in through your browser. Use a player that scrobbles what you watch to Trakt. |
| **Plex** | Enter your server URL, Plex token, and the username whose playback you want to share. |
| **Jellyfin** | Enter your server URL and approve the Quick Connect code in a signed-in Jellyfin app. |

With two or more services connected, **Presence Source** appears in Settings. Choose a specific service or leave it on **Automatic**, which checks Plex, Jellyfin, then Trakt for active playback.

## Build from source

Open `ReelSignal.xcodeproj` in Xcode, select the **ReelSignal** scheme and **My Mac**, then press **⌘R**. The app opens in the menu bar. For a local build, you can enter your TMDB key under **Settings → Artwork and Ratings**.

To run the project’s checks from the repository root:

```sh
Tests/run.sh
```

---

ReelSignal uses [Trakt](https://trakt.tv), [OMDb](https://www.omdbapi.com/), and [TMDB](https://www.themoviedb.org/). This product uses the TMDB API but is not endorsed or certified by TMDB.

[GNU General Public License v3.0](./LICENSE)
