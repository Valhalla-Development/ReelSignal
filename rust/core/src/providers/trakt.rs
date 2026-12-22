use super::{Failure, append, decode, status_error};
use crate::{Content, Playback, Source, now};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::DateTime;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use url::Url;
use uuid::Uuid;

const NAME: &str = "Trakt";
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
            return Err(Failure::Input(
                "Trakt sign-in expired. Start again in Settings.",
            ));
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
        {
            return Err(invalid);
        }
        let mut code = pairs.iter().filter(|(key, _)| key == "code");
        match (code.next(), code.next()) {
            (Some((_, value)), None) if !value.is_empty() => Ok(value.to_string()),
            _ => Err(invalid),
        }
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
    pub fn new(http: Client, client_id: String) -> Self {
        Self {
            http,
            client_id,
            auth: Url::parse("https://auth.trakt.tv").unwrap(),
            api: Url::parse("https://api.trakt.tv").unwrap(),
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
            .http
            .post(append(&self.auth, &["oauth", "token"]))
            .timeout(Duration::from_secs(15))
            .json(&parameters)
            .send()
            .await
            .map_err(|_| Failure::Network(NAME))?;
        if !response.status().is_success() {
            let fallback = status_error(&response, NAME);
            if response.status() == StatusCode::UNAUTHORIZED
                || response
                    .json::<Value>()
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
                }) if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT => {}
                result => return result,
            }
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        self.watch_once(token).await
    }

    async fn watch_once(&self, token: &Token) -> Result<Option<Playback>, Failure> {
        let response = self
            .http
            .get(append(&self.api, &["users", "me", "watching"]))
            .query(&[("extended", "full")])
            .timeout(Duration::from_secs(10))
            .bearer_auth(&token.access_token)
            .header("trakt-api-version", "2")
            .header("trakt-api-key", &self.client_id)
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
            valid.replace("://trakt", "://elsewhere"),
            valid.replace(&flow.state, "wrong"),
        ] {
            assert!(flow.callback_code(&Url::parse(&invalid).unwrap()).is_err());
        }
    }

    #[tokio::test]
    async fn watching_retries_transient_errors_and_uses_episode_runtime() {
        let (base, server) = serve(&[
            ("503 Service Unavailable", "{}"),
            (
                "200 OK",
                r#"{"started_at":"2099-01-01T00:00:00Z","expires_at":"2099-01-01T00:30:00.001Z",
             "show":{"title":"Show","runtime":60,"year":2016,"ids":{"slug":"show","tmdb":100}},
             "episode":{"title":"Episode","season":2,"number":3,"runtime":45}}"#,
            ),
        ]);
        let mut trakt = Trakt::new(http_client(), "fixture-client".into());
        trakt.api = base;
        let token = Token {
            access_token: "fixture-token".into(),
            refresh_token: "fixture-refresh".into(),
            created_at: 0.0,
            expires_in: 0.0,
        };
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
