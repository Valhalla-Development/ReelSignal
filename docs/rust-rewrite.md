# ReelSignal Rust rewrite

## Baseline at c45bcd3

| Area | macOS release | Linux release |
| --- | --- | --- |
| Entry point | Xcode's ReelSignal scheme or an installed menu bar app | Application launcher and AppIndicator tray |
| Panel | Transient popover, playback card, 64 × 96 poster, elapsed progress with remaining time, settings gear, status footer, quit | GTK panel with the same playback and settings roles, anchored where the compositor supports it |
| Connections | Trakt browser OAuth with PKCE, Plex server/token/username, Jellyfin Quick Connect or password | Same Swift provider engine, driven by a GTK front end |
| Selection | Automatic chooses Plex, Jellyfin, then Trakt. An explicit selection shares only that connected source. | Same |
| Presence | Discord desktop IPC, separate movie/TV IDs, localized titles and art, progress and provider links, clear on pause/exit | Same, with native and sandboxed Discord socket discovery |
| Artwork | TMDB film/season posters, episode stills and localized names, OMDb IMDb movie ratings with TMDB score fallback | Same, with the bundled TMDB credential supplied by the launcher |
| Settings | Provider connections, selected source, metadata keys, custom Discord IDs, sharing, login item, updates and bounded diagnostics | Same roles, with XDG login and log locations |
| Updates | Daily/manual release checks, Sparkle signed installation in configured packages, browser fallback | Daily/manual release checks, verified packaged updates and browser fallback |

The checked-in [menu screenshot](images/menu-bar.png) defines the playback panel's size, content and visual hierarchy. The [Discord screenshot](images/discord-presence.png) shows the output for active TV playback. The Swift app and Linux launcher remain in the checkout as the parity reference.
