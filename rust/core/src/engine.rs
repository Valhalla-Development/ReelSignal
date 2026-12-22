use crate::{
    Content, Metadata, Playback, Source,
    discord::{self, Discord},
    metadata::{self, Lookup},
    now, preferred_playback,
    providers::{Failure, http_client, jellyfin, plex, trakt},
    storage::{self, Store},
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep_until},
};
use url::Url;

const WAIT: Duration = Duration::from_secs(3600);
const DISCORD_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub enum Status {
    #[default]
    SignedOut,
    Checking,
    Connected,
    Unavailable,
}

#[derive(Clone, Default, Serialize)]
pub struct Service {
    connected: bool,
    status: Status,
    issue: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub services: HashMap<Source, Service>,
    pub discord: Status,
    pub discord_issue: Option<String>,
    pub discord_retry_at: Option<u64>,
    pub playback: Option<Playback>,
    pub metadata: Metadata,
    pub message: String,
    pub settings: storage::Settings,
    pub keys: (bool, bool),
    pub quick_code: Option<String>,
    pub signing_in: bool,
    pub jellyfin_issue: Option<String>,
    pub trakt_issue: Option<String>,
    pub startup_issue: Option<String>,
    pub demo: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            services: Source::PRIORITY
                .into_iter()
                .map(|source| (source, Service::default()))
                .collect(),
            discord: Status::Checking,
            discord_issue: None,
            discord_retry_at: None,
            playback: None,
            metadata: Metadata::default(),
            message: "No playback service connected".into(),
            settings: storage::Settings::default(),
            keys: (false, false),
            quick_code: None,
            signing_in: false,
            jellyfin_issue: None,
            trakt_issue: None,
            startup_issue: None,
            demo: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Plex {
        server: String,
        username: String,
        token: String,
    },
    JellyfinPassword {
        server: String,
        username: String,
        password: String,
    },
    JellyfinQuick {
        server: String,
    },
    CancelJellyfin,
    Trakt {
        client: String,
    },
    CancelTrakt,
    Disconnect {
        source: Source,
    },
    Source {
        source: Option<Source>,
    },
    Share {
        enabled: bool,
    },
    DiscordIds {
        movie: String,
        series: String,
    },
    Metadata {
        omdb: Option<String>,
        tmdb: Option<String>,
    },
    ReadLog {
        previous: bool,
    },
    UpdateQuiescence {
        active: bool,
    },
    Quit,
}

enum Command {
    Action(Action),
    Callback(Url),
}

type Reply = Result<Option<String>, String>;
type Requests = mpsc::Sender<(Command, oneshot::Sender<Reply>)>;

pub struct Handle {
    tx: Requests,
    snapshot: watch::Receiver<Snapshot>,
}

impl Handle {
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.borrow().clone()
    }

    pub async fn action(&self, action: Action) -> Reply {
        self.request(Command::Action(action)).await
    }

    pub async fn callback(&self, url: Url) -> Reply {
        self.request(Command::Callback(url)).await
    }

    async fn request(&self, command: Command) -> Reply {
        let (tx, rx) = oneshot::channel();
        let unavailable = || "The ReelSignal engine has stopped.".to_owned();
        self.tx
            .send((command, tx))
            .await
            .map_err(|_| unavailable())?;
        rx.await.map_err(|_| unavailable())?
    }
}

struct Quick {
    client: jellyfin::Jellyfin,
    challenge: jellyfin::Challenge,
    deadline: Instant,
    check: Instant,
}

pub struct Engine {
    store: Option<Store>,
    http: Client,
    language: String,
    bundled_tmdb: String,
    credentials: metadata::Credentials,
    state: Snapshot,
    requests: mpsc::Receiver<(Command, oneshot::Sender<Reply>)>,
    output: watch::Sender<Snapshot>,
    plex: Option<plex::Plex>,
    jellyfin: Option<jellyfin::Jellyfin>,
    trakt: Option<trakt::Token>,
    sign_in: Option<trakt::SignIn>,
    quick: Option<Quick>,
    discord: Discord,
    update_quiescent: bool,
    reports: HashMap<Source, Playback>,
    cache: HashMap<String, (metadata::Details, Instant)>,
    last_rating_log: Option<String>,
    next_local: Instant,
    next_trakt: Instant,
    next_discord: Option<Instant>,
    discord_id: String,
}

impl Engine {
    pub fn new(demo: bool, language: String, bundled_tmdb: String) -> (Self, Handle) {
        let (tx, requests) = mpsc::channel(24);
        let state = if demo {
            demo_snapshot()
        } else {
            Snapshot::default()
        };
        let (output, snapshot) = watch::channel(state.clone());
        let time = Instant::now();
        (
            Self {
                store: None,
                http: http_client(),
                language,
                bundled_tmdb,
                credentials: metadata::Credentials::default(),
                state,
                requests,
                output,
                plex: None,
                jellyfin: None,
                trakt: None,
                sign_in: None,
                quick: None,
                discord: Discord::default(),
                update_quiescent: false,
                reports: HashMap::new(),
                cache: HashMap::new(),
                last_rating_log: None,
                next_local: time,
                next_trakt: time,
                next_discord: Some(time),
                discord_id: String::new(),
            },
            Handle { tx, snapshot },
        )
    }

    pub async fn run(mut self) {
        if !self.state.demo {
            match Store::standard() {
                Ok(store) => self.store = Some(store),
                Err(error) => self.state.startup_issue = Some(error.to_string()),
            }
            self.load();
            self.emit();
        }
        loop {
            let next_quick = self
                .quick
                .as_ref()
                .map(|quick| quick.check)
                .unwrap_or_else(|| Instant::now() + WAIT);
            let deadline = if self.state.demo {
                Instant::now() + WAIT
            } else {
                [
                    self.next_local,
                    self.next_trakt,
                    self.next_discord.unwrap_or_else(|| Instant::now() + WAIT),
                    next_quick,
                ]
                .into_iter()
                .min()
                .unwrap()
            };
            tokio::select! {
                request = self.requests.recv() => {
                    let Some((command, reply)) = request else { break };
                    let quitting = matches!(command, Command::Action(Action::Quit));
                    let result = match command {
                        Command::Action(action) => self.apply(action).await,
                        Command::Callback(url) => {
                            let result = self.callback(url).await;
                            if let Err(error) = &result { self.state.trakt_issue = Some(error.clone()); }
                            result
                        }
                    };
                    self.emit();
                    let _ = reply.send(result);
                    if quitting { break; }
                }
                () = sleep_until(deadline), if !self.state.demo => {
                    if next_quick <= Instant::now() { self.check_quick().await; }
                    self.poll().await;
                    self.emit();
                }
            }
        }
        let _ = self.discord.clear().await;
    }

    fn emit(&self) {
        self.output.send_replace(self.state.clone());
    }

    fn store(&self) -> Result<&Store, String> {
        self.store
            .as_ref()
            .ok_or_else(|| storage::Error::Settings.to_string())
    }

    fn load(&mut self) {
        let Some(store) = &self.store else { return };
        match store.settings() {
            Ok(settings) => self.state.settings = settings,
            Err(error) => self.state.startup_issue = Some(error.to_string()),
        }
        let trakt_account = self.trakt_account();
        let plex = store.secret::<plex::Credentials>(storage::PLEX);
        let jellyfin = store.secret::<jellyfin::Credentials>(storage::JELLYFIN);
        let trakt = store.secret::<trakt::Token>(&trakt_account);
        let keys = store.secret::<metadata::Credentials>(storage::METADATA);
        self.plex = self
            .load_result(Source::Plex, plex)
            .map(|value| plex::Plex::new(self.http.clone(), value));
        self.jellyfin = self
            .load_result(Source::Jellyfin, jellyfin)
            .map(|value| jellyfin::Jellyfin::new(self.http.clone(), value));
        self.trakt = self.load_result(Source::Trakt, trakt);
        match keys {
            Ok(keys) => self.credentials = keys.unwrap_or_default(),
            Err(error) => self.state.startup_issue = Some(error.to_string()),
        }
        self.state.keys = self.credentials.saved();
    }

    fn load_result<T>(
        &mut self,
        source: Source,
        value: Result<Option<T>, storage::Error>,
    ) -> Option<T> {
        match value {
            Ok(value) => {
                self.connection(source, value.is_some());
                value
            }
            Err(error) => {
                self.report(source, Status::Unavailable, Some(error.to_string()));
                self.state.startup_issue = Some(error.to_string());
                None
            }
        }
    }

    async fn apply(&mut self, action: Action) -> Reply {
        if self.state.demo {
            match action {
                Action::ReadLog { .. } => {
                    return Ok(Some(
                        "Fixture playback is active. Real accounts and Discord are isolated."
                            .into(),
                    ));
                }
                Action::Share { enabled } => self.state.settings.sharing = enabled,
                _ => {}
            }
            return Ok(None);
        }
        match action {
            Action::Plex {
                server,
                username,
                token,
            } => {
                let credential =
                    plex::Credentials::new(&server, &token, &username).map_err(display)?;
                let mut client = plex::Plex::new(self.http.clone(), credential.clone());
                client.watching().await.map_err(display)?;
                self.store()?
                    .save_secret(storage::PLEX, &credential)
                    .map_err(display)?;
                self.plex = Some(client);
                self.connection(Source::Plex, true);
                self.enable_sharing().await?;
            }
            Action::JellyfinPassword {
                server,
                username,
                password,
            } => {
                self.quick = None;
                self.state.quick_code = None;
                let client =
                    jellyfin::Jellyfin::sign_in(self.http.clone(), &server).map_err(display)?;
                self.save_jellyfin(
                    client
                        .authenticate_password(&username, &password)
                        .await
                        .map_err(display)?,
                )
                .await?;
            }
            Action::JellyfinQuick { server } => {
                self.state.jellyfin_issue = None;
                let client =
                    jellyfin::Jellyfin::sign_in(self.http.clone(), &server).map_err(display)?;
                let challenge = client.initiate().await.map_err(display)?;
                self.state.quick_code = Some(challenge.code.clone());
                let now = Instant::now();
                self.quick = Some(Quick {
                    client,
                    challenge,
                    deadline: now + Duration::from_secs(120),
                    check: now + Duration::from_secs(3),
                });
            }
            Action::CancelJellyfin => {
                self.quick = None;
                self.state.quick_code = None;
                self.state.jellyfin_issue = None;
            }
            Action::Trakt { client } => {
                self.state.trakt_issue = None;
                let flow = trakt::SignIn::new(&client);
                let url = flow.url();
                self.sign_in = Some(flow);
                self.state.signing_in = true;
                return Ok(Some(url.into()));
            }
            Action::CancelTrakt => {
                self.sign_in = None;
                self.state.signing_in = false;
                self.state.trakt_issue = None;
            }
            Action::Disconnect { source } => {
                let account = match source {
                    Source::Plex => storage::PLEX.into(),
                    Source::Jellyfin => storage::JELLYFIN.into(),
                    Source::Trakt => self.trakt_account(),
                };
                self.store()?.delete_secret(&account).map_err(display)?;
                match source {
                    Source::Plex => self.plex = None,
                    Source::Jellyfin => self.jellyfin = None,
                    Source::Trakt => self.trakt = None,
                }
                self.connection(source, false);
                self.reports.remove(&source);
                self.restart().await;
            }
            Action::Source { source } => {
                self.preferences(|prefs| prefs.source = source)?;
                self.restart().await;
            }
            Action::Share { enabled } => {
                self.preferences(|prefs| prefs.sharing = enabled)?;
                self.restart().await;
            }
            Action::DiscordIds { movie, series } => {
                let movie = validated_id(&movie, discord::MOVIE_ID)?;
                let series = validated_id(&series, discord::SERIES_ID)?;
                self.preferences(|prefs| {
                    prefs.movie_id = movie;
                    prefs.series_id = series;
                })?;
                self.restart().await;
            }
            Action::Metadata { omdb, tmdb } => {
                let mut keys = self.credentials.clone();
                if let Some(value) = omdb {
                    keys.omdb_key = value.trim().into();
                }
                if let Some(value) = tmdb {
                    keys.tmdb_key = value.trim().into();
                }
                if keys.saved() == (false, false) {
                    self.store()?
                        .delete_secret(storage::METADATA)
                        .map_err(display)?;
                } else {
                    self.store()?
                        .save_secret(storage::METADATA, &keys)
                        .map_err(display)?;
                }
                self.credentials = keys;
                self.state.keys = self.credentials.saved();
                self.cache.clear();
                self.restart().await;
            }
            Action::ReadLog { previous } => {
                return self.store()?.read_log(previous).map(Some).map_err(display);
            }
            Action::UpdateQuiescence { active } => {
                self.update_quiescent = active;
                if active {
                    let _ = self.discord.clear().await;
                } else {
                    self.next_local = Instant::now();
                    self.next_discord = Some(Instant::now());
                }
            }
            Action::Quit => {
                let _ = self.discord.clear().await;
            }
        }
        Ok(None)
    }

    fn preferences(&mut self, change: impl FnOnce(&mut storage::Settings)) -> Result<(), String> {
        let mut settings = self.state.settings.clone();
        change(&mut settings);
        self.store()?.save_settings(&settings).map_err(display)?;
        self.state.settings = settings;
        Ok(())
    }

    async fn restart(&mut self) {
        let _ = self.discord.clear().await;
        self.discord = Discord::default();
        self.next_local = Instant::now();
        self.next_trakt = Instant::now();
        self.next_discord = Some(Instant::now());
        self.discord_id.clear();
        self.state.discord_issue = None;
        self.state.discord_retry_at = None;
        self.state.playback = None;
        self.state.metadata = Metadata::default();
    }

    async fn enable_sharing(&mut self) -> Result<(), String> {
        let result = self.preferences(|prefs| prefs.sharing = true);
        self.restart().await;
        result
    }

    fn record(&self, category: &str, text: &str) {
        if let Some(store) = &self.store {
            store.record(category, text);
        }
    }

    fn report(&mut self, source: Source, status: Status, issue: Option<String>) {
        let previous = &self.state.services[&source];
        if previous.status != status || previous.issue != issue {
            let event = issue.as_deref().unwrap_or(match status {
                Status::Checking => "Checking",
                Status::SignedOut => "Signed out",
                Status::Connected => "Connected",
                Status::Unavailable => "Unavailable",
            });
            self.record(source.name(), event);
            let service = self.state.services.get_mut(&source).unwrap();
            service.status = status;
            service.issue = issue;
        }
    }

    fn connection(&mut self, source: Source, available: bool) {
        self.state.services.get_mut(&source).unwrap().connected = available;
        self.report(
            source,
            if available {
                Status::Checking
            } else {
                Status::SignedOut
            },
            None,
        );
    }

    async fn save_jellyfin(&mut self, credential: jellyfin::Credentials) -> Result<(), String> {
        self.store()?
            .save_secret(storage::JELLYFIN, &credential)
            .map_err(display)?;
        self.jellyfin = Some(jellyfin::Jellyfin::new(self.http.clone(), credential));
        self.connection(Source::Jellyfin, true);
        self.state.jellyfin_issue = None;
        self.enable_sharing().await
    }

    async fn check_quick(&mut self) {
        let Some(mut quick) = self.quick.take() else {
            return;
        };
        let result = if quick.deadline <= Instant::now() {
            Err(Failure::ExpiredQuickConnect.to_string())
        } else {
            match quick.client.check(&quick.challenge).await {
                Ok(false) | Err(Failure::Network(_)) => {
                    quick.check = Instant::now() + Duration::from_secs(3);
                    self.quick = Some(quick);
                    return;
                }
                Ok(true) => match quick.client.authenticate_quick(&quick.challenge).await {
                    Ok(credential) => self.save_jellyfin(credential).await,
                    Err(error) => Err(error.to_string()),
                },
                Err(error) => Err(error.to_string()),
            }
        };
        self.state.quick_code = None;
        self.state.jellyfin_issue = result.err();
    }

    async fn callback(&mut self, url: Url) -> Reply {
        let flow = self
            .sign_in
            .as_ref()
            .ok_or_else(|| "Start Trakt sign-in in Settings.".to_owned())?;
        let code = flow.callback_code(&url).map_err(display)?;
        let flow = self.sign_in.take().unwrap();
        self.state.signing_in = false;
        let client = trakt::Trakt::new(self.http.clone(), flow.client_id.clone());
        let token = client.sign_in(&flow, &code).await.map_err(display)?;
        self.store()?
            .save_secret(&trakt::account(&flow.client_id), &token)
            .map_err(display)?;
        self.preferences(|prefs| {
            prefs.trakt_client = if flow.client_id == trakt::DEFAULT_CLIENT_ID {
                String::new()
            } else {
                flow.client_id
            };
        })?;
        self.trakt = Some(token);
        self.connection(Source::Trakt, true);
        self.state.trakt_issue = None;
        self.enable_sharing().await?;
        Ok(None)
    }

    fn trakt_account(&self) -> String {
        trakt::account(trakt::client_id(&self.state.settings.trakt_client))
    }

    async fn refresh(
        &mut self,
        client: &trakt::Trakt,
        old: &trakt::Token,
    ) -> Result<trakt::Token, Failure> {
        let token = client.refresh(old).await?;
        self.trakt = Some(token.clone());
        let saved = self.store().and_then(|store| {
            store
                .save_secret(&self.trakt_account(), &token)
                .map_err(display)
        });
        if let Err(error) = saved {
            self.state.startup_issue = Some(error);
            self.record("Trakt", "Could not save a refreshed connection");
        }
        Ok(token)
    }

    async fn trakt_watching(
        &mut self,
        mut token: trakt::Token,
    ) -> Result<Option<Playback>, Failure> {
        let client = trakt::Trakt::new(
            self.http.clone(),
            trakt::client_id(&self.state.settings.trakt_client).into(),
        );
        let renewed = token.expires_soon();
        if renewed {
            token = self.refresh(&client, &token).await?;
        }
        match client.watching(&token).await {
            Err(Failure::ExpiredTrakt) if !renewed => {
                let token = self.refresh(&client, &token).await?;
                client.watching(&token).await
            }
            result => result,
        }
    }

    async fn poll(&mut self) {
        let instant = Instant::now();
        if self.next_local <= instant {
            let (plex, jellyfin) = tokio::join!(
                async {
                    match &mut self.plex {
                        Some(client) => Some(client.watching().await),
                        None => None,
                    }
                },
                async {
                    match &mut self.jellyfin {
                        Some(client) => Some(client.watching().await),
                        None => None,
                    }
                },
            );
            if let Some(plex) = plex {
                self.store_report(Source::Plex, plex);
            }
            if let Some(jellyfin) = jellyfin {
                self.store_report(Source::Jellyfin, jellyfin);
            }
            self.next_local = Instant::now()
                + if self.plex.is_some() || self.jellyfin.is_some() {
                    Duration::from_secs(10)
                } else {
                    WAIT
                };
        }
        if self.next_trakt <= instant {
            self.next_trakt = Instant::now() + WAIT;
            if let Some(token) = self.trakt.clone() {
                let result = self.trakt_watching(token).await;
                let delay = match result {
                    Err(Failure::ExpiredTrakt) => {
                        self.trakt = None;
                        self.connection(Source::Trakt, false);
                        self.state.trakt_issue = Some(Failure::ExpiredTrakt.to_string());
                        self.reports.remove(&Source::Trakt);
                        if let Some(store) = &self.store {
                            let _ = store.delete_secret(&self.trakt_account());
                        }
                        WAIT
                    }
                    result => {
                        let delay = match &result {
                            Err(Failure::Http {
                                retry_after: Some(delay),
                                ..
                            }) => (*delay).clamp(Duration::from_secs(30), WAIT),
                            Ok(Some(item)) => {
                                Duration::from_secs((item.end - now()).clamp(1, 15) as u64)
                            }
                            _ => Duration::from_secs(30),
                        };
                        self.store_report(Source::Trakt, result);
                        delay
                    }
                };
                self.next_trakt = Instant::now() + delay;
            }
        }
        let selected = self
            .state
            .settings
            .source
            .filter(|source| self.state.services[source].connected);
        let current = now();
        let item = preferred_playback(
            |source| {
                self.reports
                    .get(&source)
                    .filter(|item| item.end > current)
                    .cloned()
            },
            selected,
        );
        let previous_key = self.state.playback.as_ref().map(Playback::metadata_key);
        if previous_key != item.as_ref().map(Playback::metadata_key) {
            self.last_rating_log = None;
            self.record(
                "Playback",
                if item.is_some() {
                    "Active title changed"
                } else {
                    "Playback stopped"
                },
            );
        }
        if let Some(item) = item {
            self.publish(item).await;
        } else {
            let _ = self.discord.clear().await;
            self.state.playback = None;
            self.state.metadata = Metadata::default();
            let issue = match selected {
                Some(source) => self.state.services[&source].issue.clone(),
                None => Source::PRIORITY
                    .iter()
                    .find_map(|source| self.state.services[source].issue.clone()),
            };
            self.state.message = issue.unwrap_or_else(|| {
                if self
                    .state
                    .services
                    .values()
                    .any(|service| service.connected)
                {
                    "Nothing playing".into()
                } else {
                    "No playback service connected".into()
                }
            });
        }
        // Publishing verifies the same socket when playback is being shared.
        if !self.update_quiescent && (self.state.playback.is_none() || !self.state.settings.sharing)
        {
            let id = self.state.settings.movie_id.clone();
            if self.discord_due(&id, Instant::now()) {
                let result = self.discord.verify(&id).await;
                self.discord_status(&id, result);
            }
        }
    }

    fn discord_due(&self, id: &str, now: Instant) -> bool {
        self.discord_id != id || self.next_discord.is_some_and(|deadline| deadline <= now)
    }

    async fn publish(&mut self, item: Playback) {
        let key = item.metadata_key();
        if self
            .cache
            .get(&key)
            .is_none_or(|(_, expiry)| *expiry <= Instant::now())
        {
            let lookup = Lookup::new(
                self.http.clone(),
                self.credentials.clone(),
                self.language.clone(),
                &self.bundled_tmdb,
            );
            let details = lookup.get(&item).await;
            if let Some(issue) = &details.metadata.artwork_issue {
                self.record("TMDB", issue);
            }
            let deadline = Instant::now() + details.ttl;
            if self.cache.len() >= 32 {
                self.cache.retain(|_, (_, expiry)| *expiry > Instant::now());
                if self.cache.len() >= 32 {
                    self.cache.clear();
                }
            }
            self.cache.insert(key.clone(), (details, deadline));
        }
        if item.end <= now() {
            let _ = self.discord.clear().await;
            self.state.playback = None;
            self.state.metadata = Metadata::default();
            self.state.message = "Nothing playing".into();
            return;
        }
        let (details, _) = &self.cache[&key];
        if self.last_rating_log != details.rating_log {
            if let Some(log) = &details.rating_log {
                self.record("Ratings", log);
            }
            self.last_rating_log = details.rating_log.clone();
        }
        let item = item.localized(&details.metadata);
        self.state.message.clone_from(&item.title);
        self.state.metadata.clone_from(&details.metadata);
        if self.state.settings.sharing && !self.update_quiescent {
            let id = match item.content {
                Content::Movie => self.state.settings.movie_id.clone(),
                Content::Episode { .. } => self.state.settings.series_id.clone(),
            };
            if self.state.discord == Status::Connected || self.discord_due(&id, Instant::now()) {
                let result = self
                    .discord
                    .publish(&id, item.activity(&details.metadata, &id))
                    .await;
                self.discord_status(&id, result);
            }
        }
        self.state.playback = Some(item);
    }

    fn discord_status(&mut self, id: &str, result: Result<(), discord::Error>) {
        let (status, issue, retry) = match result {
            Ok(()) => (Status::Connected, None, true),
            Err(error) => {
                let retry = !matches!(error, discord::Error::Application);
                (Status::Unavailable, Some(error.to_string()), retry)
            }
        };
        self.discord_id.clear();
        self.discord_id.push_str(id);
        self.next_discord = retry.then(|| Instant::now() + DISCORD_INTERVAL);
        self.state.discord_retry_at = if status == Status::Unavailable {
            self.next_discord.map(|deadline| {
                let now = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default();
                let remaining = deadline.saturating_duration_since(Instant::now());
                (now + remaining).as_millis() as u64
            })
        } else {
            None
        };
        if self.state.discord != status || self.state.discord_issue != issue {
            self.record("Discord", issue.as_deref().unwrap_or("Connected"));
        }
        self.state.discord = status;
        self.state.discord_issue = issue;
    }

    fn store_report(&mut self, source: Source, result: Result<Option<Playback>, Failure>) {
        let (item, issue) = match result {
            Ok(item) => (item, None),
            Err(error) => (None, Some(error.to_string())),
        };
        self.report(
            source,
            if issue.is_some() {
                Status::Unavailable
            } else {
                Status::Connected
            },
            issue,
        );
        if let Some(item) = item {
            self.reports.insert(source, item);
        } else {
            self.reports.remove(&source);
        }
    }
}

fn validated_id(value: &str, default: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(default.to_owned());
    }
    if discord::valid_id(value) {
        Ok(value.to_owned())
    } else {
        Err("Enter a numeric Discord application ID.".into())
    }
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn demo_snapshot() -> Snapshot {
    let mut state = Snapshot {
        demo: true,
        discord: Status::Connected,
        message: "Supernatural".into(),
        ..Default::default()
    };
    state.services.insert(
        Source::Trakt,
        Service {
            connected: true,
            status: Status::Connected,
            issue: None,
        },
    );
    let current = now();
    state.playback = Some(Playback {
        source: Source::Trakt,
        title: "Supernatural".into(),
        year: None,
        imdb: None,
        tmdb: None,
        content: Content::Episode {
            season: 4,
            number: 7,
            title: Some("It’s the Great Pumpkin, Sam Winchester".into()),
        },
        link: Url::parse("https://trakt.tv/shows/supernatural/seasons/4/episodes/7").unwrap(),
        start: current - 300,
        end: current + 2277,
        item_id: None,
    });
    state
}

#[cfg(test)]
mod discord_retry_tests {
    use super::*;

    #[tokio::test]
    async fn schedules_transient_failures_and_stops_countdown_on_recovery() {
        let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
        engine.discord_status(discord::MOVIE_ID, Err(discord::Error::Unavailable));
        let retry = engine.next_discord.unwrap();
        assert!(engine.state.discord_retry_at.is_some());
        assert!(!engine.discord_due(discord::MOVIE_ID, retry - Duration::from_millis(1)));
        assert!(engine.discord_due(discord::MOVIE_ID, retry));

        engine.discord_status(discord::MOVIE_ID, Ok(()));
        assert_eq!(engine.state.discord, Status::Connected);
        assert!(engine.state.discord_issue.is_none());
        assert!(engine.state.discord_retry_at.is_none());

        engine.discord_status("invalid", Err(discord::Error::Application));
        assert!(!engine.discord_due("invalid", retry + WAIT));
        assert!(engine.discord_due(discord::SERIES_ID, retry));
        assert!(engine.state.discord_retry_at.is_none());
    }
}
