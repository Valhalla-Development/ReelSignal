//! Scoped Valhalla lookups send catalogue IDs, episode numbers and locale.
//! A personal TMDB override is transmitted only on an authenticated metadata request.
use crate::{
    Content, Metadata, Playback, Rating,
    providers::{decode_limited, parse_retry_after},
};
use reqwest::{Client, StatusCode, header::RETRY_AFTER};
use serde::Deserialize;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
#[cfg(any(test, feature = "movier-local"))]
use url::Url;

const CACHE: Duration = Duration::from_secs(21600);
const RETRY: Duration = Duration::from_secs(60);
const UNAVAILABLE: &str = "Metadata temporarily unavailable. Playback can continue.";
const ACCESS: &str = crate::gateway::OFF;
const NO_ART: &str = "TMDB has no artwork for this title.";

pub struct Details {
    pub metadata: Metadata,
    pub ttl: Duration,
    pub rating_log: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Lookup(Option<Arc<Session>>);
#[derive(Clone)]
struct Session {
    access: Arc<crate::gateway::Gateway>,
    language: String,
    cooldown: Arc<Mutex<Option<Instant>>>,
}

#[derive(Deserialize)]
struct Reply {
    status: String,
    data: Data,
    issues: Vec<Issue>,
    #[serde(rename = "retryAfterSeconds")]
    retry: Option<u64>,
}
#[derive(Deserialize)]
struct Issue {
    retryable: bool,
    provider: Option<String>,
    code: Option<String>,
    #[serde(rename = "retryAfterSeconds")]
    retry: Option<u64>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    imdb_id: Option<String>,
    tmdb_id: Option<i64>,
    title: Option<String>,
    year: Option<i64>,
    poster: Option<String>,
    still: Option<String>,
    episode_title: Option<String>,
    rating: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct Score {
    source: String,
    value: f64,
    votes: u64,
}

fn language(locale: &str) -> String {
    let mut parts = locale.split(['-', '_']);
    let code = parts.next().unwrap_or_default().to_ascii_lowercase();
    if !(2..=3).contains(&code.len()) || !code.bytes().all(|c| c.is_ascii_lowercase()) {
        return "en-US".into();
    }
    if let Some(region) = parts.find(|s| s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()))
    {
        format!("{code}-{}", region.to_ascii_uppercase())
    } else {
        code
    }
}

fn image(raw: String) -> Option<String> {
    let file = raw.strip_prefix("https://image.tmdb.org/t/p/w500/")?;
    (!matches!(file, "" | "." | "..")
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
    .then_some(raw)
}

impl Lookup {
    fn client() -> Option<Client> {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(9))
            .build()
            .ok()
    }
    #[cfg(not(feature = "movier-local"))]
    pub(crate) fn hosted(locale: &str) -> Self {
        Self(
            Self::client().map(|http| Self::session(crate::gateway::Gateway::hosted(http), locale)),
        )
    }
    fn session(access: Arc<crate::gateway::Gateway>, locale: &str) -> Arc<Session> {
        Arc::new(Session {
            access,
            language: language(locale),
            cooldown: Arc::default(),
        })
    }
    #[cfg(any(feature = "movier-local", test))]
    pub(crate) fn isolated(origin: &str, locale: &str) -> Self {
        let build = || {
            let url = Url::parse(origin).ok()?;
            if url.scheme() != "http"
                || url.host_str() != Some("127.0.0.1")
                || url.port().is_none_or(|port| port == 0)
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return None;
            }
            Some(Self::session(
                crate::gateway::Gateway::isolated(Self::client()?, url),
                locale,
            ))
        };
        Self(build())
    }
    pub(crate) fn access(&self) -> Option<&Arc<crate::gateway::Gateway>> {
        self.0.as_ref().map(|s| &s.access)
    }
    #[cfg(test)]
    pub(crate) fn connect(origin: &str, key: &str, locale: &str) -> Self {
        let mut lookup = Self::isolated(origin, locale);
        if let Some(keys) = lookup
            .0
            .as_mut()
            .map(|s| &mut Arc::get_mut(s).unwrap().access)
            && keys.prime(key)
        {
            return lookup;
        }
        Self(None)
    }
    pub(crate) fn localized(&self, selection: crate::storage::UiLanguage) -> Self {
        use crate::storage::UiLanguage;
        let code = match selection {
            UiLanguage::System => return self.clone(),
            UiLanguage::En => "en-US",
            UiLanguage::Fr => "fr-FR",
            UiLanguage::Es => "es-ES",
            UiLanguage::Vi => "vi-VN",
        };
        Self(self.0.as_ref().map(|session| {
            Arc::new(Session {
                language: code.to_owned(),
                ..session.as_ref().clone()
            })
        }))
    }

    pub(crate) fn configured(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) async fn get(&self, item: &Playback) -> Details {
        fn failed(message: &str, ttl: Duration) -> Details {
            Details {
                metadata: Metadata {
                    artwork_issue: Some(message.to_owned()),
                    ..Default::default()
                },
                ttl,
                rating_log: None,
            }
        }
        let Some(session) = &self.0 else {
            return failed(ACCESS, CACHE);
        };
        let imdb = item
            .valid_imdb()
            .filter(|id| id[2..].bytes().any(|b| b != b'0'));
        let tmdb = item.valid_tmdb().filter(|id| *id <= i32::MAX as i64);
        if imdb.is_none() && tmdb.is_none() {
            return failed(
                "The playback service did not provide a usable catalogue ID.",
                CACHE,
            );
        }
        let mut url = session.access.url();
        {
            let mut query = url.query_pairs_mut();
            match item.content {
                Content::Movie => {
                    query.append_pair("type", "movie");
                }
                Content::Episode { season, number, .. } => {
                    if !(0..=9999).contains(&season) || !(1..=99999).contains(&number) {
                        return failed("Invalid episode coordinates.", CACHE);
                    }
                    query
                        .append_pair("type", "episode")
                        .append_pair("season", &season.to_string())
                        .append_pair("episode", &number.to_string());
                }
            }
            if let Some(id) = imdb {
                query.append_pair("imdbId", id);
            }
            if let Some(id) = tmdb {
                query.append_pair("tmdbId", &id.to_string());
            }
            query.append_pair("language", &session.language);
        }
        // Source IP quotas span titles and personal overrides.
        if let Some(remaining) = session
            .cooldown
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .and_then(|deadline| deadline.checked_duration_since(Instant::now()))
        {
            return failed(UNAVAILABLE, remaining.max(Duration::from_secs(1)));
        }
        let (response, personal) = match session.access.fetch(url).await {
            Ok(result) => result,
            Err((reason, delay)) => return failed(reason, delay),
        };
        let status = response.status();
        let delay = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| parse_retry_after(s, SystemTime::now().into()))
            .unwrap_or_default();
        let reply = decode_limited::<Reply>(response, "Movier", 65536)
            .await
            .ok();
        let delay = reply
            .as_ref()
            .map(|r| {
                r.issues
                    .iter()
                    .filter_map(|i| i.retry)
                    .chain(r.retry)
                    .max()
                    .unwrap_or(0)
            })
            .map(Duration::from_secs)
            .unwrap_or_default()
            .max(delay);
        // Bound extreme untrusted deltas before adding them to a monotonic clock.
        let retry = RETRY.max(delay).min(Duration::from_secs(365 * 86400));
        if (status == StatusCode::TOO_MANY_REQUESTS
            || (status == StatusCode::SERVICE_UNAVAILABLE && !delay.is_zero()))
            && let Ok(mut deadline) = session.cooldown.lock()
        {
            let until = Instant::now() + retry;
            *deadline = Some(deadline.map_or(until, |old| old.max(until)));
        }
        let denied = reply.as_ref().is_some_and(|r| {
            r.issues.iter().any(|issue| {
                issue.provider.as_deref() == Some("tmdb")
                    && issue.code.as_deref() == Some("unauthorized")
            })
        });
        let rejected = if personal {
            "TMDB rejected your credential. Replace it or clear it in Settings."
        } else {
            "Bundled TMDB access is unavailable. Add your own credential in Settings."
        };
        let unconfigured = reply.as_ref().is_some_and(|r| {
            r.issues.iter().any(|i| {
                i.provider.as_deref() == Some("tmdb") && i.code.as_deref() == Some("unconfigured")
            })
        });
        let rejected = if unconfigured && !personal {
            "TMDB access is unavailable. You can add your own credential in Settings."
        } else {
            rejected
        };
        if (denied || unconfigured) && status != StatusCode::OK {
            return failed(rejected, retry);
        }
        match status {
            StatusCode::CONFLICT | StatusCode::BAD_REQUEST => {
                return failed(
                    "Metadata identifiers could not be verified.",
                    CACHE.max(retry),
                );
            }
            StatusCode::NOT_FOUND => return failed(UNAVAILABLE, CACHE.max(retry)),
            StatusCode::OK => {}
            _ => return failed(UNAVAILABLE, retry),
        }
        let Some(reply) = reply else {
            return failed(UNAVAILABLE, retry);
        };
        let data = reply.data;
        if !matches!(reply.status.as_str(), "ok" | "partial")
            || data.tmdb_id.is_some_and(|v| {
                !(1..=i32::MAX as i64).contains(&v) || tmdb.is_some_and(|id| id != v)
            })
            || data.imdb_id.as_deref().is_some_and(|v| {
                !crate::valid_imdb_id(v)
                    || v[2..].bytes().all(|c| c == b'0')
                    || imdb.is_some_and(|id| id != v)
            })
        {
            return failed(UNAVAILABLE, retry);
        }
        let movie = matches!(item.content, Content::Movie);
        let rating = data
            .rating
            .and_then(|raw| serde_json::from_value::<Score>(raw).ok())
            .filter(|r| {
                movie
                    && r.votes > 0
                    && r.value > 0.0
                    && (0.0..=10.0).contains(&r.value)
                    && matches!(r.source.as_str(), "imdb" | "tmdb")
            })
            .map(|r| Rating {
                value: r.value,
                tmdb: r.source == "tmdb",
                votes: Some(r.votes),
            });
        let label = |s: &String| !s.trim().is_empty() && !s.chars().any(char::is_control);
        let mut metadata = Metadata {
            title: data.title.filter(label),
            year: data.year.filter(|y| (1000..=9999).contains(y)),
            poster: data.poster.and_then(image),
            still: if movie {
                None
            } else {
                data.still.and_then(image)
            },
            episode_title: if movie {
                None
            } else {
                data.episode_title.filter(label)
            },
            rating,
            artwork_issue: None,
        };
        let transient = reply.issues.iter().any(|issue| issue.retryable)
            || !delay.is_zero()
            || (reply.status == "partial" && reply.issues.is_empty());
        if metadata.poster.is_none() && metadata.still.is_none() {
            metadata.artwork_issue = Some(if transient { UNAVAILABLE } else { NO_ART }.into())
        }
        if denied || unconfigured {
            metadata.artwork_issue = Some(rejected.into())
        }
        Details {
            metadata,
            ttl: if transient || reply.status == "partial" {
                retry
            } else {
                CACHE
            },
            rating_log: rating.map(|r| {
                if r.tmdb {
                    "Using TMDB rating"
                } else {
                    "Using IMDb rating"
                }
                .into()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PresenceVisibility, Source, providers::fixture::serve};

    fn sample() -> Playback {
        Playback {
            source: Source::Plex,
            title: "Private library filename".into(),
            year: Some(2014),
            imdb: Some("tt0816692".into()),
            tmdb: None,
            content: Content::Movie,
            link: Url::parse("https://private.invalid/library").unwrap(),
            start: 0,
            end: 12345,
            paused_at: None,
            item_id: Some("private device".into()),
        }
    }

    fn local(url: &Url) -> Lookup {
        Lookup::connect(
            &url.origin().ascii_serialization(),
            &format!("rsapp_{}", "a".repeat(43)),
            "fr_FR",
        )
    }

    #[tokio::test]
    #[ignore = "requires the archived API and disposable loopback database"]
    async fn local_movier_contract() {
        use crate::gateway::Change;
        let origin = std::env::var("REELSIGNAL_MOVIER_ORIGIN").unwrap();
        let key = std::env::var("REELSIGNAL_TEST_API_KEY").unwrap();
        let mut movie = sample();
        let invalid = Lookup::connect(&origin, &format!("rsapp_{}", "z".repeat(43)), "fr_FR");
        assert!(invalid.get(&movie).await.metadata.rating.is_none());
        assert_eq!(
            invalid.access().unwrap().view().issue,
            Some(crate::gateway::REJECTED)
        );
        let lookup = Lookup::connect(&origin, &key, "fr_FR");
        let access = lookup.access().unwrap();
        assert!(
            !serde_json::to_string(&access.view())
                .unwrap()
                .contains(&key)
        );
        let restored = access.restart().await;
        let lookup = Lookup(Some(Lookup::session(restored.clone(), "fr_FR")));
        let film = lookup.get(&movie).await.metadata;
        let rating = film.rating.expect("missing film rating");
        assert!(rating.votes.is_some_and(|v| v > 0) && !rating.tmdb);
        let mode = std::env::var("REELSIGNAL_CASE").unwrap();
        if mode == "imdb" || mode == "empty" {
            assert!(film.poster.is_none() && film.title.is_none());
            assert!(film.artwork_issue.is_some());
        } else {
            assert!(film.poster.is_some() && film.year == Some(2014) && film.title.is_some());
            let mut episode = sample();
            episode.content = Content::Episode {
                season: 1,
                number: 1,
                title: None,
            };
            episode.imdb = None;
            episode.tmdb = Some(1399);
            let ep = lookup.get(&episode).await.metadata;
            assert!(ep.episode_title.is_some() && ep.still.is_some() && ep.poster.is_some());
            assert!(
                episode
                    .localized(&ep)
                    .activity(&ep, PresenceVisibility::default())["state"]
                    .as_str()
                    .is_some_and(|v| v.contains("S1 E1"))
            );
            if mode == "fixture" {
                assert_eq!(ep.episode_title.as_deref(), Some("Hiver"));
                assert!(ep.poster.as_deref().unwrap().ends_with("/season.jpg"));
                assert_eq!(film.title.as_deref(), Some("Film"));
                assert_eq!(rating.votes, Some(500));
            }
        }
        if mode == "fixture" || mode == "empty" {
            assert!(
                restored
                    .change(Change::Override("invalid".into()))
                    .await
                    .is_err()
            );
            for (key, expected) in [
                ("a".repeat(32), "Personal"),
                (format!("Bearer {}", "b".repeat(64)), "Bearer"),
            ] {
                restored.change(Change::Override(key)).await.unwrap();
                let details = lookup.get(&movie).await.metadata;
                assert_eq!(details.title.as_deref(), Some(expected));
            }
            restored
                .change(Change::Override("c".repeat(32)))
                .await
                .unwrap();
            let rejected = lookup.get(&movie).await.metadata;
            assert!(
                rejected.rating.is_some() && rejected.poster.is_none() && rejected.title.is_none()
            );
            assert!(
                rejected
                    .artwork_issue
                    .as_deref()
                    .is_some_and(|m| m.contains("rejected"))
            );
            assert!(restored.view().personal);
            restored
                .change(Change::Override(String::new()))
                .await
                .unwrap();
            let default = lookup.get(&movie).await.metadata;
            assert_eq!(default.title, film.title);
            if mode == "fixture" {
                movie.imdb = None;
                movie.tmdb = Some(42);
                let score = lookup.get(&movie).await.metadata.rating.unwrap();
                assert!(score.tmdb && score.votes == Some(100));
            }

            let (first, second) = tokio::join!(lookup.get(&movie), lookup.get(&movie));
            assert!(first.metadata.rating.is_some() && second.metadata.rating.is_some());
            assert_eq!(restored.view().phase, "active");
        }
        println!("fixture-revoke");
        use std::io::Write;
        std::io::stdout().flush().unwrap();
        let mut ack = String::new();
        std::io::stdin().read_line(&mut ack).unwrap();
        assert_eq!(ack.trim(), "removed");
        assert!(lookup.get(&movie).await.metadata.rating.is_none());
        assert_eq!(restored.view().issue, Some(crate::gateway::REJECTED));
    }

    #[tokio::test]
    async fn metadata_only_sends_catalogue_coordinates_and_preserves_activity_privacy() {
        let reply = r#"{"status":"partial","data":{"imdbId":"tt0816692","tmdbId":42,"title":"Localized","year":2021,"poster":"https://image.tmdb.org/t/p/w500/season.jpg","still":"https://image.tmdb.org/t/p/w500/still.jpg","episodeTitle":"Special"},"issues":[{"retryable":true,"retryAfterSeconds":180}],"retryAfterSeconds":95}"#;
        let (url, worker) = serve(&[("200 OK", reply)]);
        let mut item = sample();
        item.tmdb = Some(42);
        item.content = Content::Episode {
            season: 0,
            number: 2,
            title: None,
        };
        let result = local(&url).get(&item).await;
        let request = worker.join().unwrap().remove(0);
        assert!(request.starts_with("GET /v1/movier/metadata?type=episode&season=0&episode=2&imdbId=tt0816692&tmdbId=42&language=fr-FR HTTP/1.1"));
        assert!(!request.contains("private"));
        assert!(request.to_lowercase().contains("authorization: bearer "));
        assert!(
            request
                .to_lowercase()
                .contains(&format!("x-tmdb-credential: v3 {}", "d".repeat(32)))
        );
        assert_eq!(result.ttl, Duration::from_secs(180));
        let m = result.metadata;
        let localized = item.localized(&m);
        let a = localized.activity(&m, PresenceVisibility::default());
        assert_eq!(a["details"], "Localized (2021)");
        assert_eq!(a["state"], "S0 E2 · Special");
        assert_eq!(
            a["assets"]["large_image"],
            "https://image.tmdb.org/t/p/w500/season.jpg"
        );
        assert_eq!(
            a["assets"]["small_image"],
            "https://image.tmdb.org/t/p/w500/still.jpg"
        );
        let hidden = localized.activity(
            &m,
            PresenceVisibility {
                hide_episode_name: true,
                ..Default::default()
            },
        );
        assert_eq!(hidden["state"], "S0 E2");
    }

    #[tokio::test]
    async fn conflicts_and_failed_replies_keep_player_fields_and_never_log_server_text() {
        let conflict =
            r#"{"status":"ok","data":{"imdbId":"tt1234567","title":"Other"},"issues":[]}"#;
        let error = r#"{"status":"unavailable","data":{"title":"Other"},"issues":[{"retryable":true,"retryAfterSeconds":340}]}"#;
        let (url, worker) = serve(&[
            ("409 Conflict", conflict),
            ("200 OK", conflict),
            ("401 Unauthorized", "private"),
            ("429 Too Many Requests\r\nRetry-After: 99", "private"),
            ("503 Service Unavailable\r\nRetry-After: 110", error),
            ("504 Gateway Timeout", "private"),
            ("404 Not Found", "{}"),
            ("200 OK", "{"),
        ]);
        for ttl in [21600, 60, 60, 99, 340, 60, 21600, 60] {
            let result = local(&url).get(&sample()).await;
            assert_eq!(result.ttl.as_secs(), ttl);
            assert_eq!(sample().localized(&result.metadata).title, sample().title);
            assert!(!result.metadata.artwork_issue.unwrap().contains("private"));
        }
        assert_eq!(worker.join().unwrap().len(), 8);
    }

    #[tokio::test]
    async fn partial_fields_preserve_rating_visibility_and_independent_artwork() {
        let replies = [
            (
                "200 OK",
                r#"{"status":"partial","data":{"rating":{"source":"imdb","votes":123,"value":8.5}},"issues":[{"retryable":true}]}"#,
            ),
            (
                "200 OK",
                r#"{"status":"partial","data":{"title":"Film","rating":{"source":"unknown","votes":30,"value":9.9},"poster":"https://image.tmdb.org/t/p/w500/art.jpg"},"issues":[{"retryable":false}]}"#,
            ),
            (
                "200 OK",
                r#"{"status":"ok","data":{"tmdbId":45,"title":"Conflicting"},"issues":[]}"#,
            ),
        ];
        let (url, worker) = serve(&replies);
        let lookup = local(&url);
        let mut item = sample();
        let partial = lookup.get(&item).await;
        assert_eq!(partial.ttl, RETRY);
        let rating = partial.metadata.rating.unwrap();
        assert!(!rating.tmdb && rating.votes == Some(123));
        let visible = item.activity(&partial.metadata, PresenceVisibility::default());
        assert!(visible["state"].as_str().unwrap().contains("8.5"));
        let hidden = item.activity(
            &partial.metadata,
            PresenceVisibility {
                hide_rating: true,
                ..Default::default()
            },
        );
        assert!(hidden.get("state").is_none());
        let artwork = lookup.get(&item).await.metadata;
        assert!(artwork.poster.is_some() && artwork.rating.is_none());
        item.tmdb = Some(42);
        assert!(lookup.get(&item).await.metadata.title.is_none());
        assert_eq!(worker.join().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn rejects_invalid_ids_images_and_untrusted_sessions() {
        let (url, worker) = serve(&[(
            "200 OK",
            r#"{"status":"ok","data":{"poster":"https://image.tmdb.org.evil.test/a","rating":{"source":"tmdb","votes":0,"value":8}},"issues":[]}"#,
        )]);
        let mut item = sample();
        let lookup = local(&url);
        let result = lookup.get(&item).await;
        assert!(result.metadata.poster.is_none() && result.metadata.rating.is_none());
        item.imdb = Some("tt0000000".into());
        item.tmdb = Some(i64::MAX);
        assert_eq!(lookup.get(&item).await.ttl, CACHE);
        item.tmdb = Some(5);
        item.content = Content::Episode {
            season: 1,
            number: 0,
            title: None,
        };
        assert_eq!(lookup.get(&item).await.ttl, CACHE);
        assert_eq!(worker.join().unwrap().len(), 1);
        for origin in [
            "http://example.org:8080",
            "http://localhost:8080",
            "https://example.org",
            "http://127.0.0.1:123/other",
            "http://127.0.0.1:123/?key=wrong",
            "http://user@127.0.0.1:123",
        ] {
            assert!(
                !Lookup::connect(origin, &format!("rsapp_{}", "a".repeat(43)), "").configured()
            );
        }
        assert!(!Lookup::connect(&url.origin().ascii_serialization(), "", "").configured());
        for path in ["..", "a/b", "a?b", "%2e%2e", "a#b"] {
            assert!(image(format!("https://image.tmdb.org/t/p/w500/{path}")).is_none());
        }
    }

    #[tokio::test]
    async fn oversized_incomplete_and_denied_responses_fail_closed_without_losing_playback() {
        let huge = "x".repeat(65537);
        let (url, worker) = serve(&[
            ("200 OK", &huge),
            ("403 Forbidden", "{}"),
            ("200 OK", r#"{"status":"ok","data":{"title":"Unexpected"}}"#),
        ]);
        let lookup = local(&url);
        for expected in [UNAVAILABLE, crate::gateway::REJECTED, UNAVAILABLE] {
            let result = lookup.get(&sample()).await;
            assert!(!result.ttl.is_zero());
            assert_eq!(result.metadata.artwork_issue.as_deref(), Some(expected));
            assert_eq!(sample().localized(&result.metadata), sample());
        }
        assert_eq!(worker.join().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn quota_covers_other_titles_and_redirects_never_receive_the_key() {
        let (target, worker) = serve(&[("200 OK", "{}")]);
        let redirect = format!("302 Found\r\nLocation: {target}");
        let (url, server) = serve(&[
            (&redirect, ""),
            ("429 Too Many Requests\r\nRetry-After: 500", "{}"),
        ]);
        let lookup = local(&url);
        assert_eq!(lookup.get(&sample()).await.ttl, RETRY);
        assert_eq!(lookup.get(&sample()).await.ttl, Duration::from_secs(500));
        let mut other = sample();
        other.imdb = Some("tt0944947".into());
        assert!(
            lookup
                .localized(crate::storage::UiLanguage::Es)
                .get(&other)
                .await
                .ttl
                .as_secs()
                >= 498
        );
        assert_eq!(server.join().unwrap().len(), 2);
        // Only this independent, unauthenticated probe may reach the second listener.
        crate::providers::http_client()
            .get(target)
            .send()
            .await
            .unwrap();
        assert!(
            !worker.join().unwrap()[0]
                .to_lowercase()
                .contains("authorization:")
        );
    }
}
