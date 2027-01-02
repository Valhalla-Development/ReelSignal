//! Only credential status can cross the desktop snapshot boundary.
use reqwest::{
    Client, StatusCode,
    header::{AUTHORIZATION, HeaderValue},
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, watch};
use url::Url;
pub(crate) const OFF: &str = "Artwork and ratings are unavailable in this build.";
pub(crate) const REJECTED: &str = "Metadata access is unavailable. Check for an app update.";
#[cfg(target_os = "macos")]
pub(crate) const LOCKED: &str = "Check access to the local credentials file, then retry.";
#[cfg(not(target_os = "macos"))]
pub(crate) const LOCKED: &str = "Unlock the system credential store and retry metadata access.";
const UNAVAILABLE: &str = "Metadata service unavailable. Try again later.";
const BAD_KEY: &str = "Use a TMDB v3 API key or v4 read access token.";
#[cfg(any(not(feature = "movier-local"), all(test, target_os = "macos")))]
const RECORD: &str = "Movier personal TMDB override";
#[cfg(all(not(feature = "movier-local"), not(target_os = "macos")))]
const SERVICE: &str = "org.valhalladev.ReelSignal.Movier";

#[derive(Clone, Default, Serialize)]
pub struct View {
    pub phase: &'static str,
    pub personal: bool,
    pub issue: Option<&'static str>,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    personal: Option<String>,
}
fn app_header(raw: &str) -> Option<HeaderValue> {
    let suffix = raw.strip_prefix("rsapp_")?;
    if suffix.len() != 43
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    header(&format!("Bearer {raw}")).ok()
}
fn header(value: &str) -> Result<HeaderValue, &'static str> {
    let mut h = HeaderValue::from_str(value).map_err(|_| BAD_KEY)?;
    h.set_sensitive(true);
    Ok(h)
}
fn personal(raw: &str) -> Result<String, &'static str> {
    let value = raw.trim();
    let (bearer, token) = match value.split_once(' ') {
        Some((prefix, value)) if prefix.eq_ignore_ascii_case("bearer") || prefix == "v4" => {
            (true, value.trim())
        }
        Some(("v3", value)) => (false, value),
        _ => (false, value),
    };
    if !bearer
        && token.len() == 32
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Ok(format!("v3 {token}"));
    }
    if !value.starts_with("v3 ")
        && (32..=2048).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.~+/=-".contains(&b))
    {
        return Ok(format!("v4 {token}"));
    }
    Err(BAD_KEY)
}
#[derive(Clone)]
enum Vault {
    #[cfg(not(feature = "movier-local"))]
    Native,
    #[cfg(any(test, feature = "movier-local"))]
    Memory(Arc<std::sync::Mutex<Option<Vec<u8>>>>),
}

// Use the protected account file and its locking protocol, never the legacy direct-provider record.
#[cfg(all(target_os = "macos", any(test, not(feature = "movier-local"))))]
fn read_local(store: &crate::storage::Store) -> Result<Option<Vec<u8>>, &'static str> {
    store
        .secret::<Saved>(RECORD)
        .map_err(|_| LOCKED)?
        .map(|entry| serde_json::to_vec(&entry).map_err(|_| LOCKED))
        .transpose()
}

#[cfg(all(target_os = "macos", any(test, not(feature = "movier-local"))))]
fn write_local(store: &crate::storage::Store, value: &Saved) -> Result<(), &'static str> {
    if value.personal.is_some() {
        store.save_secret(RECORD, value)
    } else {
        store.delete_secret(RECORD)
    }
    .map_err(|_| LOCKED)
}

#[cfg(all(target_os = "macos", not(feature = "movier-local")))]
fn read_native() -> Result<Option<Vec<u8>>, &'static str> {
    read_local(&crate::storage::Store::standard().map_err(|_| LOCKED)?)
}
#[cfg(all(target_os = "macos", not(feature = "movier-local")))]
fn write_native(value: Option<&[u8]>) -> Result<(), &'static str> {
    let record = value
        .map(serde_json::from_slice::<Saved>)
        .transpose()
        .map_err(|_| LOCKED)?
        .unwrap_or_default();
    write_local(
        &crate::storage::Store::standard().map_err(|_| LOCKED)?,
        &record,
    )
}
#[cfg(all(not(target_os = "macos"), not(feature = "movier-local")))]
fn read_native() -> Result<Option<Vec<u8>>, &'static str> {
    match keyring::Entry::new(SERVICE, RECORD)
        .map_err(|_| LOCKED)?
        .get_secret()
    {
        Ok(bytes) => Ok(Some(bytes)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(LOCKED),
    }
}
#[cfg(all(not(target_os = "macos"), not(feature = "movier-local")))]
fn write_native(value: Option<&[u8]>) -> Result<(), &'static str> {
    let entry = keyring::Entry::new(SERVICE, RECORD).map_err(|_| LOCKED)?;
    if let Some(data) = value {
        return entry.set_secret(data).map_err(|_| LOCKED);
    }
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(LOCKED),
    }
}

impl Vault {
    async fn load(&self) -> Result<Saved, &'static str> {
        let bytes = match self {
            #[cfg(not(feature = "movier-local"))]
            Self::Native => tokio::task::spawn_blocking(read_native)
                .await
                .map_err(|_| LOCKED)??,
            #[cfg(any(test, feature = "movier-local"))]
            Self::Memory(slot) => slot.lock().map_err(|_| LOCKED)?.clone(),
        };
        let Some(bytes) = bytes else {
            return Ok(Saved::default());
        };
        let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| LOCKED)?;
        if saved
            .personal
            .as_ref()
            .is_some_and(|k| personal(k).as_ref() != Ok(k))
        {
            return Err(LOCKED);
        }
        Ok(saved)
    }
    async fn write(&self, saved: &Saved) -> Result<(), &'static str> {
        let bytes = saved
            .personal
            .as_ref()
            .map(|_| serde_json::to_vec(saved))
            .transpose()
            .map_err(|_| LOCKED)?;
        match self {
            #[cfg(not(feature = "movier-local"))]
            Self::Native => tokio::task::spawn_blocking(move || write_native(bytes.as_deref()))
                .await
                .map_err(|_| LOCKED)?,
            #[cfg(any(test, feature = "movier-local"))]
            Self::Memory(slot) => {
                *slot.lock().map_err(|_| LOCKED)? = bytes;
                Ok(())
            }
        }
    }
}

#[derive(Default)]
struct State {
    saved: Saved,
    ready: bool,
}
pub(crate) struct Gateway {
    app: Option<HeaderValue>,
    bundled: Option<HeaderValue>,
    http: Client,
    base: Url,
    vault: Vault,
    inner: Mutex<State>,
    public: watch::Sender<View>,
}
pub(crate) enum Change {
    Restore,
    Override(String),
}
pub(crate) type Trouble = (&'static str, Duration);

impl Gateway {
    fn new(http: Client, base: Url, vault: Vault) -> Arc<Self> {
        let (public, _) = watch::channel(View::default());
        Arc::new(Self {
            app: None,
            bundled: None,
            http,
            base,
            vault,
            inner: Mutex::default(),
            public,
        })
    }
    #[cfg(not(feature = "movier-local"))]
    pub(crate) fn hosted(http: Client) -> Arc<Self> {
        let mut access = Self::new(
            http,
            Url::parse("https://api.valhalladev.org/").unwrap(),
            Vault::Native,
        );
        let key = include_str!(concat!(env!("OUT_DIR"), "/catalogue.bin"));
        let gateway = Arc::get_mut(&mut access).unwrap();
        gateway.app = app_header(key);
        gateway.bundled = personal(include_str!(concat!(
            env!("OUT_DIR"),
            "/catalogue-tmdb.bin"
        )))
        .ok()
        .and_then(|value| header(&value).ok());
        access
    }
    #[cfg(any(test, feature = "movier-local"))]
    pub(crate) fn isolated(http: Client, base: Url) -> Arc<Self> {
        assert_eq!(base.scheme(), "http");
        assert_eq!(base.host_str(), Some("127.0.0.1"));
        let access = Self::new(http, base, Vault::Memory(Arc::default()));
        #[cfg(feature = "movier-local")]
        let access = {
            let mut access = access;
            let gateway = Arc::get_mut(&mut access).unwrap();
            gateway.app = std::env::var("REELSIGNAL_TEST_API_KEY")
                .ok()
                .as_deref()
                .and_then(app_header);
            gateway.bundled = std::env::var("REELSIGNAL_TEST_TMDB_KEY")
                .ok()
                .and_then(|value| personal(&value).ok())
                .and_then(|value| header(&value).ok());
            access
        };
        access
    }
    pub(crate) fn view(&self) -> View {
        self.public.borrow().clone()
    }
    fn publish(&self, state: &State, issue: Option<&'static str>) {
        self.public.send_replace(View {
            phase: if !state.ready {
                "locked"
            } else if self.app.is_some()
                && (self.bundled.is_some() || state.saved.personal.is_some())
            {
                "active"
            } else {
                "off"
            },
            personal: state.saved.personal.is_some(),
            issue,
        });
    }
    async fn save(&self, state: &mut State, next: Saved) -> Result<(), &'static str> {
        if let Err(err) = self.vault.write(&next).await {
            state.ready = false;
            state.saved = Saved::default();
            self.publish(state, Some(err));
            return Err(err);
        }
        state.saved = next;
        Ok(())
    }

    pub(crate) async fn change(self: &Arc<Self>, change: Change) -> Result<(), &'static str> {
        let access = self.clone();
        tokio::spawn(async move {
            let mut state = access.inner.lock().await;
            if matches!(change, Change::Restore) && state.ready {
                return Ok(());
            }
            if matches!(change, Change::Restore) || !state.ready {
                match access.vault.load().await {
                    Ok(value) => {
                        state.saved = value;
                        state.ready = true;
                    }
                    Err(error) => {
                        access.publish(&state, Some(error));
                        return Err(error);
                    }
                }
            }
            let mut next = state.saved.clone();
            match change {
                Change::Restore => {}
                Change::Override(input) => {
                    next.personal = if input.trim().is_empty() {
                        None
                    } else {
                        Some(personal(&input)?)
                    };
                    access.save(&mut state, next).await?;
                }
            }
            access.publish(&state, None);
            Ok(())
        })
        .await
        .map_err(|_| LOCKED)?
    }
    pub(crate) fn url(&self) -> Url {
        self.base
            .join("v1/movier/metadata")
            .expect("fixed API path")
    }
    // Loopback tests use the production header and error paths.
    #[cfg(test)]
    pub(crate) fn prime(self: &mut Arc<Self>, key: &str) -> bool {
        let Some(header) = app_header(key) else {
            return false;
        };
        let access = Arc::get_mut(self).unwrap();
        access.app = Some(header);
        access.bundled =
            personal(&std::env::var("REELSIGNAL_TEST_TMDB_KEY").unwrap_or_else(|_| "d".repeat(32)))
                .ok()
                .and_then(|value| self::header(&value).ok());
        let state = access.inner.get_mut();
        state.ready = true;
        access.public.send_replace(View {
            phase: "active",
            ..View::default()
        });
        true
    }
    #[cfg(test)]
    pub(crate) async fn restart(&self) -> Arc<Self> {
        let mut reopened = Self::new(self.http.clone(), self.base.clone(), self.vault.clone());
        let gateway = Arc::get_mut(&mut reopened).unwrap();
        gateway.app = self.app.clone();
        gateway.bundled = self.bundled.clone();
        reopened.change(Change::Restore).await.unwrap();
        reopened
    }
    pub(crate) async fn fetch(
        self: &Arc<Self>,
        url: Url,
    ) -> Result<(reqwest::Response, bool), Trouble> {
        // Only this fixed route can carry the native authorization headers.
        if url.origin() != self.base.origin()
            || url.path() != "/v1/movier/metadata"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(error_unavailable());
        }

        let (auth, personal, selected) = {
            let state = self.inner.lock().await;
            if !state.ready {
                return Err((LOCKED, Duration::from_secs(60)));
            }
            let bearer = self.app.clone().ok_or((OFF, Duration::from_secs(60)))?;
            let personal = state
                .saved
                .personal
                .as_deref()
                .map(header)
                .transpose()
                .map_err(|_| error_unavailable())?;
            let selected = personal
                .clone()
                .or_else(|| self.bundled.clone())
                .ok_or((OFF, Duration::from_secs(60)))?;
            (bearer, personal, selected)
        };
        let response = self
            .http
            .get(url)
            .header(AUTHORIZATION, auth)
            .header("X-TMDB-Credential", selected)
            .send()
            .await
            .map_err(|_| error_unavailable())?;
        let state = self.inner.lock().await;
        if !state.ready
            || state.saved.personal.as_deref().map(str::as_bytes)
                != personal.as_ref().map(HeaderValue::as_bytes)
        {
            return Err(error_unavailable());
        }
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.publish(&state, Some(REJECTED));
            return Err((REJECTED, Duration::from_secs(60)));
        }
        self.publish(&state, None);
        Ok((response, personal.is_some()))
    }
}
fn error_unavailable() -> Trouble {
    (UNAVAILABLE, Duration::from_secs(60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn isolated_override_roundtrip_protects_neighbors_and_rejects_broken_files() {
        use crate::storage::Store;
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let store = Store::for_test(temp.path());
        let path = temp.path().join("config");
        let file = path.join("local-secrets.json");
        let old = serde_json::json!({"tmdbKey":"legacy-private-fixture","retiredProvider":"unused-fixture"});
        store.save_secret(crate::storage::METADATA, &old).unwrap();
        assert!(read_local(&store).unwrap().is_none());
        let override_value = personal(&"d".repeat(32)).unwrap();
        let current = Saved {
            personal: Some(override_value.clone()),
        };
        write_local(&store, &current).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let reopened = Store::for_test(temp.path());
        let data = read_local(&reopened).unwrap().unwrap();
        let restored: Saved = serde_json::from_slice(&data).unwrap();
        assert!(restored.personal == Some(override_value));
        write_local(&reopened, &Saved::default()).unwrap();
        assert!(read_local(&store).unwrap().is_none());
        assert!(
            store
                .secret::<serde_json::Value>(crate::storage::METADATA)
                .unwrap()
                == Some(old)
        );
        std::fs::write(&file, b"bad-json").unwrap();
        assert_eq!(read_local(&store), Err(LOCKED));
        assert_eq!(write_local(&store, &current), Err(LOCKED));
        assert!(std::fs::read(&file).unwrap() == b"bad-json");
    }

    #[tokio::test]
    async fn upgrading_and_removing_keys_preserves_existing_preferences() {
        use crate::storage::{Settings, Store};
        let directory = tempfile::tempdir().unwrap();
        let store = Store::for_test(directory.path());
        let settings = Settings {
            sharing: false,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        let path = directory.path().join("config").join("settings.json");
        let original = std::fs::read(&path).unwrap();
        let vault = Vault::Memory(Arc::default());
        let client = Gateway::new(
            Client::new(),
            Url::parse("http://127.0.0.1:7/").unwrap(),
            vault.clone(),
        );
        client.change(Change::Restore).await.unwrap();
        client
            .change(Change::Override("b".repeat(32)))
            .await
            .unwrap();
        let reopened = client.restart().await;
        reopened
            .change(Change::Override(String::new()))
            .await
            .unwrap();
        assert!(!store.settings().unwrap().sharing);
        assert_eq!(std::fs::read(path).unwrap(), original);
        let saved = vault.load().await.unwrap();
        assert!(saved.personal.is_none());
    }

    #[tokio::test]
    async fn unfamiliar_vault_data_is_never_reinterpreted_as_an_api_key() {
        let old = br#"{"session":{"obsolete":true},"personal":null}"#.to_vec();
        let slot = Arc::new(std::sync::Mutex::new(Some(old.clone())));
        let client = Gateway::new(
            Client::new(),
            Url::parse("http://127.0.0.1:7/").unwrap(),
            Vault::Memory(slot.clone()),
        );
        assert_eq!(client.change(Change::Restore).await, Err(LOCKED));
        assert_eq!(client.view().phase, "locked");
        assert_eq!(
            client.change(Change::Override("a".repeat(32))).await,
            Err(LOCKED)
        );
        assert!(slot.lock().unwrap().as_deref() == Some(old.as_slice()));
    }

    #[tokio::test]
    async fn personal_keys_are_isolated_and_survive_restart() {
        let client = Gateway::isolated(Client::new(), Url::parse("http://127.0.0.1:7/").unwrap());
        client.change(Change::Restore).await.unwrap();
        client
            .change(Change::Override("a".repeat(32)))
            .await
            .unwrap();
        let copy = client.restart().await;
        assert!(copy.view().personal);
        let json = serde_json::to_string(&copy.view()).unwrap();
        assert!(!json.contains("test-only") && !json.contains(&"a".repeat(32)));
        assert!(
            copy.change(Change::Override("malformed".into()))
                .await
                .is_err()
        );
        assert!(copy.view().personal);
        copy.change(Change::Override(String::new())).await.unwrap();
        let copy = copy.restart().await;
        assert_eq!(copy.view().phase, "off");
        assert!(!copy.view().personal);
    }
    #[test]
    fn accepts_only_scoped_application_material() {
        for malformed in [
            "".to_owned(),
            "a".repeat(49),
            format!("rsapp_{}", "z".repeat(42)),
            format!("rsapp_{}!", "z".repeat(42)),
        ] {
            assert!(app_header(&malformed).is_none());
        }
        assert!(
            app_header(&format!("rsapp_{}", "z".repeat(43)))
                .unwrap()
                .is_sensitive()
        );
    }
}
