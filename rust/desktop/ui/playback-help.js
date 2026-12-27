"use strict";

// The guide is a projection of the current snapshot. Return only fixed copy,
// known provider names and playback states. Raw errors, titles, credentials,
// approval codes, server and device names never belong in these instructions.
function playbackHelp(state, phase, requested) {
  const { settings, services, active_sources: reports = {} } = state;
  const order = (settings.source_priority ?? defaultPriority).filter(name => defaultPriority.includes(name));
  const active = order.filter(name => ["Playing", "Paused"].includes(reports[name]));
  const manual = order.includes(settings.source) ? settings.source : null;
  const chosen = manual || (order.includes(state.playback?.source) ? state.playback.source : null);
  const source = order.includes(requested) ? requested : chosen ??
    order.find(name => services[name]?.status === "Unavailable" ||
      (name === "Nuvio" && phase !== "disconnected") || (name === "Plex" && (state.plex_signing_in || state.plex_servers?.length)) ||
      (name === "Trakt" && state.signing_in) || (name === "Jellyfin" && state.quick_code)) ??
    order.find(name => services[name]?.connected);
  let reason;
  if (manual) reason = "Manual selection keeps this service even when another one is playing.";
  else if (!chosen) reason = "Automatic is waiting for a playback report.";
  else if (settings.prefer_playing && reports[chosen] === "Paused") reason = "No service is playing. Automatic chose the first paused service.";
  else if (settings.prefer_playing) reason = "Automatic chose the first playing service in your order.";
  else reason = "Automatic chose the first service with playback, including pauses.";

  const filtered = ["Plex", "Emby", "Jellyfin"].includes(source) && Boolean(settings.device_filters?.[source]);
  const [step, target = "provider"] = providerStep(state, phase, source, active.includes(source), filtered);
  const [discord, destination] = sharingStep(state);
  return {
    reports: active.map(name => [name, reports[name]]),
    manual: Boolean(manual), chosen, reason, source, step, target, discord, destination,
  };
}

function providerStep(state, phase, source, active, filtered) {
  if (!source) return ["Choose a service above for setup instructions."];
  if (source === "Nuvio") return [nuvioGuidance(phase, state.nuvio_rejection)];
  const service = state.services[source];
  if (source === "Trakt" && state.signing_in) return [state.trakt_device
    ? "Finish activation using the QR code or activation page in Trakt settings."
    : "Finish signing in to Trakt in your browser."];
  if (source === "Trakt" && state.trakt_issue === "Trakt authorization expired. Sign in again.") {
    return ["Trakt authorization expired. Sign in again."];
  }
  if (source === "Plex" && state.plex_signing_in) return ["Approve Plex sign-in in your browser."];
  if (source === "Plex" && state.plex_servers?.length) return ["Select your Plex server and choose Connect to Server."];
  if (source === "Jellyfin" && state.quick_code) return ["Approve the Quick Connect code in a signed-in Jellyfin client."];
  if (service?.status === "Checking") return ["Checking playback…"];
  if (service?.status === "Unavailable") {
    if (service.issue === source + " did not authorize access. Check the connection in Settings.") {
      return ["Access was denied. Check account permissions and sign in again if needed."];
    }
    if (state.startup_issue && !service.connected) return ["Check the startup warning and unlock your credential store before reconnecting."];
    if (source === "Trakt") return ["Check your internet connection. ReelSignal will retry Trakt."];
    return ["Check that the server is running and reachable from this computer."];
  }
  if (!service?.connected) return [{
    Trakt: "Sign in to the Trakt account your player updates.",
    Plex: "Sign in to Plex and choose the server hosting your library.",
    Jellyfin: "Choose a Jellyfin server and use Quick Connect or a password.",
    Emby: "Choose your Emby server and sign in with the account used for playback.",
    Kodi: "Connect to the web interface on the Kodi device playing your media.",
  }[source]];
  if (active && source !== state.playback?.source) {
    return ["Playback detected here. Review Presence Source to use this service.", "source"];
  }
  if (active) return ["ReelSignal is using playback from this service."];
  if (filtered) return ["A device filter is active. Check the selected player or choose Any device.", "device"];
  return [{
    Trakt: "Check that your player scrobbles to this Trakt account. Start a movie or episode.",
    Plex: "Check for a movie or episode in the selected Plex server’s dashboard.",
    Jellyfin: "Play a movie or episode with the connected Jellyfin account.",
    Emby: "Play a movie or episode with the connected Emby account.",
    Kodi: "Start a movie or episode with library details on the connected Kodi device.",
  }[source]];
}

function sharingStep(state) {
  const { settings, playback } = state;
  if (state.demo) return ["Demo mode does not publish activity."];
  if (!settings.sharing) return ["Sharing is off. ReelSignal is not sending activity to Discord.", "sharing"];
  if (settings.snooze) return [state.snooze_needs_resume
    ? "Sharing is still snoozed after restart. End it manually when ready."
    : "Sharing is snoozed. Check when it resumes.", "snooze"];
  if (playback?.paused_at != null && !settings.show_paused) {
    return ["Paused playback is hidden. Resume playback or review the paused setting.", "paused"];
  }
  if (state.discord === "Unavailable") {
    return state.discord_retry_at == null
      ? ["Discord rejected the application ID. Check the movie and TV IDs.", "ids"]
      : ["Open Discord desktop on this computer. ReelSignal will retry.", "discord"];
  }
  if (!playback) return ["Start playback on the selected service to send activity to Discord."];
  if (state.discord !== "Connected") return ["Checking Discord…", "discord"];
  return ["Discord is connected. If others cannot see activity, check activity privacy in Discord.", "discord"];
}
