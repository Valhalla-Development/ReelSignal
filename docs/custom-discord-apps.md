# Custom Discord applications

ReelSignal can use separate Discord applications for films and series. Their names are yours to choose. Discord shows the relevant application name alongside your activity.

1. Create or open your movie and series applications in the [Discord Developer Portal](https://discord.com/developers/applications). The same application ID can also be entered in both fields.
2. Open **Rich Presence → Art Assets** for each application. Upload both 1024 × 1024 images below and name the assets exactly as shown. You can use these files or upload your own artwork under the same keys.
3. Copy each **Application ID** from **General Information**. In ReelSignal, open **Settings → Advanced → Discord Application IDs**, enter the movie and series IDs, and save.
4. Keep Discord desktop open. Use **Discord Presence → Test Connection** to check IPC, then play a title to verify your application and artwork in Discord. Pause a title from a provider that reports pause, with **Show paused playback on Discord** enabled, to check the paused asset.

| Upload key | Download | When used |
| --- | --- | --- |
| `reelsignal_playback` | [Playback artwork](../rust/desktop/ui/assets/discord-playback.png) | A missing or disabled poster uses this fallback with the built-in application IDs. The current custom-ID path sends a real poster when available. |
| `pause` | [Paused artwork](../rust/desktop/ui/assets/discord-pause.png) | The small image for authoritative paused playback. |

The two downloads match the artwork in both default ReelSignal applications. ReelSignal needs the numeric application IDs. Bot tokens, OAuth client secrets and bot invitations are unnecessary.
