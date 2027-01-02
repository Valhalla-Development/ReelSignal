# Movier artwork and ratings

ReelSignal uses [Movier](https://api.valhalladev.org) for catalogue data in official v1.2.0 and later builds. The app looks up artwork, dates, titles, episode details and ratings automatically. You can start without a personal credential or a new account. Playback works when lookups are unavailable.

The default Cargo development build uses direct TMDB lookups; official packages enable Movier. The hosted endpoint and bundled TMDB credential passed live movie and episode acceptance checks. This check does not establish provider redistribution rights or replace isolated native runtime tests on each operating system.

## Optional TMDB override

1. Open **Settings → General → Artwork and Ratings**. Leave **TMDB API key** blank to use the bundled TMDB credential.
2. For personal access, get a [TMDB v3 API key or v4 read access token](https://www.themoviedb.org/settings/api). Paste it into the password field and select **Save Metadata Keys**. The dots show that a value is saved. The next lookup checks provider access.
3. **Use Bundled Key** clears the override. Clearing the field and saving does the same. A rejected credential stays selected until explicitly cleared or replaced. When the selected credential is rejected, partial IMDb scores may still be available. Episode titles or artwork may be missing. The artwork form has one optional TMDB field.
4. If storage is unavailable, check the local file permissions on macOS or unlock your system credential store on Windows or Linux and choose **Retry**. After a network error the client keeps usable details and retries later. A disabled credential for this build may require an app update. Adding a personal TMDB key cannot restore app access.

The API supplies no default key. The app uses the existing owner-only local credentials file on macOS, Windows Credential Manager or Linux Secret Service for the personal override. The settings snapshot contains only credential status. Changing or clearing an override invalidates previous artwork and ratings and cancels pending title work. A rejected override never silently uses bundled credentials.

## Privacy and migration

Native code sends only `GET https://api.valhalladev.org/v1/movier/metadata` with an application Bearer header and a required `X-TMDB-Credential` header. The latter contains a v3 or v4 prefix and the selected bundled or personal value. Valhalla receives it transiently over HTTPS and forwards it to TMDB. The API does not use a shared metadata response cache. The client disables redirects and system proxy discovery on this route. Networks requiring proxies can block lookup.

IDs, language, media type, season and episode numbers, address and timing can reveal viewing activity, including while sharing is off or snoozed. Lookups omit filenames, raw titles, playback links, progress, local server addresses, usernames and player secrets. Artwork may load separately from TMDB. Diagnostics suppress titles and catalogue identifiers in this build. Review old files before sharing.

An upgrade keeps prior server connections, sharing choices, player preferences and Discord settings. Existing provider credentials stay in their original locations. Earlier TMDB keys are never silently sent to a new intermediary. Enter one explicitly if desired. Clearing an override affects only the new credential record. Unknown vault formats fail closed.

For rollback, clear the personal override in the app if desired and restore the previous signed version. Earlier versions can use their own existing provider settings. A downgrade alone cannot revoke distributed app access.

## Isolated API checks

Start from the ReelSignal root with a sibling API repository, cached dependencies, Bun, Cargo and a disposable MongoDB bound to 127.0.0.1. Set `TEST_MONGO_PORT` to its port. Use only a private temporary database instance. Stop it when finished. The following commands copy the exact server archive to a temporary directory.

```sh
set -eo pipefail
unset REELSIGNAL_TMDB_KEY TAURI_CONFIG TMDB_API_KEY TMDB_READ_ACCESS_TOKEN
root="$PWD"
mkdir -p target
work=$(mktemp -d "$root/target/movier.XXXXXXXX")
mkdir "$work/api"
git -C ../API archive 5339b259e44476e08861b3d2ebd9c365edd2dfaa | tar -x -C "$work/api"
cp scripts/check-movier.ts scripts/reelsignal-provider.ts "$work/api/scripts/"
(
  cd "$work/api"
  bun --no-env-file install --frozen-lockfile --ignore-scripts
  bun --no-env-file test
)
cargo test --locked --workspace --all-targets --features movier
cargo test --locked --features movier --lib -p reelsignal-core --no-run --message-format=json > "$work/tests.jsonl"
candidate=$(python3 -B - "$work/tests.jsonl" <<'PY'
import json, sys
with open(sys.argv[1]) as stream:
    records = map(json.loads, stream)
    test, = [r["executable"] for r in records if r.get("executable")
             and r["target"]["name"] == "reelsignal_core" and r["profile"]["test"]]
print(test)
PY
)
(
  cd "$work/api"
  bun --no-env-file scripts/check-movier.ts fixture "$candidate"
  bun --no-env-file scripts/check-movier.ts empty "$candidate"
)
```

The harness starts the real API entry point on loopback, generates a new disposable app value in memory and inserts only its SHA-256 digest and app ID into MongoDB. Fixture mode simulates a bundled client credential. Empty mode uses a rejected client credential. Both isolate the SDK provider transports, exercise the client and API through HTTP and check rejection, removal, overrides, revocation, privacy and partial responses. Run the sibling API integration tests against the same private database service for scope and quota coverage.

The `live` mode requires an authorized caller TMDB credential supplied securely to the test child. Never put real credentials into test files, command arguments, screenshots or logs.

## Native preview

On Apple Silicon continue from the same shell. Use the corresponding Intel target on Intel. The preview always uses a separate demo identity, local images, synthetic playback and memory-backed credentials. It bypasses real provider accounts, updates and Discord publication. The local build accepts only numeric loopback HTTP with an explicit port. The hosted build ignores preview overrides.

```sh
cargo build --locked --features movier-local,custom-protocol -p reelsignal --target aarch64-apple-darwin
cp target/aarch64-apple-darwin/debug/reelsignal "$work/ReelSignal-Movier"
(
  cd "$work/api"
  bun --no-env-file scripts/check-movier.ts fixture "$work/ReelSignal-Movier" --preview
)
```

Open **Settings → General → Artwork and Ratings** and confirm the single optional field. Check the localized film details and IMDb source in **Advanced → Discord Preview**. Use synthetic TMDB fixtures only. Quit the preview within two minutes.

## Release and rotation

The dedicated app credential is a public, extractable client identifier. It has no expiry. Its only permitted request is the fixed metadata GET. All other methods and routes must return 403. Normal shared developer quota does not apply. Each instance safeguards 30 requests per IP per minute, including cache hits and overrides, and six concurrent lookups. IPv6 uses /64. Provider limits and edge controls still apply.

1. Verify hosted HTTPS, source-IP proxy trust, provider contracts, attribution, title and artwork rights, bundled TMDB credential and personal credential handling. Remove queries, authorization, credential headers and provider request details from CDN, proxy, API, telemetry and crash logs. Check disposable canaries. Validate partial results, limits and revocation at the edge.
2. In a protected environment generate 32 random bytes, encode as 43 base64url characters without padding, and prepend `rsapp_`. Compute lowercase SHA-256 hex on the complete ASCII value without a newline. Follow the [server instructions](https://github.com/Valhalla-Development/API/blob/main/README.md) to register only the digest under `reelsignal-app` with the unique index enabled. Only the issuer can verify scope and approval. A build checks format alone.
3. Keep the full value in the GitHub Actions secret `REELSIGNAL_MOVIER_KEY`. The workflow injects it into the native build with `--features movier`. Inject the separately scoped TMDB key through `REELSIGNAL_TMDB_KEY`; both shipped credentials are extractable. Never use a general Valhalla developer key. Treat Cargo fingerprints, build outputs, caches and compiled packages as containing recoverable application material. Test packages generate random synthetic material. The production build never takes a credential from a user setting or a runtime environment override.
4. Verify live movie and episode lookups with approved test data. Exercise the bundled credential, rejected override and explicit clearing. Test real credential stores, signed upgrades, lock recovery, rollback, installer routing and Discord activity in authorized isolated profiles on all supported systems. Verify provider terms and privacy disclosures before distributing. Keep the previous signed release available.
5. After hosted acceptance, the release owner can set the repository variable `REELSIGNAL_MOVIER_READY=true`. Publishing additionally requires a versioned tag, signing material and separate release authorization. Keep the loopback feature out of packaging. A development build without app access can still test player playback.
6. To rotate, register a replacement digest, change the protected build input, validate the new release and allow time for upgrades before revoking the old digest. For abuse, revoke immediately. MongoDB is checked before serving even a cached response. Older builds may lose metadata until updated. Local cache entries can persist until invalidated. Disable the gate and revoke app digests before returning to a server version without route enforcement.
