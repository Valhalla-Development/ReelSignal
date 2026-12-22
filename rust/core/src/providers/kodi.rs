use super::{Failure, append, decode, server_url, status_error, valid_server};
use crate::{Content, Playback, Source, now};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::HashMap;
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
    imdbnumber: Option<String>,
    #[serde(default)]
    uniqueid: HashMap<String, String>,
}

#[derive(Clone)]
pub struct Kodi {
    http: Client,
    credential: Credentials,
}

impl Kodi {
    pub fn new(http: Client, credential: Credentials) -> Self {
        Self { http, credential }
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
            "properties": ["title", "showtitle", "season", "episode", "year", "imdbnumber", "uniqueid"]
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
        let imdb = item
            .uniqueid
            .get("imdb")
            .cloned()
            .or(item.imdbnumber)
            .filter(|value| {
                value.strip_prefix("tt").is_some_and(|digits| {
                    (7..=12).contains(&digits.len())
                        && digits.bytes().all(|byte| byte.is_ascii_digit())
                })
            });
        let tmdb = item
            .uniqueid
            .get("tmdb")
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|id| *id > 0 && matches!(content, Content::Movie));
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
}
