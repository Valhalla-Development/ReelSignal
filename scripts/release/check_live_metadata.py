"""Check production metadata from the release vault without logging secrets or titles."""
import json
import os
import re
import tomllib
from pathlib import Path
import urllib.error
import urllib.request

BASE = "https://api.valhalladev.org"
APP = os.environ.get("REELSIGNAL_MOVIER_KEY", "")
RAW = os.environ.get("REELSIGNAL_TMDB_KEY", "").strip()
VERSION = tomllib.loads((Path(__file__).resolve().parents[2] / "Cargo.toml").read_text())["workspace"]["package"]["version"]


def provider_header(value):
    if re.fullmatch(r"[A-Za-z0-9_-]{32}", value):
        return "v3 " + value
    kind, _, token = value.partition(" ")
    if kind.lower() == "bearer" or kind == "v4":
        value = token.strip()
    elif kind == "v3" and re.fullmatch(r"[A-Za-z0-9_-]{32}", token):
        return "v3 " + token
    if re.fullmatch(r"[a-zA-Z0-9_.~+/=-]{32,2048}", value):
        return "v4 " + value
    raise ValueError("Invalid configured provider credential")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def get(path, bearer=None, provider=None):
    # Match the released client rather than the generic urllib crawler identity.
    headers = {"User-Agent": f"ReelSignal/{VERSION}"}
    if bearer:
        headers["Authorization"] = "Bearer " + bearer
    if provider:
        headers["X-TMDB-Credential"] = provider
    request = urllib.request.Request(BASE + path, headers=headers)
    opener = urllib.request.build_opener(NoRedirect, urllib.request.ProxyHandler({}))
    try:
        response = opener.open(request, timeout=15)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        if response.status != 200:
            return response.status, {}
        data = response.read(65537)
        if len(data) > 65536:
            raise ValueError("Unexpected response size")
        return response.status, json.loads(data)


def main():
    if not re.fullmatch(r"rsapp_[A-Za-z0-9_-]{43}", APP):
        raise ValueError("Invalid configured app credential")
    print("App credential format verified")
    provider = provider_header(RAW)
    print("Provider credential format verified")
    movie = "/v1/movier/metadata?type=movie&tmdbId=157336&fields=title,year,poster"
    episode = "/v1/movier/metadata?type=episode&tmdbId=1399&season=1&episode=1&fields=title,year,poster,episodeTitle,still"
    for path, bearer, tmdb, expected in [
        (movie, None, provider, 401),
        (movie, APP, None, 400),
        ("/v1/word?length=5", APP, provider, 403),
    ]:
        status, _ = get(path, bearer, tmdb)
        if status != expected:
            print(f"Credential boundary expected HTTP {expected}, received HTTP {status}")
            raise ValueError("Credential scope check failed")
    print("Credential scope verified")
    for label, path, fields in [("Movie", movie, ["title", "year", "poster"]),
                                ("Episode", episode, ["title", "episodeTitle", "poster", "still"])]:
        status, body = get(path, APP, provider)
        print(f"{label} metadata HTTP {status}")
        data = body.get("data", {})
        if status != 200 or not all(data.get(field) for field in fields):
            raise ValueError(label + " metadata acceptance failed")
        print(label + " metadata verified")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        print("Live metadata acceptance failed; no credentials or provider responses logged.")
        raise SystemExit(1) from None
