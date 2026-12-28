use crate::{Handle, update_badge};
use reelsignal_core::engine::Action;
use serde::Serialize;
use std::{sync::Mutex, time::Duration};
use tauri::{
    AppHandle, Manager, State,
    utils::{config::BundleType, platform::bundle_type},
};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Error, Update, Updater, UpdaterExt};
use url::Url;

const RELEASES: &str = "https://github.com/Valhalla-Development/ReelSignal/releases";
const MANIFEST: &str =
    "https://github.com/Valhalla-Development/ReelSignal/releases/latest/download/latest.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Package {
    Mac,
    Nsis,
    Deb,
    Rpm,
    AppImage,
}

impl Package {
    fn current() -> Option<Self> {
        match bundle_type()? {
            BundleType::App => Some(Self::Mac),
            BundleType::Nsis => Some(Self::Nsis),
            BundleType::Deb => Some(Self::Deb),
            BundleType::Rpm => Some(Self::Rpm),
            BundleType::AppImage => Some(Self::AppImage),
            _ => None,
        }
    }

    fn target(self, arch: &str) -> String {
        match self {
            Self::Mac => format!("darwin-{arch}"),
            Self::Nsis => format!("windows-{arch}-nsis"),
            Self::Deb => format!("linux-{arch}-deb"),
            Self::Rpm => format!("linux-{arch}-rpm"),
            Self::AppImage => format!("linux-{arch}-appimage"),
        }
    }

    fn filename(self, version: &str, arch: &str) -> String {
        let target = if self == Self::Mac {
            "darwin-universal".to_owned()
        } else {
            self.target(arch)
        };
        let extension = match self {
            Self::Mac => "app.tar.gz",
            Self::Nsis => "exe",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::AppImage => "AppImage",
        };
        format!("ReelSignal-v{version}-{target}.{extension}")
    }

    fn manual(self) -> bool {
        matches!(self, Self::Deb | Self::Rpm)
    }

    fn accepts(self, version: &str, arch: &str, url: &Url) -> bool {
        let name = self.filename(version, arch);
        url.as_str() == format!("{RELEASES}/download/v{version}/{name}")
            || (self == Self::Mac
                && url.as_str()
                    == format!(
                        "{RELEASES}/download/v{version}/ReelSignal-v{version}-darwin-{arch}.app.tar.gz"
                    ))
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Status {
    checking: bool,
    available: bool,
    installing: bool,
    manual: bool,
    message: String,
}

#[derive(Default)]
struct Inner {
    status: Status,
    update: Option<(Update, Package)>,
}

#[derive(Default)]
pub struct Updates(Mutex<Inner>);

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
    let previous = inner.update.take();
    match result {
        Ok(Some((update, package))) => {
            let message = format!("Version {} is available.", update.version);
            if previous
                .as_ref()
                .is_none_or(|(last, _)| last.version != update.version)
            {
                let snapshot = app.state::<Handle>().snapshot();
                let title = crate::locale::text(&snapshot, "ReelSignal update available");
                let body = crate::locale::text(&snapshot, "Version {version} is available.")
                    .replace("{version}", &update.version);
                let _ = app.notification().builder().title(title).body(body).show();
            }
            inner.status.manual = package.manual();
            inner.status.message = message;
            inner.update = Some((update, package));
        }
        Ok(None) => inner.status.message = "You’re up to date".into(),
        Err(message) => inner.status.message = message.into(),
    }
    inner.status.available = inner.update.is_some();
    let available = inner.status.available;
    drop(inner);
    update_badge(app, available);
}

async fn available(app: &AppHandle) -> Result<Option<(Update, Package)>, &'static str> {
    let package = Package::current()
        .ok_or("Use the package manager or installer that installed this build.")?;
    let key = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|config| config.get("pubkey"))
        .and_then(|key| key.as_str())
        .filter(|key| !key.trim().is_empty())
        .ok_or("Signed updates are unavailable in this build.")?;
    let arch = std::env::consts::ARCH;
    let updater = app
        .updater_builder()
        .pubkey(key)
        .target(package.target(arch))
        .timeout(Duration::from_secs(20))
        .endpoints(vec![Url::parse(MANIFEST).expect("update endpoint")])
        .and_then(|builder| builder.build())
        .map_err(|_| "Could not configure signed updates.")?;
    check_package(&updater, package, arch)
        .await
        .map(|update| update.map(|update| (update, package)))
}

async fn check_package(
    updater: &Updater,
    package: Package,
    arch: &str,
) -> Result<Option<Update>, &'static str> {
    let mut update = updater.check().await.map_err(|error| match error {
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => {
            "A newer release has no package for this installation."
        }
        Error::ReleaseNotFound => "The signed update feed is unavailable.",
        _ => "Could not check for updates. Try again later.",
    })?;
    if let Some(update) = &mut update {
        if !package.accepts(&update.version, arch, &update.download_url) {
            return Err("The update feed lists an unexpected package for this installation.");
        }
        // The plugin does not carry the manifest timeout over to the package.
        // Give large installers more time, but allow retries after a stalled transfer.
        update.timeout = Some(Duration::from_secs(10 * 60));
    }
    Ok(update)
}

#[tauri::command]
pub async fn install(app: AppHandle) {
    let state = app.state::<Updates>();
    let (update, package) = {
        let mut inner = state.0.lock().unwrap();
        if inner.status.installing || inner.status.checking {
            return;
        }
        let Some(update) = inner.update.clone() else {
            return;
        };
        inner.status.installing = true;
        inner.status.message = "Downloading and verifying the update…".into();
        update
    };
    let result = deliver(&app, update, package).await;
    let mut inner = state.0.lock().unwrap();
    inner.status.installing = false;
    inner.status.message = match result {
        Ok(message) => message,
        Err(error) => error.to_owned(),
    };
}

async fn deliver(
    app: &AppHandle,
    update: Update,
    package: Package,
) -> Result<String, &'static str> {
    let filename = package.filename(&update.version, std::env::consts::ARCH);
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|error| match error {
            Error::Network(_) | Error::Reqwest(_) => {
                "Could not download the update. Try again later."
            }
            _ => "Could not verify the update. Check again before downloading another copy.",
        })?;
    if package.manual() {
        return stage_verified_download(app, package, &filename, &bytes);
    }
    app.state::<Updates>().0.lock().unwrap().status.message =
        "Installing the verified update…".into();
    let engine = app.state::<Handle>();
    if package == Package::Nsis {
        // The plugin exits the process after launching NSIS. Clear while this process still owns IPC.
        engine
            .action(Action::UpdateQuiescence { active: true })
            .await
            .map_err(|_| "Could not pause Rich Presence before starting the installer.")?;
    }
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes)).await;
    let result = installed
        .map_err(|_| "Could not start the update installer.")
        .and_then(|result| result.map_err(|_| "The verified update could not be installed."));
    if result.is_err() && package == Package::Nsis {
        let _ = engine
            .action(Action::UpdateQuiescence { active: false })
            .await;
    }
    result?;
    let _ = app.state::<Handle>().action(Action::Quit).await;
    app.restart();
}

const SAVE_FAILED: &str = "Could not save the verified package in Downloads.";

fn persist_verified_download(
    downloads: &std::path::Path,
    filename: &str,
    bytes: &[u8],
) -> Result<std::path::PathBuf, &'static str> {
    use std::io::Write;
    let destination = downloads.join(filename);
    // Persist only a complete, verified file and preserve any existing file.
    let mut staged = tempfile::NamedTempFile::new_in(downloads).map_err(|_| SAVE_FAILED)?;
    staged.write_all(bytes).map_err(|_| SAVE_FAILED)?;
    staged.persist_noclobber(&destination).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            "A package with this name is already in Downloads. Move it aside and try again."
        } else {
            SAVE_FAILED
        }
    })?;
    Ok(destination)
}

fn stage_verified_download(
    app: &AppHandle,
    package: Package,
    filename: &str,
    bytes: &[u8],
) -> Result<String, &'static str> {
    let downloads = app.path().download_dir().map_err(|_| SAVE_FAILED)?;
    let destination = persist_verified_download(&downloads, filename, bytes)?;
    let _ = app.opener().reveal_item_in_dir(&destination);
    let command = if package == Package::Deb {
        "sudo apt install"
    } else {
        "sudo dnf install"
    };
    Ok(format!(
        "Verified package saved in Downloads. Quit ReelSignal, run {command} ./{filename} from Downloads, then reopen ReelSignal."
    ))
}

#[cfg(test)]
mod tests;
