use crate::{Handle, update_badge};
use reelsignal_core::{engine::Action, providers::http_client};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};
use url::Url;

const RELEASES: &str = "https://github.com/Valhalla-Development/ReelSignal/releases";
const MANIFEST: &str =
    "https://github.com/Valhalla-Development/ReelSignal/releases/latest/download/latest.json";
const API: &str = "https://api.github.com/repos/Valhalla-Development/ReelSignal/releases/latest";

#[derive(Clone, Default, Serialize)]
pub struct Status {
    checking: bool,
    available: bool,
    installing: bool,
    message: String,
}

#[derive(Default)]
struct Inner {
    status: Status,
    signed: Option<Update>,
    tag: Option<String>,
}

#[derive(Default)]
pub struct Updates(Mutex<Inner>);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

#[tauri::command]
pub fn status(updates: State<'_, Updates>) -> Status {
    updates.0.lock().unwrap().status.clone()
}

#[tauri::command]
pub async fn check(app: AppHandle) {
    refresh(&app).await;
}

pub async fn refresh(app: &AppHandle) {
    if app.state::<Handle>().snapshot().demo {
        return;
    }
    let state = app.state::<Updates>();
    {
        let mut inner = state.0.lock().unwrap();
        if inner.status.checking || inner.status.installing {
            return;
        }
        inner.status.checking = true;
    }
    let result = available(app).await;
    let mut inner = state.0.lock().unwrap();
    inner.status.checking = false;
    match result {
        Ok((signed, tag)) => {
            let new_version = tag.as_ref().filter(|tag| Some(*tag) != inner.tag.as_ref());
            if let Some(tag) = new_version {
                let _ = app
                    .notification()
                    .builder()
                    .title("ReelSignal update available")
                    .body(format!("{tag} is ready to download."))
                    .show();
            }
            inner.signed = signed;
            inner.status.available = tag.is_some();
            inner.status.message = if tag.is_some() {
                String::new()
            } else {
                "You’re up to date".into()
            };
            inner.tag = tag;
            update_badge(app, inner.status.available);
        }
        Err(()) => inner.status.message = "Could not check for updates".into(),
    }
}

async fn available(app: &AppHandle) -> Result<(Option<Update>, Option<String>), ()> {
    if let Some(key) = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|config| config.get("pubkey"))
        .and_then(|key| key.as_str())
        .filter(|key| !key.trim().is_empty())
        && let Ok(builder) = app
            .updater_builder()
            .pubkey(key)
            .endpoints(vec![Url::parse(MANIFEST).unwrap()])
        && let Ok(updater) = builder.build()
        && let Ok(Some(update)) = updater.check().await
    {
        let version = format!("v{}", update.version);
        return Ok((Some(update), Some(version)));
    }
    let response = http_client()
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| ())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok((None, None));
    }
    let release: Release = response
        .error_for_status()
        .map_err(|_| ())?
        .json()
        .await
        .map_err(|_| ())?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| ())?;
    let latest = Version::parse(release.tag_name.strip_prefix('v').ok_or(())?).map_err(|_| ())?;
    if latest > current && release.assets.iter().any(|asset| compatible(&asset.name)) {
        Ok((None, Some(format!("v{latest}"))))
    } else {
        Ok((None, None))
    }
}

fn compatible(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if cfg!(target_os = "windows") {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        (name.ends_with(".msi") || name.ends_with("-setup.exe")) && name.contains(arch)
    } else if cfg!(target_os = "macos") {
        name.ends_with(".dmg")
    } else {
        let arch = if cfg!(target_arch = "aarch64") {
            ["aarch64", "arm64"]
        } else {
            ["x86_64", "amd64"]
        };
        (name.ends_with(".deb") || name.ends_with(".appimage"))
            && arch.iter().any(|arch| name.contains(arch))
    }
}

#[tauri::command]
pub async fn install(app: AppHandle) -> Result<(), String> {
    let state = app.state::<Updates>();
    let (signed, tag) = {
        let mut inner = state.0.lock().unwrap();
        if inner.status.installing {
            return Ok(());
        }
        let Some(tag) = inner.tag.clone() else {
            return Ok(());
        };
        let signed = inner.signed.clone();
        inner.status.installing = signed.is_some();
        (signed, tag)
    };
    if let Some(update) = signed {
        if update.download_and_install(|_, _| {}, || {}).await.is_ok() {
            let _ = app.state::<Handle>().action(Action::Quit).await;
            app.restart();
        }
        state.0.lock().unwrap().status.installing = false;
        state.0.lock().unwrap().status.message =
            "Update verification or installation failed".into();
    }
    app.opener()
        .open_url(format!("{RELEASES}/tag/{tag}"), None::<&str>)
        .map_err(|_| "Could not open the release download.".into())
}
