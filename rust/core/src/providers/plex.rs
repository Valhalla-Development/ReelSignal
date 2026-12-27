use super::{
    Failure, MediaIdCache, MediaIds, PlaybackDevice, SECURE_SERVER_REQUIRED, append,
    credentialed_server, decode, remember_device, server_url, status_error,
};
use crate::{Content, Playback, Source, now};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

#[path = "plex_account.rs"]
pub mod account;

const NAME: &str = "Plex";

#[derive(Clone, Deserialize, Serialize)]
pub struct Credentials {
    pub server: Url,
    token: String,
    username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    jwt: Option<account::ServerAuth>,
}

impl Credentials {
    pub fn new(server: &str, token: &str, username: &str) -> Result<Self, Failure> {
        Self::with_client_id(server, token, username, uuid::Uuid::new_v4().to_string())
    }

    fn with_client_id(
        server: &str,
        token: &str,
        username: &str,
        client_id: String,
    ) -> Result<Self, Failure> {
        let server =
            server_url(server).ok_or(Failure::Input("Enter an HTTP or HTTPS Plex server URL."))?;
        if !credentialed_server(&server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        let (token, username) = (token.trim(), username.trim());
        if token.is_empty() || username.is_empty() {
            return Err(Failure::Input("Enter a Plex token and playback username."));
        }
        Ok(Self {
            server,
            token: token.into(),
            username: username.into(),
            client_id,
            jwt: None,
        })
    }

    fn headers(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let client_id = self
            .jwt
            .as_ref()
            .map_or(self.client_id.as_str(), |auth| auth.client_id());
        request
            .header("X-Plex-Token", &self.token)
            .header("X-Plex-Product", "ReelSignal")
            .header("X-Plex-Client-Identifier", client_id)
    }
}

#[derive(Deserialize)]
struct Response {
    #[serde(rename = "MediaContainer")]
    container: Container,
}

#[derive(Deserialize)]
struct Container {
    #[serde(rename = "Metadata")]
    items: Option<Vec<Item>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(rename = "type")]
    kind: Option<String>,
    title: Option<String>,
    year: Option<i64>,
    rating_key: Option<String>,
    grandparent_rating_key: Option<String>,
    grandparent_title: Option<String>,
    parent_index: Option<i64>,
    index: Option<i64>,
    duration: Option<i64>,
    view_offset: Option<i64>,
    #[serde(rename = "User")]
    user: Option<User>,
    #[serde(rename = "Player")]
    player: Option<Player>,
    #[serde(rename = "Guid")]
    guids: Option<Vec<Guid>>,
}

#[derive(Deserialize)]
struct User {
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Player {
    state: String,
    machine_identifier: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct Guid {
    id: String,
}

fn catalogue_ids(guids: &[Guid]) -> MediaIds {
    let find = |prefix: &str| guids.iter().find_map(|guid| guid.id.strip_prefix(prefix));
    MediaIds::new(find("imdb://"), find("tmdb://"))
}

#[derive(Clone)]
pub struct Plex {
    http: Client,
    credential: Credentials,
    ids: MediaIdCache,
    devices: Vec<PlaybackDevice>,
    refresh_retry: Option<std::time::Instant>,
    credential_dirty: bool,
}

impl Plex {
    pub fn new(http: Client, mut credential: Credentials) -> Self {
        // Older manual and legacy logins predate per-client IDs. Persist one
        // through the same path as token renewal, keeping JWT device IDs intact.
        let credential_dirty = credential.jwt.is_none() && credential.client_id.is_empty();
        if credential_dirty {
            credential.client_id = uuid::Uuid::new_v4().to_string();
        }
        Self {
            http: super::media_client(http, &credential.server),
            credential,
            ids: MediaIdCache::default(),
            devices: Vec::new(),
            refresh_retry: None,
            credential_dirty,
        }
    }

    pub async fn watching(&mut self) -> Result<Option<Playback>, Failure> {
        self.watching_filtered(None).await
    }

    /// Verify only this candidate. During setup the caller owns the fallback
    /// list and must save the same address and token it actually tested.
    pub async fn verify_connection(&self) -> Result<(), Failure> {
        self.fetch(&["status", "sessions"], &[]).await.map(|_| ())
    }

    pub fn devices(&self) -> &[PlaybackDevice] {
        &self.devices
    }

    pub async fn watching_filtered(
        &mut self,
        selected: Option<&str>,
    ) -> Result<Option<Playback>, Failure> {
        let response = self.sessions().await?;
        Ok(self.playback(response, selected).await)
    }

    async fn sessions(&mut self) -> Result<Response, Failure> {
        // Saved connections can predate the transport restriction.
        if !credentialed_server(&self.credential.server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        if self
            .credential
            .jwt
            .as_ref()
            .is_some_and(|auth| auth.refresh_at <= now())
            && let Ok(response) = self.refresh_token(false).await
        {
            return Ok(response);
        }
        match self.fetch(&["status", "sessions"], &[]).await {
            Err(error)
                if self.credential.jwt.is_some()
                    && (matches!(error, Failure::Unauthorized(_) | Failure::Network(_))
                        || matches!(&error, Failure::Http { status, .. } if status.as_u16() == 498)) =>
            {
                self.refresh_token(matches!(error, Failure::Network(_)))
                    .await
            }
            result => result,
        }
    }

    async fn playback(&mut self, response: Response, selected: Option<&str>) -> Option<Playback> {
        let mut items: Vec<_> = response
            .container
            .items
            .unwrap_or_default()
            .into_iter()
            .filter(|item| {
                item.user
                    .as_ref()
                    .and_then(|user| user.title.as_deref())
                    .is_some_and(|user| {
                        user.to_lowercase() == self.credential.username.to_lowercase()
                    })
            })
            .collect();
        for item in &items {
            if let Some(player) = &item.player {
                remember_device(
                    &mut self.devices,
                    player.machine_identifier.as_deref(),
                    player.title.as_deref(),
                );
            }
        }
        // If several devices play at once, prefer active playback over an old paused session.
        items.sort_by_key(|item| {
            !item
                .player
                .as_ref()
                .is_some_and(|player| player.state == "playing")
        });
        for item in items {
            if selected.is_some_and(|id| {
                item.player
                    .as_ref()
                    .and_then(|player| player.machine_identifier.as_deref())
                    != Some(id)
            }) {
                continue;
            }
            if let Some(playback) = self.item(item).await {
                return Some(playback);
            }
        }
        None
    }

    /// Official Plex events are hints only. Reconcile the real sessions using
    /// the selected username/device rather than trusting notification metadata.
    pub async fn playback_hints(&self, changes: tokio::sync::mpsc::Sender<Source>) {
        if !credentialed_server(&self.credential.server) {
            return;
        }
        let Ok(client) = super::media_builder(&self.credential.server)
            .connect_timeout(std::time::Duration::from_secs(5))
            .build()
        else {
            return;
        };
        while !changes.is_closed() {
            let request = client
                .get(append(
                    &self.credential.server,
                    &[":", "eventsource", "notifications"],
                ))
                .query(&[("filters", "playing")])
                .header("Accept", "text/event-stream");
            let request = self.credential.headers(request);
            if let Ok(Ok(mut response)) =
                tokio::time::timeout(std::time::Duration::from_secs(5), request.send()).await
                && response.status() == StatusCode::OK
                && response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with("text/event-stream"))
            {
                let mut buffer = Vec::new();
                while let Ok(Ok(Some(chunk))) =
                    tokio::time::timeout(std::time::Duration::from_secs(60), response.chunk()).await
                {
                    if buffer.len().saturating_add(chunk.len()) > 64 * 1024 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk);
                    while let Some((end, delimiter)) = event_boundary(&buffer) {
                        if is_playback_hint(&buffer[..end]) {
                            let _ = changes.try_send(Source::Plex);
                        }
                        buffer.drain(..end + delimiter);
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    }

    async fn refresh_token(&mut self, prefer_other: bool) -> Result<Response, Failure> {
        if self
            .refresh_retry
            .is_some_and(|deadline| deadline > std::time::Instant::now())
        {
            return Err(Failure::Input(
                "Plex token renewal is temporarily unavailable. Retrying shortly.",
            ));
        }
        let auth = self
            .credential
            .jwt
            .as_ref()
            .ok_or(Failure::Unauthorized(NAME))?;
        let result = account::Account::refresh_server(
            self.http.clone(),
            auth,
            &self.credential.server,
            prefer_other,
        )
        .await;
        let outcome = match result {
            Ok(candidates) => self.verify_refresh(candidates).await,
            Err(error) => Err(error),
        };
        if let Err(error) = &outcome {
            let delay = match error {
                Failure::Http { retry_after, .. } => {
                    retry_after.unwrap_or(std::time::Duration::from_secs(60))
                }
                _ => std::time::Duration::from_secs(60),
            }
            .clamp(
                std::time::Duration::from_secs(60),
                std::time::Duration::from_secs(3600),
            );
            self.refresh_retry = Some(std::time::Instant::now() + delay);
        }
        outcome
    }

    async fn verify_refresh(&mut self, candidates: Vec<Credentials>) -> Result<Response, Failure> {
        // Only replace credentials after the selected resource verifies. Reuse
        // its sessions response as the current playback sample.
        let (candidate, response) = Self::probe_addresses(&self.http, &candidates).await?;
        self.credential = candidate.credential;
        self.http = candidate.http;
        self.credential_dirty = true;
        self.refresh_retry = None;
        Ok(response)
    }

    pub(crate) async fn select_server(
        http: &Client,
        options: &[Credentials],
    ) -> Option<(Credentials, Self)> {
        let (client, _) = Self::probe_addresses(http, options).await.ok()?;
        Some((client.credential.clone(), client))
    }

    async fn probe_addresses(
        http: &Client,
        options: &[Credentials],
    ) -> Result<(Self, Response), Failure> {
        use futures_util::stream::{FuturesUnordered, StreamExt};
        use tokio::time::{Duration, Instant, sleep_until};

        // Only direct routes for the same selected resource are candidates.
        // Give the preferred route a head start and stop at the first success.
        let mut options = options.iter().take(4).peekable();
        let mut checks = FuturesUnordered::new();
        let mut failure = Failure::Network(NAME);
        while let Some(credential) = options.next() {
            let client = Self::new(http.clone(), credential.clone());
            checks.push(async move {
                let response = client.fetch(&["status", "sessions"], &[]).await?;
                Ok((client, response))
            });
            let next = Instant::now() + Duration::from_millis(350);
            while !checks.is_empty() {
                tokio::select! {
                    biased;
                    Some(result) = checks.next() => match result {
                        Ok(verified) => return Ok(verified),
                        Err(error) => failure = error,
                    },
                    () = sleep_until(next), if options.peek().is_some() => break,
                }
            }
        }
        Err(failure)
    }

    pub fn refreshed_credential(&self) -> Option<&Credentials> {
        self.credential_dirty.then_some(&self.credential)
    }

    pub fn credential_saved(&mut self) {
        self.credential_dirty = false;
    }

    async fn item(&mut self, item: Item) -> Option<Playback> {
        let paused = match item.player?.state.as_str() {
            "playing" => false,
            "paused" => true,
            _ => return None,
        };
        if item.user?.title?.to_lowercase() != self.credential.username.to_lowercase() {
            return None;
        }
        let (duration, offset) = (item.duration?, item.view_offset?);
        if offset < 0 || offset >= duration {
            return None;
        }
        let name = item.title?;
        let (title, content, key, inline, year) = match item.kind.as_deref()? {
            "movie" => (
                name,
                Content::Movie,
                item.rating_key.as_deref(),
                item.guids,
                item.year,
            ),
            "episode" => (
                item.grandparent_title?,
                Content::Episode {
                    season: item.parent_index?,
                    number: item.index?,
                    title: Some(name),
                },
                item.grandparent_rating_key.as_deref(),
                None,
                None,
            ),
            _ => return None,
        };
        let sampled = now();
        let MediaIds { imdb, tmdb } = self.external_ids(key, inline).await;
        Some(Playback {
            source: Source::Plex,
            title,
            year,
            imdb,
            tmdb,
            content,
            link: append(&self.credential.server, &["web", "index.html"]),
            start: sampled - offset / 1000,
            end: sampled + (duration - offset - 1) / 1000 + 1,
            paused_at: paused.then_some(offset / 1000),
            item_id: item.rating_key,
        })
    }

    async fn external_ids(&mut self, key: Option<&str>, inline: Option<Vec<Guid>>) -> MediaIds {
        let ids = catalogue_ids(inline.as_deref().unwrap_or_default());
        let Some(key) = key.filter(|key| {
            (1..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_digit())
        }) else {
            return ids;
        };
        if let Some(saved) = self.ids.get(key, &ids) {
            return saved;
        }
        let detail = self
            .fetch(&["library", "metadata", key], &[("includeGuids", "1")])
            .await
            .and_then(|reply| {
                let items = reply.container.items.unwrap_or_default();
                let item = match items.as_slice() {
                    [only] if only.rating_key.is_none() => only,
                    _ => items
                        .iter()
                        .find(|item| item.rating_key.as_deref() == Some(key))
                        .ok_or(Failure::Response(NAME))?,
                };
                Ok(catalogue_ids(item.guids.as_deref().unwrap_or_default()))
            });
        self.ids.store(key, ids, detail)
    }

    async fn fetch(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Response, Failure> {
        if !credentialed_server(&self.credential.server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        let request = self
            .http
            .get(append(&self.credential.server, path))
            .query(query)
            .header("Accept", "application/json");
        let response = self
            .credential
            .headers(request)
            .send()
            .await
            .map_err(|_| Failure::Network(NAME))?;
        if response.status() == StatusCode::OK {
            decode(response, NAME).await
        } else {
            Err(status_error(&response, NAME))
        }
    }
}

fn event_boundary(buffer: &[u8]) -> Option<(usize, usize)> {
    let lf = buffer
        .windows(2)
        .position(|window| window == b"\n\n")
        .map(|position| (position, 2));
    let crlf = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| (position, 4));
    lf.into_iter()
        .chain(crlf)
        .min_by_key(|(position, _)| *position)
}

fn is_playback_hint(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    if text.lines().any(|line| {
        line.strip_prefix("event:")
            .is_some_and(|value| value.trim() == "playing")
    }) {
        return true;
    }
    let data: String = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str::<serde_json::Value>(&data)
        .is_ok_and(|value| value["NotificationContainer"]["type"] == "playing")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{fixture::serve, http_client};

    #[tokio::test]
    async fn saved_manual_connections_get_one_persistent_client_identifier() {
        let (base, worker) = serve(&[("200 OK", r#"{"MediaContainer":{}}"#); 2]);
        let saved = serde_json::json!({"server":base, "token":"fixture", "username":"viewer"});
        let client = Plex::new(http_client(), serde_json::from_value(saved).unwrap());
        client.verify_connection().await.unwrap();
        let upgraded = client.refreshed_credential().unwrap();
        let id = &upgraded.client_id;
        assert!(uuid::Uuid::parse_str(id).is_ok());
        assert_ne!(
            Credentials::new(base.as_str(), "fixture", "viewer")
                .unwrap()
                .client_id,
            *id
        );
        let saved = serde_json::to_value(upgraded).unwrap();
        let reopened = Plex::new(http_client(), serde_json::from_value(saved).unwrap());
        assert!(reopened.refreshed_credential().is_none());
        reopened.verify_connection().await.unwrap();
        assert!(
            worker
                .join()
                .unwrap()
                .iter()
                .all(|request| { request.contains(&format!("x-plex-client-identifier: {id}")) })
        );
    }

    #[tokio::test]
    async fn renewal_drops_stalled_routes_and_leaves_later_backups_uncontacted() {
        let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backup = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let route = |listener: &tokio::net::TcpListener| {
            Credentials::new(
                &format!("http://{}", listener.local_addr().unwrap()),
                "fixture",
                "viewer",
            )
            .unwrap()
        };
        let (ready, worker) = serve(&[("200 OK", r#"{"MediaContainer":{}}"#)]);
        let mut client = Plex::new(http_client(), route(&stalled));
        let candidates = vec![
            route(&stalled),
            Credentials::new(ready.as_str(), "new", "viewer").unwrap(),
            route(&backup),
        ];
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.verify_refresh(candidates),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(client.refreshed_credential().unwrap().server, ready);
        assert_eq!(worker.join().unwrap().len(), 1);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), backup.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn renewal_reuses_only_the_verified_servers_session_sample() {
        let (rejected, first) = serve(&[("401 Unauthorized", "{}")]);
        let (verified, second) = serve(&[(
            "200 OK",
            r#"{"MediaContainer":{"Metadata":[
            {"type":"movie","Player":{"state":"playing","machineIdentifier":"tv"},"User":{"title":"other"},"title":"Private","duration":100000,"viewOffset":1000},
            {"type":"movie","Player":{"state":"playing","machineIdentifier":"desktop"},"User":{"title":"viewer"},"title":"Ignored","duration":100000,"viewOffset":1000},
            {"type":"movie","Player":{"state":"playing","machineIdentifier":"tv"},"User":{"title":"viewer"},"title":"Chosen","duration":100000,"viewOffset":1000}
        ]}}"#,
        )]);
        let previous = Credentials::new(rejected.as_str(), "old", "viewer").unwrap();
        let mut client = Plex::new(http_client(), previous);
        let response = client
            .verify_refresh(vec![
                Credentials::new(rejected.as_str(), "rejected", "viewer").unwrap(),
                Credentials::new(verified.as_str(), "new", "viewer").unwrap(),
            ])
            .await
            .unwrap();
        assert_eq!(client.refreshed_credential().unwrap().server, verified);
        let item = client.playback(response, Some("tv")).await.unwrap();
        assert_eq!(item.title, "Chosen");
        assert_eq!(client.devices().len(), 2);
        for (worker, token) in [(first, "rejected"), (second, "new")] {
            let requests = worker.join().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].starts_with("GET /proxy/status/sessions HTTP"));
            assert!(requests[0].contains(&format!("x-plex-token: {token}")));
        }
    }

    #[tokio::test]
    async fn connection_check_tests_only_the_supplied_server_and_token() {
        let (base, server) = serve(&[
            (
                "200 OK",
                r#"{"MediaContainer":{"Metadata":[
                    {"type":"movie","ratingKey":"22","title":"Movie","duration":100000,
                     "viewOffset":5000,"Player":{"state":"playing"},"User":{"title":"viewer"}}
                ]}}"#,
            ),
            ("401 Unauthorized", "{}"),
            ("200 OK", "{}"),
        ]);
        let credentials = Credentials::new(base.as_str(), "fixture-token", "viewer").unwrap();
        let client = Plex::new(http_client(), credentials);
        client.verify_connection().await.unwrap();
        assert!(matches!(
            client.verify_connection().await,
            Err(Failure::Unauthorized(NAME))
        ));
        assert!(matches!(
            client.verify_connection().await,
            Err(Failure::Response(NAME))
        ));
        let requests = server.join().unwrap();
        assert!(requests.iter().all(|request| {
            request.starts_with("GET /proxy/status/sessions HTTP")
                && request.contains("x-plex-token: fixture-token")
        }));
    }

    #[tokio::test]
    async fn complete_session_ids_skip_library_requests_and_replace_old_matches() {
        let movie = |imdb: &str, tmdb: u32| {
            serde_json::json!({"MediaContainer":{"Metadata":[{
                "type":"movie","ratingKey":"22","title":"Movie","duration":100000,
                "viewOffset":5000,"Player":{"state":"playing"},"User":{"title":"viewer"},
                "Guid":[{"id":format!("imdb://{imdb}")},{"id":format!("tmdb://{tmdb}")}]
            }]}})
            .to_string()
        };
        let (base, worker) = serve(&[
            ("200 OK", &movie("tt1234567", 10)),
            ("200 OK", &movie("tt7654321", 11)),
        ]);
        let credentials = Credentials::new(base.as_str(), "fixture", "viewer").unwrap();
        let mut client = Plex::new(http_client(), credentials);
        for (imdb, tmdb) in [("tt1234567", 10), ("tt7654321", 11)] {
            let item = client.watching().await.unwrap().unwrap();
            assert_eq!(item.imdb.as_deref(), Some(imdb));
            assert_eq!(item.tmdb, Some(tmdb));
        }
        assert!(
            worker
                .join()
                .unwrap()
                .iter()
                .all(|request| request.starts_with("GET /proxy/status/sessions "))
        );
    }

    #[tokio::test]
    async fn failed_library_lookups_do_not_delay_consecutive_session_polls() {
        let session = r#"{"MediaContainer":{"Metadata":[{
            "type":"movie","ratingKey":"22","title":"Movie","duration":100000,
            "viewOffset":5000,"Player":{"state":"playing"},"User":{"title":"viewer"}
        }]}}"#;
        let (base, worker) = serve(&[
            ("200 OK", session),
            ("429 Too Many Requests\r\nRetry-After: 120", "{}"),
            ("200 OK", session),
            ("200 OK", session),
        ]);
        let credentials = Credentials::new(base.as_str(), "fixture", "viewer").unwrap();
        let mut client = Plex::new(http_client(), credentials);
        let started = std::time::Instant::now();
        for _ in 0..3 {
            let item = client.watching().await.unwrap().unwrap();
            assert_eq!(item.title, "Movie");
            assert!(item.tmdb.is_none());
        }
        assert!(client.ids.0["22"].1 >= started + std::time::Duration::from_secs(120));
        let requests = worker.join().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|r| r.starts_with("GET /proxy/library/"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn filters_sessions_and_looks_up_parent_guids_without_query_tokens() {
        let (base, server) = serve(&[
            (
                "200 OK",
                r#"{"MediaContainer":{"Metadata":[
                {"Player":{"state":"paused"},"User":{"title":"viewer"},"title":"Ignore"},
                {"Player":{"state":"playing"},"User":{"title":"Other"},"title":"Ignore"},
                {"type":"episode","Player":{"state":"playing"},"User":{"title":"VIEWER"},
                 "title":"Episode","grandparentTitle":"Show","grandparentRatingKey":"22",
                 "ratingKey":"25","parentIndex":1,"index":2,"duration":100000,"viewOffset":5000}
            ]}}"#,
            ),
            (
                "200 OK",
                r#"{"MediaContainer":{"Metadata":[{"Guid":[{"id":"tmdb://100"},{"id":"imdb://tt100"}]}]}}"#,
            ),
        ]);
        let credentials = Credentials::new(base.as_str(), "fixture-token", "viewer").unwrap();
        let playback = Plex::new(http_client(), credentials)
            .watching()
            .await
            .unwrap()
            .unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /proxy/status/sessions HTTP"));
        assert!(requests[0].contains("x-plex-token: fixture-token"));
        assert!(requests[1].starts_with("GET /proxy/library/metadata/22?includeGuids=1 HTTP"));
        assert_eq!(playback.title, "Show");
        assert_eq!(playback.tmdb, Some(100));
        assert_eq!(playback.link.as_str(), format!("{base}/web/index.html"));
        assert_eq!(playback.end - playback.start, 100);
    }

    #[tokio::test]
    async fn rejects_new_and_saved_remote_http_before_sending_credentials() {
        let address = "http://public.example.test:32400";
        assert!(matches!(
            Credentials::new(address, "fixture-token", "viewer"),
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        let credential = Credentials {
            server: Url::parse(address).unwrap(),
            token: "fixture-token".into(),
            username: "viewer".into(),
            client_id: String::new(),
            jwt: None,
        };
        let mut client = Plex::new(http_client(), credential);
        assert!(matches!(
            client.verify_connection().await,
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        assert!(matches!(
            client.watching().await,
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        client.playback_hints(sender).await;
        assert!(receiver.recv().await.is_none());
        assert!(Credentials::new("https://public.example.test", "fixture-token", "viewer").is_ok());
        assert!(Credentials::new("http://192.168.1.10:32400", "fixture-token", "viewer").is_ok());
    }

    #[tokio::test]
    async fn rejects_redirects_on_credentialed_requests() {
        let (base, server) = serve(&[("302 Found\r\nLocation: https://example.invalid/", "{}")]);
        let credentials = Credentials::new(base.as_str(), "fixture-token", "viewer").unwrap();
        assert!(matches!(
            Plex::new(http_client(), credentials).watching().await,
            Err(Failure::Http {
                status: StatusCode::FOUND,
                ..
            })
        ));
        server.join().unwrap();
    }
    #[tokio::test]
    async fn playback_device_filter_keeps_other_users_out_and_prefers_playing() {
        let sessions = r#"{"MediaContainer":{"Metadata":[
          {"type":"movie","Player":{"state":"paused","machineIdentifier":"tv","title":"TV"},"User":{"title":"viewer"},"title":"Paused on TV","duration":100000,"viewOffset":1000},
          {"type":"movie","Player":{"state":"playing","machineIdentifier":"laptop","title":"Laptop"},"User":{"title":"viewer"},"title":"Playing on Laptop","duration":100000,"viewOffset":1000},
          {"type":"movie","Player":{"state":"playing","machineIdentifier":"other","title":"Private device"},"User":{"title":"other"},"title":"Private","duration":100000,"viewOffset":1000}
        ]}}"#;
        let (base, worker) = serve(&[
            ("200 OK", sessions),
            ("200 OK", sessions),
            ("200 OK", sessions),
        ]);
        let credential = Credentials::new(base.as_str(), "fixture-token", "viewer").unwrap();
        let mut client = Plex::new(http_client(), credential);
        assert_eq!(
            client.watching().await.unwrap().unwrap().title,
            "Playing on Laptop"
        );
        assert_eq!(
            client
                .watching_filtered(Some("tv"))
                .await
                .unwrap()
                .unwrap()
                .title,
            "Paused on TV"
        );
        assert!(
            client
                .watching_filtered(Some("other"))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(client.devices().len(), 2);
        assert!(!client.devices().iter().any(|device| device.id == "other"));
        worker.join().unwrap();
    }
    #[test]
    fn sse_hints_only_trigger_for_playback_notifications() {
        assert!(is_playback_hint(b"event: playing\ndata: {}"));
        assert!(is_playback_hint(
            br#"data: {"NotificationContainer":{"type":"playing"}}"#
        ));
        assert!(!is_playback_hint(b":keepalive"));
        assert!(!is_playback_hint(b"event: library\ndata: {}"));
        assert!(!is_playback_hint(
            br#"data: {"NotificationContainer":{"type":"timeline"}}"#
        ));
        assert_eq!(
            event_boundary(b"event: playing\r\n\r\n:comment"),
            Some((14, 4))
        );
    }
    #[tokio::test]
    async fn fragmented_plex_sse_requests_scope_and_coalesce_playback_hint() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let credential =
            Credentials::new(&format!("http://{address}"), "fixture-token", "viewer").unwrap();
        let client_id = credential.client_id.clone();
        let client = Plex::new(http_client(), credential);
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let task = tokio::spawn(async move { client.playback_hints(tx).await });
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
                assert!(request.len() < 8192);
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            assert!(request.starts_with("get /:/eventsource/notifications?filters=playing http"));
            assert!(request.contains("x-plex-token: fixture-token"));
            assert!(request.contains(&format!("x-plex-client-identifier: {client_id}")));
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: library\ndata: {}\n\nevent: play").await.unwrap();
            stream.write_all(b"ing\r\ndata: {}\r\n\r\n").await.unwrap();
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(rx.try_recv().is_err());
        server.await.unwrap();
        task.abort();
        let _ = task.await;
    }
}
