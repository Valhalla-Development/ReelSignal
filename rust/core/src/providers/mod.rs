pub mod discovery;
pub mod jellyfin;
pub mod kodi;
pub mod plex;
pub mod trakt;

use reqwest::{Client, Response, StatusCode};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub enum Failure {
    #[error("{0}")]
    Input(&'static str),
    #[error("{0} did not authorize access. Check the connection in Settings.")]
    Unauthorized(&'static str),
    #[error("Trakt authorization expired. Sign in again.")]
    ExpiredTrakt,
    #[error("The Jellyfin Quick Connect code expired. Start again to get a new one.")]
    ExpiredQuickConnect,
    #[error("{provider} returned HTTP {status}.")]
    Http {
        provider: &'static str,
        status: StatusCode,
        retry_after: Option<Duration>,
    },
    #[error("Could not reach {0}.")]
    Network(&'static str),
    #[error("{0} did not return a valid response.")]
    Response(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlaybackDevice {
    pub id: String,
    pub name: String,
}

pub(crate) fn remember_device(
    devices: &mut Vec<PlaybackDevice>,
    id: Option<&str>,
    name: Option<&str>,
) {
    let Some(id) =
        id.filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
    else {
        return;
    };
    let name = name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("Playback device")
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect::<String>();
    devices.retain(|device| device.id != id);
    devices.push(PlaybackDevice {
        id: id.to_owned(),
        name,
    });
    if devices.len() > 32 {
        devices.remove(0);
    }
}

fn client_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(concat!("ReelSignal/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
}

pub fn http_client() -> Client {
    client_builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("Rustls HTTP client configuration")
}

fn media_builder(server: &Url) -> reqwest::ClientBuilder {
    // Cleartext credentials are allowed only on a direct local connection.
    // A system or environment proxy could otherwise receive them off-LAN.
    if server.scheme() == "http" {
        client_builder().no_proxy()
    } else {
        client_builder()
    }
}

fn media_client(http: Client, server: &Url) -> Client {
    if server.scheme() == "https" {
        return http;
    }
    media_builder(server)
        .timeout(Duration::from_secs(5))
        .build()
        .expect("Local media HTTP client configuration")
}

#[tokio::test]
async fn local_media_logins_and_polls_bypass_http_proxies() {
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let http = Client::builder()
        .proxy(reqwest::Proxy::http(format!("http://{}", proxy.local_addr().unwrap())).unwrap())
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let login = r#"{"AccessToken":"fixture","User":{"Id":"user"}}"#;
    let (url, worker) = fixture::serve(&[
        ("200 OK", r#"{"MediaContainer":{}}"#),
        ("200 OK", login),
        ("200 OK", "[]"),
        ("200 OK", login),
        ("200 OK", "[]"),
        ("200 OK", r#"{"id":1,"result":[]}"#),
    ]);
    let plex = plex::Credentials::new(url.as_str(), "fixture", "user").unwrap();
    plex::Plex::new(http.clone(), plex)
        .verify_connection()
        .await
        .unwrap();
    for emby in [false, true] {
        let login = if emby {
            jellyfin::Jellyfin::sign_in_emby
        } else {
            jellyfin::Jellyfin::sign_in
        };
        let open = if emby {
            jellyfin::Jellyfin::new_emby
        } else {
            jellyfin::Jellyfin::new
        };
        let credentials = login(http.clone(), url.as_str())
            .unwrap()
            .authenticate_password("user", "fixture")
            .await
            .unwrap();
        open(http.clone(), credentials).watching().await.unwrap();
    }
    let kodi = kodi::Credentials::new(url.as_str(), "user".into(), "fixture".into()).unwrap();
    kodi::Kodi::new(http, kodi).watching().await.unwrap();
    assert_eq!(worker.join().unwrap().len(), 6);
    assert_eq!(
        proxy.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn server_url(value: &str) -> Option<Url> {
    let url = Url::parse(value.trim()).ok()?;
    valid_server(&url).then_some(url)
}

fn valid_server(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

// Credentials sent over HTTP must stay on explicit private or loopback
// addresses. A hostname may resolve outside the LAN or change between lookups.
pub(crate) fn credentialed_server(url: &Url) -> bool {
    valid_server(url)
        && (url.scheme() == "https"
            || matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_private() || ip.is_loopback())
            || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_unique_local() || ip.is_loopback()))
}

const SECURE_SERVER_REQUIRED: &str = "Use HTTPS or the server’s private IP address.";

#[test]
fn credentialed_servers_allow_private_literals_and_https_only() {
    for address in [
        "https://server.example.test:443/proxy",
        "http://192.168.50.10:8096",
        "http://10.0.0.1",
        "http://127.0.0.1",
        "http://[::1]",
        "http://[fd00::1]",
    ] {
        assert!(
            credentialed_server(&Url::parse(address).unwrap()),
            "{address}"
        );
    }
    for address in [
        "http://public.example.test",
        "http://8.8.8.8",
        "http://[2606:4700::1111]",
        "http://server.local",
        "https://user:password@example.test",
        "https://server.example.test?token=value",
        "ftp://192.168.1.10",
    ] {
        assert!(
            !credentialed_server(&Url::parse(address).unwrap()),
            "{address}"
        );
    }
}

pub(crate) fn append(url: &Url, segments: &[&str]) -> Url {
    let mut url = url.clone();
    url.path_segments_mut()
        .expect("validated HTTP URL")
        .pop_if_empty()
        .extend(segments);
    url
}

pub(crate) async fn decode<T: DeserializeOwned>(
    response: Response,
    provider: &'static str,
) -> Result<T, Failure> {
    // Allow large multi-user session lists while bounding each server reply.
    decode_limited(response, provider, 8 * 1024 * 1024).await
}

pub(crate) async fn decode_limited<T: DeserializeOwned>(
    mut response: Response,
    provider: &'static str,
    limit: usize,
) -> Result<T, Failure> {
    // Count the actual bytes so chunked replies have the same limit. A broken
    // stream is retryable during approval, unlike an invalid complete document.
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Failure::Network(provider))?
    {
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(Failure::Response(provider));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| Failure::Response(provider))
}

#[tokio::test]
async fn provider_json_limits_include_trailing_bytes() {
    use tokio_tungstenite::tungstenite::http;
    let response = |body: &'static str| Response::from(http::Response::new(body));
    assert_eq!(
        decode_limited::<u8>(response("12"), "Fixture", 2)
            .await
            .unwrap(),
        12
    );
    assert!(matches!(
        decode_limited::<u8>(response("12 "), "Fixture", 2).await,
        Err(Failure::Response("Fixture"))
    ));
}

pub(crate) fn status_error(response: &Response, provider: &'static str) -> Failure {
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Failure::Unauthorized(provider);
    }
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| parse_retry_after(value, std::time::SystemTime::now().into()));
    Failure::Http {
        provider,
        status,
        retry_after,
    }
}

pub(crate) fn parse_retry_after(
    value: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&chrono::Utc);
    Some((date - now).to_std().unwrap_or_default())
}

#[cfg(test)]
#[test]
fn retry_after_accepts_http_dates_and_multihour_deltas() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-22T14:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        parse_retry_after("9000", now),
        Some(Duration::from_secs(9000))
    );
    assert_eq!(
        parse_retry_after("Tue, 22 Dec 2026 16:00:00 GMT", now),
        Some(Duration::from_secs(7200))
    );
    assert_eq!(
        parse_retry_after("Tue, 22 Dec 2026 13:00:00 GMT", now),
        Some(Duration::ZERO)
    );
    assert!(parse_retry_after("invalid", now).is_none());
}

pub(crate) fn cache_put<K: Eq + Hash + Clone, V, Deadline: Ord + Copy>(
    cache: &mut HashMap<K, (V, Deadline)>,
    limit: usize,
    key: K,
    value: (V, Deadline),
) {
    // Each cache holds at most a few dozen titles. Reclaim the entry nearest
    // expiry on overflow, retaining unrelated playback and retry deadlines.
    if cache.len() >= limit
        && !cache.contains_key(&key)
        && let Some((oldest, _)) = cache.iter().min_by_key(|(_, (_, expiry))| *expiry)
    {
        let oldest = oldest.clone();
        cache.remove(&oldest);
    }
    cache.insert(key, value);
}

#[test]
fn a_full_title_cache_replaces_only_the_closest_expiry() {
    for limit in [32, 64] {
        let mut cache = HashMap::new();
        for i in 0..limit {
            cache_put(&mut cache, limit, i, ("original", i));
        }
        cache_put(&mut cache, limit, 0, ("renewed", limit));
        assert_eq!(cache.len(), limit);
        cache_put(&mut cache, limit, limit, ("new", limit));
        assert_eq!(cache.len(), limit);
        assert_eq!(cache[&0].0, "renewed");
        assert!(!cache.contains_key(&1));
        assert_eq!(cache[&limit].0, "new");
    }
}

// Retain just the catalogue IDs used for playback, even when a media server
// includes many other providers in every session and library reply.
#[derive(Clone, Default)]
struct MediaIds {
    imdb: Option<String>,
    tmdb: Option<i64>,
}

impl MediaIds {
    fn new(imdb: Option<&str>, tmdb: Option<&str>) -> Self {
        Self {
            imdb: imdb
                .filter(|id| crate::valid_imdb_id(id))
                .map(str::to_owned),
            tmdb: tmdb.and_then(|id| id.parse().ok()).filter(|id| *id > 0),
        }
    }

    fn agrees_with(&self, other: &Self) -> bool {
        self.imdb
            .as_ref()
            .zip(other.imdb.as_ref())
            .is_none_or(|(a, b)| a == b)
            && self.tmdb.zip(other.tmdb).is_none_or(|(a, b)| a == b)
    }
}

#[derive(Clone, Default)]
struct MediaIdCache(HashMap<String, (MediaIds, Instant)>);

impl MediaIdCache {
    fn get(&mut self, key: &str, inline: &MediaIds) -> Option<MediaIds> {
        // A library rematch can change the IDs without changing the local key.
        if let Some((saved, expires)) = self.0.get(key)
            && *expires > Instant::now()
            && inline
                .imdb
                .as_ref()
                .is_none_or(|id| saved.imdb.as_ref() == Some(id))
            && inline.tmdb.is_none_or(|id| saved.tmdb == Some(id))
        {
            return Some(saved.clone());
        }
        if inline.imdb.is_some() && inline.tmdb.is_some() {
            return Some(self.store(key, inline.clone(), Ok(MediaIds::default())));
        }
        None
    }

    fn store(
        &mut self,
        key: &str,
        mut ids: MediaIds,
        detail: Result<MediaIds, Failure>,
    ) -> MediaIds {
        // Retry temporary failures soon without delaying every playback poll.
        let ttl = match detail {
            Ok(extra) if ids.agrees_with(&extra) => {
                ids.imdb = ids.imdb.or(extra.imdb);
                ids.tmdb = ids.tmdb.or(extra.tmdb);
                if ids.imdb.is_none() && ids.tmdb.is_none() {
                    Duration::from_secs(60)
                } else {
                    Duration::from_secs(6 * 60 * 60)
                }
            }
            Err(Failure::Http {
                retry_after: Some(delay),
                ..
            }) => delay.clamp(Duration::from_secs(15), Duration::from_secs(3600)),
            _ => Duration::from_secs(15),
        };
        cache_put(
            &mut self.0,
            64,
            key.to_owned(),
            (ids.clone(), Instant::now() + ttl),
        );
        ids
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };
    use url::Url;

    pub fn serve(responses: &[(&str, &str)]) -> (Url, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/proxy", listener.local_addr().unwrap())).unwrap();
        let responses: Vec<_> = responses
            .iter()
            .map(|(status, body)| (status.to_string(), body.to_string()))
            .collect();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    request.push_str(&line);
                }
                requests.push(request);
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        (url, server)
    }
}
