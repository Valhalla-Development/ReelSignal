use crate::{
    Content, Metadata, Playback, Rating,
    providers::{Failure, append, decode, status_error},
};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use url::Url;

const CACHE_LIFETIME: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    #[serde(default)]
    pub tmdb_key: String,
}

impl Credentials {
    pub fn saved(&self) -> bool {
        !self.tmdb_key.trim().is_empty()
    }
}
#[derive(Deserialize)]
struct Movie {
    id: Option<i64>,
    imdb_id: Option<String>,
    title: Option<String>,
    poster_path: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<u64>,
}

#[derive(Deserialize)]
struct Find {
    #[serde(default)]
    movie_results: Vec<Movie>,
    #[serde(default)]
    tv_results: Vec<Show>,
}

#[derive(Deserialize)]
struct Show {
    id: i64,
    name: Option<String>,
    first_air_date: Option<String>,
    poster_path: Option<String>,
}

#[derive(Deserialize)]
struct Season {
    season_number: Option<i64>,
    poster_path: Option<String>,
    episodes: Vec<Episode>,
}

#[derive(Deserialize)]
struct Episode {
    name: Option<String>,
    episode_number: i64,
    still_path: Option<String>,
}

pub struct Details {
    pub metadata: Metadata,
    pub ttl: Duration,
    pub rating_log: Option<String>,
}

pub struct Lookup {
    http: Client,
    credentials: Credentials,
    language: String,
    tmdb: Url,
}

impl Lookup {
    pub fn new(
        http: Client,
        mut credentials: Credentials,
        language: String,
        default_key: &str,
    ) -> Self {
        if credentials.tmdb_key.is_empty() {
            credentials.tmdb_key = default_key.into();
        }
        Self {
            http,
            credentials,
            language,
            tmdb: Url::parse("https://api.themoviedb.org/3/").unwrap(),
        }
    }

    pub async fn get(&self, playback: &Playback) -> Details {
        let mut metadata = Metadata::default();
        let response = self.tmdb(playback, &mut metadata).await;
        let ttl = match response {
            Err(failure) => {
                let retry = retry_tmdb(&failure);
                let wait = retry_after(&failure);
                if metadata.poster.is_none() && metadata.still.is_none() {
                    metadata.artwork_issue = Some(artwork_error(&failure));
                }
                if retry {
                    wait.max(Duration::from_secs(60)).min(CACHE_LIFETIME)
                } else {
                    CACHE_LIFETIME
                }
            }
            Ok(()) => CACHE_LIFETIME,
        };
        let rating_log = metadata
            .rating
            .as_ref()
            .map(|_| "Using TMDB rating".to_owned());
        Details {
            metadata,
            ttl,
            rating_log,
        }
    }

    async fn tmdb(&self, playback: &Playback, metadata: &mut Metadata) -> Result<(), Failure> {
        if self.credentials.tmdb_key.is_empty() {
            return Ok(());
        }
        match playback.content {
            Content::Movie => {
                let movie: Movie = if let Some(id) = playback.valid_tmdb() {
                    self.tmdb_request(&["movie", &id.to_string()], false)
                        .await?
                } else if let Some(id) = playback.valid_imdb() {
                    let found: Find = self.tmdb_request(&["find", id], true).await?;
                    let Ok([movie]) = <[Movie; 1]>::try_from(found.movie_results) else {
                        return Err(Failure::Input(NO_ART));
                    };
                    if movie.id.is_some_and(|id| id <= 0) {
                        return Err(Failure::Response("TMDB"));
                    }
                    movie
                } else {
                    return Err(Failure::Input(MISSING_ID));
                };
                if movie
                    .id
                    .zip(playback.valid_tmdb())
                    .is_some_and(|(a, b)| a != b)
                    || movie
                        .imdb_id
                        .as_deref()
                        .zip(playback.valid_imdb())
                        .is_some_and(|(a, b)| a != b)
                {
                    return Err(Failure::Response("TMDB"));
                }
                let rating = movie
                    .vote_average
                    .filter(|value| {
                        movie.vote_count.unwrap_or_default() > 0 && *value > 0.0 && *value <= 10.0
                    })
                    .map(|value| Rating {
                        value,
                        tmdb: true,
                        votes: movie.vote_count,
                    });
                metadata.title = movie.title;
                metadata.poster = image(movie.poster_path.as_deref());
                metadata.rating = rating;
            }
            Content::Episode { season, number, .. } => {
                let id = if let Some(id) = playback.valid_tmdb() {
                    id
                } else {
                    let imdb = playback.valid_imdb().ok_or(Failure::Input(MISSING_ID))?;
                    let found: Find = self.tmdb_request(&["find", imdb], true).await?;
                    match found.tv_results.as_slice() {
                        [show] if show.id > 0 => show.id,
                        _ => return Err(Failure::Input(NO_ART)),
                    }
                };
                let show_id = id.to_string();
                let season_no = season.to_string();
                let show_path = ["tv", &show_id];
                let season_path = ["tv", &show_id, "season", &season_no];
                let (show, season_reply) = tokio::join!(
                    self.tmdb_request::<Show>(&show_path, false),
                    self.tmdb_request::<Season>(&season_path, false)
                );
                let show = show.and_then(|show| {
                    (show.id == id)
                        .then_some(show)
                        .ok_or(Failure::Response("TMDB"))
                });
                let season = season_reply.and_then(|reply| {
                    reply
                        .season_number
                        .is_none_or(|n| n == season)
                        .then_some(reply)
                        .ok_or(Failure::Response("TMDB"))
                });
                // Keep either successful reply. A transient failure on the other
                // endpoint still needs the shorter retry interval.
                if let Ok(show) = &show {
                    metadata.title.clone_from(&show.name);
                    metadata.year = show
                        .first_air_date
                        .as_deref()
                        .and_then(|date| date.split_once('-'))
                        .and_then(|(year, _)| year.parse().ok());
                    metadata.poster = image(show.poster_path.as_deref());
                }
                if let Ok(season) = &season {
                    if let Some(poster) = image(season.poster_path.as_deref()) {
                        metadata.poster = Some(poster);
                    }
                    if let Some(episode) = season
                        .episodes
                        .iter()
                        .find(|episode| episode.episode_number == number)
                    {
                        metadata.still = image(episode.still_path.as_deref());
                        metadata.episode_title.clone_from(&episode.name);
                    }
                }
                if let Some(error) = [show.err(), season.err()]
                    .into_iter()
                    .flatten()
                    .max_by_key(|error| (retry_tmdb(error), retry_after(error)))
                {
                    return Err(error);
                }
            }
        };
        if metadata.poster.is_none() && metadata.still.is_none() {
            metadata.artwork_issue = Some(NO_ART.into());
        }
        Ok(())
    }

    async fn tmdb_request<T: DeserializeOwned>(
        &self,
        path: &[&str],
        imdb: bool,
    ) -> Result<T, Failure> {
        let mut request = self
            .http
            .get(append(&self.tmdb, path))
            .query(&[("language", self.language.as_str())]);
        if imdb {
            request = request.query(&[("external_source", "imdb_id")]);
        }
        let response = tmdb_auth(request, &self.credentials.tmdb_key)
            .send()
            .await
            .map_err(|_| Failure::Network("TMDB"))?;
        if response.status() == StatusCode::OK {
            decode(response, "TMDB").await
        } else {
            Err(status_error(&response, "TMDB"))
        }
    }
}

fn tmdb_auth(request: RequestBuilder, token: &str) -> RequestBuilder {
    let token = token.trim();
    if token
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
    {
        request.bearer_auth(token[7..].trim())
    } else if token.split('.').count() == 3 {
        request.bearer_auth(token)
    } else {
        request.query(&[("api_key", token)])
    }
}

#[derive(Deserialize)]
struct TmdbAuthentication {
    success: bool,
}

async fn checked_response(request: RequestBuilder) -> Result<reqwest::Response, String> {
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            "TMDB did not respond in time. Try again.".to_owned()
        } else {
            "Could not reach TMDB. Check your connection and try again.".to_owned()
        }
    })?;
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(rejected()),
        StatusCode::TOO_MANY_REQUESTS => {
            Err("TMDB is rate limiting requests. Try again later.".to_owned())
        }
        _ => Err("TMDB is unavailable. Try again later.".to_owned()),
    }
}

fn rejected() -> String {
    "TMDB rejected this credential. Your settings were kept.".to_owned()
}

impl Lookup {
    pub async fn validate_key(&self) -> Result<(), String> {
        let key = self.credentials.tmdb_key.trim();
        if key.is_empty() {
            return Ok(());
        }
        let request = tmdb_auth(self.http.get(append(&self.tmdb, &["authentication"])), key);
        let response = checked_response(request).await?;
        let result: TmdbAuthentication = decode(response, "TMDB")
            .await
            .map_err(|error| error.to_string())?;
        result.success.then_some(()).ok_or_else(rejected)
    }
}

const NO_ART: &str = "TMDB has no artwork for this title.";
const MISSING_ID: &str = "The playback service did not provide an ID TMDB can use.";

fn retry_tmdb(error: &Failure) -> bool {
    !matches!(
        error,
        Failure::Input(_)
            | Failure::Http {
                status: StatusCode::NOT_FOUND,
                ..
            }
    )
}

fn retry_after(error: &Failure) -> Duration {
    match error {
        Failure::Http { retry_after, .. } => retry_after.unwrap_or_default(),
        _ => Duration::ZERO,
    }
}

fn artwork_error(error: &Failure) -> String {
    match error {
        Failure::Unauthorized(_) => {
            "TMDB rejected the saved credential. Check it in Settings.".into()
        }
        Failure::Http {
            status: StatusCode::TOO_MANY_REQUESTS,
            ..
        } => "TMDB is temporarily rate limiting artwork requests.".into(),
        Failure::Http {
            status: StatusCode::NOT_FOUND,
            ..
        } => NO_ART.into(),
        _ => error.to_string(),
    }
}

fn image(path: Option<&str>) -> Option<String> {
    let file = path?.strip_prefix('/')?;
    if file.is_empty()
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        || matches!(file, "." | "..")
    {
        return None;
    }
    Some(format!("https://image.tmdb.org/t/p/w500/{file}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Source,
        providers::{fixture::serve, http_client},
    };

    #[tokio::test]
    async fn validates_tmdb_key_and_bearer_at_authentication() {
        for (credential, expected) in [
            ("fixture-v3-key", "api_key=fixture-v3-key"),
            (
                "Bearer fixture-read-token",
                "authorization: Bearer fixture-read-token",
            ),
        ] {
            let (base, task) = serve(&[("200 OK", r#"{"success":true}"#)]);
            let mut lookup = Lookup::new(
                http_client(),
                Credentials {
                    tmdb_key: credential.into(),
                },
                "en-US".into(),
                "",
            );
            lookup.tmdb = base;
            lookup.validate_key().await.unwrap();
            let requests = task.join().unwrap();
            assert!(requests[0].starts_with("GET /proxy/authentication"));
            assert!(requests[0].contains(expected));
        }
    }

    #[tokio::test]
    async fn distinguishes_rejected_rate_limited_and_offline_tmdb_responses() {
        for (status, expected) in [
            ("401 Unauthorized", "rejected"),
            ("429 Too Many Requests", "rate limiting"),
        ] {
            let (base, task) = serve(&[(status, r#"{}"#)]);
            let mut lookup = Lookup::new(
                http_client(),
                Credentials {
                    tmdb_key: "test-key".into(),
                },
                "en-US".into(),
                "",
            );
            lookup.tmdb = base;
            assert!(lookup.validate_key().await.unwrap_err().contains(expected));
            task.join().unwrap();
            assert!(
                lookup
                    .validate_key()
                    .await
                    .unwrap_err()
                    .contains("Could not reach")
            );
            lookup.credentials.tmdb_key.clear();
            lookup.validate_key().await.unwrap();
        }
    }

    #[tokio::test]
    async fn invalid_ids_stay_local_and_imdb_ids_can_locate_tmdb_records() {
        let (endpoint, worker) = serve(&[("200 OK", r#"{"movie_results":[{"title":"Fixture"}]}"#)]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        lookup.tmdb = endpoint;
        let mut item = Playback {
            source: Source::Plex,
            title: "Fixture".into(),
            year: None,
            imdb: Some("tt123/private-directory".into()),
            tmdb: Some(-1),
            content: Content::Movie,
            link: Url::parse("https://example.test").unwrap(),
            start: 0,
            end: 120,
            paused_at: None,
            item_id: None,
        };
        let missing = lookup.get(&item).await;
        assert_eq!(missing.metadata.artwork_issue.as_deref(), Some(MISSING_ID));
        item.tmdb = Some(0);
        item.imdb = Some("tt1234567".into());
        let mut movie = Metadata::default();
        lookup.tmdb(&item, &mut movie).await.unwrap();
        assert_eq!(movie.title.as_deref(), Some("Fixture"));
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("GET /proxy/find/tt1234567?"));
    }

    #[tokio::test]
    async fn episode_retries_respect_the_longer_request_delay() {
        let mut item = Playback {
            source: Source::Plex,
            title: "Fixture".into(),
            year: None,
            imdb: Some("tt1234567".into()),
            tmdb: Some(42),
            content: Content::Movie,
            link: Url::parse("https://example.test/title").unwrap(),
            start: 0,
            end: 200,
            paused_at: None,
            item_id: None,
        };
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        item.content = Content::Episode {
            season: 1,
            number: 2,
            title: None,
        };
        let (tmdb, art) = serve(&[
            ("429 Too Many Requests\r\nRetry-After: 300", "{}"),
            ("503 Service Unavailable\r\nRetry-After: 90", "{}"),
        ]);
        lookup.tmdb = tmdb;
        let details = lookup.get(&item).await;
        assert_eq!(details.ttl, Duration::from_secs(300));
        assert!(
            details
                .metadata
                .artwork_issue
                .unwrap()
                .contains("rate limiting")
        );
        art.join().unwrap();
        let (tmdb, art) = serve(
            &[(
                "429 Too Many Requests\r\nRetry-After: 18446744073709551615",
                "{}",
            ); 2],
        );
        lookup.tmdb = tmdb;
        assert_eq!(lookup.get(&item).await.ttl, CACHE_LIFETIME);
        art.join().unwrap();
    }

    #[tokio::test]
    async fn partial_tmdb_episode_replies_keep_available_artwork_and_retry_soon() {
        let item = Playback {
            source: Source::Plex,
            title: "Fixture".into(),
            year: None,
            imdb: None,
            tmdb: Some(42),
            content: Content::Episode {
                season: 3,
                number: 7,
                title: None,
            },
            link: Url::parse("https://example.test/title").unwrap(),
            start: 0,
            end: 200,
            paused_at: None,
            item_id: None,
        };
        // Each body satisfies just one of the two concurrent request schemas.
        // Returning it twice keeps the fixture independent of arrival order.
        for (body, title, episode, file) in [
            (
                r#"{"id":42,"name":"Show","poster_path":"/show.jpg"}"#,
                Some("Show"),
                None,
                "show.jpg",
            ),
            (
                r#"{"poster_path":"/season.jpg","episodes":[{"episode_number":7,"name":"Episode"}]}"#,
                None,
                Some("Episode"),
                "season.jpg",
            ),
        ] {
            let (endpoint, task) = serve(&[("200 OK", body); 2]);
            let mut lookup = Lookup::new(
                http_client(),
                Credentials::default(),
                "en".into(),
                "fixture",
            );
            lookup.tmdb = endpoint;
            let details = lookup.get(&item).await;
            assert_eq!(details.metadata.title.as_deref(), title);
            assert_eq!(details.metadata.episode_title.as_deref(), episode);
            assert!(details.metadata.poster.unwrap().ends_with(file));
            assert!(details.metadata.artwork_issue.is_none());
            assert_eq!(details.ttl, Duration::from_secs(60));
            assert_eq!(task.join().unwrap().len(), 2);
        }
        let (endpoint, task) = serve(&[("404 Not Found", "{}"), ("503 Service Unavailable", "{}")]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials::default(),
            "en".into(),
            "fixture",
        );
        lookup.tmdb = endpoint;
        let details = lookup.get(&item).await;
        assert!(details.metadata.artwork_issue.unwrap().contains("503"));
        assert_eq!(details.ttl, Duration::from_secs(60));
        assert_eq!(task.join().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn resolves_an_imdb_episode_through_its_exact_tmdb_show() {
        let show = r#"{"id":42,"name":"Fixture Show","first_air_date":"2024-01-02","poster_path":"/season.jpg","episodes":[{"episode_number":7,"name":"Fixture Episode","still_path":"/still.jpg"}]}"#;
        let (endpoint, task) = serve(&[
            ("200 OK", r#"{"tv_results":[{"id":42}]}"#),
            ("200 OK", show),
            ("200 OK", show),
        ]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials::default(),
            "en-US".into(),
            "fixture",
        );
        lookup.tmdb = endpoint;
        let item = Playback {
            source: Source::Trakt,
            title: "Placeholder".into(),
            year: None,
            imdb: Some("tt1234567".into()),
            tmdb: None,
            content: Content::Episode {
                season: 3,
                number: 7,
                title: None,
            },
            link: Url::parse("https://example.test/title").unwrap(),
            start: 0,
            end: 200,
            paused_at: None,
            item_id: None,
        };
        let metadata = lookup.get(&item).await.metadata;
        assert_eq!(metadata.title.as_deref(), Some("Fixture Show"));
        assert_eq!(metadata.year, Some(2024));
        assert_eq!(metadata.episode_title.as_deref(), Some("Fixture Episode"));
        assert_eq!(
            metadata.poster.as_deref(),
            Some("https://image.tmdb.org/t/p/w500/season.jpg")
        );
        assert_eq!(
            metadata.still.as_deref(),
            Some("https://image.tmdb.org/t/p/w500/still.jpg")
        );
        let requests = task.join().unwrap();
        assert!(requests[0].contains("/find/tt1234567?"));
        assert!(
            requests[1..]
                .iter()
                .any(|request| request.contains("/tv/42?"))
        );
        assert!(
            requests[1..]
                .iter()
                .any(|request| request.contains("/tv/42/season/3?"))
        );
    }

    #[tokio::test]
    async fn mismatched_catalogue_replies_never_replace_the_active_title_or_rating() {
        let wrong_episode = r#"{"id":43,"name":"Wrong show","poster_path":"/wrong.jpg","season_number":4,"episodes":[{"episode_number":7,"name":"Wrong season"}]}"#;
        let (tmdb, tmdb_worker) = serve(&[
            (
                "200 OK",
                r#"{"id":43,"title":"Wrong movie","poster_path":"/wrong.jpg"}"#,
            ),
            ("200 OK", wrong_episode),
            ("200 OK", wrong_episode),
        ]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        lookup.tmdb = tmdb;
        let mut item = Playback {
            source: Source::Plex,
            title: "Original".into(),
            year: None,
            imdb: Some("tt1234567".into()),
            tmdb: Some(42),
            content: Content::Movie,
            link: Url::parse("https://example.test").unwrap(),
            start: 0,
            end: 120,
            paused_at: None,
            item_id: None,
        };
        let movie = lookup.get(&item).await;
        item.content = Content::Episode {
            season: 3,
            number: 7,
            title: None,
        };
        let episode = lookup.get(&item).await;
        tmdb_worker.join().unwrap();
        for details in [movie, episode] {
            assert!(details.metadata.rating.is_none());
            assert!(details.metadata.title.is_none());
            assert!(details.metadata.poster.is_none());
            assert!(details.metadata.episode_title.is_none());
            assert_eq!(details.ttl, Duration::from_secs(60));
        }
    }

    #[test]
    fn older_credential_records_ignore_unknown_fields_and_keep_saved_tmdb_values() {
        // Old installations can have provider fields that no longer belong to this client.
        let data = br#"{"retiredProvider":"ignored-private-fixture","tmdbKey":"current-fixture"}"#;
        let saved: Credentials = serde_json::from_slice(data).unwrap();
        assert_eq!(saved.tmdb_key, "current-fixture");
        assert!(saved.saved());
        assert!(
            !serde_json::to_string(&saved)
                .unwrap()
                .contains("ignored-private-fixture")
        );
        let blank: Credentials =
            serde_json::from_str(r#"{"retiredProvider":"private-fixture"}"#).unwrap();
        assert!(!blank.saved());
    }
    #[tokio::test]
    async fn movie_lookup_uses_the_verified_tmdb_rating() {
        let (tmdb_url, tmdb_server) = serve(&[(
            "200 OK",
            r#"{"movie_results":[{"title":"Film","poster_path":"/movie.jpg","vote_count":100,"vote_average":7.7}]}"#,
        )]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                tmdb_key: "bearer tmdb-fixture".into(),
            },
            "en-US".into(),
            "",
        );
        lookup.tmdb = tmdb_url;
        let details = lookup
            .get(&Playback {
                source: Source::Trakt,
                title: "Fixture".into(),
                year: None,
                imdb: Some("tt1234567".into()),
                tmdb: None,
                content: Content::Movie,
                link: Url::parse("https://example.com").unwrap(),
                start: 0,
                end: 60,
                paused_at: None,
                item_id: None,
            })
            .await;
        let rating = details.metadata.rating.unwrap();
        assert_eq!(rating.value, 7.7);
        assert!(rating.tmdb);
        assert_eq!(
            details.metadata.poster.as_deref(),
            Some("https://image.tmdb.org/t/p/w500/movie.jpg")
        );
        let request = &tmdb_server.join().unwrap()[0];
        assert!(request.contains("authorization: Bearer tmdb-fixture"));
        assert!(request.contains("/find/tt1234567?language=en-US&external_source=imdb_id"));
    }
}
