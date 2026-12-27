use crate::{Content, Playback, PresenceVisibility, Source, discord};
use directories::BaseDirs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
};
use thiserror::Error;

#[cfg(not(target_os = "macos"))]
const SERVICE: &str = "org.valhalladev.ReelSignal.Rust";
#[cfg(target_os = "macos")]
mod local_secrets;
pub const PLEX: &str = "Plex server";
pub const JELLYFIN: &str = "Jellyfin server";
pub const EMBY: &str = "Emby server";
pub const KODI: &str = "Kodi server";
pub const METADATA: &str = "Media metadata";
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, Error)]
pub enum Error {
    #[error("Could not access ReelSignal’s settings.")]
    Settings,
    #[cfg_attr(
        target_os = "macos",
        error("Could not access ReelSignal’s protected local credentials.")
    )]
    #[cfg_attr(
        not(target_os = "macos"),
        error(
            "Could not access the system credential store. On Linux, unlock your desktop keyring and try again."
        )
    )]
    Vault,
    #[error("The saved connection format is invalid.")]
    SecretFormat,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "saved_source")]
    pub source: Option<Source>,
    #[serde(deserialize_with = "saved_source_priority")]
    pub source_priority: Vec<Source>,
    #[serde(deserialize_with = "saved_prefer_playing")]
    pub prefer_playing: bool,
    #[serde(deserialize_with = "saved_device_filters")]
    pub device_filters: std::collections::HashMap<Source, String>,
    pub appearance: Appearance,
    pub ui_language: UiLanguage,
    pub sharing: bool,
    #[serde(default = "existing_setup_dismissed")]
    pub setup_dismissed: bool,
    #[serde(default)]
    pub show_paused: bool,
    pub presence_visibility: PresenceVisibility,
    pub snooze: Option<Snooze>,
    pub movie_id: String,
    pub series_id: String,
    pub trakt_client: String,
    pub plex_client: String,
}

// Retired source choices must not invalidate the rest of the saved settings.
fn saved_source<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Source>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.and_then(|name| serde_json::from_value(name.into()).ok()))
}

// Keep the user's ordering of known services. Ignore retired or repeated
// entries and append missing providers in their original priority order.
fn saved_source_priority<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Source>, D::Error> {
    let entries = match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Array(values) => values,
        _ => Vec::new(),
    };
    let mut order = Vec::with_capacity(Source::PRIORITY.len());
    for source in entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Source>(entry).ok())
        .chain(Source::PRIORITY)
    {
        if !order.contains(&source) {
            order.push(source);
        }
    }
    Ok(order)
}

fn saved_prefer_playing<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?
        .as_bool()
        .unwrap_or_default())
}

fn saved_device_filters<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::collections::HashMap<Source, String>, D::Error> {
    let filters = std::collections::HashMap::<String, String>::deserialize(deserializer)?;
    Ok(filters
        .into_iter()
        .filter_map(|(name, value)| {
            serde_json::from_value(name.into())
                .ok()
                .map(|source| (source, value))
        })
        .collect())
}

fn existing_setup_dismissed() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: None,
            source_priority: Source::PRIORITY.to_vec(),
            prefer_playing: false,
            device_filters: std::collections::HashMap::new(),
            appearance: Appearance::System,
            ui_language: UiLanguage::System,
            sharing: true,
            setup_dismissed: false,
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

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    #[default]
    System,
    En,
    Es,
    Fr,
    Vi,
}

#[cfg(test)]
#[test]
fn fresh_settings_show_paused_and_existing_preferences_are_preserved() {
    assert!(matches!(
        serde_json::from_str::<Settings>(r#"{"ui_language":"vi"}"#)
            .unwrap()
            .ui_language,
        UiLanguage::Vi
    ));
    assert!(Settings::default().show_paused);
    assert!(!Settings::default().setup_dismissed);
    assert!(
        serde_json::from_str::<Settings>("{}")
            .unwrap()
            .setup_dismissed
    );
    assert!(
        !serde_json::from_str::<Settings>(r#"{"setup_dismissed":false}"#)
            .unwrap()
            .setup_dismissed
    );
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

#[cfg(test)]
#[test]
fn saved_priority_migrates_without_changing_manual_selection_or_privacy() {
    for document in [
        "{}",
        r#"{"source_priority":null}"#,
        r#"{"source_priority":"Plex","prefer_playing":"yes"}"#,
    ] {
        let settings = serde_json::from_str::<Settings>(document).unwrap();
        assert_eq!(settings.source_priority, Source::PRIORITY);
        assert!(!settings.prefer_playing);
    }
    let settings: Settings = serde_json::from_str(
        r#"{
        "source":"Kodi", "sharing":false, "prefer_playing":true,
        "source_priority":["Trakt","Retired","Plex","Trakt",false,null]
    }"#,
    )
    .unwrap();
    assert_eq!(settings.source, Some(Source::Kodi));
    assert!(!settings.sharing);
    assert!(settings.prefer_playing);
    assert_eq!(
        settings.source_priority,
        [
            Source::Trakt,
            Source::Plex,
            Source::Nuvio,
            Source::Jellyfin,
            Source::Emby,
            Source::Kodi
        ]
    );
}

#[cfg(test)]
#[test]
fn removed_source_does_not_discard_other_preferences() {
    let settings = serde_json::from_str::<Settings>(r#"{"source":"RetiredProvider","device_filters":{"RetiredProvider":"old","Plex":"living-room"},"sharing":false,"ui_language":"vi"}"#).unwrap();
    assert!(settings.source.is_none());
    assert!(!settings.sharing);
    assert!(matches!(settings.ui_language, UiLanguage::Vi));
    assert_eq!(settings.device_filters.len(), 1);
    assert_eq!(settings.device_filters[&Source::Plex], "living-room");
    let selected = serde_json::from_str::<Settings>(r#"{"source":"Nuvio"}"#).unwrap();
    assert_eq!(selected.source, Some(Source::Nuvio));
}

pub struct Store {
    path: PathBuf,
    logs: PathBuf,
}

/// Optional viewing history is stored separately from the allowlisted event.
#[derive(Default, Deserialize, Serialize)]
pub(crate) struct MediaDetail {
    imdb: Option<String>,
    tmdb: Option<i64>,
    season: Option<i64>,
    episode: Option<i64>,
    title: Option<String>,
}

impl MediaDetail {
    pub(crate) fn imdb(id: String) -> Self {
        Self {
            imdb: Some(id),
            ..Default::default()
        }
    }

    pub(crate) fn playback(item: &Playback, catalogue_title: Option<&str>) -> Self {
        let (season, episode) = match item.content {
            Content::Movie => (None, None),
            Content::Episode { season, number, .. } => (Some(season), Some(number)),
        };
        Self {
            imdb: item.imdb.clone(),
            tmdb: item.tmdb,
            season,
            episode,
            title: catalogue_title.map(str::to_owned),
        }
    }

    fn sanitized(mut self) -> Self {
        self.imdb = self.imdb.filter(|id| crate::valid_imdb_id(id));
        self.tmdb = self.tmdb.filter(|id| *id > 0);
        self.season = self.season.filter(|value| (0..=65535).contains(value));
        self.episode = self.episode.filter(|value| (0..=65535).contains(value));
        if self.season.is_none() || self.episode.is_none() {
            self.season = None;
            self.episode = None;
        }
        // Only resolved public catalogue titles are supplied by the caller.
        // Refuse values resembling paths, URLs or credential assignments.
        self.title = self.title.filter(|title| {
            !title.trim().is_empty()
                && title.chars().count() <= 200
                && !title
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '/' | '\\' | '@' | '='))
                && !title.to_ascii_lowercase().contains("localhost")
        });
        if self.imdb.is_none() && self.tmdb.is_none() {
            self.title = None;
            self.season = None;
            self.episode = None;
        }
        self
    }

    fn display(&self) -> String {
        let mut fields = Vec::new();
        if let Some(title) = &self.title {
            fields.push(title.clone());
        }
        if let Some(id) = &self.imdb {
            fields.push(format!("IMDb {id}"));
        }
        if let Some(id) = self.tmdb {
            fields.push(format!("TMDB {id}"));
        }
        if let (Some(season), Some(episode)) = (self.season, self.episode) {
            fields.push(format!("S{season}E{episode}"));
        }
        fields.join(", ")
    }
}

impl Store {
    #[cfg(test)]
    pub(crate) fn for_test(path: &std::path::Path) -> Self {
        Self {
            path: path.join("config"),
            logs: path.join("logs"),
        }
    }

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
        let path = self.path.join("settings.json");
        // Only an absent entry is a first launch. A link whose target is
        // unavailable may hide an explicit opt-out or a device filter.
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Settings::default());
            }
            Err(_) => return Err(Error::Settings),
            Ok(_) => {}
        }
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A FIFO in place of the settings file must not stall startup.
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options.read(true).open(path).map_err(|_| Error::Settings)?;
        if !file.metadata().map_err(|_| Error::Settings)?.is_file() {
            return Err(Error::Settings);
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Settings)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Error::Settings);
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::Settings)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), Error> {
        fs::create_dir_all(&self.path).map_err(|_| Error::Settings)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.path).map_err(|_| Error::Settings)?;
        serde_json::to_writer_pretty(&mut file, settings).map_err(|_| Error::Settings)?;
        // Never replace working preferences with a file that cannot be loaded on restart.
        if file
            .as_file()
            .metadata()
            .map_err(|_| Error::Settings)?
            .len()
            > MAX_BYTES
        {
            return Err(Error::Settings);
        }
        file.as_file().sync_all().map_err(|_| Error::Settings)?;
        file.persist(self.path.join("settings.json"))
            .map_err(|_| Error::Settings)?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn startup_credentials(&self) -> local_secrets::Snapshot {
        local_secrets::Snapshot::open(&self.path)
    }

    #[cfg(target_os = "macos")]
    pub fn secret<T: DeserializeOwned>(&self, account: &str) -> Result<Option<T>, Error> {
        local_secrets::load(&self.path, account)
    }

    #[cfg(target_os = "macos")]
    pub fn save_secret<T: Serialize>(&self, account: &str, value: &T) -> Result<(), Error> {
        local_secrets::save(&self.path, account, value)
    }

    #[cfg(target_os = "macos")]
    pub fn delete_secret(&self, account: &str) -> Result<(), Error> {
        local_secrets::delete(&self.path, account)
    }

    #[cfg(not(target_os = "macos"))]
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

    #[cfg(not(target_os = "macos"))]
    pub fn save_secret<T: Serialize>(&self, account: &str, value: &T) -> Result<(), Error> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|_| Error::Vault)?;
        let data = serde_json::to_vec(value).map_err(|_| Error::SecretFormat)?;
        entry.set_secret(&data).map_err(|_| Error::Vault)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn delete_secret(&self, account: &str) -> Result<(), Error> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|_| Error::Vault)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::Vault),
        }
    }

    pub fn record(&self, category: &str, message: &str) {
        let _ = self.write_log(category, message, None);
    }

    pub(crate) fn record_media(&self, category: &str, message: &str, detail: MediaDetail) {
        let _ = self.write_log(category, message, Some(detail));
    }

    fn write_log(
        &self,
        category: &str,
        message: &str,
        detail: Option<MediaDetail>,
    ) -> std::io::Result<()> {
        let stamp = chrono::DateTime::from_timestamp(crate::now(), 0)
            .expect("current time")
            .format("%Y-%m-%dT%H:%M:%SZ");
        let mut line = format!(
            "{stamp} [{}] {}",
            log_category(category),
            log_event(message)
        );
        if let Some(detail) = detail {
            let detail = detail.sanitized();
            if !detail.display().is_empty()
                && let Ok(json) = serde_json::to_string(&detail)
            {
                line.push('\t');
                line.push_str(&json);
            }
        }
        line.push('\n');
        fs::create_dir_all(&self.logs)?;
        let mut file = self.open_log(false, true)?;
        if file.metadata()?.len().saturating_add(line.len() as u64) > MAX_BYTES {
            drop(file);
            let (current, previous) = (self.log_path(false), self.log_path(true));
            match fs::remove_file(&previous) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::rename(&current, &previous)?;
            file = self.open_log(false, true)?;
        }
        file.write_all(line.as_bytes())
    }

    fn open_log(&self, previous: bool, append: bool) -> std::io::Result<File> {
        let mut options = OpenOptions::new();
        options.read(!append).create(append).append(append);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(self.log_path(previous))?;
        let info = file.metadata()?;
        if !info.is_file() {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            // Creation mode does not protect a restored, already readable file.
            // Check the opened inode before changing permissions or appending history.
            // SAFETY: geteuid has no arguments or caller preconditions.
            if info.uid() != unsafe { libc::geteuid() } || info.nlink() != 1 {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            if append && info.mode() & 0o777 != 0o600 {
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
        }
        Ok(file)
    }

    #[cfg(test)]
    pub fn read_log(&self, previous: bool) -> Result<String, Error> {
        self.read_log_with_media(previous, false)
    }

    pub(crate) fn read_log_with_media(
        &self,
        previous: bool,
        include_media: bool,
    ) -> Result<String, Error> {
        match self.open_log(previous, false) {
            Ok(file) => {
                let mut result = String::new();
                file.take(MAX_BYTES)
                    .read_to_string(&mut result)
                    .map_err(|_| Error::Settings)?;
                Ok(compact_log(&result, include_media))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(_) => Err(Error::Settings),
        }
    }

    pub fn log_directory(&self) -> Result<&std::path::Path, Error> {
        fs::create_dir_all(&self.logs).map_err(|_| Error::Settings)?;
        Ok(&self.logs)
    }

    fn log_path(&self, previous: bool) -> PathBuf {
        self.logs.join(if previous {
            "reelsignal.old.log"
        } else {
            "reelsignal.log"
        })
    }
}

fn log_category(category: &str) -> &str {
    match category {
        "Playback" | "Discord" | "Plex" | "Jellyfin" | "Emby" | "Kodi" | "Trakt" | "Nuvio"
        | "TMDB" | "Ratings" => category,
        _ => "ReelSignal",
    }
}

// Preserve only recognized, application-generated error messages. Never pass
// through a provider's arbitrary response body, URLs, or credentials.
fn safe_provider_error(message: &str) -> bool {
    const PROVIDERS: &[&str] = &[
        "Plex",
        "Plex sign-in",
        "Plex token refresh",
        "Jellyfin",
        "Emby",
        "Kodi",
        "Trakt",
        "Nuvio",
        "TMDB",
        "OMDb",
    ];
    if matches!(
        message,
        "Trakt authorization expired. Sign in again."
            | "The Jellyfin Quick Connect code expired. Start again to get a new one."
            | "The saved Plex device key is invalid. Sign in again."
            | "Sign in to Plex again."
            | "TMDB rejected the saved credential. Check it in Settings."
            | "TMDB is temporarily rate limiting artwork requests."
            | "TMDB has no artwork for this title."
            | "The playback service did not provide an ID TMDB can use."
            | "OMDb rejected the rating request"
            | "No OMDb key configured"
            | "No IMDb ID for this movie"
            | "OMDb returned no usable IMDb rating"
    ) {
        return true;
    }
    PROVIDERS.iter().any(|provider| {
        if message == format!("Could not reach {provider}.")
            || message
                == format!("{provider} did not authorize access. Check the connection in Settings.")
            || message == format!("{provider} did not return a valid response.")
        {
            return true;
        }
        // Compare to the complete canonical status string, not a loose prefix.
        let prefix = format!("{provider} returned HTTP ");
        message.strip_prefix(&prefix).is_some_and(|rest| {
            rest.get(..3)
                .and_then(|code| code.parse::<u16>().ok())
                .and_then(|code| reqwest::StatusCode::from_u16(code).ok())
                .is_some_and(|code| message == format!("{provider} returned HTTP {code}."))
        })
    })
}

fn log_event(message: &str) -> &str {
    match message {
        "Checking"
        | "Signed out"
        | "Connected"
        | "Unavailable"
        | "Active title changed"
        | "Playback stopped"
        | "Playback paused"
        | "Playback resumed"
        | "Playback report expired"
        | "Playback position adjusted"
        | "Heartbeat advertised (30 seconds)"
        | "Heartbeat not advertised"
        | "Catalogue title resolved"
        | "Playback rejected: missing season or episode number (HTTP 404)"
        | "Playback rejected: invalid player event (HTTP 404)"
        | "Discord desktop is unavailable."
        | "Discord stopped responding."
        | "Discord sent an unexpected response."
        | "Discord rejected the Rich Presence request."
        | "Could not save a refreshed connection"
        | "Service unreachable"
        | "Using TMDB rating"
        | "Rating unavailable"
        | "Details omitted" => message,
        text if safe_provider_error(text) => text,
        text if [". Using TMDB rating.", ". TMDB rating unavailable."]
            .iter()
            .any(|suffix| text.strip_suffix(suffix).is_some_and(safe_provider_error)) =>
        {
            text
        }
        text if text.starts_with("Using IMDb rating") => "Using IMDb rating",
        text if text.ends_with("Using TMDB rating.") => "Using TMDB rating",
        text if text.ends_with("TMDB rating unavailable.") => "Rating unavailable",
        text if text.starts_with("Could not reach ") => "Service unreachable",
        _ => "Details omitted",
    }
}

fn compact_log(log: &str, include_media: bool) -> String {
    use std::fmt::Write;
    let mut compact = String::new();
    for line in log.lines() {
        let Some((stamp, event)) = line.split_once(" [") else {
            continue;
        };
        let Some((category, message)) = event.split_once("] ") else {
            continue;
        };
        let Ok(time) = chrono::DateTime::parse_from_rfc3339(stamp) else {
            continue;
        };
        let (message, detail) = message.split_once('\t').unwrap_or((message, ""));
        let event = log_event(message);
        let _ = write!(
            compact,
            "{} [{}] {}",
            time.with_timezone(&chrono::Utc).format("%m-%d %H:%M:%S"),
            log_category(category),
            event,
        );
        if include_media
            && matches!(
                event,
                "Active title changed"
                    | "Catalogue title resolved"
                    | "Playback rejected: missing season or episode number (HTTP 404)"
            )
            && let Ok(detail) = serde_json::from_str::<MediaDetail>(detail)
        {
            let description = detail.sanitized().display();
            if !description.is_empty() {
                let _ = write!(compact, " ({description})");
            }
        }
        compact.push('\n');
    }
    compact
}

#[cfg(test)]
#[test]
fn legacy_logs_do_not_export_titles_tokens_paths_or_addresses() {
    let raw = "2026-01-02T03:04:05+00:00 [Playback] Private fixture title https://example.test/token\n2026-01-02T03:04:06Z [private fixture path] secret-value\n2026-01-02T03:04:07Z [Discord] Connected";
    let result = compact_log(raw, false);
    assert_eq!(
        result,
        "01-02 03:04:05 [Playback] Details omitted\n01-02 03:04:06 [ReelSignal] Details omitted\n01-02 03:04:07 [Discord] Connected\n"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn diagnostic_writes_protect_existing_files_and_refuse_linked_destinations() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let store = Store::for_test(dir.path());
        fs::create_dir_all(&store.logs).unwrap();
        let current = store.log_path(false);
        fs::write(&current, "legacy\n").unwrap();
        fs::set_permissions(&current, fs::Permissions::from_mode(0o644)).unwrap();
        store.write_log("Plex", "Connected", None).unwrap();
        assert_eq!(
            fs::metadata(&current).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            fs::read_to_string(&current)
                .unwrap()
                .starts_with("legacy\n")
        );

        let target = dir.path().join("unrelated");
        fs::write(&target, "untouched").unwrap();
        for hard_link in [false, true] {
            fs::remove_file(&current).unwrap();
            if hard_link {
                fs::hard_link(&target, &current).unwrap();
            } else {
                symlink(&target, &current).unwrap();
            }
            assert!(store.write_log("Plex", "Connected", None).is_err());
            assert!(store.read_log(false).is_err());
            assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");
        }
    }

    #[test]
    fn oversized_settings_neither_replace_preferences_nor_load_a_truncated_prefix() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::for_test(temporary.path());
        let mut settings = Settings {
            sharing: false,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
        settings
            .device_filters
            .insert(Source::Plex, "x".repeat(MAX_BYTES as usize));
        assert!(store.save_settings(&settings).is_err());
        assert!(!store.settings().unwrap().sharing);

        let mut document = b"{}".to_vec();
        document.resize(MAX_BYTES as usize, b' ');
        document.push(b'!');
        fs::write(store.path.join("settings.json"), document).unwrap();
        assert!(store.settings().is_err());
    }

    #[test]
    fn current_and_rotated_diagnostics_redact_private_fixture_data() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::for_test(temporary.path());
        fs::create_dir_all(&store.logs).unwrap();
        let legacy = concat!(
            "2026-01-02T03:04:05Z [Playback] Private fixture title\n",
            "2026-01-02T03:04:06Z [Nuvio] http://192.168.1.8/private-token/manifest.json\n",
            "2026-01-02T03:04:07Z [Trakt] user fixture-user authorization fixture-secret\n",
            "2026-01-02T03:04:08Z [Ratings] Private API key fixture-key. Using TMDB rating.\n",
            "2026-01-02T03:04:09Z [/Users/private-fixture] Connected\n",
            "invalid fixture timestamp [Plex] private fixture\n",
        );
        for previous in [false, true] {
            fs::write(store.log_path(previous), legacy).unwrap();
            let report = store.read_log(previous).unwrap();
            assert_eq!(
                report,
                concat!(
                    "01-02 03:04:05 [Playback] Details omitted\n",
                    "01-02 03:04:06 [Nuvio] Details omitted\n",
                    "01-02 03:04:07 [Trakt] Details omitted\n",
                    "01-02 03:04:08 [Ratings] Using TMDB rating\n",
                    "01-02 03:04:09 [ReelSignal] Connected\n",
                )
            );
        }
        // Newly written disk events are allowlisted before opening the raw log.
        fs::write(store.log_path(false), "").unwrap();
        store.record("Nuvio", "Private fixture URL http://192.168.1.8/secret");
        store.record("Ratings", "Private fixture. Using TMDB rating.");
        let report = store.read_log(false).unwrap();
        assert!(!report.contains("Private"));
        assert!(report.ends_with("[Ratings] Using TMDB rating\n"));
        assert!(
            fs::read_to_string(store.log_path(false))
                .unwrap()
                .contains("[Nuvio] Details omitted\n")
        );
    }

    #[test]
    fn useful_provider_errors_survive_without_accepting_arbitrary_details() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::for_test(temporary.path());
        let permitted = [
            "Trakt returned HTTP 429 Too Many Requests.",
            "Jellyfin did not authorize access. Check the connection in Settings.",
            "Plex did not return a valid response.",
            "The playback service did not provide an ID TMDB can use.",
            "TMDB is temporarily rate limiting artwork requests.",
            "No IMDb ID for this movie. Using TMDB rating.",
            "OMDb returned HTTP 503 Service Unavailable.. TMDB rating unavailable.",
        ];
        for message in permitted {
            store.record("Ratings", message);
        }
        store.record(
            "Trakt",
            "Trakt returned HTTP 429 Too Many Requests. private-token",
        );
        store.record(
            "Ratings",
            "OMDb returned HTTP 503 private-token. Using TMDB rating.",
        );
        let report = store.read_log(false).unwrap();
        for message in permitted {
            assert!(report.contains(message), "{message}");
        }
        assert!(!report.contains("private-token"));
        assert!(report.contains("Details omitted"));
    }

    #[test]
    fn media_details_are_separate_and_never_exported_by_default() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::for_test(temporary.path());
        store.record_media(
            "Nuvio",
            "Active title changed",
            MediaDetail {
                imdb: Some("tt1234567".into()),
                tmdb: Some(42),
                season: Some(2),
                episode: Some(10),
                title: Some("Fixture series".into()),
            },
        );
        store.record_media(
            "Nuvio",
            "Playback rejected: missing season or episode number (HTTP 404)",
            MediaDetail::imdb("tt7654321".into()),
        );
        store.record_media(
            "Nuvio",
            "Catalogue title resolved",
            MediaDetail {
                imdb: Some("http://192.168.1.8/token".into()),
                title: Some("/Users/private/secret".into()),
                ..Default::default()
            },
        );
        let redacted = store.read_log_with_media(false, false).unwrap();
        let detailed = store.read_log_with_media(false, true).unwrap();
        assert!(redacted.contains("missing season or episode number (HTTP 404)"));
        assert!(!redacted.contains("Fixture series"));
        assert!(!redacted.contains("tt1234567"));
        assert!(detailed.contains("Fixture series, IMDb tt1234567, TMDB 42, S2E10"));
        assert!(detailed.contains("IMDb tt7654321"));
        for value in ["/Users/private", "192.168.1.8", "token"] {
            assert!(!detailed.contains(value));
            assert!(
                !fs::read_to_string(store.log_path(false))
                    .unwrap()
                    .contains(value)
            );
        }
    }

    #[test]
    fn settings_roundtrip_and_logs_rotate() {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::for_test(temporary.path());
        assert!(store.settings().unwrap().sharing);
        store
            .save_settings(&Settings {
                source: Some(Source::Plex),
                ui_language: UiLanguage::Es,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(store.settings().unwrap().source, Some(Source::Plex));
        assert!(matches!(
            store.settings().unwrap().ui_language,
            UiLanguage::Es
        ));
        fs::create_dir_all(&store.logs).unwrap();
        fs::write(store.log_path(false), vec![b'x'; MAX_BYTES as usize]).unwrap();
        store.record("Discord", "Connected");
        assert_eq!(fs::metadata(store.log_path(true)).unwrap().len(), MAX_BYTES);
        assert!(store.read_log(true).unwrap().is_empty());
        assert!(
            store
                .read_log(false)
                .unwrap()
                .contains("[Discord] Connected")
        );
    }
}
