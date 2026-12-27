# Nuvio setup

ReelSignal can display Nuvio playback directly, without Trakt or a public relay server. Both devices must be on the same trusted local network, with ReelSignal and Discord running on your desktop computer.

1. Open **Settings → Connections → Nuvio → Connect**.
2. Choose your playback device. If discovery misses it, select **Search Again** or enter its private address or `.local` hostname in **Advanced network setup**.
3. Click **Connect**, then **Copy Link**. Paste the private link into Nuvio on the selected device and install it as a tracking add-on.
4. Start a movie or episode. Check **Settings → Connections → Playback help** to see whether Nuvio is reporting playback.

Open **Nuvio → Manage** to copy the same link again. **Copy Link** works while the address is hidden. Use **Show Link** only when you need to see the address and can keep it private.

The link returns a tracking add-on manifest. Scanning it as a QR code on a phone cannot install it on your TV. The receiver accepts requests only from the selected playback device. Enter the link in Nuvio’s tracking add-on settings on that device.

Automatic discovery uses local network services and may not list every type of playback device. Make sure the Nuvio client supports tracking add-ons. If a previously installed add-on does not send events, check the client's tracking add-on settings.

## Network and connection changes

ReelSignal prefers a verified system `.local` hostname, then a dedicated hostname it advertises on the network, then a private IP address if neither hostname is available. The saved port, pairing token and URL are retained across normal restarts and app updates. The receiver resolves saved hostnames again when network addresses change; it does not silently replace the installed link. A hostname requires working local network name resolution, and an IP-only connection may require a DHCP reservation. If discovery is blocked by guest Wi-Fi, network isolation, a VPN or a firewall, use a reachable local connection.

The link is private. It uses HTTP within your LAN, only accepts requests from the paired playback device and includes a random pairing token. Never port-forward it or share the link publicly.

To remove a pairing, open **Nuvio → Manage → Disconnect**. Confirming closes the receiver, revokes the pairing and clears playback. Choose **Cancel** or press **Esc** to keep the existing pairing. If you reconnect after disconnecting, install the new link in Nuvio.

## Playback and troubleshooting

- Nuvio sends playback position and duration with start, pause and stop events, using IMDb IDs for supported titles. ReelSignal can use TMDB to resolve names and artwork.
- On clients that support Playback Heartbeat, enable it for ReelSignal in Nuvio’s tracking add-on settings. Repeated playback events restore an active title after a ReelSignal restart, without reinstalling the add-on. No ReelSignal setting is needed.
- ReelSignal supports an explicit `X-Nuvio-Playback-Heartbeat: 30` request header for automatic 90-second stale activity expiry and paused recovery. The Nuvio client must send that header on every playback event when heartbeat is enabled for the add-on. Current clients without that header retain the original playback expiry (15 minutes when paused). An absent or disabled heartbeat signal never shortens ordinary playback.
- For event-only clients, pause and resume to recover playback after a restart. If Nuvio closes without sending a stop, activity may remain until the reported end time (15 minutes for paused playback).
- If a client leaves stale activity behind, select **Settings → General → Clear Playback**. The button is disabled when nothing is detected. The paired add-on remains connected and fresh playback events will restore activity.
- Open **Nuvio → Manage** for guidance based on the receiver’s current status. If it is waiting for playback, check that the add-on is installed and enabled in the active Nuvio profile, then pause and resume. A saved link alone cannot confirm installation.
- If **Playback help** reports an incomplete episode, check that the player has both the season and episode numbers. For an unsupported event, try a title with an IMDb ID. These hints clear when a valid event arrives or after two minutes without another reported rejection.
- If another service takes priority, select **Nuvio** under **Presence Source** or move it up in **Automatic priority** and save. With **Prefer playing over paused** enabled, a playing session takes priority over paused Nuvio playback. Check **Share on Discord** and any active snooze if the title appears only in ReelSignal.

For diagnostic logs, use **Settings → Advanced → Diagnostic Log**. Do not include your private manifest URL in support messages.

The tracking protocol is based on Nuvio's [tracking add-on implementation](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.5.9/tvosApp/NuvioTV/Sources/Core/Addons/TrackingAddonService.swift) and [URL builder](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.5.9/tvosApp/NuvioTV/Sources/Core/Addons/AddonTransportUrls.swift).

The Connections icon is the unmodified [NuvioTVOS 3.6.0 guide icon](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.6.0/docs/settings-guides/images/nuvio-icon.png) from the [GPL-3.0 repository](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.6.0/LICENSE). It identifies the compatible Nuvio service.
