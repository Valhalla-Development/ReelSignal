use super::{Endpoint, Pairing, PairingStatus, Receiver, receiver_status, start_listener};
use reelsignal_core::{Source, engine::Handle};
use std::{net::Ipv4Addr, path::PathBuf};
use tauri::{AppHandle, Manager, State};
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
    ));
    Ok(())
}

pub async fn restore(app: AppHandle) {
    let stremio = app.state::<Stremio>();
    let engine = app.state::<Handle>();
    let mut state = stremio.inner().0.0.lock().await;
    if state.session.is_some() {
        return;
    }
    let Ok(path) = pairing_path(&app) else {
        return;
    };
    let pairing = match Pairing::load_loopback(&path) {
        Ok(Some(pairing)) => pairing,
        Ok(None) => return,
        Err(_) => {
            state.issue = Some("Could not read the saved Stremio pairing.");
            return;
        }
    };
    state.saved_link = Some(pairing.link());
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, pairing.port)).await else {
        state.issue = Some("The saved Stremio port is in use. Reopen ReelSignal to retry.");
        return;
    };
    if engine
        .tracking_receiver(Source::Stremio, true)
        .await
        .is_err()
    {
        state.issue = Some("Could not start the saved Stremio receiver.");
        return;
    }
    let port = pairing.port;
    state.session = Some(start_listener(
        listener,
        pairing,
        engine.inner().clone(),
        Endpoint::Stremio(port),
        true,
    ));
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
