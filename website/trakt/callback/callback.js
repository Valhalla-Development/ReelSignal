"use strict";

function appCallback(search) {
  const params = new URLSearchParams(search);
  const codes = params.getAll("code");
  const states = params.getAll("state");
  if (params.has("error") || codes.length !== 1 || states.length !== 1 ||
      !codes[0] || !states[0] || codes[0].length > 4096 || states[0].length > 256) {
    return null;
  }
  // The app validates state and exchanges the short-lived code using its private PKCE verifier.
  // Never forward arbitrary parameters, a redirect target, tokens, or an error description.
  const destination = new URL("reelsignal://trakt");
  destination.searchParams.set("code", codes[0]);
  destination.searchParams.set("state", states[0]);
  return destination.href;
}

if (typeof module !== "undefined" && module.exports) module.exports = { appCallback };

if (typeof document !== "undefined") {
  const destination = appCallback(window.location.search);
  // Remove the authorization response from the browser address and current history entry.
  window.history.replaceState(null, "", window.location.pathname);
  const status = document.getElementById("callback-status");
  const button = document.getElementById("open-app");
  if (destination) {
    status.textContent = "Return to ReelSignal to finish connecting your Trakt account.";
    button.disabled = false;
    button.addEventListener("click", () => {
      window.location.href = destination;
    });
  } else {
    status.textContent = "No valid sign-in response was received. Start again from ReelSignal settings.";
    button.hidden = true;
  }
}
