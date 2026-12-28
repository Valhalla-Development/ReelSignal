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
    pub omdb_key: String,
    pub tmdb_key: String,
}

impl Credentials {
    pub fn saved(&self) -> (bool, bool) {
        (!self.omdb_key.is_empty(), !self.tmdb_key.is_empty())
    }
}

#[derive(Deserialize)]
struct OmdbMovie {
    #[serde(rename = "imdbID")]
    imdb_id: Option<String>,
    #[serde(rename = "imdbRating")]
    imdb_rating: Option<String>,
    #[serde(rename = "Response")]
    response: String,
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
    omdb: Url,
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
            omdb: Url::parse("https://www.omdbapi.com/").unwrap(),
            tmdb: Url::parse("https://api.themoviedb.org/3/").unwrap(),
        }
    }

    pub async fn get(&self, playback: &Playback) -> Details {
        let mut metadata = Metadata::default();
        let (imdb, tmdb) = tokio::join!(self.imdb(playback), self.tmdb(playback, &mut metadata));
        // The engine retries both lookups together. Respect either service's
        // backoff, bounded by the usual lifetime of one cached title.
        let ttl = if imdb.is_err() || tmdb.as_ref().is_err_and(retry_tmdb) {
            [imdb.as_ref().err(), tmdb.as_ref().err()]
                .into_iter()
                .flatten()
                .map(retry_after)
                .fold(Duration::from_secs(60), Duration::max)
                .min(CACHE_LIFETIME)
        } else {
            CACHE_LIFETIME
        };
        if let Err(error) = tmdb
            && metadata.poster.is_none()
            && metadata.still.is_none()
        {
            metadata.artwork_issue = Some(artwork_error(&error));
        }
        let rating_log = if matches!(playback.content, Content::Movie) {
            let message = match imdb {
                Ok(Some(value)) => {
                    metadata.rating = Some(Rating { value, tmdb: false });
                    "Using IMDb rating".into()
                }
                otherwise => {
                    let reason = match otherwise {
                        Err(error) => error.to_string(),
                        _ if self.credentials.omdb_key.is_empty() => {
                            "No OMDb key configured".into()
                        }
                        _ if playback.valid_imdb().is_none() => "No IMDb ID for this movie".into(),
                        _ => "OMDb returned no usable IMDb rating".into(),
                    };
                    let fallback = if metadata.rating.is_some() {
                        "Using TMDB rating."
                    } else {
                        "TMDB rating unavailable."
                    };
                    format!("{reason}. {fallback}")
                }
            };
            Some(message)
        } else {
            None
        };
        Details {
            metadata,
            ttl,
            rating_log,
        }
    }

    async fn imdb(&self, playback: &Playback) -> Result<Option<f64>, Failure> {
        let Some(id) = playback.valid_imdb().filter(|_| {
            matches!(playback.content, Content::Movie) && !self.credentials.omdb_key.is_empty()
        }) else {
            return Ok(None);
        };
        let response = self
            .http
            .get(self.omdb.clone())
            .query(&[("apikey", self.credentials.omdb_key.as_str()), ("i", id)])
            .send()
            .await
            .map_err(|_| Failure::Network("OMDb"))?;
        if response.status() != StatusCode::OK {
            return Err(status_error(&response, "OMDb"));
        }
        let movie: OmdbMovie = decode(response, "OMDb").await?;
        if movie.response != "True" {
            return Err(Failure::Input("OMDb rejected the rating request"));
        }
        if movie
            .imdb_id
            .as_deref()
            .is_some_and(|returned| returned != id)
        {
            return Err(Failure::Response("OMDb"));
        }
        Ok(movie
            .imdb_rating
            .and_then(|rating| rating.trim().parse().ok())
            .filter(|r| (1.0..=10.0).contains(r)))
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
                    .map(|value| Rating { value, tmdb: true });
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

async fn checked_response(
    request: RequestBuilder,
    provider: &str,
) -> Result<reqwest::Response, String> {
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            format!("{provider} did not respond in time. Try again.")
        } else {
            format!("Could not reach {provider}. Check your connection and try again.")
        }
    })?;
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(rejected(provider)),
        StatusCode::TOO_MANY_REQUESTS => Err(format!(
            "{provider} is rate limiting requests. Try again later."
        )),
        _ => Err(format!("{provider} is unavailable. Try again later.")),
    }
}

fn rejected(provider: &str) -> String {
    format!("{provider} rejected this credential. Your settings were kept.")
}

impl Lookup {
    pub async fn validate_keys(&self) -> Result<(), String> {
        let check_tmdb = async {
            let key = self.credentials.tmdb_key.trim();
            if key.is_empty() {
                return Ok(());
            }
            let request = tmdb_auth(self.http.get(append(&self.tmdb, &["authentication"])), key);
            let response = checked_response(request, "TMDB").await?;
            let result: TmdbAuthentication = decode(response, "TMDB")
                .await
                .map_err(|error| error.to_string())?;
            result.success.then_some(()).ok_or_else(|| rejected("TMDB"))
        };
        let check_omdb = async {
            let key = self.credentials.omdb_key.trim();
            if key.is_empty() {
                return Ok(());
            }
            // Public reference title used only for credential verification.
            let request = self
                .http
                .get(self.omdb.clone())
                .query(&[("apikey", key), ("i", "tt0111161")]);
            let response = checked_response(request, "OMDb").await?;
            let result: OmdbMovie = decode(response, "OMDb")
                .await
                .map_err(|error| error.to_string())?;
            (result.response == "True")
                .then_some(())
                .ok_or_else(|| rejected("OMDb"))
        };
        tokio::try_join!(check_tmdb, check_omdb).map(|_| ())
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
                    ..Default::default()
                },
                "en-US".into(),
                "",
            );
            lookup.tmdb = base;
            lookup.validate_keys().await.unwrap();
            let requests = task.join().unwrap();
            assert!(requests[0].starts_with("GET /proxy/authentication"));
            assert!(requests[0].contains(expected));
        }
    }

    #[tokio::test]
    async fn rejected_rate_limited_and_offline_metadata_keys_are_distinct() {
        for (status, expected) in [
            ("401 Unauthorized", "rejected"),
            ("429 Too Many Requests", "rate limiting"),
        ] {
            let (base, task) = serve(&[(status, r#"{}"#)]);
            let mut lookup = Lookup::new(
                http_client(),
                Credentials {
                    tmdb_key: "test-key".into(),
                    ..Default::default()
                },
                "en-US".into(),
                "",
            );
            lookup.tmdb = base;
            assert!(lookup.validate_keys().await.unwrap_err().contains(expected));
            task.join().unwrap();
            assert!(
                lookup
                    .validate_keys()
                    .await
                    .unwrap_err()
                    .contains("Could not reach")
            );
            lookup.credentials.tmdb_key.clear();
            lookup.validate_keys().await.unwrap();
        }

        let (base, task) = serve(&[(
            "200 OK",
            r#"{"Response":"False","Error":"Invalid API key!"}"#,
        )]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                omdb_key: "test-key".into(),
                ..Default::default()
            },
            "en-US".into(),
            "",
        );
        lookup.omdb = base;
        assert_eq!(lookup.validate_keys().await.unwrap_err(), rejected("OMDb"));
        task.join().unwrap();
    }

    #[tokio::test]
    async fn invalid_media_ids_stay_local_and_nonpositive_tmdb_falls_back_to_imdb() {
        let (endpoint, worker) = serve(&[("200 OK", r#"{"movie_results":[{"title":"Fixture"}]}"#)]);
        let mut lookup = Lookup::new(
            http_client(),
            Credentials {
                omdb_key: "fixture".into(),
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        lookup.tmdb = endpoint.clone();
        lookup.omdb = endpoint;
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
        assert!(missing.rating_log.unwrap().starts_with("No IMDb ID"));
        item.tmdb = Some(0);
        item.imdb = Some("tt1234567".into());
        let mut movie = Metadata::default();
        lookup.tmdb(&item, &mut movie).await.unwrap();
        assert_eq!(movie.title.as_deref(), Some("Fixture"));
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("GET /proxy/find/tt1234567?"));
    }

    #[tokio::test]
    async fn shared_metadata_retries_wait_for_the_longest_provider_delay() {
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
                omdb_key: "fixture".into(),
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        let (omdb, ratings) = serve(&[("429 Too Many Requests\r\nRetry-After: 180", "{}")]);
        let (tmdb, art) = serve(&[(
            "200 OK",
            r#"{"title":"Film","vote_average":8.5,"vote_count":10}"#,
        )]);
        lookup.omdb = omdb;
        lookup.tmdb = tmdb;
        let details = lookup.get(&item).await;
        assert_eq!(details.ttl, Duration::from_secs(180));
        assert_eq!(details.metadata.rating.unwrap().value, 8.5);
        ratings.join().unwrap();
        art.join().unwrap();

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
        let (omdb, omdb_worker) = serve(&[(
            "200 OK",
            r#"{"Response":"True","imdbID":"tt7654321","imdbRating":"9.5"}"#,
        )]);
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
                omdb_key: "fixture".into(),
                tmdb_key: "fixture".into(),
            },
            "en".into(),
            "",
        );
        lookup.omdb = omdb;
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
        omdb_worker.join().unwrap();
        tmdb_worker.join().unwrap();
        for details in [movie, episode] {
            assert!(details.metadata.rating.is_none());
            assert!(details.metadata.title.is_none());
            assert!(details.metadata.poster.is_none());
            assert!(details.metadata.episode_title.is_none());
            assert_eq!(details.ttl, Duration::from_secs(60));
        }
    }

    #[tokio::test]
    async fn imdb_wins_then_tmdb_score_is_attributed_as_fallback() {
        for (response, expected, tmdb) in [
            (r#"{"Response":"True","imdbRating":"8.3"}"#, 8.3, false),
            (r#"{"Response":"False"}"#, 7.7, true),
        ] {
            let (omdb, omdb_server) = serve(&[("200 OK", response)]);
            let (tmdb_url, tmdb_server) = serve(&[(
                "200 OK",
                r#"{"movie_results":[{"title":"Film","poster_path":"/movie.jpg","vote_count":100,"vote_average":7.7}]}"#,
            )]);
            let mut lookup = Lookup::new(
                http_client(),
                Credentials {
                    omdb_key: "omdb-fixture".into(),
                    tmdb_key: "bearer tmdb-fixture".into(),
                },
                "en-US".into(),
                "",
            );
            lookup.omdb = omdb;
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
            assert_eq!((rating.value, rating.tmdb), (expected, tmdb));
            assert_eq!(
                details.metadata.poster.as_deref(),
                Some("https://image.tmdb.org/t/p/w500/movie.jpg")
            );
            assert!(omdb_server.join().unwrap()[0].contains("apikey=omdb-fixture"));
            let request = &tmdb_server.join().unwrap()[0];
            assert!(request.contains("authorization: Bearer tmdb-fixture"));
            assert!(request.contains("/find/tt1234567?language=en-US&external_source=imdb_id"));
        }
    }
}
