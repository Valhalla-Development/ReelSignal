use reelsignal_core::{Source, engine::Handle, nuvio::Event};
use serde::Serialize;
use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Manager, State};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::timeout,
};
mod advertise;
pub(crate) mod lan;
mod pairing;
pub(crate) mod stremio;
use pairing::Pairing;

const TIMEOUT: Duration = Duration::from_secs(2);
const MANIFEST: &str = r#"{"id":"org.valhalladev.reelsignal.nuvio","version":"0.0.1","name":"ReelSignal","description":"Share playback with ReelSignal on your private network.","resources":["player"],"types":["movie","series"],"idPrefixes":["tt"],"catalogs":[]}"#;

#[derive(Default)]
pub struct Receiver(Mutex<ReceiverState>);

#[derive(Default)]
struct ReceiverState {
    session: Option<Session>,
    saved_link: Option<String>,
    fixed_addresses: bool,
    issue: Option<&'static str>,
}

fn pairing_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|path| path.join("nuvio-pairing.json"))
        .map_err(|_| "Could not find the private Nuvio settings folder.".into())
}

struct Session {
    task: tokio::task::JoinHandle<()>,
    link: String,
    local: Ipv4Addr,
    peer: Ipv4Addr,
    manifest_fetched: Arc<AtomicBool>,
    advertisement: Option<advertise::Advertisement>,
}

impl Session {
    fn healthy(&self) -> bool {
        !self.task.is_finished()
            && self
                .advertisement
                .as_ref()
                .is_none_or(advertise::Advertisement::healthy)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingState {
    Disconnected,
    WaitingForInstall,
    WaitingForPlayback,
    Unavailable,
    Connected,
}

fn pairing_state(manifest_fetched: bool, connected: bool) -> PairingState {
    if connected {
        PairingState::Connected
    } else if manifest_fetched {
        PairingState::WaitingForPlayback
    } else {
        PairingState::WaitingForInstall
    }
}

#[derive(Serialize)]
pub struct PairingStatus {
    phase: PairingState,
    link: Option<String>,
    fixed_addresses: bool,
    issue: Option<&'static str>,
}

#[tauri::command]
pub async fn nuvio_status(
    receiver: State<'_, Receiver>,
    engine: State<'_, Handle>,
) -> Result<PairingStatus, String> {
    Ok(receiver_status(
        &*receiver.0.lock().await,
        &engine,
        Source::Nuvio,
    ))
}

fn receiver_status(state: &ReceiverState, engine: &Handle, source: Source) -> PairingStatus {
    let Some(session) = state.session.as_ref().filter(|session| session.healthy()) else {
        let issue = state.issue.or(state
            .session
            .as_ref()
            .map(|_| "Receiver stopped. Reopen ReelSignal to retry this link."));
        return PairingStatus {
            phase: if issue.is_some() {
                PairingState::Unavailable
            } else {
                PairingState::Disconnected
            },
            link: state.saved_link.clone(),
            fixed_addresses: state.fixed_addresses,
            issue,
        };
    };
    let connected = engine.snapshot().services[&source].connected;
    PairingStatus {
        phase: pairing_state(session.manifest_fetched.load(Ordering::Relaxed), connected),
        link: Some(session.link.clone()),
        fixed_addresses: state.fixed_addresses,
        issue: None,
    }
}

#[tauri::command]
pub async fn start_nuvio(
    app: AppHandle,
    receiver: State<'_, Receiver>,
    engine: State<'_, Handle>,
    local: String,
    tv: String,
    local_fallback: Option<Ipv4Addr>,
    tv_fallback: Option<Ipv4Addr>,
) -> Result<String, String> {
    let (local_candidates, peer_candidates) =
        tokio::join!(lan::private_addresses(&local), lan::private_addresses(&tv));
    let (local_name, peer_name, local, tv) = match (local_fallback, tv_fallback) {
        (Some(local_ip), Some(peer_ip)) if lan::valid_route(local_ip, peer_ip) => {
            // The user selected a specific discovered device and LAN. Retain
            // each hostname only if it still resolves to that selection.
            let local_name = if local_candidates.contains(&local_ip) {
                local
            } else {
                local_ip.to_string()
            };
            let peer_name = if peer_candidates.contains(&peer_ip) {
                tv
            } else {
                peer_ip.to_string()
            };
            (local_name, peer_name, local_ip, peer_ip)
        }
        (None, None) => {
            if local_candidates.is_empty() {
                return Err("Choose this computer’s private LAN address.".into());
            }
            let (local_ip, peer_ip) =
                lan::routed_pair(&local_candidates, &peer_candidates, None, lan::valid_route)
                    .ok_or("Choose a private playback device address on the same LAN.")?;
            (local, tv, local_ip, peer_ip)
        }
        _ => {
            return Err(
                "Choose a computer and playback device address on the same private LAN.".into(),
            );
        }
    };
    if engine.snapshot().demo {
        return Err("The Nuvio receiver is disabled in demo mode.".into());
    }
    let path = pairing_path(&app)?;
    let mut state = receiver.0.lock().await;
    if state.session.is_some() || state.issue.is_some() || path.exists() {
        return Err("Disconnect the saved pairing before starting a new one.".into());
    }
    if !lan::valid_route(local, tv) {
        return Err(
            "Choose a computer and playback device address on the same private LAN.".into(),
        );
    }
    let listener = TcpListener::bind((local, 0))
        .await
        .map_err(|_| "Could not listen on that address. Use this computer’s LAN address.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not read the receiver address.")?
        .port();
    let mut pairing = Pairing::new(local, tv, port).with_hosts(&local_name, &peer_name);
    // An explicitly entered address stays exactly as requested. Automatic
    // setup prefers a verified OS hostname, then a dedicated advertised name.
    let advertisement = if local_fallback.is_some() && pairing.local_host.is_none() {
        let hostname = advertise::new_hostname();
        let advertised = advertise::Advertisement::start(&hostname, local, port).await;
        if advertised.is_some() {
            pairing.local_host = Some(hostname);
            pairing.advertise_local = true;
        }
        advertised
    } else {
        None
    };
    pairing
        .save(&path)
        .map_err(|_| "Could not save the private Nuvio pairing.")?;
    if let Err(error) = engine.tracking_receiver(Source::Nuvio, true).await {
        let _ = Pairing::forget(&path);
        return Err(error);
    }
    let link = pairing.link();
    state.saved_link = Some(link.clone());
    state.fixed_addresses = pairing.local_host.is_none() || pairing.peer_host.is_none();
    state.session = Some(start_listener(
        listener,
        pairing,
        engine.inner().clone(),
        Endpoint::Nuvio,
        false,
        advertisement,
    ));
    Ok(link)
}

pub async fn restore(app: AppHandle) {
    let Ok(path) = pairing_path(&app) else {
        return;
    };
    // Recover boundedly after sleep, temporary port conflicts, or DHCP changes.
    // Unpaired installs do not perform LAN/DNS lookups.
    loop {
        let healthy = reconcile_saved(&app, &path).await;
        tokio::time::sleep(Duration::from_secs(if healthy { 30 } else { 5 })).await;
    }
}

async fn reconcile_saved(app: &AppHandle, path: &std::path::Path) -> bool {
    let receiver = app.state::<Receiver>();
    let engine = app.state::<Handle>();
    let saved = Pairing::load(path);
    // DNS can take time. Resolve outside the mutex so the tray stays responsive.
    let resolved = match &saved {
        Ok(Some(pairing)) => pairing.resolved().await,
        _ => None,
    };
    let mut state = receiver.0.lock().await;
    // Disconnect/reconnect may have occurred during resolution. Never start
    // a revoked token or overwrite a newly paired receiver.
    if let Ok(current) = &saved {
        if Pairing::load(path).ok().as_ref() != Some(current) {
            return true;
        }
    } else if Pairing::load(path).is_ok() {
        return true;
    }
    let pairing = match saved {
        Ok(Some(pairing)) => pairing,
        Ok(None) => {
            if let Some(session) = state.session.take() {
                session.task.abort();
                let _ = session.task.await;
                let _ = engine.tracking_receiver(Source::Nuvio, false).await;
            }
            state.saved_link = None;
            state.fixed_addresses = false;
            state.issue = None;
            return true;
        }
        Err(_) => {
            if let Some(session) = state.session.take() {
                session.task.abort();
                let _ = session.task.await;
                let _ = engine.tracking_receiver(Source::Nuvio, false).await;
            }
            state.issue = Some("Could not read the saved Nuvio pairing.");
            return false;
        }
    };
    state.saved_link = Some(pairing.link());
    state.fixed_addresses = pairing.local_host.is_none() || pairing.peer_host.is_none();
    if let (Some(session), Some(resolved)) = (&state.session, &resolved)
        && session.healthy()
        && session.local == resolved.local
        && session.peer == resolved.tv
        && session.link == resolved.link()
    {
        return true;
    }
    if let Some(session) = state.session.take() {
        session.task.abort();
        let _ = session.task.await;
        let _ = engine.tracking_receiver(Source::Nuvio, false).await;
    }
    let Some(pairing) = resolved else {
        state.issue = Some("Saved network is unavailable. Retrying the same private link.");
        return false;
    };
    let listener = match TcpListener::bind((pairing.local, pairing.port)).await {
        Ok(listener) => listener,
        Err(_) => {
            state.issue =
                Some("Saved address or port is unavailable. Retrying the same private link.");
            return false;
        }
    };
    let advertisement = if pairing.advertise_local {
        let Some(hostname) = pairing.local_host.as_deref() else {
            return false;
        };
        let Some(advertised) =
            advertise::Advertisement::start(hostname, pairing.local, pairing.port).await
        else {
            state.issue = Some("Saved network is unavailable. Retrying the same private link.");
            return false;
        };
        Some(advertised)
    } else {
        None
    };
    if engine.tracking_receiver(Source::Nuvio, true).await.is_err() {
        state.issue = Some("Could not start the saved Nuvio receiver. Retrying.");
        return false;
    }
    state.issue = None;
    state.session = Some(start_listener(
        listener,
        pairing,
        engine.inner().clone(),
        Endpoint::Nuvio,
        true,
        advertisement,
    ));
    true
}

fn start_listener(
    listener: TcpListener,
    pairing: Pairing,
    engine: Handle,
    endpoint: Endpoint,
    restored: bool,
    advertisement: Option<advertise::Advertisement>,
) -> Session {
    let link = pairing.link();
    let manifest_fetched = Arc::new(AtomicBool::new(restored));
    let task = tokio::spawn(serve(
        listener,
        pairing.tv,
        pairing.token,
        engine,
        Arc::clone(&manifest_fetched),
        endpoint,
    ));
    Session {
        task,
        link,
        local: pairing.local,
        peer: pairing.tv,
        manifest_fetched,
        advertisement,
    }
}

#[tauri::command]
pub async fn stop_nuvio(
    app: AppHandle,
    receiver: State<'_, Receiver>,
    engine: State<'_, Handle>,
) -> Result<(), String> {
    let mut state = receiver.0.lock().await;
    Pairing::forget(&pairing_path(&app)?)
        .map_err(|_| "Could not remove the saved Nuvio pairing.")?;
    state.issue = None;
    state.saved_link = None;
    state.fixed_addresses = false;
    if let Some(session) = state.session.take() {
        session.task.abort();
        let _ = session.task.await;
    }
    engine.tracking_receiver(Source::Nuvio, false).await?;
    Ok(())
}

async fn serve(
    listener: TcpListener,
    tv: Ipv4Addr,
    pair: String,
    engine: Handle,
    manifest_fetched: Arc<AtomicBool>,
    endpoint: Endpoint,
) {
    let (send_event, mut events) = tokio::sync::mpsc::channel(32);
    let receive_http = async {
        while let Ok((stream, remote)) = listener.accept().await {
            if remote.ip() == IpAddr::V4(tv)
                && matches!(
                    timeout(
                        TIMEOUT,
                        respond(stream, &pair, endpoint, async |event| send_event
                            .try_send((event, tokio::time::Instant::now(), reelsignal_core::now()))
                            .is_ok())
                    )
                    .await,
                    Ok(Ok(true))
                )
            {
                manifest_fetched.store(true, Ordering::Relaxed);
            }
        }
    };
    let process_events = async {
        while let Some((event, received_at, seconds)) = events.recv().await {
            let _ = engine
                .tracking_event(endpoint.source(), event, received_at, seconds)
                .await;
        }
    };
    tokio::select! { () = receive_http => {}, () = process_events => {} }
    let _ = engine.tracking_receiver(endpoint.source(), false).await;
}

#[derive(Clone, Copy)]
enum Endpoint {
    Nuvio,
    Stremio(u16),
}

impl Endpoint {
    fn source(self) -> Source {
        match self {
            Self::Nuvio => Source::Nuvio,
            Self::Stremio(_) => Source::Stremio,
        }
    }
}

enum Request {
    Manifest,
    Playback(Event),
    Preflight,
}

#[cfg(test)]
fn request(bytes: &[u8], pair: &str) -> Option<Request> {
    scoped_request(bytes, pair, Endpoint::Nuvio).map(|(request, _)| request)
}

fn scoped_request(
    bytes: &[u8],
    pair: &str,
    endpoint: Endpoint,
) -> Option<(Request, Option<&'static str>)> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    let consumed = match request.parse(bytes).ok()? {
        httparse::Status::Complete(count) => count,
        httparse::Status::Partial => return None,
    };
    if consumed != bytes.len()
        || request.headers.iter().any(|header| {
            header.name.eq_ignore_ascii_case("Transfer-Encoding")
                || (header.name.eq_ignore_ascii_case("Content-Length") && header.value != b"0")
        })
    {
        return None;
    }
    let path = request.path?.strip_prefix('/')?;
    let (token, path) = path.split_once('/')?;
    if token != pair {
        return None;
    }
    let cors = match endpoint {
        Endpoint::Nuvio => None,
        Endpoint::Stremio(port) => {
            let header = |name: &str| {
                let mut values = request
                    .headers
                    .iter()
                    .filter(|header| header.name.eq_ignore_ascii_case(name));
                values
                    .next()
                    .filter(|_| values.next().is_none())
                    .map(|header| header.value)
            };
            if header("Host")? != format!("127.0.0.1:{port}").as_bytes() {
                return None;
            }
            let origin = header("Origin");
            // Known official web clients and local Stremio shell proxy only.
            // No wildcard; duplicate headers and any other origin fail closed.
            let cors = match origin {
                Some(b"https://web.stremio.com") => Some("https://web.stremio.com"),
                Some(b"https://app.strem.io") => Some("https://app.strem.io"),
                Some(b"http://127.0.0.1:11470") => Some("http://127.0.0.1:11470"),
                Some(b"http://localhost:11470") => Some("http://localhost:11470"),
                None if !request
                    .headers
                    .iter()
                    .any(|header| header.name.eq_ignore_ascii_case("Origin")) =>
                {
                    None
                }
                _ => return None,
            };
            if request.method == Some("OPTIONS")
                && cors.is_some()
                && header("Access-Control-Request-Method") == Some(b"GET")
                && (path == "manifest.json" || path.starts_with("player/"))
            {
                return Some((Request::Preflight, cors));
            }
            cors
        }
    };
    if request.method != Some("GET") {
        return None;
    }
    if path == "manifest.json" {
        return Some((Request::Manifest, cors));
    }
    let mut parts = path.strip_prefix("player/")?.split('/');
    let event = Event::parse(parts.next()?, parts.next()?, parts.next()?)?;
    parts
        .next()
        .is_none()
        .then_some((Request::Playback(event), cors))
}

async fn respond(
    mut stream: TcpStream,
    pair: &str,
    endpoint: Endpoint,
    playback: impl AsyncFnOnce(Event) -> bool,
) -> io::Result<bool> {
    let mut bytes = [0; 8192];
    let mut read = 0;
    loop {
        let count = stream.read(&mut bytes[read..]).await?;
        read += count;
        if count == 0 || read == bytes.len() || bytes[..read].windows(4).any(|b| b == b"\r\n\r\n") {
            break;
        }
    }
    let (status, body, manifest, cors) = match scoped_request(&bytes[..read], pair, endpoint) {
        Some((Request::Manifest, cors)) => (
            "200 OK",
            match endpoint {
                Endpoint::Nuvio => MANIFEST,
                Endpoint::Stremio(_) => stremio::MANIFEST,
            },
            true,
            cors,
        ),
        Some((Request::Preflight, cors)) => ("204 No Content", "", false, cors),
        Some((Request::Playback(event), cors)) => {
            let status = if playback(event).await {
                "200 OK"
            } else {
                "503 Service Unavailable"
            };
            (status, "{}", false, cors)
        }
        _ => ("404 Not Found", "{}", false, None),
    };
    let cors_headers = cors.map(|origin| format!(
        "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Methods: GET\r\nAccess-Control-Allow-Private-Network: true\r\nVary: Origin\r\n"
    )).unwrap_or_default();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\n{cors_headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stremio_accepts_its_own_loopback_link_and_restricts_browser_access() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoint = Endpoint::Stremio(port);
        let worker = tokio::spawn(async move {
            for _ in 0..6 {
                let (stream, peer) = listener.accept().await.unwrap();
                assert!(peer.ip().is_loopback());
                respond(stream, "stremio-test-token", endpoint, async |event| {
                    assert_eq!(event.id, "tt1234567");
                    true
                })
                .await
                .unwrap();
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let manifest = format!("{base}/stremio-test-token/manifest.json");
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(TIMEOUT)
            .build()
            .unwrap();
        let correct_origin = "https://web.stremio.com";
        let installed = client
            .get(&manifest)
            .header("Origin", correct_origin)
            .send()
            .await
            .unwrap();
        assert_eq!(
            installed.headers()["access-control-allow-origin"],
            correct_origin
        );
        let content: serde_json::Value = installed.json().await.unwrap();
        assert_eq!(content["id"], "org.valhalladev.reelsignal.stremio");

        let preflight = client
            .request(reqwest::Method::OPTIONS, &manifest)
            .header("Origin", correct_origin)
            .header("Access-Control-Request-Method", "GET")
            .send()
            .await
            .unwrap();
        assert_eq!(preflight.status(), 204);
        assert_eq!(
            preflight.headers()["access-control-allow-private-network"],
            "true"
        );
        for blocked in [
            client
                .get(&manifest)
                .header("Origin", "https://untrusted.test"),
            client.get(&manifest).header("Host", "not-loopback.test"),
            client.get(format!("{base}/nuvio-test-token/manifest.json")),
        ] {
            let response = blocked.send().await.unwrap();
            assert_eq!(response.status(), 404);
            assert!(
                !response
                    .headers()
                    .contains_key("access-control-allow-origin")
            );
        }
        let event = client.get(format!("{base}/stremio-test-token/player/movie/tt1234567/action=start&currentTime=1000&duration=80000.json"))
            .send().await.unwrap();
        assert_eq!(event.status(), 200);
        worker.await.unwrap();
    }

    #[test]
    fn stremio_scopes_web_and_shell_origins_without_wildcard() {
        let endpoint = Endpoint::Stremio(53123);
        let request = |origin: &str| {
            format!(
                "GET /token/manifest.json HTTP/1.1\r\nHost: 127.0.0.1:53123\r\nOrigin: {origin}\r\n\r\n"
            )
        };
        for origin in [
            "https://web.stremio.com",
            "https://app.strem.io",
            "http://127.0.0.1:11470",
            "http://localhost:11470",
        ] {
            assert!(
                matches!(scoped_request(request(origin).as_bytes(), "token", endpoint),
                Some((Request::Manifest, Some(allowed))) if allowed == origin)
            );
        }
        for invalid in [
            "https://untrusted.test",
            "http://127.0.0.1:55555",
            "http://localhost:11470.evil.test",
            "null",
        ] {
            assert!(scoped_request(request(invalid).as_bytes(), "token", endpoint).is_none());
        }
        let duplicate = "GET /token/manifest.json HTTP/1.1\r\nHost: 127.0.0.1:53123\r\nOrigin: https://web.stremio.com\r\nOrigin: https://app.strem.io\r\n\r\n";
        assert!(scoped_request(duplicate.as_bytes(), "token", endpoint).is_none());
    }

    #[test]
    fn relaunch_preserves_manifest_and_player_route_until_explicit_disconnect() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("pairing.json");
        assert!(Pairing::load(&path).unwrap().is_none());
        let installed = Pairing::new(
            Ipv4Addr::new(10, 42, 0, 10),
            Ipv4Addr::new(10, 42, 0, 20),
            52704,
        );
        installed.save(&path).unwrap();
        let restored = Pairing::load(&path).unwrap().unwrap();
        assert_eq!(installed.link(), restored.link());
        assert_eq!(
            (restored.local, restored.tv, restored.port),
            (installed.local, installed.tv, installed.port)
        );
        assert!(matches!(
            pairing_state(true, false),
            PairingState::WaitingForPlayback
        ));
        let get = |path| format!("GET {path} HTTP/1.1\r\nHost: fixture\r\n\r\n");
        let manifest = get(format!("/{}/manifest.json", installed.token));
        let callback = get(format!(
            "/{}/player/series/tt1234567%3A1%3A2/action=start&currentTime=3000&duration=120000.json",
            installed.token
        ));
        assert!(matches!(
            request(manifest.as_bytes(), &restored.token),
            Some(Request::Manifest)
        ));
        assert!(matches!(
            request(callback.as_bytes(), &restored.token),
            Some(Request::Playback(_))
        ));
        let new_pairing = Pairing::new(installed.local, installed.tv, installed.port);
        assert!(new_pairing.save(&path).is_err());
        Pairing::forget(&path).unwrap();
        assert!(Pairing::load(&path).unwrap().is_none());
        new_pairing.save(&path).unwrap();
        assert_ne!(new_pairing.link(), installed.link());
        assert!(request(callback.as_bytes(), &new_pairing.token).is_none());
    }

    #[tokio::test]
    async fn saved_link_serves_its_manifest_and_callback_over_http() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("pairing.json");
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let pairing = Pairing::new(
            Ipv4Addr::new(10, 42, 0, 10),
            Ipv4Addr::new(10, 42, 0, 20),
            port,
        );
        pairing.save(&path).unwrap();
        let saved = Pairing::load(&path).unwrap().unwrap();
        let endpoint = format!("http://127.0.0.1:{}/{}", saved.port, saved.token);
        let worker = tokio::spawn(async move {
            let (manifest, _) = listener.accept().await.unwrap();
            assert!(
                respond(manifest, &saved.token, Endpoint::Nuvio, async |_| panic!(
                    "manifest routed as playback"
                ))
                .await
                .unwrap()
            );
            let (player, _) = listener.accept().await.unwrap();
            assert!(
                !respond(player, &saved.token, Endpoint::Nuvio, async |event| {
                    assert_eq!(event.id, "tt1234567:1:2");
                    true
                })
                .await
                .unwrap()
            );
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(TIMEOUT)
            .build()
            .unwrap();
        let manifest = client
            .get(format!("{endpoint}/manifest.json"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(manifest.text().await.unwrap(), MANIFEST);
        let callback = format!(
            "{endpoint}/player/series/tt1234567%3A1%3A2/action=start&currentTime=3000&duration=120000.json"
        );
        let response = client
            .get(callback)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(response.text().await.unwrap(), "{}");
        worker.await.unwrap();
    }

    #[test]
    fn manifest_request_and_confirmed_playback_have_distinct_states() {
        assert!(matches!(
            pairing_state(false, false),
            PairingState::WaitingForInstall
        ));
        assert!(matches!(
            pairing_state(true, false),
            PairingState::WaitingForPlayback
        ));
        assert!(matches!(pairing_state(true, true), PairingState::Connected));
    }

    #[test]
    fn only_the_paired_manifest_and_player_route_are_available() {
        let get = |path| format!("GET {path} HTTP/1.1\r\nHost: receiver\r\n\r\n");
        assert!(matches!(
            request(get("/token/manifest.json").as_bytes(), "token"),
            Some(Request::Manifest)
        ));
        assert!(matches!(request(get("/token/player/series/tt1234567%3A1%3A2/action=start&currentTime=1000&duration=12000.json").as_bytes(), "token"), Some(Request::Playback(_))));
        assert!(request(get("/other/manifest.json").as_bytes(), "token").is_none());
        assert!(
            request(
                get("/token/library/movie/tt1234567/action=watched.json").as_bytes(),
                "token"
            )
            .is_none()
        );
        assert!(request(b"POST /token/manifest.json HTTP/1.1\r\n\r\n", "token").is_none());
        assert!(
            request(
                b"GET /token/manifest.json HTTP/1.1\r\nContent-Length: 1\r\n\r\na",
                "token"
            )
            .is_none()
        );
    }
}
