use super::{
    Failure, MediaIdCache, MediaIds, PlaybackDevice, SECURE_SERVER_REQUIRED, append,
    credentialed_server, decode, discovery, remember_device, server_url, status_error,
};
use crate::{Content, Playback, Source, now};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{
        Message, client::IntoClientRequest, http::HeaderValue, protocol::WebSocketConfig,
    },
};
use url::Url;
use uuid::Uuid;

fn valid_item_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && (Uuid::parse_str(id).is_ok() || id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn same_item_id(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
        || matches!((Uuid::parse_str(left), Uuid::parse_str(right)), (Ok(a), Ok(b)) if a == b)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    pub server: Url,
    #[serde(rename = "deviceID")]
    device_id: String,
    access_token: String,
    #[serde(rename = "userID")]
    user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Challenge {
    pub code: String,
    secret: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Authorization {
    authenticated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Login {
    access_token: String,
    server_id: Option<String>,
    user: User,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Session {
    user_id: Option<String>,
    server_id: Option<String>,
    device_id: Option<String>,
    device_name: Option<String>,
    now_playing_item: Option<Item>,
    play_state: Option<PlayerState>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlayerState {
    position_ticks: Option<i64>,
    is_paused: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    id: Option<String>,
    name: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
    series_id: Option<String>,
    series_name: Option<String>,
    index_number: Option<i64>,
    parent_index_number: Option<i64>,
    production_year: Option<i64>,
    run_time_ticks: Option<i64>,
    provider_ids: Option<ProviderIds>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProviderIds {
    imdb: Option<String>,
    tmdb: Option<String>,
}

impl ProviderIds {
    fn catalogue_ids(self) -> MediaIds {
        MediaIds::new(self.imdb.as_deref(), self.tmdb.as_deref())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Items {
    items: Vec<Item>,
}

#[derive(Clone)]
pub struct Jellyfin {
    http: Client,
    source: Source,
    server: Url,
    device_id: String,
    credential: Option<Credentials>,
    ids: MediaIdCache,
    devices: Vec<PlaybackDevice>,
    rediscover_at: Option<Instant>,
    credential_dirty: bool,
}

impl Jellyfin {
    pub fn sign_in(http: Client, address: &str) -> Result<Self, Failure> {
        Self::sign_in_for(http, address, Source::Jellyfin)
    }

    pub fn sign_in_emby(http: Client, address: &str) -> Result<Self, Failure> {
        Self::sign_in_for(http, address, Source::Emby)
    }

    fn sign_in_for(http: Client, address: &str, source: Source) -> Result<Self, Failure> {
        let address = address.trim();
        let address = if address.contains("://") {
            address.to_owned()
        } else {
            format!("https://{address}")
        };
        let mut server =
            server_url(&address).ok_or(Failure::Input("Enter an HTTP or HTTPS server URL."))?;
        if !credentialed_server(&server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        if source == Source::Emby
            && server.path().trim_end_matches('/').rsplit('/').next() != Some("emby")
        {
            server = append(&server, &["emby"]);
        }
        Ok(Self {
            http: super::media_client(http, &server),
            source,
            server,
            device_id: Uuid::new_v4().to_string(),
            credential: None,
            ids: MediaIdCache::default(),
            devices: Vec::new(),
            rediscover_at: None,
            credential_dirty: false,
        })
    }

    pub fn new(http: Client, credential: Credentials) -> Self {
        Self::new_for(http, credential, Source::Jellyfin)
    }

    pub fn new_emby(http: Client, credential: Credentials) -> Self {
        Self::new_for(http, credential, Source::Emby)
    }

    fn new_for(http: Client, credential: Credentials, source: Source) -> Self {
        Self {
            http: super::media_client(http, &credential.server),
            source,
            server: credential.server.clone(),
            device_id: credential.device_id.clone(),
            credential: Some(credential),
            ids: MediaIdCache::default(),
            devices: Vec::new(),
            rediscover_at: None,
            credential_dirty: false,
        }
    }

    pub async fn initiate(&self) -> Result<Challenge, Failure> {
        let path = &["QuickConnect", "Initiate"];
        let challenge: Challenge = match self.fetch(path, &[], Some(json!({}))).await {
            Err(Failure::Http {
                status: StatusCode::METHOD_NOT_ALLOWED,
                ..
            }) => self.fetch(path, &[], None).await?,
            result => result?,
        };
        if challenge.code.is_empty() || challenge.secret.is_empty() {
            return Err(Failure::Response(self.source.name()));
        }
        Ok(challenge)
    }

    pub async fn check(&self, challenge: &Challenge) -> Result<bool, Failure> {
        let result: Authorization = self
            .fetch(
                &["QuickConnect", "Connect"],
                &[("Secret", &challenge.secret)],
                None,
            )
            .await?;
        Ok(result.authenticated)
    }

    pub async fn authenticate_quick(&self, challenge: &Challenge) -> Result<Credentials, Failure> {
        self.authenticate(
            "AuthenticateWithQuickConnect",
            json!({"Secret": challenge.secret}),
        )
        .await
    }

    pub async fn authenticate_password(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Credentials, Failure> {
        if username.trim().is_empty() || (self.source == Source::Jellyfin && password.is_empty()) {
            return Err(Failure::Input("Enter your server username and password."));
        }
        self.authenticate(
            "AuthenticateByName",
            json!({"Username": username.trim(), "Pw": password}),
        )
        .await
    }

    async fn authenticate(&self, method: &str, body: Value) -> Result<Credentials, Failure> {
        let login: Login = self.fetch(&["Users", method], &[], Some(body)).await?;
        if login.access_token.is_empty() || login.user.id.is_empty() {
            return Err(Failure::Response(self.source.name()));
        }
        Ok(Credentials {
            server: self.server.clone(),
            device_id: self.device_id.clone(),
            access_token: login.access_token,
            user_id: login.user.id,
            server_id: login.server_id.filter(|id| discovery::valid_id(id)),
        })
    }

    pub async fn watching(&mut self) -> Result<Option<Playback>, Failure> {
        self.watching_filtered(None).await
    }

    pub fn devices(&self) -> &[PlaybackDevice] {
        &self.devices
    }

    pub async fn watching_filtered(
        &mut self,
        selected: Option<&str>,
    ) -> Result<Option<Playback>, Failure> {
        let user = self
            .credential
            .as_ref()
            .ok_or(Failure::Unauthorized(self.source.name()))?
            .user_id
            .clone();
        let sessions = self.sessions().await?;
        let mut sessions: Vec<_> = sessions
            .into_iter()
            .filter(|session| session.user_id.as_deref() == Some(&user))
            .collect();
        for session in &sessions {
            remember_device(
                &mut self.devices,
                session.device_id.as_deref(),
                session.device_name.as_deref(),
            );
        }
        sessions.sort_by_key(|session| {
            session
                .play_state
                .as_ref()
                .and_then(|state| state.is_paused)
                != Some(false)
        });
        for session in sessions {
            if selected.is_some_and(|id| session.device_id.as_deref() != Some(id)) {
                continue;
            }
            if let Some(playback) = self.item(session).await {
                return Ok(Some(playback));
            }
        }
        Ok(None)
    }

    pub fn refreshed_credential(&self) -> Option<&Credentials> {
        self.credential.as_ref().filter(|_| self.credential_dirty)
    }

    pub fn credential_saved(&mut self) {
        self.credential_dirty = false;
    }

    async fn sessions(&mut self) -> Result<Vec<Session>, Failure> {
        if !credentialed_server(&self.server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        let identity = self
            .credential
            .as_ref()
            .and_then(|credential| credential.server_id.clone());
        if let Some(id) = &identity {
            // The stored address might now belong to a different DHCP client.
            // Check its public server ID before sending the saved token.
            if discovery::public_id(&self.http, &self.server, self.source)
                .await
                .as_ref()
                != Some(id)
            {
                if self.rediscover_at.is_some_and(|when| when > Instant::now()) {
                    return Err(Failure::Network(self.source.name()));
                }
                self.rediscover_at = Some(Instant::now() + Duration::from_secs(60));
                let candidates = discovery::rediscover(self.source, id).await;
                return self.recover_from_candidates(id, candidates).await;
            }
        }
        let sessions = self.fetch::<Vec<Session>>(&["Sessions"], &[], None).await?;
        self.rediscover_at = None;
        // Older saved credentials do not contain the server ID. Learn it only
        // from a successful authenticated session belonging to the saved user.
        if let Some(credential) = self.credential.as_mut()
            && credential.server_id.is_none()
        {
            let ids = sessions
                .iter()
                .filter(|session| session.user_id.as_deref() == Some(&credential.user_id))
                .filter_map(|session| session.server_id.as_deref())
                .filter(|id| discovery::valid_id(id))
                .collect::<std::collections::HashSet<_>>();
            if ids.len() == 1 {
                credential.server_id = ids.into_iter().next().map(str::to_owned);
                self.credential_dirty = true;
            }
        }
        Ok(sessions)
    }

    async fn recover_from_candidates(
        &mut self,
        id: &str,
        candidates: Vec<discovery::Server>,
    ) -> Result<Vec<Session>, Failure> {
        let mut candidates = candidates
            .into_iter()
            .filter_map(|candidate| {
                if candidate.id != id {
                    return None;
                }
                let address = if self.source == Source::Emby {
                    discovery::emby_address(&candidate.address)
                } else {
                    candidate.address
                };
                // Never downgrade HTTPS, or change a custom remote connection to
                // a LAN endpoint without an exact public server identity match.
                (address.scheme() == self.server.scheme() && credentialed_server(&address))
                    .then_some(address)
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        candidates.dedup();
        // Discovery may find the original address again after a transient
        // failure. It still counts when deciding if a replacement is unique.
        if candidates.len() != 1 || candidates[0] == self.server {
            return Err(Failure::Network(self.source.name()));
        }
        let address = candidates.pop().unwrap();
        if discovery::public_id(&self.http, &address, self.source)
            .await
            .as_deref()
            != Some(id)
        {
            return Err(Failure::Network(self.source.name()));
        }
        let previous = std::mem::replace(&mut self.server, address);
        // Persist only after the old credential actually authorizes the new endpoint.
        match self.fetch::<Vec<Session>>(&["Sessions"], &[], None).await {
            Ok(sessions) => {
                if let Some(credential) = self.credential.as_mut() {
                    credential.server = self.server.clone();
                    self.credential_dirty = true;
                }
                self.rediscover_at = None;
                Ok(sessions)
            }
            Err(error) => {
                self.server = previous;
                Err(error)
            }
        }
    }

    fn socket_request(&self) -> Option<tokio_tungstenite::tungstenite::http::Request<()>> {
        // The official server socket accepts authenticated session subscriptions.
        // Use the same Authorization header as the existing HTTP client, not
        // an access token in the URL or a public/third-party relay.
        let credential = self.credential.as_ref()?;
        if self.source != Source::Jellyfin
            || !credentialed_server(&self.server)
            || [&credential.access_token, &self.device_id]
                .into_iter()
                .any(|part| {
                    part.chars()
                        .any(|c| c.is_control() || matches!(c, '"' | '\\' | ','))
                })
        {
            return None;
        }
        let mut url = append(&self.server, &["socket"]);
        let scheme = if self.server.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        url.set_scheme(scheme).ok()?;
        let mut request = url.as_str().into_client_request().ok()?;
        let authorization = format!(
            "MediaBrowser Client=\"ReelSignal\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\", Token=\"{}\"",
            std::env::consts::OS,
            self.device_id,
            env!("CARGO_PKG_VERSION"),
            credential.access_token
        );
        request
            .headers_mut()
            .insert("Authorization", HeaderValue::from_str(&authorization).ok()?);
        Some(request)
    }

    pub async fn playback_hints(&self, changes: tokio::sync::mpsc::Sender<Source>) {
        let Some(credential) = &self.credential else {
            return;
        };
        while !changes.is_closed() {
            // Validate the stored URL before even a public probe. URL userinfo
            // could otherwise be sent as HTTP authentication by the client.
            let Some(request) = self.socket_request() else {
                return;
            };
            if let Some(id) = credential.server_id.as_deref()
                && discovery::public_id(&self.http, &self.server, self.source)
                    .await
                    .as_deref()
                    != Some(id)
            {
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
            let config = WebSocketConfig::default()
                .max_message_size(Some(2 * 1024 * 1024))
                .max_frame_size(Some(512 * 1024));
            if let Ok(Ok((mut socket, _))) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                connect_async_with_config(request, Some(config), false),
            )
            .await
            {
                let subscribe = json!({"MessageType":"SessionsStart","Data":"0,10000"});
                if socket
                    .send(Message::Text(subscribe.to_string().into()))
                    .await
                    .is_ok()
                {
                    let mut previous = None;
                    while let Ok(Some(Ok(message))) =
                        tokio::time::timeout(std::time::Duration::from_secs(45), socket.next())
                            .await
                    {
                        match message {
                            Message::Text(text) => {
                                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                                    if let Some(fingerprint) =
                                        session_fingerprint(&value, &credential.user_id)
                                        && previous.as_ref() != Some(&fingerprint)
                                    {
                                        previous = Some(fingerprint);
                                        let _ = changes.try_send(Source::Jellyfin);
                                    }
                                    if value["MessageType"] == "ForceKeepAlive"
                                        && socket
                                            .send(Message::Text(
                                                json!({"MessageType":"KeepAlive"})
                                                    .to_string()
                                                    .into(),
                                            ))
                                            .await
                                            .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            Message::Ping(data) => {
                                if socket.send(Message::Pong(data)).await.is_err() {
                                    break;
                                }
                            }
                            Message::Close(_) => break,
                            _ => {}
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    }

    async fn item(&mut self, session: Session) -> Option<Playback> {
        let (item, player) = (session.now_playing_item?, session.play_state?);
        let (duration, offset) = (item.run_time_ticks?, player.position_ticks?);
        let paused = player.is_paused?;
        if offset < 0 || offset >= duration {
            return None;
        }
        let item_name = item.name?;
        let (title, content, provider_item, inline, year) = match item.kind.as_deref()? {
            "Movie" => (
                item_name,
                Content::Movie,
                item.id.as_deref(),
                item.provider_ids.unwrap_or_default().catalogue_ids(),
                item.production_year,
            ),
            "Episode" => (
                item.series_name?,
                Content::Episode {
                    season: item.parent_index_number?,
                    number: item.index_number?,
                    title: Some(item_name),
                },
                item.series_id.as_deref(),
                MediaIds::default(),
                None,
            ),
            _ => return None,
        };
        let sampled = now();
        let ids = self.external_ids(provider_item, inline).await;
        let mut link = append(&self.server, &["web", "index.html"]);
        if let Some(id) = item.id.as_ref().filter(|id| valid_item_id(id)) {
            link.set_fragment(Some(&format!("/details?id={id}")));
        }
        Some(Playback {
            source: self.source,
            title,
            year,
            imdb: ids.imdb,
            tmdb: ids.tmdb,
            content,
            link,
            start: sampled - offset / 10_000_000,
            end: sampled + (duration - offset - 1) / 10_000_000 + 1,
            paused_at: paused.then_some(offset / 10_000_000),
            item_id: item.id,
        })
    }

    async fn external_ids(&mut self, item: Option<&str>, inline: MediaIds) -> MediaIds {
        let Some(item) = item.filter(|id| valid_item_id(id)) else {
            return inline;
        };
        if let Some(saved) = self.ids.get(item, &inline) {
            return saved;
        }
        let detail = self
            .fetch::<Items>(
                &["Items"],
                &[("ids", item), ("fields", "ProviderIds")],
                None,
            )
            .await
            .and_then(|result| {
                // A server ignoring the ID filter may return unrelated items.
                result
                    .items
                    .into_iter()
                    .find(|entry| entry.id.as_deref().is_some_and(|id| same_item_id(id, item)))
                    .map(|entry| entry.provider_ids.unwrap_or_default().catalogue_ids())
                    .ok_or(Failure::Response(self.source.name()))
            });
        self.ids.store(item, inline, detail)
    }

    async fn fetch<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        post: Option<Value>,
    ) -> Result<T, Failure> {
        if !credentialed_server(&self.server) {
            return Err(Failure::Input(SECURE_SERVER_REQUIRED));
        }
        let token = self
            .credential
            .as_ref()
            .map(|credential| credential.access_token.as_str());
        if [&self.device_id[..], token.unwrap_or_default()]
            .into_iter()
            .any(|value| {
                value
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '"' | '\\' | ','))
            })
        {
            return Err(Failure::Response(self.source.name()));
        }
        let mut auth = format!(
            "MediaBrowser Client=\"ReelSignal\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
            std::env::consts::OS,
            self.device_id,
            env!("CARGO_PKG_VERSION")
        );
        if self.source == Source::Jellyfin
            && let Some(token) = token
        {
            auth.push_str(&format!(", Token=\"{token}\""));
        }
        let method = if post.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let mut request = self
            .http
            .request(method, append(&self.server, path))
            .query(query)
            .header("Accept", "application/json");
        if self.source == Source::Emby {
            request = request.header("X-Emby-Authorization", auth);
            if let Some(token) = token {
                request = request.header("X-Emby-Token", token);
            }
        } else {
            request = request.header("Authorization", auth);
        }
        if let Some(body) = post {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|_| Failure::Network(self.source.name()))?;
        match (path, response.status()) {
            (_, StatusCode::OK) => decode(response, self.source.name()).await,
            (["QuickConnect", "Connect"], StatusCode::NOT_FOUND | StatusCode::GONE) => {
                Err(Failure::ExpiredQuickConnect)
            }
            (
                ["QuickConnect", "Initiate"],
                StatusCode::BAD_REQUEST
                | StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND,
            ) => Err(Failure::Input(
                "Quick Connect is unavailable. Check that it is enabled on the server.",
            )),
            _ => Err(status_error(&response, self.source.name())),
        }
    }
}

// The server may send other sessions to an administrator. Read only the
// current user's device/item/state identifiers, and emit no contents or titles.
fn session_fingerprint(value: &Value, user_id: &str) -> Option<Vec<(String, String, bool)>> {
    if value["MessageType"] != "Sessions" {
        return None;
    }
    let sessions = value["Data"].as_array()?;
    let mut active: Vec<_> = sessions
        .iter()
        .filter_map(|session| {
            if session["UserId"].as_str()? != user_id {
                return None;
            }
            Some((
                session["DeviceId"].as_str()?.to_owned(),
                session["NowPlayingItem"]["Id"].as_str()?.to_owned(),
                session["PlayState"]["IsPaused"].as_bool()?,
            ))
        })
        .collect();
    active.sort();
    active.dedup();
    Some(active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{fixture::serve, http_client};

    #[tokio::test]
    async fn rediscovery_verifies_identity_before_sending_saved_credentials() {
        let (replacement, worker) = serve(&[
            (
                "200 OK",
                r#"{"Id":"same-server","ProductName":"Jellyfin Server"}"#,
            ),
            ("200 OK", "[]"),
        ]);
        let previous = Url::parse("http://127.0.0.1:12345/proxy").unwrap();
        let credential = Credentials {
            server: previous,
            device_id: "fixture-device".into(),
            access_token: "fixture-access".into(),
            user_id: "viewer".into(),
            server_id: Some("same-server".into()),
        };
        let mut client = Jellyfin::new(http_client(), credential);
        let candidate = discovery::Server {
            name: "Fixture".into(),
            address: replacement.clone(),
            id: "same-server".into(),
        };
        assert!(
            client
                .recover_from_candidates("same-server", vec![candidate])
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(client.refreshed_credential().unwrap().server, replacement);
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("GET /proxy/System/Info/Public"));
        assert!(!requests[0].contains("fixture-access"));
        assert!(requests[1].contains("Token=\"fixture-access\""));
    }

    #[tokio::test]
    async fn rediscovery_never_sends_credentials_to_mismatched_server() {
        let (replacement, worker) = serve(&[(
            "200 OK",
            r#"{"Id":"different-server","ProductName":"Jellyfin Server"}"#,
        )]);
        let prior = Url::parse("http://127.0.0.1:12345/proxy").unwrap();
        let credential = Credentials {
            server: prior.clone(),
            device_id: "fixture-device".into(),
            access_token: "fixture-access".into(),
            user_id: "viewer".into(),
            server_id: Some("same-server".into()),
        };
        let mut client = Jellyfin::new(http_client(), credential);
        let candidate = discovery::Server {
            name: "Fixture".into(),
            address: replacement,
            id: "same-server".into(),
        };
        assert!(
            client
                .recover_from_candidates("same-server", vec![candidate])
                .await
                .is_err()
        );
        assert_eq!(client.server, prior);
        assert!(client.refreshed_credential().is_none());
        assert!(!worker.join().unwrap()[0].contains("fixture-access"));
    }

    #[tokio::test]
    async fn legacy_session_can_learn_server_identity_without_collecting_other_users_ids() {
        let (address, worker) = serve(&[(
            "200 OK",
            r#"[
            {"UserId":"other","ServerId":"wrong-server"},
            {"UserId":"viewer","ServerId":"correct-server"}
        ]"#,
        )]);
        let mut client = Jellyfin::new(
            http_client(),
            Credentials {
                server: address,
                device_id: "fixture-device".into(),
                access_token: "fixture-access".into(),
                user_id: "viewer".into(),
                server_id: None,
            },
        );
        assert!(client.watching().await.unwrap().is_none());
        assert_eq!(
            client.refreshed_credential().unwrap().server_id.as_deref(),
            Some("correct-server")
        );
        assert_eq!(worker.join().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rediscovery_rejects_https_downgrade_and_ambiguous_identity() {
        let credential = Credentials {
            server: Url::parse("https://old.example").unwrap(),
            device_id: "fixture-device".into(),
            access_token: "fixture-access".into(),
            user_id: "viewer".into(),
            server_id: Some("same-server".into()),
        };
        let mut client = Jellyfin::new(http_client(), credential);
        let candidate = |address: &str| discovery::Server {
            name: "Fixture".into(),
            address: Url::parse(address).unwrap(),
            id: "same-server".into(),
        };
        assert!(
            client
                .recover_from_candidates("same-server", vec![candidate("http://192.168.1.3:8096")])
                .await
                .is_err()
        );
        assert!(
            client
                .recover_from_candidates(
                    "same-server",
                    vec![
                        candidate("https://192.168.1.3"),
                        candidate("https://192.168.1.4")
                    ]
                )
                .await
                .is_err()
        );
        assert!(client.refreshed_credential().is_none());
    }

    #[tokio::test]
    async fn emby_keeps_saved_address_when_a_verified_replacement_rejects_the_token() {
        let (replacement, worker) = serve(&[
            (
                "200 OK",
                r#"{"Id":"same-server","ProductName":"Emby Server"}"#,
            ),
            ("401 Unauthorized", "{}"),
        ]);
        let original = Url::parse("http://127.0.0.1:12345/proxy/emby").unwrap();
        let credential = Credentials {
            server: original.clone(),
            device_id: "fixture-device".into(),
            access_token: "fixture-access".into(),
            user_id: "viewer".into(),
            server_id: Some("same-server".into()),
        };
        let mut client = Jellyfin::new_emby(http_client(), credential);
        let candidate = discovery::Server {
            name: "Fixture".into(),
            address: replacement,
            id: "same-server".into(),
        };
        assert!(matches!(
            client
                .recover_from_candidates("same-server", vec![candidate])
                .await,
            Err(Failure::Unauthorized("Emby"))
        ));
        assert_eq!(client.server, original);
        assert!(client.refreshed_credential().is_none());
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("GET /proxy/emby/System/Info/Public"));
        assert!(!requests[0].contains("fixture-access"));
        assert!(requests[1].starts_with("GET /proxy/emby/Sessions"));
        assert!(requests[1].contains("x-emby-token: fixture-access"));
    }

    #[tokio::test]
    async fn rediscovery_counts_the_original_address_when_checking_for_ambiguity() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let replacement =
            Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let original = Url::parse("http://127.0.0.1:12345/proxy").unwrap();
        let credential = Credentials {
            server: original.clone(),
            device_id: "fixture-device".into(),
            access_token: "fixture-access".into(),
            user_id: "viewer".into(),
            server_id: Some("same-server".into()),
        };
        let mut client = Jellyfin::new(http_client(), credential);
        let candidates = [original.clone(), replacement]
            .into_iter()
            .map(|address| discovery::Server {
                name: "Fixture".into(),
                address,
                id: "same-server".into(),
            })
            .collect();
        assert!(matches!(
            client
                .recover_from_candidates("same-server", candidates)
                .await,
            Err(Failure::Network(_))
        ));
        assert_eq!(client.server, original);
        assert!(client.refreshed_credential().is_none());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[tokio::test]
    async fn saved_invalid_jellyfin_addresses_cannot_trigger_a_socket_identity_probe() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = Url::parse(&format!(
            "http://fixture@{}",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let client = Jellyfin::new(
            http_client(),
            Credentials {
                server,
                device_id: "fixture-device".into(),
                access_token: "fixture-token".into(),
                user_id: "viewer".into(),
                server_id: Some("fixture-server".into()),
            },
        );
        let (sender, _receiver) = tokio::sync::mpsc::channel(1);
        let result =
            tokio::time::timeout(Duration::from_secs(1), client.playback_hints(sender)).await;
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn rejects_new_and_saved_remote_http_before_sending_credentials() {
        let address = "http://public.example.test:8096";
        assert!(matches!(
            Jellyfin::sign_in(http_client(), address),
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        assert!(matches!(
            Jellyfin::sign_in_emby(http_client(), address),
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        let credentials = Credentials {
            server: Url::parse(address).unwrap(),
            device_id: "fixture-device".into(),
            access_token: "fixture-token".into(),
            user_id: "viewer".into(),
            server_id: None,
        };
        let mut jellyfin = Jellyfin::new(http_client(), credentials.clone());
        assert!(jellyfin.socket_request().is_none());
        assert!(matches!(
            jellyfin.watching().await,
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        let mut emby = Jellyfin::new_emby(http_client(), credentials);
        assert!(matches!(
            emby.watching().await,
            Err(Failure::Input(SECURE_SERVER_REQUIRED))
        ));
        assert!(Jellyfin::sign_in(http_client(), "https://public.example.test").is_ok());
        assert!(Jellyfin::sign_in(http_client(), "http://192.168.1.10:8096").is_ok());
    }

    #[tokio::test]
    async fn emby_signs_in_and_reads_only_the_matched_users_session() {
        let (base, worker) = serve(&[
            (
                "200 OK",
                r#"{"AccessToken":"emby-fixture-token","User":{"Id":"viewer-fixture"}}"#,
            ),
            (
                "200 OK",
                r#"[
                {"UserId":"other","NowPlayingItem":{"Name":"Other title","Type":"Movie","RunTimeTicks":900000000},"PlayState":{"IsPaused":false,"PositionTicks":100000000}},
                {"UserId":"viewer-fixture","NowPlayingItem":{"Id":"abcd","Name":"My title","Type":"Movie","RunTimeTicks":900000000,"ProviderIds":{"Imdb":"tt1234567","Tmdb":"123"}},"PlayState":{"IsPaused":true,"PositionTicks":100000000}}
            ]"#,
            ),
        ]);
        let sign_in = Jellyfin::sign_in_emby(http_client(), base.as_str()).unwrap();
        let credentials = sign_in
            .authenticate_password("viewer", "fixture-pass")
            .await
            .unwrap();
        let mut connection = Jellyfin::new_emby(http_client(), credentials);
        let playing = connection.watching().await.unwrap().unwrap();
        assert_eq!(playing.source, Source::Emby);
        assert_eq!(playing.title, "My title");
        assert_eq!(playing.paused_at, Some(10));
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("POST /proxy/emby/Users/AuthenticateByName"));
        assert!(requests[0].contains("x-emby-authorization: MediaBrowser"));
        assert!(requests[1].starts_with("GET /proxy/emby/Sessions"));
        assert!(requests[1].contains("x-emby-token: emby-fixture-token"));
        assert!(!requests[1].contains("fixture-pass"));
        assert!(Jellyfin::sign_in_emby(http_client(), "http://public.example.test").is_err());
    }

    #[tokio::test]
    async fn quick_connect_supports_old_servers_and_keeps_the_signed_in_user() {
        let (base, server) = serve(&[
            ("405 Method Not Allowed", "{}"),
            ("200 OK", r#"{"Code":"123456","Secret":"fixture-secret"}"#),
            ("200 OK", r#"{"Authenticated":true}"#),
            (
                "200 OK",
                r#"{"AccessToken":"fixture-access","User":{"Id":"viewer"}}"#,
            ),
            (
                "200 OK",
                r#"[
              {"UserId":"other","NowPlayingItem":{"Name":"Ignore"}},
              {"UserId":"viewer","NowPlayingItem":{"Type":"Movie","Name":"Film","Id":"a0","RunTimeTicks":900000000,
                "ProviderIds":{"Tmdb":"23","Imdb":"tt0000023"}},"PlayState":{"IsPaused":false,"PositionTicks":100000000}}
            ]"#,
            ),
        ]);
        let client = Jellyfin::sign_in(http_client(), base.as_str()).unwrap();
        let challenge = client.initiate().await.unwrap();
        assert_eq!(challenge.code, "123456");
        assert!(client.check(&challenge).await.unwrap());
        let credential = client.authenticate_quick(&challenge).await.unwrap();
        let playback = Jellyfin::new(http_client(), credential)
            .watching()
            .await
            .unwrap()
            .unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("POST /proxy/QuickConnect/Initiate HTTP"));
        assert!(requests[1].starts_with("GET /proxy/QuickConnect/Initiate HTTP"));
        assert!(requests[4].contains("Token=\"fixture-access\""));
        assert_eq!(playback.title, "Film");
        assert_eq!(playback.end - playback.start, 90);
        assert_eq!(playback.link.fragment(), Some("/details?id=a0"));
    }
    #[tokio::test]
    async fn movie_ids_follow_the_requested_item_and_back_off_failed_details() {
        let movie = |imdb: &str| {
            json!([{
                "UserId":"viewer","NowPlayingItem":{"Id":"a0","Name":"Film","Type":"Movie",
                "RunTimeTicks":900000000,"ProviderIds":{"Imdb":imdb}},
                "PlayState":{"IsPaused":false,"PositionTicks":100000000}
            }])
            .to_string()
        };
        let (base, worker) = serve(&[
            (
                "200 OK",
                r#"{"AccessToken":"fixture","User":{"Id":"viewer"}}"#,
            ),
            ("200 OK", &movie("tt1234567")),
            (
                "200 OK",
                r#"{"Items":[{"Id":"a1","ProviderIds":{"Tmdb":"999"}},{"Id":"a0","ProviderIds":{"Tmdb":"42"}}]}"#,
            ),
            ("200 OK", &movie("tt7654321")),
            ("503 Service Unavailable", "{}"),
            ("200 OK", &movie("tt7654321")),
            ("200 OK", &movie("tt7654321")),
            (
                "200 OK",
                r#"{"Items":[{"Id":"a0","ProviderIds":{"Tmdb":"53"}}]}"#,
            ),
        ]);
        let login = Jellyfin::sign_in(http_client(), base.as_str()).unwrap();
        let credentials = login
            .authenticate_password("viewer", "fixture")
            .await
            .unwrap();
        let mut client = Jellyfin::new(http_client(), credentials);
        assert_eq!(client.watching().await.unwrap().unwrap().tmdb, Some(42));
        for _ in 0..2 {
            let item = client.watching().await.unwrap().unwrap();
            assert_eq!(item.imdb.as_deref(), Some("tt7654321"));
            assert_eq!(item.tmdb, None);
        }
        client.ids.0.get_mut("a0").unwrap().1 = Instant::now();
        assert_eq!(client.watching().await.unwrap().unwrap().tmdb, Some(53));
        let requests = worker.join().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|r| r.starts_with("GET /proxy/Items?ids=a0&"))
                .count(),
            3
        );
    }

    #[tokio::test]
    async fn jellyfin_password_episode_pause_seek_resume_and_stop() {
        let episode = |position: i64, paused: bool| {
            json!([{
                "UserId":"viewer", "DeviceId":"living-room", "DeviceName":"Living Room",
                "NowPlayingItem":{"Id":"abcd","Type":"Episode","Name":"Episode",
                    "SeriesId":"a0","SeriesName":"Series","ParentIndexNumber":2,
                    "IndexNumber":3,"RunTimeTicks":900000000,
                    "ProviderIds":{"Imdb":"tt0000001","Tmdb":"999"}},
                "PlayState":{"IsPaused":paused,"PositionTicks":position}
            }])
            .to_string()
        };
        let playing = episode(100000000, false);
        let paused = episode(200000000, true);
        let sought = episode(600000000, false);
        let (base, server) = serve(&[
            (
                "200 OK",
                r#"{"AccessToken":"fixture-access","User":{"Id":"viewer"}}"#,
            ),
            ("200 OK", &playing),
            (
                "200 OK",
                r#"{"Items":[{"Id":"a0","ProviderIds":{"Imdb":"tt1234567","Tmdb":"42"}}]}"#,
            ),
            ("200 OK", &paused),
            ("200 OK", &sought),
            (
                "200 OK",
                r#"[{"UserId":"viewer","DeviceId":"living-room","NowPlayingItem":null}]"#,
            ),
        ]);
        let sign_in = Jellyfin::sign_in(http_client(), base.as_str()).unwrap();
        let credentials = sign_in
            .authenticate_password("viewer", "fixture-password")
            .await
            .unwrap();
        let mut client = Jellyfin::new(http_client(), credentials);
        let playback = client.watching().await.unwrap().unwrap();
        assert_eq!(playback.source, Source::Jellyfin);
        assert_eq!(playback.title, "Series");
        assert_eq!(playback.imdb.as_deref(), Some("tt1234567"));
        assert_eq!(playback.tmdb, Some(42));
        assert_eq!(
            playback.content,
            Content::Episode {
                season: 2,
                number: 3,
                title: Some("Episode".into())
            }
        );
        assert_eq!(playback.end - playback.start, 90);
        assert!(playback.paused_at.is_none());
        assert_eq!(
            client
                .watching_filtered(Some("living-room"))
                .await
                .unwrap()
                .unwrap()
                .paused_at,
            Some(20)
        );
        let playback = client.watching().await.unwrap().unwrap();
        assert!(playback.paused_at.is_none());
        assert!((now() - playback.start - 60).abs() <= 1);
        assert!(client.watching().await.unwrap().is_none());
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("POST /proxy/Users/AuthenticateByName"));
        assert!(requests[1].contains("Token=\"fixture-access\""));
        assert!(requests[2].starts_with("GET /proxy/Items?ids=a0&fields=ProviderIds"));
        assert!(
            requests[1..]
                .iter()
                .all(|request| !request.contains("fixture-password"))
        );
    }

    #[tokio::test]
    async fn quick_connect_distinguishes_interrupted_and_invalid_approval_replies() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for body in [
                // Missing final chunk, then complete but malformed JSON.
                "1\r\n{\r\n",
                "1\r\n{\r\n0\r\n\r\n",
                "16\r\n{\"Authenticated\":true}\r\n0\r\n\r\n",
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                while stream.read_line(&mut line).await.unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{body}"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let client = Jellyfin::sign_in(http_client(), &url).unwrap();
        let challenge = Challenge {
            code: "123456".into(),
            secret: "fixture".into(),
        };
        assert!(matches!(
            client.check(&challenge).await,
            Err(Failure::Network("Jellyfin"))
        ));
        assert!(matches!(
            client.check(&challenge).await,
            Err(Failure::Response("Jellyfin"))
        ));
        assert!(client.check(&challenge).await.unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn jellyfin_quick_connect_waits_then_reports_expired_code() {
        let (base, server) = serve(&[
            ("200 OK", r#"{"Code":"123456","Secret":"fixture-secret"}"#),
            ("200 OK", r#"{"Authenticated":false}"#),
            ("410 Gone", "{}"),
        ]);
        let client = Jellyfin::sign_in(http_client(), base.as_str()).unwrap();
        let challenge = client.initiate().await.unwrap();
        assert!(!client.check(&challenge).await.unwrap());
        assert!(matches!(
            client.check(&challenge).await,
            Err(Failure::ExpiredQuickConnect)
        ));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn jellyfin_distinguishes_unavailable_and_unauthorized_from_idle() {
        let (base, server) = serve(&[
            (
                "200 OK",
                r#"{"AccessToken":"fixture-access","User":{"Id":"viewer"}}"#,
            ),
            ("503 Service Unavailable", "{}"),
            ("401 Unauthorized", "{}"),
            ("200 OK", "[]"),
        ]);
        let sign_in = Jellyfin::sign_in(http_client(), base.as_str()).unwrap();
        let credentials = sign_in
            .authenticate_password("viewer", "fixture-password")
            .await
            .unwrap();
        let mut client = Jellyfin::new(http_client(), credentials);
        assert!(matches!(
            client.watching().await,
            Err(Failure::Http {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            })
        ));
        assert!(matches!(
            client.watching().await,
            Err(Failure::Unauthorized(_))
        ));
        assert!(client.watching().await.unwrap().is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn playback_device_filter_uses_stable_id_and_never_offers_other_users_devices() {
        let sessions = r#"[
          {"UserId":"viewer","DeviceId":"tv","DeviceName":"TV","NowPlayingItem":{"Name":"Paused on TV","Type":"Movie","RunTimeTicks":900000000},"PlayState":{"IsPaused":true,"PositionTicks":100000000}},
          {"UserId":"viewer","DeviceId":"laptop","DeviceName":"Laptop","NowPlayingItem":{"Name":"Playing on Laptop","Type":"Movie","RunTimeTicks":900000000},"PlayState":{"IsPaused":false,"PositionTicks":100000000}},
          {"UserId":"other","DeviceId":"other","DeviceName":"Private device","NowPlayingItem":{"Name":"Private","Type":"Movie","RunTimeTicks":900000000},"PlayState":{"IsPaused":false,"PositionTicks":100000000}}
        ]"#;
        let (base, worker) = serve(&[
            ("200 OK", sessions),
            ("200 OK", sessions),
            ("200 OK", sessions),
        ]);
        let credential = Credentials {
            server: base,
            device_id: "fixture-client".into(),
            access_token: "fixture-token".into(),
            user_id: "viewer".into(),
            server_id: None,
        };
        let mut client = Jellyfin::new(http_client(), credential);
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
    fn websocket_fingerprint_only_tracks_authenticated_users_state_and_title_id() {
        let sessions = json!({"MessageType":"Sessions","Data":[
            {"UserId":"viewer","DeviceId":"device","NowPlayingItem":{"Id":"title","Name":"Never export this"},"PlayState":{"IsPaused":false,"PositionTicks":100}},
            {"UserId":"other","DeviceId":"private","NowPlayingItem":{"Id":"other-title"},"PlayState":{"IsPaused":true}}
        ]});
        let before = session_fingerprint(&sessions, "viewer").unwrap();
        assert_eq!(before, vec![("device".into(), "title".into(), false)]);
        let mut progress = sessions.clone();
        progress["Data"][0]["PlayState"]["PositionTicks"] = json!(200);
        assert_eq!(
            session_fingerprint(&progress, "viewer"),
            Some(before.clone())
        );
        progress["Data"][0]["PlayState"]["IsPaused"] = json!(true);
        assert_ne!(session_fingerprint(&progress, "viewer"), Some(before));
        progress["Data"][0]["NowPlayingItem"] = Value::Null;
        assert_eq!(session_fingerprint(&progress, "viewer"), Some(Vec::new()));
        assert!(session_fingerprint(&json!({"MessageType":"KeepAlive"}), "viewer").is_none());
    }
}
