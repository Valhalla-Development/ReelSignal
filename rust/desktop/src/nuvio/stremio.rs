use super::{
    Endpoint, Pairing, PairingStatus, Receiver, ReceiverState, receiver_status, start_listener,
};
use reelsignal_core::{Source, engine::Handle};
use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::net::TcpListener;

pub(super) const MANIFEST: &str = r#"{"id":"org.valhalladev.reelsignal.stremio","version":"0.0.1","name":"ReelSignal for Stremio","description":"Share this computer’s playback with ReelSignal.","resources":["player"],"types":["movie","series"],"idPrefixes":["tt"],"catalogs":[]}"#;

#[derive(Default)]
pub struct Stremio(Receiver);

fn pairing_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|path| path.join("stremio-pairing.json"))
        .map_err(|_| "Could not find the private Stremio settings folder.".into())
}

#[tauri::command]
pub async fn stremio_status(
    stremio: State<'_, Stremio>,
    engine: State<'_, Handle>,
) -> Result<PairingStatus, String> {
    let state = stremio.inner().0.0.lock().await;
    Ok(receiver_status(&state, &engine, Source::Stremio))
}

#[tauri::command]
pub async fn start_stremio(
    app: AppHandle,
    stremio: State<'_, Stremio>,
    engine: State<'_, Handle>,
) -> Result<(), String> {
    if engine.snapshot().demo {
        return Err("The Stremio receiver is disabled in demo mode.".into());
    }
    let path = pairing_path(&app)?;
    let mut state = stremio.inner().0.0.lock().await;
    if state.session.is_some() || state.issue.is_some() || path.exists() {
        return Err("Disconnect the saved Stremio pairing before starting a new one.".into());
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "Could not listen on this computer.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not read the local port.")?
        .port();
    let pairing = Pairing::new(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, port);
    pairing
        .save(&path)
        .map_err(|_| "Could not save the private Stremio pairing.")?;
    if let Err(error) = engine.tracking_receiver(Source::Stremio, true).await {
        let _ = Pairing::forget(&path);
        return Err(error);
    }
    state.saved_link = Some(pairing.link());
    state.session = Some(start_listener(
        listener,
        pairing,
        engine.inner().clone(),
        Endpoint::Stremio(port),
        false,
        None,
    ));
    Ok(())
}

pub async fn restore(app: AppHandle) {
    let Ok(path) = pairing_path(&app) else {
        return;
    };
    let stremio = app.state::<Stremio>();
    let engine = app.state::<Handle>();
    loop {
        let healthy = {
            let mut state = stremio.inner().0.0.lock().await;
            reconcile_saved(&mut state, &path, &engine).await
        };
        tokio::time::sleep(Duration::from_secs(if healthy { 30 } else { 5 })).await;
    }
}

async fn bind_saved(pairing: &Pairing) -> std::io::Result<TcpListener> {
    // Keep the installed manifest and callback URL stable during a conflict.
    TcpListener::bind((Ipv4Addr::LOCALHOST, pairing.port)).await
}

async fn reconcile_saved(state: &mut ReceiverState, path: &Path, engine: &Handle) -> bool {
    // Connect/Disconnect share this lock; a retry cannot revive a revoked token.
    let saved = Pairing::load_loopback(path);
    if let Ok(Some(pairing)) = &saved
        && state
            .session
            .as_ref()
            .is_some_and(|session| !session.task.is_finished() && session.link == pairing.link())
    {
        return true;
    }
    if let Some(session) = state.session.take() {
        session.task.abort();
        let _ = session.task.await;
        let _ = engine.tracking_receiver(Source::Stremio, false).await;
    }
    let pairing = match saved {
        Ok(Some(pairing)) => pairing,
        Ok(None) => {
            state.issue = None;
            state.saved_link = None;
            return true;
        }
        Err(_) => {
            state.issue = Some("Could not read the saved Stremio pairing.");
            return false;
        }
    };
    state.saved_link = Some(pairing.link());
    let Ok(listener) = bind_saved(&pairing).await else {
        state.issue = Some("Saved Stremio port is in use. Retrying the same private link.");
        return false;
    };
    if engine
        .tracking_receiver(Source::Stremio, true)
        .await
        .is_err()
    {
        state.issue = Some("Could not start the saved Stremio receiver. Retrying.");
        return false;
    }
    let port = pairing.port;
    state.issue = None;
    state.session = Some(start_listener(
        listener,
        pairing,
        engine.clone(),
        Endpoint::Stremio(port),
        true,
        None,
    ));
    true
}

fn install_url(pairing: &Pairing) -> Option<String> {
    // Official Stremio SDK opens a loopback manifest with the stremio scheme.
    // Supply no arbitrary URL from the webview, and never open a LAN Nuvio link.
    if pairing.local != Ipv4Addr::LOCALHOST
        || pairing.tv != Ipv4Addr::LOCALHOST
        || pairing.port == 0
        || pairing.local_host.is_some()
        || pairing.peer_host.is_some()
        || pairing.token.len() != 32
        || !pairing.token.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "stremio://127.0.0.1:{}/{}/manifest.json",
        pairing.port, pairing.token
    ))
}

#[tauri::command]
pub async fn open_stremio_install(
    app: AppHandle,
    stremio: State<'_, Stremio>,
) -> Result<(), String> {
    let state = stremio.inner().0.0.lock().await;
    if !state
        .session
        .as_ref()
        .is_some_and(|session| !session.task.is_finished())
    {
        return Err("Connect Stremio first.".into());
    }
    let pairing = Pairing::load_loopback(&pairing_path(&app)?)
        .map_err(|_| "Could not read the private Stremio link.")?
        .ok_or("Connect Stremio first.")?;
    let link = install_url(&pairing).ok_or("Invalid private Stremio link.")?;
    if state.session.as_ref().map(|session| session.link.as_str()) != Some(pairing.link().as_str())
    {
        return Err("The saved Stremio link is not active.".into());
    }
    app.opener()
        .open_url(link, None::<&str>)
        .map_err(|_| "Could not open Stremio. Use Copy Link and install it in Stremio.".into())
}

#[cfg(test)]
#[test]
fn install_url_only_opens_the_saved_loopback_manifest() {
    let loopback = Pairing::new(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, 53123);
    let url = install_url(&loopback).unwrap();
    assert_eq!(url, loopback.link().replacen("http://", "stremio://", 1));
    let remote = Pairing::new(
        "10.42.0.10".parse().unwrap(),
        "10.42.0.20".parse().unwrap(),
        53123,
    );
    assert!(install_url(&remote).is_none());
}

#[cfg(test)]
#[tokio::test]
async fn saved_stremio_port_recovers_without_changing_the_manifest() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stremio-pairing.json");
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = occupied.local_addr().unwrap().port();
    let pairing = Pairing::new(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, port);
    pairing.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let saved = Pairing::load_loopback(&path).unwrap().unwrap();
    assert!(bind_saved(&saved).await.is_err());
    drop(occupied);
    let listener = bind_saved(&saved).await.unwrap();
    assert_eq!(
        listener.local_addr().unwrap(),
        (Ipv4Addr::LOCALHOST, port).into()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(saved.link(), pairing.link());
    Pairing::forget(&path).unwrap();
    assert!(Pairing::load_loopback(&path).unwrap().is_none());
}

#[tauri::command]
pub async fn stop_stremio(
    app: AppHandle,
    stremio: State<'_, Stremio>,
    engine: State<'_, Handle>,
) -> Result<(), String> {
    let mut state = stremio.inner().0.0.lock().await;
    Pairing::forget(&pairing_path(&app)?)
        .map_err(|_| "Could not remove the saved Stremio pairing.")?;
    state.issue = None;
    state.saved_link = None;
    if let Some(session) = state.session.take() {
        session.task.abort();
        let _ = session.task.await;
    }
    engine.tracking_receiver(Source::Stremio, false).await?;
    Ok(())
}
