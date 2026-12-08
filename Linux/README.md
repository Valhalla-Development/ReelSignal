# ReelSignal for Linux

This preview targets Debian 12 or newer on ARM64 and x86-64. Run Discord Desktop in the same Linux session as ReelSignal.

## Install

Install the GTK dependencies on Debian or Ubuntu.

```sh
sudo apt install python3-gi gir1.2-gtk-3.0 gir1.2-ayatanaappindicator3-0.1 librsvg2-common xdg-utils libcurl4 ca-certificates
```

For an anchored dropdown on Wayland desktops that support layer shell, also install `gir1.2-gtklayershell-0.1`. Without it, ReelSignal uses a regular window on Wayland.

Extract the preview archive and run `./install.sh` inside it. Open **ReelSignal** from the application launcher. The installer registers the browser callback used for Trakt sign-in.

Click the ReelSignal icon in your desktop panel to see playback and Discord status. Open **Settings → Connections** in that menu to connect a service. Your desktop needs a system tray or AppIndicator panel extension.

Release builds include TMDB artwork access. You can override it with your own TMDB key or add an OMDb key for ratings under **Artwork and Ratings**. It uses the same Discord activity and service handling as the Mac app. Use **Check for Updates** in Settings to look for a Linux download. Install the downloaded update manually.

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
