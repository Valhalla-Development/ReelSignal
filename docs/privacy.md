# Privacy and data handling

ReelSignal runs on your computer. You do not need a ReelSignal account, and the tracking add-on does not use a ReelSignal relay server. The application has no analytics or telemetry integration.

## Network requests

| Destination | Purpose |
| --- | --- |
| Trakt, Plex, Jellyfin, Emby and Kodi | Authorize the connected account and read its current playback. Plex sign-in also discovers servers through Plex's account service. |
| Your local Nuvio playback device | Discover local devices and receive start, pause and stop events through a private tracking add-on. |
| TMDB (direct builds) | Look up media IDs, episode numbers, titles, artwork and ratings using the configured credential. The service can see the requested metadata and your IP address. |
| Discord desktop | Publish the current activity through local IPC. Discord receives the title, optional rating and episode information, artwork references, timestamps and a public title link when available. Discord controls access to the published activity. |
| GitHub | Check the signed release manifest and download updates. The website also queries GitHub for releases and links directly to its downloads. |
| Trakt browser sign-in | The desktop app asks Trakt to return the short-lived authorization code and state directly to `reelsignal://trakt`. The app checks the state and uses its private PKCE verifier to exchange the code for tokens. |

Metadata lookups and playback detection can continue when sharing is disabled or snoozed; these controls specifically stop publication to Discord. Sign out of a provider to stop reading that provider. Remote media servers require HTTPS. For local HTTP connections, enter a private IPv4 or IPv6 address instead of a hostname. ReelSignal connects directly to these addresses and bypasses HTTP proxies. Local HTTP connections, including the Nuvio add-on, are not encrypted in transit. Do not expose Nuvio to the internet.

### Movier metadata (official builds from v1.2.0)

The [Movier build](movier.md) sends the application credential, catalogue IDs, media type, language and episode coordinates to Valhalla. The service sees the source IP and time. These can identify what you watch while Discord publication is paused or snoozed. The lookup omits titles, filenames, private links, player account credentials and progress. Artwork can load from TMDB.

ReelSignal includes a TMDB credential in its build. A personal TMDB v3 key or v4 read access token may override it. Valhalla receives the selected credential over HTTPS with each lookup and forwards it to TMDB for processing. The API does not provide a default credential. The API contract requires transient handling. A rejected personal override stays selected until you explicitly replace or clear it. Credentials saved in previous releases remain separate. This build omits titles and catalogue IDs from diagnostic exports. Previous log files may contain viewing history.

## Local storage

- The Movier override uses a dedicated entry in the existing owner-only file on macOS, Windows Credential Manager or Linux Secret Service. Choose **Settings → General → Artwork and Ratings → Use Bundled Key** to clear the local override before uninstalling. Revocation through TMDB is separate. The distributed application credential is shared and extractable. Its server scope is limited to metadata.

- Preferences include presentation settings, source selections, automatic priority order, the preference for playing over paused sessions, application IDs, device filters and snooze state.
- On macOS, provider credentials are stored in an owner-only file under `~/Library/Application Support/ReelSignal Rust/`. It is protected by filesystem permissions, without separate file encryption. Another process running as your user can read it. Disk encryption and keeping your operating system secure help protect it.
- On Windows, provider credentials use Windows Credential Manager. Linux uses the desktop Secret Service keyring. Unlock your keyring if connection saving or restoration fails.
- The local Nuvio pairing stores its private addresses or names, port and random token. The add-on URL is hidden by default. **Show Link** reveals it on screen and **Copy Link** puts the full URL on your clipboard even while hidden. Treat it as a credential. Disconnecting revokes the pairing.
- **Settings → Connections → Playback help** uses the current status already available to ReelSignal. Playback reports show eligible service names and whether each is playing or paused. The guide displays no viewing history and starts no additional connection tests.
- Diagnostics in **Settings → Advanced → Diagnostic Log** record timestamps, provider statuses, recognized playback events and safe error details such as HTTP status codes. Local logs may include validated public IMDb/TMDB IDs, season and episode numbers, and resolved catalogue titles. **Copy Diagnostics** excludes these viewing-history fields by default; enable **Include titles and IDs when copying** only when they are useful to your report. Tokens, credentials and private server addresses are not intentionally logged. Unrecognized legacy entries are redacted in the viewer and exported report. Review the report before sharing, and do not attach raw log files.

## Control what others see

Changing the source or automatic priority can select a different title and end an **Until next title** snooze. Timed snoozes keep their original end time.

Turn off **Share on Discord** to stop publishing activity or use a timed snooze. The separate controls in **Advanced → Discord Presence** hide episode names, movie ratings and playback times. Hiding an episode name still shows its season and episode numbers; it does not hide the title or artwork. Public title links point to IMDb or Trakt, not private media server addresses.

Only connect accounts and devices you are authorized to use. Never share your local credential file or Nuvio link in a bug report.

## Before uninstalling

To remove saved connections, use **Disconnect** for each provider and Nuvio under **Settings → Connections**. Revoke access with the provider if you also want to invalidate its existing authorization. To remove personal metadata keys, clear the saved fields under **Artwork and Ratings** and select **Save Metadata Keys**.

On Windows, the uninstaller's **Delete app data** option only clears the application's bundle directories. Credentials can remain in Windows Credential Manager. Preferences in `%APPDATA%\reelsignal-rust` and diagnostic logs in `%LOCALAPPDATA%\reelsignal-rust` also survive uninstall.
