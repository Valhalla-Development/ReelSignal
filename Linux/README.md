# ReelSignal for Linux

This preview targets Debian 12 or newer on ARM64. Run Discord Desktop in the same Linux session as ReelSignal.

## Install

Install the GTK dependencies on Debian or Ubuntu.

```sh
sudo apt install python3-gi gir1.2-gtk-3.0 gir1.2-ayatanaappindicator3-0.1 xdg-utils libcurl4 ca-certificates
```

Extract the preview archive and run `./install.sh` inside it. Open **ReelSignal** from the application launcher. The installer registers the browser callback used for Trakt sign-in.

Use **Settings** to connect Trakt, Plex, or Jellyfin. Use **Playback** to check the active title and Discord connection. The tray menu needs an AppIndicator-compatible desktop panel. On desktops without one, keep the window open and use the application launcher to bring it back after hiding it.

The preview accepts your own TMDB and OMDb keys under **Artwork and Ratings**. It uses the same Discord activity and service handling as the Mac app. Linux updates are installed manually for this preview.

## Build from source

Build with Swift 6.1 or later on Linux.

```sh
swift build -c release --static-swift-stdlib
```

Copy `.build/release/reelsignal-engine`, `Linux/reelsignal.py`, and `Linux/install.sh` to the same directory before running the installer.
