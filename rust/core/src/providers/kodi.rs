use super::{Failure, append, cache_put, decode, server_url, status_error, valid_server};
use crate::{Content, Playback, Source, now};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::{Host, Url};

const NAME: &str = "Kodi";

#[derive(Clone, Deserialize, Serialize)]
pub struct Credentials {
    server: Url,
    username: String,
    password: String,
}

impl Credentials {
    pub fn new(address: &str, username: String, password: String) -> Result<Self, Failure> {
        let server = server_url(address)
            .filter(safe_address)
            .ok_or(Failure::Input(
                "Use a Kodi HTTPS address or the server’s private IP address.",
            ))?;
        if username.contains(':') || (username.is_empty() && !password.is_empty()) {
            return Err(Failure::Input("Enter a Kodi username for this password."));
        }
        Ok(Self {
            server,
            username,
            password,
        })
    }
}

fn safe_address(url: &Url) -> bool {
    valid_server(url)
        && (url.scheme() == "https"
            || matches!(url.host(), Some(Host::Ipv4(ip)) if ip.is_private() || ip.is_loopback())
            || matches!(url.host(), Some(Host::Ipv6(ip)) if ip.is_unique_local() || ip.is_loopback()))
}

#[derive(Deserialize)]
struct Rpc<T> {
    id: u8,
    result: Option<T>,
}

#[derive(Deserialize)]
struct Player {
    playerid: u32,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct Span {
    hours: u32,
    minutes: u32,
    seconds: u32,
}

impl Span {
    fn seconds(&self) -> i64 {
        i64::from(self.hours) * 3600 + i64::from(self.minutes) * 60 + i64::from(self.seconds)
    }
}

#[derive(Deserialize)]
struct Properties {
    speed: i32,
    time: Span,
    totaltime: Span,
}

#[derive(Deserialize)]
struct ItemReply {
    item: Item,
}

#[derive(Deserialize)]
struct Item {
    id: Option<i64>,
    #[serde(rename = "type")]
    kind: String,
    label: String,
    title: Option<String>,
    showtitle: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    tvshowid: Option<i64>,
    #[serde(flatten)]
    ids: ExternalIds,
}

#[derive(Deserialize)]
struct ExternalIds {
    imdbnumber: Option<String>,
    uniqueid: Option<UniqueIds>,
}

#[derive(Deserialize)]
struct UniqueIds {
    imdb: Option<String>,
    tmdb: Option<String>,
}

impl ExternalIds {
    fn canonical(&self) -> CanonicalIds {
        let imdb = self
            .uniqueid
            .as_ref()
            .and_then(|ids| ids.imdb.as_ref())
            .into_iter()
            .chain(self.imdbnumber.as_ref())
            .find(|value| crate::valid_imdb_id(value))
            .cloned();
        let tmdb = self
            .uniqueid
            .as_ref()
            .and_then(|ids| ids.tmdb.as_ref())
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|id| *id > 0);
        (imdb, tmdb)
    }
}

#[derive(Deserialize)]
struct ShowReply {
    tvshowdetails: ShowDetails,
}

#[derive(Deserialize)]
struct ShowDetails {
    tvshowid: Option<i64>,
    #[serde(flatten)]
    ids: ExternalIds,
}

// Never retain or clone arbitrary library fields on each playback poll.
type CanonicalIds = (Option<String>, Option<i64>);
type ShowCache = HashMap<i64, (CanonicalIds, Instant)>;

#[derive(Clone)]
pub struct Kodi {
    http: Client,
    credential: Credentials,
    shows: Arc<Mutex<ShowCache>>,
}

impl Kodi {
    pub fn new(http: Client, credential: Credentials) -> Self {
        Self {
            http: super::media_client(http, &credential.server),
            credential,
            shows: Arc::default(),
        }
    }

    pub async fn watching(&self) -> Result<Option<Playback>, Failure> {
        let players: Vec<Player> = self.read("Player.GetActivePlayers", json!({})).await?;
        let Some(player) = players
            .into_iter()
            .filter(|player| player.kind == "video")
            .min_by_key(|player| player.playerid)
        else {
            return Ok(None);
        };
        let properties: Properties = self
            .read(
                "Player.GetProperties",
                json!({
                    "playerid": player.playerid, "properties": ["speed", "time", "totaltime"]
                }),
            )
            .await?;
        let elapsed = properties.time.seconds();
        let duration = properties.totaltime.seconds();
        if !(0..duration).contains(&elapsed) || !matches!(properties.speed, 0 | 1) {
            return Ok(None);
        }
        let reply: ItemReply = self.read("Player.GetItem", json!({
            "playerid": player.playerid,
            "properties": ["title", "showtitle", "season", "episode", "year", "imdbnumber", "uniqueid", "tvshowid"]
        })).await?;
        let item = reply.item;
        let title = item
            .title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(item.label);
        let (title, content) = match item.kind.as_str() {
            "movie" => (title, Content::Movie),
            "episode" => match (item.showtitle, item.season, item.episode) {
                (Some(show), Some(season), Some(number)) if !show.trim().is_empty() => (
                    show,
                    Content::Episode {
                        season,
                        number,
                        title: Some(title),
                    },
                ),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if title.trim().is_empty() {
            return Ok(None);
        }
        // The playing episode's IDs identify the episode, not its parent show.
        // Artwork and cross-provider identity both require the show's IDs.
        let (imdb, tmdb) = match content {
            Content::Movie => item.ids.canonical(),
            Content::Episode { .. } => self.series_ids(item.tvshowid).await,
        };
        let sampled = now();
        Ok(Some(Playback {
            source: Source::Kodi,
            title,
            year: item.year.filter(|year| *year > 0),
            imdb,
            tmdb,
            content,
            link: self.credential.server.clone(),
            start: sampled - elapsed,
            end: sampled + duration - elapsed,
            paused_at: (properties.speed == 0).then_some(elapsed),
            item_id: item.id.map(|id| format!("{}:{id}", item.kind)),
        }))
    }

    async fn series_ids(&self, id: Option<i64>) -> CanonicalIds {
        let Some(id) = id.filter(|id| *id > 0) else {
            return (None, None);
        };
        if let Some(ids) = self
            .shows
            .lock()
            .ok()
            .and_then(|shows| {
                shows
                    .get(&id)
                    .filter(|(_, expiry)| *expiry > Instant::now())
                    .cloned()
            })
            .map(|(ids, _)| ids)
        {
            return ids;
        }
        let result: Result<ShowReply, _> = self
            .read(
                "VideoLibrary.GetTVShowDetails",
                json!({"tvshowid": id, "properties": ["imdbnumber", "uniqueid"]}),
            )
            .await;
        // A library lookup failure must not hide valid playback. Retry it soon
        // without adding a failing request to every subsequent poll.
        let parent = result
            .ok()
            .map(|reply| reply.tvshowdetails)
            .filter(|show| show.tvshowid.is_none_or(|returned| returned == id));
        let ttl = if parent.is_some() { 300 } else { 15 };
        let ids = parent.map(|show| show.ids.canonical()).unwrap_or_default();
        if let Ok(mut shows) = self.shows.lock() {
            cache_put(
                &mut shows,
                64,
                id,
                (ids.clone(), Instant::now() + Duration::from_secs(ttl)),
            );
        }
        ids
    }

    async fn read<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<T, Failure> {
        if !safe_address(&self.credential.server) {
            return Err(Failure::Input(
                "Use a Kodi HTTPS address or the server’s private IP address.",
            ));
        }
        let mut request = self
            .http
            .post(append(&self.credential.server, &["jsonrpc"]))
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": method, "params": params,
            }));
        if !self.credential.username.is_empty() {
            request =
                request.basic_auth(&self.credential.username, Some(&self.credential.password));
        }
        let response = request.send().await.map_err(|_| Failure::Network(NAME))?;
        if response.status() != StatusCode::OK {
            return Err(status_error(&response, NAME));
        }
        let response: Rpc<T> = decode(response, NAME).await?;
        response
            .result
            .filter(|_| response.id == 1)
            .ok_or(Failure::Response(NAME))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{fixture::serve, http_client};

    #[tokio::test]
    async fn reads_a_paused_video_without_requesting_remote_control() {
        let (address, fixture) = serve(&[
            (
                "200 OK",
                r#"{"id":1,"result":[{"playerid":0,"type":"audio"},{"playerid":1,"type":"video"}]}"#,
            ),
            (
                "200 OK",
                r#"{"id":1,"result":{"speed":0,"time":{"hours":1,"minutes":23,"seconds":50},"totaltime":{"hours":2,"minutes":23,"seconds":58}}}"#,
            ),
            (
                "200 OK",
                r#"{"id":1,"result":{"item":{"id":123,"type":"movie","label":"Fixture title","uniqueid":{"imdb":"tt1234567","tmdb":"678"}}}}"#,
            ),
        ]);
        let credential =
            Credentials::new(address.as_str(), "fixture".into(), "fixture".into()).unwrap();
        let item = Kodi::new(http_client(), credential)
            .watching()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.source, Source::Kodi);
        assert_eq!(item.paused_at, Some(5030));
        assert_eq!(item.end - item.start, 8638);
        assert_eq!(item.imdb.as_deref(), Some("tt1234567"));
        assert_eq!(item.tmdb, Some(678));
        let requests = fixture.join().unwrap();
        assert!(
            requests
                .iter()
                .all(|request| request.starts_with("POST /proxy/jsonrpc"))
        );
        assert!(
            Credentials::new("http://public.example.test", String::new(), String::new()).is_err()
        );
    }

    const ACTIVE_VIDEO: &str = r#"{"id":1,"result":[{"playerid":1,"type":"video"}]}"#;
    const PLAYING_VIDEO: &str = r#"{"id":1,"result":{"speed":1,"time":{"hours":0,"minutes":10,"seconds":0},"totaltime":{"hours":0,"minutes":45,"seconds":0}}}"#;
    const EPISODE: &str = r#"{"id":1,"result":{"item":{"id":123,"type":"episode","label":"Episode title","showtitle":"Series title","season":2,"episode":3,"tvshowid":14,"uniqueid":{"imdb":"tt1234567","tmdb":"999"}}}}"#;
    const SHOW: &str = r#"{"id":1,"result":{"tvshowdetails":{"tvshowid":14,"uniqueid":{"imdb":"tt7654321","tmdb":"678"}}}}"#;

    #[tokio::test]
    async fn episodes_use_parent_show_ids_and_reuse_them_across_poll_clones() {
        let (address, fixture) = serve(&[
            ("200 OK", ACTIVE_VIDEO),
            ("200 OK", PLAYING_VIDEO),
            ("200 OK", EPISODE),
            ("200 OK", SHOW),
            ("200 OK", ACTIVE_VIDEO),
            ("200 OK", PLAYING_VIDEO),
            ("200 OK", EPISODE),
        ]);
        let credentials = Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
        let kodi = Kodi::new(http_client(), credentials);
        for item in [
            kodi.watching().await.unwrap().unwrap(),
            kodi.clone().watching().await.unwrap().unwrap(),
        ] {
            assert_eq!(item.title, "Series title");
            assert_eq!(item.imdb.as_deref(), Some("tt7654321"));
            assert_eq!(item.tmdb, Some(678));
            assert_eq!(item.item_id.as_deref(), Some("episode:123"));
            assert_eq!(
                item.content,
                Content::Episode {
                    season: 2,
                    number: 3,
                    title: Some("Episode title".into()),
                }
            );
            assert_eq!(item.end - item.start, 2700);
        }
        assert_eq!(fixture.join().unwrap().len(), 7);
    }

    #[tokio::test]
    async fn cache_only_keeps_validated_ids_from_large_parent_replies() {
        let reply = json!({"id":1, "result":{"tvshowdetails":{
            "tvshowid":14, "imdbnumber":"tt1234567",
            "uniqueid":{"imdb":"bad", "tmdb":"42", "extra":"x".repeat(256 * 1024)}
        }}})
        .to_string();
        let (address, fixture) = serve(&[("200 OK", &reply)]);
        let credential = Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
        let kodi = Kodi::new(http_client(), credential);
        for _ in 0..64 {
            assert_eq!(
                kodi.series_ids(Some(14)).await,
                (Some("tt1234567".into()), Some(42))
            );
        }
        assert_eq!(fixture.join().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn mismatched_parent_cannot_supply_episode_identity() {
        let wrong = SHOW.replace("\"tvshowid\":14", "\"tvshowid\":15");
        let (address, fixture) = serve(&[
            ("200 OK", ACTIVE_VIDEO),
            ("200 OK", PLAYING_VIDEO),
            ("200 OK", EPISODE),
            ("200 OK", &wrong),
        ]);
        let credential = Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
        let item = Kodi::new(http_client(), credential)
            .watching()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.title, "Series title");
        assert_eq!((item.imdb, item.tmdb), (None, None));
        assert_eq!(fixture.join().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn episodes_remain_playing_without_parent_metadata() {
        let (address, fixture) = serve(&[
            ("200 OK", ACTIVE_VIDEO),
            ("200 OK", PLAYING_VIDEO),
            ("200 OK", EPISODE),
            (
                "200 OK",
                r#"{"id":1,"error":{"code":-32602,"message":"Invalid params"}}"#,
            ),
        ]);
        let credentials = Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
        let item = Kodi::new(http_client(), credentials)
            .watching()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.title, "Series title");
        assert_eq!(item.imdb, None);
        assert_eq!(item.tmdb, None);
        assert_eq!(item.item_id.as_deref(), Some("episode:123"));
        assert_eq!(fixture.join().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn episodes_without_a_library_parent_never_use_episode_ids_as_show_ids() {
        let (address, fixture) = serve(&[
            ("200 OK", ACTIVE_VIDEO),
            ("200 OK", PLAYING_VIDEO),
            (
                "200 OK",
                r#"{"id":1,"result":{"item":{"id":123,"type":"episode","label":"Episode title","showtitle":"Series title","season":2,"episode":3,"tvshowid":-1,"imdbnumber":"tt1234567","uniqueid":{"tmdb":"999"}}}}"#,
            ),
        ]);
        let credentials = Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
        let item = Kodi::new(http_client(), credentials)
            .watching()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.imdb, None);
        assert_eq!(item.tmdb, None);
        assert_eq!(item.title, "Series title");
        assert_eq!(fixture.join().unwrap().len(), 3);
    }
}
