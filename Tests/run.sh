#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
python3 Tests/LinuxUpdateCheck.py
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
common=(ReelSignal/Playback.swift ReelSignal/DiscordActivity.swift ReelSignal/MediaMetadata.swift ReelSignal/DiagnosticLog.swift)
swiftc -swift-version 6 "${common[@]}" ReelSignal/TraktClient.swift Tests/TraktCheck.swift -o "$scratch/trakt"
swiftc -swift-version 6 "${common[@]}" Tests/MetadataCheck.swift -o "$scratch/metadata"
"$scratch/trakt"
"$scratch/metadata"
swiftc -swift-version 6 ReelSignal/DiscordActivity.swift ReelSignal/DiscordRPC.swift Tests/DiscordCheck.swift -o "$scratch/discord"
python3 Tests/DiscordFixture.py "$scratch/discord"
swiftc -swift-version 6 "${common[@]}" ReelSignal/PlexClient.swift Tests/PlexCheck.swift -o "$scratch/plex"
"$scratch/plex"
swiftc -swift-version 6 "${common[@]}" ReelSignal/JellyfinClient.swift ReelSignal/CredentialStore.swift Tests/JellyfinCheck.swift -o "$scratch/jellyfin"
"$scratch/jellyfin"
swiftc -swift-version 6 ReelSignal/AppUpdates.swift Tests/UpdateCheck.swift -o "$scratch/updates"
"$scratch/updates"
swiftc -swift-version 6 ReelSignal/CredentialStore.swift Tests/CredentialCheck.swift -o "$scratch/credentials"
"$scratch/credentials"
