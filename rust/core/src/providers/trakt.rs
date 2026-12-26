use super::{Failure, append, decode, status_error};
use crate::{Content, Playback, Source, now};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::DateTime;
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use url::Url;
use uuid::Uuid;

const NAME: &str = "Trakt";
pub(crate) const SIGN_IN_EXPIRED: &str = "Trakt sign-in expired. Start again in Settings.";
pub const DEFAULT_CLIENT_ID: &str = "bA5xVz5LdeMpZRpf01CNsjrXVyhMb-g8XaccMss2Zqw";
pub const REDIRECT: &str = "reelsignal://trakt";

pub fn client_id(value: &str) -> &str {
    let value = value.trim();
    if value.is_empty() {
        DEFAULT_CLIENT_ID
    } else {
        value
    }
}

pub fn account(id: &str) -> String {
    format!("Trakt OAuth: {id}")
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Token {
    access_token: String,
    refresh_token: String,
    expires_in: f64,
    created_at: f64,
}

impl Token {
    pub fn expires_soon(&self) -> bool {
        self.created_at + self.expires_in < now() as f64 + 60.0
    }
}

pub struct SignIn {
    pub client_id: String,
    state: String,
    verifier: String,
    deadline: Instant,
}

impl SignIn {
    pub fn new(value: &str) -> Self {
        Self {
            client_id: client_id(value).to_owned(),
            state: Uuid::new_v4().to_string(),
            verifier: format!("{}{}", Uuid::new_v4(), Uuid::new_v4()),
            deadline: Instant::now() + Duration::from_secs(600),
        }
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn url(&self) -> Url {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        let mut url = Url::parse("https://auth.trakt.tv/oauth/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", &self.client_id),
            ("redirect_uri", REDIRECT),
            ("state", &self.state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        url
    }

    pub fn callback_code(&self, callback: &Url) -> Result<String, Failure> {
        let invalid = Failure::Input("Trakt did not return a valid sign-in response.");
        if self.deadline <= Instant::now() {
            return Err(Failure::Input(SIGN_IN_EXPIRED));
        }
        if callback.scheme() != "reelsignal"
            || callback.host_str() != Some("trakt")
            || !callback.username().is_empty()
            || callback.password().is_some()
            || callback.port().is_some()
            || !matches!(callback.path(), "" | "/")
            || callback.fragment().is_some()
        {
            return Err(invalid);
        }
        let pairs: Vec<_> = callback.query_pairs().collect();
        let mut state = pairs.iter().filter(|(key, _)| key == "state");
        if state.next().map(|(_, value)| value.as_ref()) != Some(self.state.as_str())
            || state.next().is_some()
            || pairs.iter().any(|(key, _)| key == "error")
        {
            return Err(invalid);
        }
        let mut code = pairs.iter().filter(|(key, _)| key == "code");
        match (code.next(), code.next()) {
            (Some((_, value)), None) if (1..=4096).contains(&value.len()) => Ok(value.to_string()),
            _ => Err(invalid),
        }
    }
}

/// Only the user-facing activation data crosses into the webview. The device
/// code used to obtain OAuth tokens remains in the Rust task.
#[derive(Clone, Debug, Serialize)]
pub struct DevicePrompt {
    pub user_code: String,
    pub verification_url: String,
    pub qr_size: usize,
    pub qr_modules: Vec<bool>,
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_url: String,
    expires_in: u64,
    interval: u64,
}

pub struct DeviceGrant {
    device_code: String,
    pub prompt: DevicePrompt,
    deadline: Instant,
    interval: Duration,
}

impl DeviceGrant {
    fn from_response(response: DeviceCodeResponse) -> Result<Self, Failure> {
        let url = Url::parse(&response.verification_url).map_err(|_| Failure::Response(NAME))?;
        if url.scheme() != "https"
            || !matches!(
                url.host_str(),
                Some("auth.trakt.tv" | "trakt.tv" | "app.trakt.tv")
            )
            || !matches!(url.path(), "/activate" | "/activate/")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || response.device_code.is_empty()
            || response.device_code.len() > 512
            || !(4..=16).contains(&response.user_code.len())
            || !response
                .user_code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !(1..=1800).contains(&response.expires_in)
            || !(1..=300).contains(&response.interval)
        {
            return Err(Failure::Response(NAME));
        }
        let qr = qrcode::QrCode::new(url.as_str()).map_err(|_| Failure::Response(NAME))?;
        Ok(Self {
            device_code: response.device_code,
            prompt: DevicePrompt {
                user_code: response.user_code,
                verification_url: url.into(),
                qr_size: qr.width(),
                qr_modules: qr
                    .to_colors()
                    .into_iter()
                    .map(|color| color == qrcode::Color::Dark)
                    .collect(),
            },
            deadline: Instant::now() + Duration::from_secs(response.expires_in),
            interval: Duration::from_secs(response.interval),
        })
    }
}

#[derive(Deserialize)]
struct Watching {
    started_at: String,
    expires_at: String,
    movie: Option<Title>,
    show: Option<Title>,
    episode: Option<Episode>,
}

#[derive(Deserialize)]
struct Title {
    title: String,
    year: Option<i64>,
    runtime: Option<i64>,
    ids: Ids,
}

#[derive(Deserialize)]
struct Ids {
    trakt: Option<i64>,
    slug: Option<String>,
    imdb: Option<String>,
    tmdb: Option<i64>,
}

#[derive(Deserialize)]
struct Episode {
    title: Option<String>,
    season: i64,
    number: i64,
    runtime: Option<i64>,
}

pub struct Trakt {
    http: Client,
    client_id: String,
    auth: Url,
    api: Url,
}

impl Trakt {
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn fixture(auth: Url, api: Url) -> Self {
        Self {
            http: Client::builder().no_proxy().build().unwrap(),
            client_id: "fixture".into(),
            auth,
            api,
        }
    }

    pub fn new(http: Client, client_id: String) -> Self {
        Self {
            http,
            client_id,
            auth: Url::parse("https://auth.trakt.tv").unwrap(),
            api: Url::parse("https://api.trakt.tv").unwrap(),
        }
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.http
            .request(method, url)
            .header("Content-Type", "application/json")
            .header("trakt-api-version", "2")
            .header("trakt-api-key", &self.client_id)
    }

    pub async fn device_code(&self) -> Result<DeviceGrant, Failure> {
        let response = self
            .request(
                Method::POST,
                append(&self.auth, &["oauth", "device", "code"]),
            )
            .json(&json!({"client_id": self.client_id}))
            .send()
            .await
            .map_err(|_| Failure::Network(NAME))?;
        if !response.status().is_success() {
            return Err(status_error(&response, NAME));
        }
        DeviceGrant::from_response(decode(response, NAME).await?)
    }

    pub async fn poll_device(&self, mut grant: DeviceGrant) -> Result<Token, Failure> {
        let expired = || Failure::Input("Trakt sign-in expired. Start again in Settings.");
        loop {
            let next = Instant::now()
                .checked_add(grant.interval)
                .unwrap_or(grant.deadline)
                .min(grant.deadline);
            tokio::time::sleep_until(tokio::time::Instant::from_std(next)).await;
            let remaining = grant.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(expired());
            }
            let response = self
                .request(
                    Method::POST,
                    append(&self.auth, &["oauth", "device", "token"]),
                )
                .timeout(remaining.min(Duration::from_secs(5)))
                .json(&json!({"code": grant.device_code, "client_id": self.client_id}))
                .send()
                .await;
            let Ok(response) = response else {
                continue;
            };
            if Instant::now() >= grant.deadline {
                return Err(expired());
            }
            match response.status().as_u16() {
                200 => {
                    let token: Token = decode(response, NAME).await?;
                    if token.access_token.is_empty()
                        || token.refresh_token.is_empty()
                        || token.expires_in <= 0.0
                    {
                        return Err(Failure::Response(NAME));
                    }
                    return Ok(token);
                }
                400 => {} // Waiting for the user to approve the code.
                404 | 409 | 410 => return Err(expired()),
                418 => {
                    return Err(Failure::Input(
                        "Trakt sign-in was denied. Start again in Settings.",
                    ));
                }
                429 | 500..=599 => {
                    let retry = match status_error(&response, NAME) {
                        Failure::Http { retry_after, .. } => retry_after.unwrap_or_default(),
                        _ => Duration::ZERO,
                    };
                    if response.status() == StatusCode::TOO_MANY_REQUESTS {
                        grant.interval = grant.interval.saturating_add(Duration::from_secs(5));
                    }
                    grant.interval = grant
                        .interval
                        .max(retry)
                        .max(overload_delay(response.status()));
                }
                _ => return Err(status_error(&response, NAME)),
            }
        }
    }

    pub async fn sign_in(&self, flow: &SignIn, code: &str) -> Result<Token, Failure> {
        self.token(json!({
            "grant_type": "authorization_code", "code": code, "code_verifier": flow.verifier,
            "redirect_uri": REDIRECT,
        }))
        .await
    }

    pub async fn refresh(&self, token: &Token) -> Result<Token, Failure> {
        self.token(json!({"grant_type": "refresh_token", "refresh_token": token.refresh_token}))
            .await
    }

    async fn token(&self, mut parameters: Value) -> Result<Token, Failure> {
        parameters["client_id"] = json!(self.client_id);
        let response = self
            .request(Method::POST, append(&self.auth, &["oauth", "token"]))
            .timeout(Duration::from_secs(15))
            .json(&parameters)
            .send()
            .await
            .map_err(|_| Failure::Network(NAME))?;
        if !response.status().is_success() {
            let fallback = status_error(&response, NAME);
            // Only a rejected OAuth grant invalidates the saved refresh token.
            // An API client rejection or a proxy error can also produce a 401.
            if matches!(
                response.status(),
                StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED
            ) && decode::<Value>(response, NAME)
                .await
                .ok()
                .is_some_and(|body| body["error"] == "invalid_grant")
            {
                return Err(Failure::ExpiredTrakt);
            }
            return Err(fallback);
        }
        let token: Token = decode(response, NAME).await?;
        if token.access_token.is_empty()
            || token.refresh_token.is_empty()
            || token.expires_in <= 0.0
        {
            return Err(Failure::Response(NAME));
        }
        Ok(token)
    }

    pub async fn watching(&self, token: &Token) -> Result<Option<Playback>, Failure> {
        for delay in [250, 500] {
            match self.watch_once(token).await {
                Err(Failure::Network(_)) => {}
                Err(Failure::Http {
                    status,
                    retry_after: None,
                    ..
                }) if status == StatusCode::REQUEST_TIMEOUT
                    || (status.is_server_error() && overload_delay(status).is_zero()) => {}
                result => return result,
            }
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        self.watch_once(token).await
    }

    async fn watch_once(&self, token: &Token) -> Result<Option<Playback>, Failure> {
        let response = self
            .request(Method::GET, append(&self.api, &["users", "me", "watching"]))
            .query(&[("extended", "full")])
            .timeout(Duration::from_secs(10))
            .bearer_auth(&token.access_token)
            .send()
            .await
            .map_err(|_| Failure::Network(NAME))?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(None),
            StatusCode::UNAUTHORIZED => Err(Failure::ExpiredTrakt),
            StatusCode::OK => {
                let item: Watching = decode(response, NAME).await?;
                playback(item, now())
            }
            _ => Err(status_error(&response, NAME)),
        }
    }
}

// Trakt asks clients to wait 30 seconds for overloaded servers. Playback
// polling already has that minimum backoff in the engine.
fn overload_delay(status: StatusCode) -> Duration {
    if matches!(status.as_u16(), 502..=504) {
        Duration::from_secs(30)
    } else {
        Duration::ZERO
    }
}

fn playback(item: Watching, current: i64) -> Result<Option<Playback>, Failure> {
    let parse = |value| {
        DateTime::parse_from_rfc3339(value)
            .map(|date| date.timestamp())
            .map_err(|_| Failure::Response(NAME))
    };
    let (start, end) = (parse(&item.started_at)?, parse(&item.expires_at)?);
    if end <= start.max(current) {
        return Ok(None);
    }
    let (item, content, section, runtime) = if let Some(movie) = item.movie {
        let runtime = movie.runtime;
        (movie, Content::Movie, "movies", runtime)
    } else if let (Some(show), Some(episode)) = (item.show, item.episode) {
        let runtime = episode
            .runtime
            .filter(|minutes| *minutes > 0)
            .or(show.runtime);
        (
            show,
            Content::Episode {
                season: episode.season,
                number: episode.number,
                title: episode.title,
            },
            "shows",
            runtime,
        )
    } else {
        return Ok(None);
    };
    let mut link = Url::parse("https://trakt.tv").unwrap();
    if let Some(id) = item
        .ids
        .slug
        .or_else(|| item.ids.trakt.map(|id| id.to_string()))
    {
        link = append(&link, &[section, &id]);
        if let Content::Episode { season, number, .. } = &content {
            link = append(
                &link,
                &[
                    "seasons",
                    &season.to_string(),
                    "episodes",
                    &number.to_string(),
                ],
            );
        }
    }
    let start = runtime
        .filter(|minutes| *minutes > 0)
        .and_then(|minutes| minutes.checked_mul(60))
        .and_then(|seconds| end.checked_sub(seconds))
        .unwrap_or(start);
    Ok(Some(Playback {
        source: Source::Trakt,
        title: item.title,
        year: item.year,
        imdb: item.ids.imdb,
        tmdb: item.ids.tmdb,
        content,
        link,
        start,
        end,
        paused_at: None,
        item_id: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{fixture::serve, http_client};

    #[test]
    fn pkce_checks_state_and_rejects_duplicate_codes() {
        let flow = SignIn::new("");
        let url = flow.url();
        assert_eq!(url.host_str(), Some("auth.trakt.tv"));
        assert!(
            url.query_pairs()
                .any(|(key, value)| key == "redirect_uri" && value == "reelsignal://trakt")
        );
        assert_eq!(
            url.query_pairs()
                .find(|(key, _)| key == "code_challenge_method")
                .unwrap()
                .1,
            "S256"
        );
        let valid = format!("{REDIRECT}?state={}&code=fixture", flow.state);
        assert_eq!(
            flow.callback_code(&Url::parse(&valid).unwrap()).unwrap(),
            "fixture"
        );
        for invalid in [
            format!("{valid}&code=duplicate"),
            format!("{valid}&error=access_denied"),
            format!("{valid}&state={}", flow.state),
            format!("{valid}{}", "a".repeat(4096)),
            valid.replace("://trakt", "://elsewhere"),
            valid.replace(&flow.state, "wrong"),
        ] {
            assert!(flow.callback_code(&Url::parse(&invalid).unwrap()).is_err());
        }
    }

    #[test]
    fn device_prompt_does_not_expose_polling_code_or_untrusted_urls() {
        let response = |url: &str| DeviceCodeResponse {
            device_code: "private-device-fixture".into(),
            user_code: "ABCD1234".into(),
            verification_url: url.into(),
            expires_in: 600,
            interval: 5,
        };
        let grant = DeviceGrant::from_response(response("https://auth.trakt.tv/activate")).unwrap();
        let encoded = serde_json::to_string(&grant.prompt).unwrap();
        assert!(encoded.contains("ABCD1234"));
        assert!(!encoded.contains("private-device-fixture"));
        assert_eq!(grant.prompt.qr_modules.len(), grant.prompt.qr_size.pow(2));
        for invalid in [
            "https://bad.example/activate",
            "http://auth.trakt.tv/activate",
            "https://auth.trakt.tv/other",
            "https://auth.trakt.tv/activate?redirect=evil",
            "https://bad@auth.trakt.tv/activate",
        ] {
            assert!(DeviceGrant::from_response(response(invalid)).is_err());
        }
    }

    #[tokio::test]
    async fn device_code_polls_at_server_interval_and_returns_token_without_secret() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/proxy", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in [
                (
                    "200 OK",
                    r#"{"device_code":"private-device-fixture","user_code":"ABCD1234","verification_url":"https://auth.trakt.tv/activate","expires_in":8,"interval":1}"#,
                ),
                ("400 Bad Request", "{}"),
                (
                    "200 OK",
                    r#"{"access_token":"test-access","refresh_token":"test-refresh","created_at":1,"expires_in":600}"#,
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = value.trim().parse::<usize>().unwrap();
                    }
                }
                let mut payload = vec![0u8; len];
                reader.read_exact(&mut payload).unwrap();
                let payload: Value = serde_json::from_slice(&payload).unwrap();
                assert_eq!(payload["client_id"], "fixture-client");
                assert!(payload.get("client_secret").is_none());
                if request.contains("/device/token") {
                    assert_eq!(payload["code"], "private-device-fixture");
                }
                requests.push((request, Instant::now()));
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        let mut trakt = Trakt::new(http_client(), "fixture-client".into());
        trakt.auth = base;
        let grant = trakt.device_code().await.unwrap();
        assert_eq!(grant.prompt.user_code, "ABCD1234");
        let token = tokio::time::timeout(Duration::from_secs(6), trakt.poll_device(grant))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(token.access_token, "test-access");
        assert_eq!(token.refresh_token, "test-refresh");
        let requests = server.join().unwrap();
        assert!(requests[0].0.starts_with("POST /proxy/oauth/device/code "));
        assert!(requests[1].0.starts_with("POST /proxy/oauth/device/token "));
        assert!(requests[2].1.duration_since(requests[1].1) >= Duration::from_millis(950));
    }

    fn saved_token() -> Token {
        Token {
            access_token: "fixture-token".into(),
            refresh_token: "fixture-refresh".into(),
            created_at: 0.0,
            expires_in: 0.0,
        }
    }

    #[tokio::test]
    async fn refresh_distinguishes_rejected_grants_from_other_failures() {
        let (base, server) = serve(&[
            ("401 Unauthorized", r#"{"error":"invalid_client"}"#),
            ("503 Service Unavailable", r#"{"error":"invalid_grant"}"#),
            ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
            ("429 Too Many Requests\r\nRetry-After: 120", "{}"),
        ]);
        let mut trakt = Trakt::new(http_client(), "fixture-client".into());
        trakt.auth = base;
        let token = saved_token();
        assert!(matches!(
            trakt.refresh(&token).await,
            Err(Failure::Unauthorized(NAME))
        ));
        assert!(matches!(
            trakt.refresh(&token).await,
            Err(Failure::Http {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            })
        ));
        assert!(matches!(
            trakt.refresh(&token).await,
            Err(Failure::ExpiredTrakt)
        ));
        assert!(matches!(trakt.refresh(&token).await, Err(Failure::Http {
            status: StatusCode::TOO_MANY_REQUESTS, retry_after: Some(delay), ..
        }) if delay == Duration::from_secs(120)));
        assert!(server.join().unwrap().iter().all(|request| {
            request.starts_with("POST /proxy/oauth/token ")
                && request.contains("trakt-api-key: fixture-client")
                && request.contains("trakt-api-version: 2")
        }));
    }

    #[tokio::test]
    async fn watching_defers_overload_retries_to_the_scheduler() {
        let (base, server) = serve(&[
            ("503 Service Unavailable", "{}"),
            ("401 Unauthorized", "{}"),
            ("204 No Content", ""),
        ]);
        let mut trakt = Trakt::new(http_client(), "fixture-client".into());
        trakt.api = base;
        let token = saved_token();
        assert!(matches!(
            trakt.watching(&token).await,
            Err(Failure::Http {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            })
        ));
        assert!(matches!(
            trakt.watching(&token).await,
            Err(Failure::ExpiredTrakt)
        ));
        assert!(trakt.watching(&token).await.unwrap().is_none());
        assert!(
            server
                .join()
                .unwrap()
                .iter()
                .all(|request| request.contains("content-type: application/json"))
        );
    }

    #[tokio::test]
    async fn watching_retries_transient_errors_and_uses_episode_runtime() {
        let (base, server) = serve(&[
            ("408 Request Timeout", "{}"),
            (
                "200 OK",
                r#"{"started_at":"2099-01-01T00:00:00Z","expires_at":"2099-01-01T00:30:00.001Z",
             "show":{"title":"Show","runtime":60,"year":2016,"ids":{"slug":"show","tmdb":100}},
             "episode":{"title":"Episode","season":2,"number":3,"runtime":45}}"#,
            ),
        ]);
        let mut trakt = Trakt::new(http_client(), "fixture-client".into());
        trakt.api = base;
        let token = saved_token();
        let playing = trakt.watching(&token).await.unwrap().unwrap();
        let requests = server.join().unwrap();
        assert!(requests[1].contains("authorization: Bearer fixture-token"));
        assert!(requests[1].starts_with("GET /proxy/users/me/watching?extended=full HTTP"));
        assert_eq!(
            playing.link.as_str(),
            "https://trakt.tv/shows/show/seasons/2/episodes/3"
        );
        assert_eq!(playing.end - playing.start, 2700);
    }
}
