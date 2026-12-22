# Nuvio on the local network

This prototype is on `prototype/nuvio`. Run `cargo run --locked -p reelsignal` in this worktree. Open Settings → Connections and choose Connect beside Nuvio. Select the playback device, generate its private link, and copy it into Nuvio as an add-on. Start playback or pause and resume a title. Enable Share on Discord and use Automatic for Presence Source.

If playback does not appear on an older NuvioTVOS build, open Tracking Add-ons and enable ReelSignal for the active profile. NuvioTVOS 3.5.9 required that step.

The receiver is off until you explicitly connect it. Once paired, it reopens the saved port on the specified private interface across restarts and updates and accepts requests from only the paired TV address with the current random link. This is HTTP on your LAN. Use a trusted network, keep the link private, and avoid port forwarding. Disconnect closes the port, removes the private pairing and clears the Nuvio playback state. After a relaunch the same link remains installed on the Apple TV. Nuvio sends state when playback starts or changes, so pause and resume an already playing title to send a fresh event. Starting again produces a new link, which must be installed and approved again.

Nuvio sends playback position and duration in milliseconds and includes an IMDb item ID for supported movies and episodes. ReelSignal uses that position for the Discord timestamp, pauses or clears sharing when Nuvio reports a pause or stop, and expires playback at the reported end if the final event never arrives. A stop for an older item leaves the newer item alone. Without metadata, the title displays the IMDb ID. Nuvio sends no regular heartbeat. A crash or lost connection can leave the last title up until its reported end, with an eight-hour bound on the total reported duration.

The protocol was checked against the [3.5.9 tracking add-on](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.5.9/tvosApp/NuvioTV/Sources/Core/Addons/TrackingAddonService.swift) and [URL builder](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.5.9/tvosApp/NuvioTV/Sources/Core/Addons/AddonTransportUrls.swift). Synthetic tests cover each playback transition, expiry, the timing and item contract, and the receiver's accepted HTTP routes. Real tvOS testing still needs to check local-network permission, the manifest install and approval flow, actual pause, seek and resume events, and what Discord displays.

The Connections icon is the unmodified [NuvioTVOS 3.6.0 guide icon](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.6.0/docs/settings-guides/images/nuvio-icon.png) from the [GPL-3.0 repository](https://github.com/bobsupra/NuvioTVOS/blob/tvos-beta-3.6.0/LICENSE). It identifies the compatible Nuvio service.

Connect can discover Apple TVs over AirPlay Bonjour on active physical Wi-Fi or Ethernet. Choose the playback device and confirm before generating its private link. If discovery fails, Advanced network setup accepts a private IPv4 address or a resolvable .local hostname on the same subnet.

The manifest still uses the selected IPv4 address. The link is specific to this ReelSignal profile and the selected TV address. Keep both addresses stable with DHCP reservations if you need the link to remain reachable after network changes. Ordinary app restarts and updates keep the existing URL and port. A deliberate Disconnect revokes it. ReelSignal does not query the TV’s current playback on launch. A fresh start, resume or seek event is required to restore live presence.

## Stremio on this computer

Use the separate Stremio card to generate a loopback add-on URL, then install it in a compatible Stremio client running on the same computer. ReelSignal accepts the tracking add-on player resource and validates the Stremio pairing separately from Nuvio. The manifest and HTTP callbacks are covered by local fixtures. Desktop and web player support still needs a live client check. No remote-client or installation deep-link support is claimed. Stremio Web also depends on the browser granting access to the local service. The icon comes from the official Stremio homepage.
