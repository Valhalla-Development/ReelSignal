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
    sync::{Mutex, Notify},
    time::timeout,
};
mod advertise;
pub(crate) mod lan;
mod pairing;
use pairing::Pairing;

const TIMEOUT: Duration = Duration::from_secs(2);
const MANIFEST: &str = r#"{"id":"org.valhalladev.reelsignal.nuvio","version":"0.0.1","name":"ReelSignal","description":"Share playback with ReelSignal on your private network.","resources":["player"],"types":["movie","series"],"idPrefixes":["tt"],"catalogs":[]}"#;

#[derive(Default)]
pub struct Receiver {
    state: Mutex<ReceiverState>,
    retry: Arc<Notify>,
}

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
    stopped: Arc<AtomicBool>,
    link: String,
    local: Ipv4Addr,
    peer: Ipv4Addr,
    manifest_fetched: Arc<AtomicBool>,
    advertisement: Option<advertise::Advertisement>,
}

impl Session {
    fn healthy(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
            && !self.task.is_finished()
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
    PairedIdle,
    Unavailable,
    Connected,
}

fn pairing_state(manifest_fetched: bool, connected: bool, active: bool) -> PairingState {
    if connected && active {
        PairingState::Connected
    } else if connected {
        PairingState::PairedIdle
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
    let state = receiver.state.lock().await;
    if state
        .session
        .as_ref()
        .is_some_and(|session| !session.healthy())
    {
        receiver.retry.notify_one();
    }
    Ok(receiver_status(&state, &engine, Source::Nuvio))
}

fn receiver_status(state: &ReceiverState, engine: &Handle, source: Source) -> PairingStatus {
    let Some(session) = state.session.as_ref().filter(|session| session.healthy()) else {
        let issue = state.issue.or(state
            .session
            .as_ref()
            .map(|_| "Receiver stopped. Retrying the same private link."));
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
    let snapshot = engine.snapshot();
    let connected = snapshot.services[&source].connected;
    PairingStatus {
        phase: pairing_state(
            session.manifest_fetched.load(Ordering::Relaxed),
            connected,
            snapshot.nuvio_playback_active,
        ),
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
    crate::require_live_connections(&engine)?;
    let (local_candidates, peer_candidates) =
        tokio::join!(lan::private_addresses(&local), lan::private_addresses(&tv));
    let (local_name, peer_name, local, tv) = match (local_fallback, tv_fallback) {
        (Some(local_ip), Some(peer_ip)) => {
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
            let (local_ip, peer_ip) = lan::routed_pair(
                &local_candidates,
                &peer_candidates,
                None,
                lan::active_routes(),
            )
            .ok_or("Choose a private playback device address on the same LAN.")?;
            (local, tv, local_ip, peer_ip)
        }
        _ => {
            return Err(
                "Choose a computer and playback device address on the same private LAN.".into(),
            );
        }
    };
    let path = pairing_path(&app)?;
    let mut state = receiver.state.lock().await;
    if state.session.is_some() || state.issue.is_some() || path.exists() {
        return Err("Disconnect the saved pairing before starting a new one.".into());
    }
    // Revalidate just before binding, including explicit discovery selections.
    let reachable = lan::active_routes();
    if !reachable(local, tv) {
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
        false,
        advertisement,
        receiver.retry.clone(),
    ));
    Ok(link)
}

pub async fn restore(app: AppHandle) {
    let Ok(path) = pairing_path(&app) else {
        return;
    };
    // Recover boundedly after sleep, temporary port conflicts, or DHCP changes.
    // Unpaired installs do not perform LAN/DNS lookups.
    let receiver = app.state::<Receiver>();
    loop {
        let started = tokio::time::Instant::now();
        let healthy = reconcile_saved(&app, &path).await;
        if healthy {
            wait_for_recheck(&receiver.retry, started).await;
        } else {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}

async fn wait_for_recheck(retry: &Notify, started: tokio::time::Instant) {
    // Listener failure can be detected before the next DHCP check. Coalesce
    // repeated failures so an unavailable socket cannot spin the restore loop.
    if timeout(Duration::from_secs(30), retry.notified())
        .await
        .is_ok()
    {
        tokio::time::sleep_until(started + Duration::from_secs(5)).await;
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
    let mut state = receiver.state.lock().await;
    if matches!(saved, Ok(None)) && state.session.is_none() && state.issue.is_none() {
        return true;
    }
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
            state.saved_link = None;
            state.fixed_addresses = false;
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
        true,
        advertisement,
        receiver.retry.clone(),
    ));
    true
}

fn start_listener(
    listener: TcpListener,
    pairing: Pairing,
    engine: Handle,
    restored: bool,
    advertisement: Option<advertise::Advertisement>,
    retry: Arc<Notify>,
) -> Session {
    let link = pairing.link();
    let manifest_fetched = Arc::new(AtomicBool::new(restored));
    let fetched = Arc::clone(&manifest_fetched);
    let stopped = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&stopped);
    let task = tokio::spawn(async move {
        serve(listener, pairing.tv, pairing.token, engine, fetched).await;
        // A woken restore can run before JoinHandle::is_finished becomes true.
        signal.store(true, Ordering::Release);
        // Explicit disconnect aborts this task, so it cannot request a restart.
        retry.notify_one();
    });
    Session {
        task,
        stopped,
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
    crate::require_live_connections(&engine)?;
    let mut state = receiver.state.lock().await;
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
) {
    let (send_event, mut events) = tokio::sync::mpsc::channel(32);
    let receive_http = async {
        while let Ok((stream, remote)) = listener.accept().await {
            if remote.ip() == IpAddr::V4(tv)
                && matches!(
                    timeout(
                        TIMEOUT,
                        respond(stream, &pair, async |event| send_event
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
        let mut last_rejection = None;
        while let Some((incoming, received_at, seconds)) = events.recv().await {
            match incoming {
                Incoming::Playback(event) => {
                    last_rejection = None;
                    let _ = engine
                        .tracking_event(Source::Nuvio, event, received_at, seconds)
                        .await;
                }
                Incoming::Rejected(imdb) => {
                    // A broken heartbeat can repeat every 30 seconds. Keep
                    // the first diagnostic and coalesce repeated failures.
                    if last_rejection.as_ref().is_none_or(
                        |(previous, at): &(Option<String>, tokio::time::Instant)| {
                            *previous != imdb
                                || received_at.saturating_duration_since(*at)
                                    >= Duration::from_secs(60)
                        },
                    ) {
                        last_rejection = Some((imdb.clone(), received_at));
                        let _ = engine.tracking_rejected(imdb).await;
                    }
                }
            }
        }
    };
    tokio::select! { () = receive_http => {}, () = process_events => {} }
    let _ = engine.tracking_receiver(Source::Nuvio, false).await;
}

enum Request {
    Manifest,
    Playback(Event),
    RejectedPlayback(Option<String>),
}

enum Incoming {
    Playback(Event),
    Rejected(Option<String>),
}

fn request(bytes: &[u8], pair: &str) -> Option<Request> {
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
    if request.method != Some("GET") {
        return None;
    }
    if path == "manifest.json" {
        return Some(Request::Manifest);
    }
    let mut parts = path.strip_prefix("player/")?.split('/');
    let (kind, id, timing) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(kind), Some(id), Some(timing), None) => (kind, id, timing),
        _ => return Some(Request::RejectedPlayback(None)),
    };
    let Some(mut event) = Event::parse(kind, id, timing) else {
        // Only retain a validated public IMDb series ID from an authenticated
        // request. Never log the raw route, timing parameters or headers.
        let missing_episode = kind == "series"
            && id.strip_prefix("tt").is_some_and(|digits| {
                (7..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
            });
        return Some(Request::RejectedPlayback(
            missing_episode.then(|| id.to_owned()),
        ));
    };
    // The sender advertises its 30-second heartbeat on every playback event
    // when enabled for this add-on. Missing, ambiguous or unsupported values
    // retain legacy event-only behaviour.
    let mut heartbeat = request.headers.iter().filter(|header| {
        header
            .name
            .eq_ignore_ascii_case("X-Nuvio-Playback-Heartbeat")
    });
    event.heartbeat =
        heartbeat.next().is_some_and(|header| header.value == b"30") && heartbeat.next().is_none();
    Some(Request::Playback(event))
}

async fn respond(
    mut stream: TcpStream,
    pair: &str,
    playback: impl AsyncFnOnce(Incoming) -> bool,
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
    let (status, body, manifest) = match request(&bytes[..read], pair) {
        Some(Request::Manifest) => ("200 OK", MANIFEST, true),
        Some(Request::Playback(event)) => {
            let status = if playback(Incoming::Playback(event)).await {
                "200 OK"
            } else {
                "503 Service Unavailable"
            };
            (status, "{}", false)
        }
        Some(Request::RejectedPlayback(imdb)) => {
            let _ = playback(Incoming::Rejected(imdb)).await;
            ("404 Not Found", "{}", false)
        }
        _ => ("404 Not Found", "{}", false),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopped_listener_wakes_restore_without_waiting_for_the_next_network_scan() {
        let retry = Notify::new();
        let started = tokio::time::Instant::now() - Duration::from_secs(10);
        retry.notify_one();
        retry.notify_one();
        timeout(Duration::from_secs(1), wait_for_recheck(&retry, started))
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(10), retry.notified())
                .await
                .is_err()
        );
        retry.notify_one();
        assert!(
            timeout(
                Duration::from_millis(10),
                wait_for_recheck(&retry, tokio::time::Instant::now())
            )
            .await
            .is_err()
        );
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
            pairing_state(true, false, false),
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
                respond(manifest, &saved.token, async |_| panic!(
                    "manifest routed as playback"
                ))
                .await
                .unwrap()
            );
            let (player, _) = listener.accept().await.unwrap();
            assert!(
                !respond(player, &saved.token, async |event| {
                    let Incoming::Playback(event) = event else {
                        panic!("valid playback")
                    };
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

    #[tokio::test]
    async fn malformed_episode_returns_404_and_reports_only_a_public_id() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let worker = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            assert!(
                !respond(stream, "private-pairing-token", async |incoming| {
                    assert!(matches!(incoming, Incoming::Rejected(Some(id)) if id == "tt1234567"));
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
        let response = client.get(format!(
            "http://{address}/private-pairing-token/player/series/tt1234567/action=start&currentTime=0&duration=120000.json"
        )).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
        worker.await.unwrap();
        let get = |path| format!("GET {path} HTTP/1.1\r\nHost: receiver\r\n\r\n");
        assert!(
            request(
                get("/wrong/player/series/tt1234567/action=start.json").as_bytes(),
                "private-pairing-token"
            )
            .is_none()
        );
        assert!(matches!(
            request(
                get("/private-pairing-token/player/series/private-value/action=start.json")
                    .as_bytes(),
                "private-pairing-token"
            ),
            Some(Request::RejectedPlayback(None))
        ));
    }

    #[test]
    fn manifest_request_and_confirmed_playback_have_distinct_states() {
        assert!(matches!(
            pairing_state(false, false, false),
            PairingState::WaitingForInstall
        ));
        assert!(matches!(
            pairing_state(true, false, false),
            PairingState::WaitingForPlayback
        ));
        assert!(matches!(
            pairing_state(true, true, true),
            PairingState::Connected
        ));
        assert!(matches!(
            pairing_state(true, true, false),
            PairingState::PairedIdle
        ));
    }

    #[test]
    fn heartbeat_is_explicit_and_never_assumed_for_legacy_requests() {
        for (headers, expected) in [
            ("", false),
            ("X-Nuvio-Playback-Heartbeat: 30\r\n", true),
            ("x-nuvio-playback-heartbeat: 30\r\n", true),
            ("X-Nuvio-Playback-Heartbeat: 0\r\n", false),
            ("X-Nuvio-Playback-Heartbeat: 60\r\n", false),
            (
                "X-Nuvio-Playback-Heartbeat: 30\r\nX-Nuvio-Playback-Heartbeat: 0\r\n",
                false,
            ),
        ] {
            let bytes = format!(
                "GET /token/player/movie/tt1234567/action=pause&currentTime=1000&duration=120000.json HTTP/1.1\r\nHost: receiver\r\n{headers}\r\n"
            );
            let Some(Request::Playback(event)) = request(bytes.as_bytes(), "token") else {
                panic!("valid playback request")
            };
            assert_eq!(event.heartbeat, expected);
        }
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
