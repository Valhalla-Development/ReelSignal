# ReelSignal for Linux

Linux releases target Debian 12 or newer on ARM64 and x86-64. Run Discord Desktop in the same Linux session as ReelSignal.

## Install

Extract the release archive and run `./install.sh` inside it. On Debian and Ubuntu, the installer checks for missing runtime packages and installs them when needed, requesting administrator access. On other distributions, install the equivalent GTK 3, Python GObject, AppIndicator, SVG, curl and XDG packages with your package manager.

Release builds include the library needed for an anchored dropdown on Wayland desktops that support layer shell.

Open **ReelSignal** from the application launcher. The installer registers the browser callback used for Trakt sign-in.

Click the ReelSignal icon in your desktop panel to see playback and Discord status. Open **Settings → Connections** in that menu to connect a service. Your desktop needs a system tray or AppIndicator panel extension.

Release builds include TMDB artwork access. You can override it with your own TMDB key or add an OMDb key to prefer IMDb movie ratings under **Artwork and Ratings**. Movies fall back to TMDB ratings when IMDb ratings are unavailable. Use **Settings → View Log** to inspect playback and connection diagnostics. ReelSignal uses the same Discord activity and service handling as the Mac app. ReelSignal checks for updates automatically and displays a desktop notification when one is available. You can also use **Check for Updates** in Settings, then **Install Update** when one is available. If the update cannot be verified or installed, ReelSignal offers a manual download.

## Build from source

Build with Swift 6.1 or later on Linux.

```sh
swift build -c release --static-swift-stdlib
```

On Linux, package the native build with:

```sh
bash scripts/linux/package.sh v0.1.2 .build/release/reelsignal-engine
```

Use the version you're building in place of `v0.1.2`. The archive is written to `dist/`.
