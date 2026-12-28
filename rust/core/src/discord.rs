use serde_json::{Value, json};
use std::{io, time::Duration};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use url::Url;
use uuid::Uuid;

pub const MOVIE_ID: &str = "1441542175253860394";
pub const SERIES_ID: &str = "1441552674704068638";
const DEADLINE: Duration = Duration::from_secs(2);
const FRAME_LIMIT: usize = 1024 * 1024;

#[cfg(unix)]
type Ipc = tokio::net::UnixStream;
#[cfg(windows)]
type Ipc = tokio::net::windows::named_pipe::NamedPipeClient;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Add a valid Discord application ID in Settings.")]
    Application,
    #[error("Discord desktop is unavailable.")]
    Unavailable,
    #[error("Discord stopped responding.")]
    Disconnected,
    #[error("Discord sent an unexpected response.")]
    Frame,
    #[error("Discord rejected the Rich Presence request.")]
    Rejected,
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Disconnected
    }
}

pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u64>().is_ok_and(|id| id > 0)
}

#[derive(Default)]
pub struct Discord {
    connection: Option<Session<Ipc>>,
    id: String,
}

impl Discord {
    pub async fn verify(&mut self, id: &str) -> Result<(), Error> {
        if !valid_id(id) {
            return Err(Error::Application);
        }
        if self.id != id {
            let _ = self.clear().await;
            self.connection = None;
        }
        if let Some(connection) = &mut self.connection {
            let result = limit(connection.ping()).await;
            if result.is_err() {
                self.connection = None;
            }
            return result;
        }
        self.connect(id).await
    }

    pub(crate) fn published(&self, id: &str, activity: &Value) -> bool {
        self.id == id
            && self
                .connection
                .as_ref()
                .and_then(|session| session.published.as_ref())
                == Some(activity)
    }

    pub async fn publish(&mut self, id: &str, activity: Value) -> Result<(), Error> {
        if !valid_id(id) {
            return Err(Error::Application);
        }
        if self.id != id {
            let _ = self.clear().await;
            self.connection = None;
        }
        self.connect(id).await?;
        let connection = self.connection.as_mut().expect("connected");
        // SET_ACTIVITY already waits for a nonce-matched acknowledgement.
        let result = limit(connection.set(Some(activity))).await;
        if result.is_err() {
            self.connection = None;
        }
        result
    }

    pub fn application_name(&self, id: &str) -> Option<&str> {
        (self.id == id)
            .then(|| self.connection.as_ref()?.reported_name.as_deref())
            .flatten()
    }

    pub async fn clear(&mut self) -> Result<(), Error> {
        if let Some(connection) = &mut self.connection {
            let result = limit(connection.set(None)).await;
            if result.is_err() {
                self.connection = None;
            }
            return result;
        }
        Ok(())
    }

    async fn connect(&mut self, id: &str) -> Result<(), Error> {
        if self.connection.is_some() {
            return Ok(());
        }
        if !valid_id(id) {
            return Err(Error::Application);
        }
        self.connection = Some(limit(async { Session::handshake(open().await?, id).await }).await?);
        self.id = id.to_owned();
        Ok(())
    }
}

async fn limit<T>(future: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    tokio::time::timeout(DEADLINE, future)
        .await
        .map_err(|_| Error::Disconnected)?
}

#[cfg(unix)]
async fn open() -> Result<Ipc, Error> {
    use std::path::PathBuf;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let temporary = ["TMPDIR", "TMP", "TEMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .chain([std::env::temp_dir(), PathBuf::from("/tmp")]);
    open_unix(runtime, temporary).await
}

#[cfg(unix)]
fn peer_is_user(connection: &Ipc, uid: u32) -> bool {
    connection.peer_cred().is_ok_and(|peer| peer.uid() == uid)
}

#[cfg(unix)]
async fn open_unix(
    runtime: Option<std::path::PathBuf>,
    temporary: impl IntoIterator<Item = std::path::PathBuf>,
) -> Result<Ipc, Error> {
    use std::collections::HashSet;
    let mut directories: Vec<_> = runtime.iter().cloned().chain(temporary).collect();
    if cfg!(target_os = "linux") {
        let sandboxed: Vec<_> = directories
            .iter()
            .flat_map(|dir| {
                [
                    dir.join("app/com.discordapp.Discord"),
                    dir.join("snap.discord"),
                ]
            })
            .collect();
        directories.extend(sandboxed);
        // Vesktop exposes its Flatpak socket inside the host runtime directory.
        directories.extend(runtime.map(|dir| dir.join(".flatpak/dev.vencord.Vesktop/xdg-run")));
    }
    // Shared temporary directories can contain sockets belonging to other
    // users. Check the connected peer before sending any Discord frames.
    // SAFETY: geteuid has no arguments or caller preconditions.
    let uid = unsafe { libc::geteuid() };
    let mut visited = HashSet::new();
    for directory in directories
        .into_iter()
        .filter(|dir| visited.insert(dir.clone()))
    {
        for index in 0..10 {
            if let Ok(connection) =
                Ipc::connect(directory.join(format!("discord-ipc-{index}"))).await
                && peer_is_user(&connection, uid)
            {
                return Ok(connection);
            }
        }
    }
    Err(Error::Unavailable)
}

#[cfg(windows)]
async fn open() -> Result<Ipc, Error> {
    for index in 0..10 {
        if let Ok(pipe) = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(format!(r"\\.\pipe\discord-ipc-{index}"))
        {
            return Ok(pipe);
        }
    }
    Err(Error::Unavailable)
}

struct Session<T> {
    stream: T,
    published: Option<Value>,
    application_id: String,
    reported_name: Option<String>,
}

impl<T: AsyncRead + AsyncWrite + Unpin> Session<T> {
    async fn handshake(stream: T, id: &str) -> Result<Self, Error> {
        let mut session = Self {
            stream,
            published: None,
            application_id: id.to_owned(),
            reported_name: None,
        };
        let handshake = json!({"v": 1, "client_id": id});
        write_frame(&mut session.stream, 0, &encode(&handshake)?).await?;
        let reply = session.reply(None).await?;
        if reply["cmd"] != "DISPATCH" || reply["evt"] != "READY" {
            return Err(Error::Rejected);
        }
        Ok(session)
    }

    async fn ping(&mut self) -> Result<(), Error> {
        let ping = encode(&json!({"nonce": Uuid::new_v4().to_string()}))?;
        write_frame(&mut self.stream, 3, &ping).await?;
        loop {
            let (opcode, body) = read_frame(&mut self.stream).await?;
            match opcode {
                4 if body == ping => return Ok(()),
                3 => write_frame(&mut self.stream, 4, &body).await?,
                2 => return Err(Error::Disconnected),
                1 => continue,
                _ => return Err(Error::Frame),
            }
        }
    }

    async fn set(&mut self, activity: Option<Value>) -> Result<(), Error> {
        if self.published == activity {
            return Ok(());
        }
        if let Some(activity) = &activity {
            validate_button(activity)?;
        }
        let nonce = Uuid::new_v4().to_string();
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": nonce,
        });
        write_frame(&mut self.stream, 1, &encode(&command)?).await?;
        let reply = self.reply(Some(&nonce)).await?;
        if reply["evt"] == "ERROR" || reply["cmd"] != "SET_ACTIVITY" {
            return Err(Error::Rejected);
        }
        if activity.is_some() {
            // Prefer the application's name returned by the acknowledged RPC
            // activity, when supplied. Never infer a custom app name from its ID.
            let data = &reply["data"];
            let matches_app = data.get("application_id").is_none_or(|value| {
                value.as_str().is_some_and(|id| id == self.application_id)
                    || value
                        .as_u64()
                        .is_some_and(|id| id.to_string() == self.application_id)
            });
            if matches_app
                && let Some(name) = data["name"].as_str().filter(|name| {
                    !name.trim().is_empty()
                        && name.len() <= 128
                        && !name.chars().any(char::is_control)
                })
            {
                self.reported_name = Some(name.to_owned());
            }
        }
        self.published = activity;
        Ok(())
    }

    async fn reply(&mut self, nonce: Option<&str>) -> Result<Value, Error> {
        loop {
            let (opcode, body) = read_frame(&mut self.stream).await?;
            match opcode {
                1 => {
                    let body: Value = serde_json::from_slice(&body).map_err(|_| Error::Frame)?;
                    if nonce.is_none() || body["nonce"].as_str() == nonce {
                        return Ok(body);
                    }
                }
                3 => write_frame(&mut self.stream, 4, &body).await?,
                2 => return Err(Error::Disconnected),
                _ => return Err(Error::Frame),
            }
        }
    }
}

fn validate_button(activity: &Value) -> Result<(), Error> {
    for button in activity["buttons"].as_array().into_iter().flatten() {
        let url = button["url"]
            .as_str()
            .and_then(|url| Url::parse(url).ok())
            .ok_or(Error::Frame)?;
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Frame);
        }
    }
    Ok(())
}

fn encode(value: &Value) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::Frame)
}

async fn write_frame(
    stream: &mut (impl AsyncWrite + Unpin),
    opcode: u32,
    body: &[u8],
) -> Result<(), Error> {
    if body.len() > FRAME_LIMIT {
        return Err(Error::Frame);
    }
    stream.write_u32_le(opcode).await?;
    stream.write_u32_le(body.len() as u32).await?;
    stream.write_all(body).await?;
    Ok(())
}

async fn read_frame(stream: &mut (impl AsyncRead + Unpin)) -> Result<(u32, Vec<u8>), Error> {
    let opcode = stream.read_u32_le().await?;
    let length = stream.read_u32_le().await? as usize;
    if length > FRAME_LIMIT {
        return Err(Error::Frame);
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    Ok((opcode, body))
}

#[cfg(all(test, unix))]
pub(crate) fn recording_session(id: &str) -> (Discord, tokio::task::JoinHandle<Vec<u32>>) {
    let (stream, mut peer) = Ipc::pair().unwrap();
    let discord = Discord {
        id: id.to_owned(),
        connection: Some(Session {
            stream,
            published: None,
            application_id: id.to_owned(),
            reported_name: None,
        }),
    };
    let recorder = tokio::spawn(async move {
        let mut frames = Vec::new();
        while let Ok((opcode, body)) = read_frame(&mut peer).await {
            frames.push(opcode);
            match opcode {
                3 => write_frame(&mut peer, 4, &body).await.unwrap(),
                1 => {
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    let reply = json!({"cmd": "SET_ACTIVITY", "nonce": request["nonce"]});
                    write_frame(&mut peer, 1, &encode(&reply).unwrap())
                        .await
                        .unwrap();
                }
                _ => panic!("unexpected opcode {opcode}"),
            }
        }
        frames
    });
    (discord, recorder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn discord_socket_must_belong_to_the_current_user() {
        let runtime = tempfile::tempdir().unwrap();
        let _listener =
            tokio::net::UnixListener::bind(runtime.path().join("discord-ipc-3")).unwrap();
        let stream = open_unix(None, [runtime.path().to_owned()]).await.unwrap();
        let peer = stream.peer_cred().unwrap();
        assert!(peer_is_user(&stream, peer.uid()));
        assert!(!peer_is_user(&stream, peer.uid().wrapping_add(1)));
    }

    #[cfg(target_os = "linux")]
    fn bind_socket(runtime: &std::path::Path, relative: &str) -> tokio::net::UnixListener {
        let path = runtime.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        tokio::net::UnixListener::bind(path).unwrap()
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn finds_vesktop_flatpak_without_a_compatibility_symlink() {
        let runtime = tempfile::tempdir().unwrap();
        let socket = bind_socket(
            runtime.path(),
            ".flatpak/dev.vencord.Vesktop/xdg-run/discord-ipc-7",
        );

        let stream = open_unix(Some(runtime.path().to_owned()), [])
            .await
            .unwrap();
        let reply = async {
            let (mut peer, _) = socket.accept().await.unwrap();
            assert_eq!(read_frame(&mut peer).await.unwrap().0, 0);
            write_frame(&mut peer, 1, br#"{"cmd":"DISPATCH","evt":"READY"}"#)
                .await
                .unwrap();
        };
        let (session, ()) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(Session::handshake(stream, MOVIE_ID), reply)
        })
        .await
        .unwrap();
        assert!(session.is_ok());
        assert!(!runtime.path().join("discord-ipc-0").exists());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn prefers_existing_discord_sockets_over_vesktop_flatpak() {
        for path in [
            "discord-ipc-8",
            "app/com.discordapp.Discord/discord-ipc-4",
            "snap.discord/discord-ipc-5",
        ] {
            let runtime = tempfile::tempdir().unwrap();
            let _official = bind_socket(runtime.path(), path);
            let _vesktop = bind_socket(
                runtime.path(),
                ".flatpak/dev.vencord.Vesktop/xdg-run/discord-ipc-0",
            );

            let stream = open_unix(Some(runtime.path().to_owned()), [])
                .await
                .unwrap();
            assert_eq!(
                stream.peer_addr().unwrap().as_pathname(),
                Some(runtime.path().join(path).as_path()),
            );
        }
    }

    #[tokio::test]
    async fn handshake_ping_publish_deduplicate_and_clear() {
        let (client, mut server) = tokio::io::duplex(4096);
        let rpc = async {
            let mut client = Session::handshake(client, MOVIE_ID).await.unwrap();
            client.ping().await.unwrap();
            let activity = json!({"details": "Fixture"});
            client.set(Some(activity.clone())).await.unwrap();
            assert_eq!(client.reported_name.as_deref(), Some("Fixture App"));
            client.set(Some(activity)).await.unwrap();
            client.set(None).await.unwrap();
        };
        let fixture = async {
            let (opcode, body) = read_frame(&mut server).await.unwrap();
            assert_eq!(opcode, 0);
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["client_id"], MOVIE_ID);
            write_frame(&mut server, 1, br#"{"cmd":"DISPATCH","evt":"READY"}"#)
                .await
                .unwrap();
            let (opcode, body) = read_frame(&mut server).await.unwrap();
            assert_eq!(opcode, 3);
            write_frame(&mut server, 3, b"fixture ping").await.unwrap();
            let pong = read_frame(&mut server).await.unwrap();
            assert_eq!(pong, (4, b"fixture ping".to_vec()));
            write_frame(&mut server, 4, &body).await.unwrap();
            for expected in [json!({"details":"Fixture"}), Value::Null] {
                let (opcode, body) = read_frame(&mut server).await.unwrap();
                assert_eq!(opcode, 1);
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["cmd"], "SET_ACTIVITY");
                assert_eq!(body["args"]["activity"], expected);
                let ack = encode(&json!({"cmd":"SET_ACTIVITY","nonce": body["nonce"],
                    "data":{"name":"Fixture App","application_id":MOVIE_ID}}))
                .unwrap();
                write_frame(&mut server, 1, &ack).await.unwrap();
            }
        };
        tokio::time::timeout(DEADLINE, async {
            tokio::join!(rpc, fixture);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn reconnects_never_reuse_a_rejected_or_disconnected_activity() {
        let activity = json!({"details": "Fixture"});
        for _ in 0..32 {
            let (client, mut server) = tokio::io::duplex(2048);
            let rpc = async {
                let mut session = Session::handshake(client, MOVIE_ID).await.unwrap();
                assert!(matches!(
                    session.set(Some(activity.clone())).await,
                    Err(Error::Rejected)
                ));
                assert!(session.published.is_none());
                assert!(session.reported_name.is_none());
                session.set(Some(activity.clone())).await.unwrap();
                assert_eq!(session.published.as_ref(), Some(&activity));
                assert!(matches!(session.set(None).await, Err(Error::Disconnected)));
            };
            let fixture = async {
                assert_eq!(read_frame(&mut server).await.unwrap().0, 0);
                write_frame(&mut server, 1, br#"{"cmd":"DISPATCH","evt":"READY"}"#)
                    .await
                    .unwrap();
                for evt in [json!("ERROR"), Value::Null] {
                    let (opcode, body) = read_frame(&mut server).await.unwrap();
                    assert_eq!(opcode, 1);
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(request["args"]["activity"], activity);
                    // A late success from an earlier command must not win.
                    write_frame(
                        &mut server,
                        1,
                        br#"{"cmd":"SET_ACTIVITY","nonce":"old","data":{"name":"Stale"}}"#,
                    )
                    .await
                    .unwrap();
                    let ack = json!({"cmd":"SET_ACTIVITY","evt":evt,"nonce":request["nonce"]});
                    write_frame(&mut server, 1, &encode(&ack).unwrap())
                        .await
                        .unwrap();
                }
                let (_, body) = read_frame(&mut server).await.unwrap();
                let clear: Value = serde_json::from_slice(&body).unwrap();
                assert!(clear["args"]["activity"].is_null());
                write_frame(&mut server, 2, b"{}").await.unwrap();
            };
            tokio::time::timeout(DEADLINE, async { tokio::join!(rpc, fixture) })
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn rejects_oversized_frames_before_reading_body() {
        let (mut client, mut server) = tokio::io::duplex(32);
        server.write_u32_le(1).await.unwrap();
        server.write_u32_le(FRAME_LIMIT as u32 + 1).await.unwrap();
        assert!(matches!(read_frame(&mut client).await, Err(Error::Frame)));
    }
}
