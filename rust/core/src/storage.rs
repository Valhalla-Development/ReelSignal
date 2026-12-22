use crate::{PresenceVisibility, Source, discord};
use directories::BaseDirs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
};
use thiserror::Error;

const SERVICE: &str = "org.valhalladev.ReelSignal.Rust";
pub const PLEX: &str = "Plex server";
pub const JELLYFIN: &str = "Jellyfin server";
pub const EMBY: &str = "Emby server";
pub const METADATA: &str = "Media metadata";
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Could not access ReelSignal’s settings.")]
    Settings,
    #[error(
        "Could not access the system credential store. On Linux, unlock your desktop keyring and try again."
    )]
    Vault,
    #[error("The saved connection format is invalid.")]
    SecretFormat,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub source: Option<Source>,
    pub appearance: Appearance,
    pub sharing: bool,
    #[serde(default)]
    pub show_paused: bool,
    pub presence_visibility: PresenceVisibility,
    pub snooze: Option<Snooze>,
    pub movie_id: String,
    pub series_id: String,
    pub trakt_client: String,
    pub plex_client: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: None,
            appearance: Appearance::System,
            sharing: true,
            show_paused: true,
            presence_visibility: PresenceVisibility::default(),
            snooze: None,
            movie_id: discord::MOVIE_ID.into(),
            series_id: discord::SERIES_ID.into(),
            trakt_client: String::new(),
            plex_client: String::new(),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Snooze {
    Timed { until: i64 },
    UntilNextTitle,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Midnight,
    Daylight,
    Glass,
}

#[cfg(test)]
#[test]
fn fresh_settings_show_paused_and_existing_preferences_are_preserved() {
    assert!(Settings::default().show_paused);
    for (document, expected) in [
        ("{}", false),
        (r#"{"show_paused":false}"#, false),
        (r#"{"show_paused":true}"#, true),
    ] {
        assert_eq!(
            serde_json::from_str::<Settings>(document)
                .unwrap()
                .show_paused,
            expected
        );
    }
}

pub struct Store {
    path: PathBuf,
    logs: PathBuf,
}

impl Store {
    pub fn standard() -> Result<Self, Error> {
        let dirs = BaseDirs::new().ok_or(Error::Settings)?;
        let (path, logs) = if cfg!(target_os = "macos") {
            (
                dirs.home_dir()
                    .join("Library/Application Support/ReelSignal Rust"),
                dirs.home_dir().join("Library/Logs/ReelSignal Rust"),
            )
        } else {
            let path = dirs.config_dir().join("reelsignal-rust");
            let logs = dirs
                .state_dir()
                .unwrap_or_else(|| dirs.data_local_dir())
                .join("reelsignal-rust");
            (path, logs)
        };
        Ok(Self { path, logs })
    }

    pub fn settings(&self) -> Result<Settings, Error> {
        match File::open(self.path.join("settings.json")) {
            Ok(file) => serde_json::from_reader(file.take(MAX_BYTES)).map_err(|_| Error::Settings),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(_) => Err(Error::Settings),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), Error> {
        fs::create_dir_all(&self.path).map_err(|_| Error::Settings)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.path).map_err(|_| Error::Settings)?;
        serde_json::to_writer_pretty(&mut file, settings).map_err(|_| Error::Settings)?;
        file.as_file().sync_all().map_err(|_| Error::Settings)?;
        file.persist(self.path.join("settings.json"))
            .map_err(|_| Error::Settings)?;
        Ok(())
    }

    pub fn secret<T: DeserializeOwned>(&self, account: &str) -> Result<Option<T>, Error> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|_| Error::Vault)?;
        match entry.get_secret() {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| Error::SecretFormat),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::Vault),
        }
    }

    pub fn save_secret<T: Serialize>(&self, account: &str, value: &T) -> Result<(), Error> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|_| Error::Vault)?;
        let data = serde_json::to_vec(value).map_err(|_| Error::SecretFormat)?;
        entry.set_secret(&data).map_err(|_| Error::Vault)
    }

    pub fn delete_secret(&self, account: &str) -> Result<(), Error> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|_| Error::Vault)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::Vault),
        }
    }

    pub fn record(&self, category: &str, message: &str) {
        let _ = self.write_log(category, message);
    }

    fn write_log(&self, category: &str, message: &str) -> std::io::Result<()> {
        let stamp = chrono::DateTime::from_timestamp(crate::now(), 0)
            .expect("current time")
            .to_rfc3339();
        let line = format!("{stamp} [{category}] {message}\n");
        fs::create_dir_all(&self.logs)?;
        let (current, previous) = (self.log_path(false), self.log_path(true));
        if current
            .metadata()
            .is_ok_and(|info| info.len() + line.len() as u64 > MAX_BYTES)
        {
            match fs::remove_file(&previous) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::rename(&current, &previous)?;
        }
        let mut file = OpenOptions::new();
        file.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        file.open(current)?.write_all(line.as_bytes())
    }

    pub fn read_log(&self, previous: bool) -> Result<String, Error> {
        match File::open(self.log_path(previous)) {
            Ok(file) => {
                let mut result = String::new();
                file.take(MAX_BYTES)
                    .read_to_string(&mut result)
                    .map_err(|_| Error::Settings)?;
                Ok(result)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(_) => Err(Error::Settings),
        }
    }

    fn log_path(&self, previous: bool) -> PathBuf {
        self.logs.join(if previous {
            "reelsignal.old.log"
        } else {
            "reelsignal.log"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_logs_rotate() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store {
            path: temporary.path().join("config"),
            logs: temporary.path().join("logs"),
        };
        assert!(store.settings().unwrap().sharing);
        store
            .save_settings(&Settings {
                source: Some(Source::Plex),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(store.settings().unwrap().source, Some(Source::Plex));
        fs::create_dir_all(&store.logs).unwrap();
        fs::write(store.log_path(false), vec![b'x'; MAX_BYTES as usize]).unwrap();
        store.record("Fixture", "Test event");
        assert_eq!(store.read_log(true).unwrap().len(), MAX_BYTES as usize);
        assert!(
            store
                .read_log(false)
                .unwrap()
                .contains("[Fixture] Test event")
        );
    }
}
