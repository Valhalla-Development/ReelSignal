use crate::{
    Content, Metadata, Playback, PresenceVisibility, Source,
    discord::{self, Discord},
    metadata::{self, Lookup},
    now, preferred_playback_in_order,
    providers::{Failure, http_client, jellyfin, kodi, plex, trakt},
    storage::{self, Snooze, Store},
};
use futures_util::future::{BoxFuture, OptionFuture};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, SystemTime},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::{Id, JoinHandle, JoinSet},
    time::{Instant, sleep_until},
};
use url::Url;

const WAIT: Duration = Duration::from_secs(3600);
const DISCORD_INTERVAL: Duration = Duration::from_secs(10);
const NUVIO_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(90);
// The receiver coalesces repeated failures for one minute. Keep a current
// failure visible between reports, but let an abandoned attempt fade out.
const NUVIO_REJECTION_LIFETIME: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq)]
struct ReportExpiry {
    deadline: Instant,
    wall_seconds: i64,
}

impl ReportExpiry {
    fn active(&self, instant: Instant, seconds: i64) -> bool {
        // Some monotonic clocks pause during suspend. Wall time catches a
        // missed heartbeat on wake, while Instant preserves subsecond timing
        // and prevents a backward clock change from extending the session.
        self.deadline > instant && self.wall_seconds > seconds
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub enum Status {
    #[default]
    SignedOut,
    Checking,
    Connected,
    Unavailable,
}

#[derive(Clone, Copy, Serialize)]
pub enum PlaybackState {
    Playing,
    Paused,
}

impl PlaybackState {
    fn current(item: &Playback, seconds: i64) -> Option<Self> {
        if item.paused_at.is_some() {
            Some(Self::Paused)
        } else {
            (item.end > seconds).then_some(Self::Playing)
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub enum NuvioRejection {
    MissingEpisode,
    InvalidEvent,
}

#[derive(Clone, Default, Serialize)]
pub struct Service {
    pub connected: bool,
    status: Status,
    issue: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct DiscordPreview {
    application: String,
    activity: serde_json::Value,
}

impl DiscordPreview {
    pub fn button_url(&self, index: usize) -> Option<&str> {
        self.activity
            .get("buttons")?
            .as_array()?
            .get(index)?
            .get("url")?
            .as_str()
    }
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub services: HashMap<Source, Service>,
    pub discord: Status,
    pub discord_issue: Option<String>,
    pub discord_retry_at: Option<u64>,
    pub discord_preview: Option<DiscordPreview>,
    pub snooze_needs_resume: bool,
    pub playback: Option<Playback>,
    pub active_sources: HashMap<Source, PlaybackState>,
    pub nuvio_playback_active: bool,
    pub nuvio_rejection: Option<NuvioRejection>,
    pub metadata: Metadata,
    pub message: String,
    pub settings: storage::Settings,
    pub system_locale: String,
    pub tmdb_saved: bool,
    pub tmdb_configured: bool,
    pub managed_metadata: bool,
    pub isolated_metadata: bool,
    #[cfg(feature = "movier")]
    pub metadata_access: crate::gateway::View,
    pub quick_code: Option<String>,
    pub signing_in: bool,
    pub trakt_device: Option<trakt::DevicePrompt>,
    pub jellyfin_issue: Option<String>,
    pub plex_signing_in: bool,
    pub plex_servers: Vec<plex::account::ServerChoice>,
    pub playback_devices: HashMap<Source, Vec<crate::providers::PlaybackDevice>>,
    pub trakt_issue: Option<String>,
    pub startup_issue: Option<String>,
    pub settings_ready: bool,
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
            discord_preview: None,
            snooze_needs_resume: false,
            playback: None,
            active_sources: HashMap::new(),
            nuvio_playback_active: false,
            nuvio_rejection: None,
            metadata: Metadata::default(),
            message: "No playback service connected".into(),
            settings: storage::Settings::default(),
            system_locale: String::new(),
            tmdb_saved: false,
            tmdb_configured: false,
            managed_metadata: cfg!(feature = "movier"),
            isolated_metadata: cfg!(feature = "movier-local"),
            #[cfg(feature = "movier")]
            metadata_access: Default::default(),
            quick_code: None,
            signing_in: false,
            trakt_device: None,
            jellyfin_issue: None,
            plex_signing_in: false,
            plex_servers: Vec::new(),
            playback_devices: HashMap::new(),
            trakt_issue: None,
            startup_issue: None,
            settings_ready: false,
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
    PlexPin {
        #[serde(default)]
        legacy: bool,
    },
    CancelPlexPin,
    PlexSelect {
        server: String,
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
    Kodi {
        server: String,
        username: String,
        password: String,
    },
    Emby {
        server: String,
        username: String,
        password: String,
    },
    Trakt {
        client: String,
    },
    TraktDevice {
        client: String,
    },
    TraktDevicePage,
    CancelTrakt,
    Disconnect {
        source: Source,
    },
    Source {
        source: Option<Source>,
    },
    SourcePriority {
        order: Vec<Source>,
        prefer_playing: bool,
    },
    PlaybackDevice {
        source: Source,
        device: Option<String>,
    },
    Share {
        enabled: bool,
    },
    Snooze {
        duration: SnoozeDuration,
    },
    ResumeSharing,
    ClearPlayback,
    Appearance {
        appearance: storage::Appearance,
    },
    UiLanguage {
        language: storage::UiLanguage,
    },
    ShowPaused {
        enabled: bool,
    },
    DiscordVisibility {
        visibility: PresenceVisibility,
    },
    DismissSetup,
    DiscordIds {
        movie: String,
        series: String,
    },
    #[cfg(feature = "movier")]
    InvalidateArtwork,
    Metadata {
        tmdb: Option<String>,
    },
    ExportDiagnostics {
        #[serde(default)]
        include_media: bool,
    },
    ReadLog {
        previous: bool,
    },
    UpdateQuiescence {
        active: bool,
    },
    Quit,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnoozeDuration {
    HalfHour,
    Hour,
    UntilNextTitle,
}

enum Command {
    Action(Action),
    Callback(Url),
    TrackingReceiver(Source, bool),
    TrackingRejected(Option<String>),
    TrackingEvent {
        source: Source,
        event: crate::nuvio::Event,
        received_at: Instant,
        seconds: i64,
    },
}

type Reply = Result<Option<String>, String>;
type Requests = mpsc::Sender<(Command, oneshot::Sender<Reply>)>;

// The panel can read the last published snapshot as soon as a computer wakes,
// before any engine timer fires. Carry only timing and state for other sources.
#[derive(Default)]
struct Published {
    state: Snapshot,
    reports: Vec<ReportState>,
    rejection: Option<(NuvioRejection, ReportExpiry)>,
}

struct ReportState {
    source: Source,
    state: PlaybackState,
    end: i64,
    expiry: Option<ReportExpiry>,
}

impl Published {
    fn read(&self, instant: Instant, seconds: i64) -> Snapshot {
        let mut snapshot = self.state.clone();
        if snapshot.demo {
            return snapshot;
        }
        snapshot.nuvio_rejection = self
            .rejection
            .filter(|(_, expiry)| expiry.active(instant, seconds))
            .map(|(reason, _)| reason);
        for report in &self.reports {
            if report
                .expiry
                .is_some_and(|expiry| !expiry.active(instant, seconds))
                || matches!(report.state, PlaybackState::Playing) && report.end <= seconds
            {
                continue;
            }
            snapshot.active_sources.insert(report.source, report.state);
        }
        snapshot.nuvio_playback_active = snapshot.active_sources.contains_key(&Source::Nuvio);
        if let Some(item) = &snapshot.playback
            && !snapshot.active_sources.contains_key(&item.source)
        {
            snapshot.playback = None;
            snapshot.message = "Nothing playing".into();
            snapshot.metadata = Metadata::default();
            snapshot.discord_preview = None;
        }
        snapshot
    }
}

#[derive(Clone)]
pub struct Handle {
    tx: Requests,
    snapshot: watch::Receiver<Published>,
    #[cfg(feature = "movier")]
    lookup: Lookup,
    #[cfg(not(feature = "movier"))]
    http: Client,
}

impl Handle {
    pub fn snapshot(&self) -> Snapshot {
        let state = self.snapshot.borrow().read(Instant::now(), now());
        #[cfg(feature = "movier")]
        let state = {
            let mut state = state;
            if let Some(access) = self.lookup.access() {
                state.metadata_access = access.view();
                state.tmdb_configured = state.metadata_access.phase == "active";
                state.tmdb_saved = state.metadata_access.personal;
            }
            state
        };
        state
    }

    pub async fn action(&self, action: Action) -> Reply {
        #[cfg(feature = "movier")]
        if let Action::Metadata { tmdb } = &action {
            use crate::gateway::Change;
            if self.snapshot.borrow().state.demo && !cfg!(feature = "movier-local") {
                return Err("Connections are unavailable in the preview.".into());
            }
            let change = tmdb
                .as_ref()
                .map_or(Change::Restore, |input| Change::Override(input.clone()));
            let access = self
                .lookup
                .access()
                .ok_or("Metadata configuration is unavailable.")?;
            let result = access.change(change).await;
            self.request(Command::Action(Action::InvalidateArtwork))
                .await?;
            result.map_err(str::to_owned)?;
            return Ok(None);
        }
        #[cfg(not(feature = "movier"))]
        if let Action::Metadata { tmdb } = &action
            && !self.snapshot.borrow().state.demo
        {
            let credentials = metadata::Credentials {
                tmdb_key: tmdb.as_deref().unwrap_or_default().trim().to_owned(),
            };
            Lookup::new(self.http.clone(), credentials, String::new(), "")
                .validate_key()
                .await?;
        }
        self.request(Command::Action(action)).await
    }

    pub async fn callback(&self, url: Url) -> Reply {
        self.request(Command::Callback(url)).await
    }

    pub async fn tracking_receiver(&self, source: Source, enabled: bool) -> Reply {
        self.request(Command::TrackingReceiver(source, enabled))
            .await
    }

    pub async fn tracking_rejected(&self, imdb: Option<String>) -> Reply {
        self.request(Command::TrackingRejected(imdb)).await
    }

    pub async fn tracking_event(
        &self,
        source: Source,
        event: crate::nuvio::Event,
        received_at: Instant,
        seconds: i64,
    ) -> Reply {
        self.request(Command::TrackingEvent {
            source,
            event,
            received_at,
            seconds,
        })
        .await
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

// Poll sign-in alongside commands. Dropping the future cancels both the
// delay and any pending request, including an approval already in flight.
type PendingSignIn<T> = Option<BoxFuture<'static, Result<T, String>>>;

struct PendingTraktDevice {
    client_id: String,
    task: JoinHandle<Result<trakt::Token, Failure>>,
}
impl Drop for PendingTraktDevice {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct ProviderEventTask(JoinHandle<()>);

impl Drop for ProviderEventTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct PendingMetadata {
    key: String,
    task: JoinHandle<metadata::Details>,
}

impl Drop for PendingMetadata {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type ProviderResult = Result<Option<Playback>, Failure>;

enum TraktPoll {
    Renewed(trakt::Trakt, trakt::Token),
    Report(ProviderResult),
}

struct PendingTraktPoll(JoinHandle<TraktPoll>);

impl Drop for PendingTraktPoll {
    fn drop(&mut self) {
        self.0.abort();
    }
}

const LOCAL_SOURCES: [Source; 4] = [Source::Plex, Source::Jellyfin, Source::Emby, Source::Kodi];

enum LocalPoll {
    Plex(plex::Plex, ProviderResult),
    Jellyfin(jellyfin::Jellyfin, ProviderResult),
    Emby(jellyfin::Jellyfin, ProviderResult),
    Kodi(ProviderResult),
}

struct LocalSchedule {
    next: Instant,
    last_started: Instant,
    retry_until: Option<Instant>,
    hinted: bool,
}

impl LocalSchedule {
    fn new(now: Instant) -> Self {
        Self {
            next: now,
            last_started: now,
            retry_until: None,
            hinted: false,
        }
    }

    fn hint(&mut self, now: Instant, pending: bool) {
        if pending {
            self.hinted = true;
        } else {
            let earliest = (self.last_started + Duration::from_secs(1))
                .max(now)
                .max(self.retry_until.unwrap_or(now));
            self.next = self.next.min(earliest);
        }
    }

    fn complete(&mut self, now: Instant, result: &ProviderResult) {
        let hinted = std::mem::take(&mut self.hinted);
        let delay = match result {
            Err(Failure::Http {
                retry_after: Some(delay),
                ..
            }) => (*delay).max(Duration::from_secs(20)),
            // A single dropped request should recover before the 20-second
            // playback grace expires. Repeated failures keep the normal backoff.
            Err(Failure::Network(_)) if self.retry_until.is_none() => Duration::from_secs(3),
            Ok(Some(_)) => Duration::from_secs(3),
            Ok(None) => Duration::from_secs(8),
            Err(_) => Duration::from_secs(20),
        };
        self.next = now.checked_add(delay).unwrap_or(now + WAIT);
        // Playback hints are not proof that an unavailable or rate-limited
        // sessions endpoint is ready to accept requests again.
        self.retry_until = result.is_err().then_some(self.next);
        if hinted && result.is_ok() {
            self.hint(now, false);
        }
    }
}

#[cfg(test)]
#[test]
fn transient_local_outages_retry_once_early_and_hints_cannot_flood_a_failed_server() {
    let now = Instant::now();
    let mut schedule = LocalSchedule::new(now);
    let lost = Err(Failure::Network("Jellyfin"));
    schedule.complete(now, &lost);
    assert_eq!(schedule.next, now + Duration::from_secs(3));
    let retry = schedule.next;
    schedule.hint(retry, true);
    schedule.complete(retry, &lost);
    for i in 1..20 {
        schedule.hint(retry + Duration::from_secs(i), false);
    }
    assert_eq!(schedule.next, retry + Duration::from_secs(20));
    let recovered = schedule.next;
    schedule.complete(recovered, &Ok(None));
    schedule.hint(recovered, false);
    assert_eq!(schedule.next, recovered);
    schedule.complete(recovered, &lost);
    assert_eq!(schedule.next, recovered + Duration::from_secs(3));
}

pub struct Engine {
    store: Option<Store>,
    http: Client,
    #[cfg(not(feature = "movier"))]
    language: String,
    #[cfg(not(feature = "movier"))]
    bundled_tmdb: String,
    #[cfg(not(feature = "movier"))]
    credentials: metadata::Credentials,
    #[cfg(feature = "movier")]
    lookup: Lookup,
    state: Snapshot,
    requests: mpsc::Receiver<(Command, oneshot::Sender<Reply>)>,
    output: watch::Sender<Published>,
    plex: Option<plex::Plex>,
    plex_sign_in: PendingSignIn<Vec<plex::account::Server>>,
    plex_candidates: Vec<plex::account::Server>,
    jellyfin: Option<jellyfin::Jellyfin>,
    emby: Option<jellyfin::Jellyfin>,
    kodi: Option<kodi::Kodi>,
    trakt: Option<trakt::Token>,
    sign_in: Option<trakt::SignIn>,
    trakt_device: Option<PendingTraktDevice>,
    quick: PendingSignIn<jellyfin::Credentials>,
    discord: Discord,
    update_quiescent: bool,
    snoozed_titles: HashMap<Source, Playback>,
    reports: HashMap<Source, Playback>,
    cleared_polls: HashSet<Source>,
    tracking_cleared_at: Option<Instant>,
    outage_deadlines: HashMap<Source, ReportExpiry>,
    trakt_failures: u32,
    pending_trakt: Option<PendingTraktPoll>,
    cache: HashMap<String, (metadata::Details, Instant)>,
    last_rating_log: Option<String>,
    pending_metadata: Option<PendingMetadata>,
    pending_local: JoinSet<LocalPoll>,
    local_tasks: HashMap<Id, Source>,
    local_schedule: HashMap<Source, LocalSchedule>,
    plex_events: Option<ProviderEventTask>,
    jellyfin_events: Option<ProviderEventTask>,
    event_send: mpsc::Sender<Source>,
    event_receive: mpsc::Receiver<Source>,
    tracking_enabled: HashSet<Source>,
    tracking_expiry: HashMap<Source, ReportExpiry>,
    nuvio_heartbeat_mode: Option<bool>,
    nuvio_rejection: Option<(NuvioRejection, ReportExpiry)>,
    next_trakt: Instant,
    next_discord: Option<Instant>,
    discord_id: String,
}

impl Engine {
    pub fn new(demo: bool, language: String, bundled_tmdb: String) -> (Self, Handle) {
        let (tx, requests) = mpsc::channel(24);
        let (event_send, event_receive) = mpsc::channel(4);
        let state = if demo {
            demo_snapshot()
        } else {
            Snapshot::default()
        };
        #[cfg(feature = "movier")]
        let lookup = {
            #[cfg(feature = "movier-local")]
            {
                Lookup::isolated(
                    &std::env::var("REELSIGNAL_MOVIER_ORIGIN").unwrap_or_default(),
                    &language,
                )
            }
            #[cfg(not(feature = "movier-local"))]
            {
                Lookup::hosted(&language)
            }
        };
        #[cfg(feature = "movier")]
        let _ = bundled_tmdb;
        let state = Snapshot {
            #[cfg(feature = "movier")]
            tmdb_configured: lookup.configured(),
            #[cfg(not(feature = "movier"))]
            tmdb_configured: !bundled_tmdb.trim().is_empty(),
            system_locale: language.clone(),
            ..state
        };
        let (output, snapshot) = watch::channel(Published {
            state: state.clone(),
            ..Default::default()
        });
        let http = http_client();
        let time = Instant::now();
        (
            Self {
                store: None,
                http: http.clone(),
                #[cfg(feature = "movier")]
                lookup: lookup.clone(),
                #[cfg(not(feature = "movier"))]
                language,
                #[cfg(not(feature = "movier"))]
                bundled_tmdb,
                #[cfg(not(feature = "movier"))]
                credentials: metadata::Credentials::default(),
                state,
                requests,
                output,
                plex: None,
                plex_sign_in: None,
                plex_candidates: Vec::new(),
                jellyfin: None,
                emby: None,
                kodi: None,
                trakt: None,
                sign_in: None,
                trakt_device: None,
                quick: None,
                discord: Discord::default(),
                update_quiescent: false,
                snoozed_titles: HashMap::new(),
                reports: HashMap::new(),
                cleared_polls: HashSet::new(),
                tracking_cleared_at: None,
                outage_deadlines: HashMap::new(),
                trakt_failures: 0,
                pending_trakt: None,
                cache: HashMap::new(),
                last_rating_log: None,
                pending_metadata: None,
                pending_local: JoinSet::new(),
                local_tasks: HashMap::new(),
                local_schedule: LOCAL_SOURCES
                    .into_iter()
                    .map(|source| (source, LocalSchedule::new(time)))
                    .collect(),
                plex_events: None,
                jellyfin_events: None,
                event_send,
                event_receive,
                tracking_enabled: HashSet::new(),
                tracking_expiry: HashMap::new(),
                nuvio_heartbeat_mode: None,
                nuvio_rejection: None,
                next_trakt: time,
                next_discord: Some(time),
                discord_id: String::new(),
            },
            Handle {
                #[cfg(feature = "movier")]
                lookup,
                tx,
                snapshot,
                #[cfg(not(feature = "movier"))]
                http,
            },
        )
    }

    pub async fn run(mut self) {
        if !self.state.demo {
            self.load_settings(Store::standard());
            // A locked keyring can delay the remaining startup work.
            self.emit();
            #[cfg(feature = "movier")]
            if let Some(access) = self.lookup.access() {
                let _ = access.change(crate::gateway::Change::Restore).await;
            }
            self.load_accounts();
            self.emit();
        }
        #[cfg(feature = "movier-local")]
        if self.state.demo
            && let Some(access) = self.lookup.access()
        {
            let _ = access.change(crate::gateway::Change::Restore).await;
            self.refresh_sample().await;
        }
        self.run_commands().await;
    }

    #[cfg(feature = "movier-local")]
    async fn refresh_sample(&mut self) {
        if self.state.demo && self.lookup.configured() {
            // The local preview enriches a public fixture without starting
            // account restoration, polling or a Discord IPC session.
            let Some(mut item) = demo_snapshot().playback else {
                return;
            };
            item.title = "Interstellar".into();
            item.year = Some(2014);
            item.imdb = Some("tt0816692".into());
            item.content = Content::Movie;
            item.link = url::Url::parse("https://trakt.tv/movies/interstellar-2014").unwrap();
            item.start = now() - 300;
            item.end = item.start + 169 * 60;
            let details = self.lookup.get(&item).await;
            self.state.metadata = details.metadata;
            // Preview assets stay local. Integration tests inspect the URLs
            // in the activity payload before this presentation-only substitution.
            self.state.metadata.poster = None;
            let item = item.localized(&self.state.metadata);
            self.state.message.clone_from(&item.title);
            self.state.discord = Status::Unavailable;
            self.state.discord_preview = Some(DiscordPreview {
                application: "a Movie".into(),
                activity: item.activity(
                    &self.state.metadata,
                    self.state.settings.presence_visibility,
                ),
            });
            self.state.playback = Some(item);
            self.emit();
        }
    }

    async fn run_commands(mut self) {
        loop {
            let outage = self
                .outage_deadlines
                .values()
                .map(|expiry| expiry.deadline)
                .min();
            let snooze_deadline = match self.state.settings.snooze {
                Some(Snooze::Timed { until }) if until > now() => {
                    Instant::now() + Duration::from_secs((until - now()).max(0) as u64)
                }
                _ => Instant::now() + WAIT,
            };
            let deadline = if self.state.demo {
                Instant::now() + WAIT
            } else {
                [
                    self.next_local_deadline(),
                    self.next_trakt,
                    self.discord_deadline()
                        .unwrap_or_else(|| Instant::now() + WAIT),
                    self.sign_in
                        .as_ref()
                        .map(|flow| Instant::from_std(flow.deadline()))
                        .unwrap_or_else(|| Instant::now() + WAIT),
                    outage.unwrap_or_else(|| Instant::now() + WAIT),
                    self.nuvio_rejection
                        .as_ref()
                        .map(|(_, expiry)| expiry.deadline)
                        .unwrap_or_else(|| Instant::now() + WAIT),
                    snooze_deadline,
                    self.tracking_expiry
                        .values()
                        .map(|expiry| expiry.deadline)
                        .min()
                        .unwrap_or_else(|| Instant::now() + WAIT),
                ]
                .into_iter()
                .min()
                .unwrap()
            };
            tokio::select! {
                biased;
                request = self.requests.recv() => {
                    let Some((command, reply)) = request else { break };
                    let quitting = matches!(command, Command::Action(Action::Quit));
                    let result = match command {
                        Command::Action(action) => self.apply(action).await,
                        Command::TrackingReceiver(source, enabled)
                            if !self.state.demo && source == Source::Nuvio => {
                            self.set_tracking_receiver(source, enabled);
                            if !enabled {
                                self.refresh_presence().await;
                            }
                            Ok(None)
                        }
                        Command::TrackingEvent { source, event, received_at, seconds }
                            if self.tracking_enabled.contains(&source) => {
                            self.apply_tracking(source, event, seconds, received_at);
                            self.refresh_presence().await;
                            Ok(None)
                        }
                        Command::TrackingRejected(imdb) if self.tracking_enabled.contains(&Source::Nuvio) && !self.state.demo => {
                            self.record_tracking_rejection(imdb);
                            Ok(None)
                        }
                        Command::TrackingReceiver(_, _) | Command::TrackingEvent { .. } | Command::TrackingRejected(_) => {
                            Err("The tracking add-on receiver is disabled.".into())
                        }
                        Command::Callback(_) if self.sign_in.is_none() => Ok(None),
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
                Some(result) = OptionFuture::from(self.quick.as_mut()) => {
                    self.quick = None;
                    self.state.quick_code = None;
                    self.state.jellyfin_issue = match result {
                        Ok(credential) => self.save_jellyfin(credential).await.err(),
                        Err(issue) => Some(issue),
                    };
                    self.emit();
                }
                Some(result) = OptionFuture::from(self.plex_sign_in.as_mut()) => {
                    self.plex_sign_in = None;
                    self.finish_plex_pin(result);
                    self.emit();
                }
                result = async {
                    match self.trakt_device.as_mut() {
                        Some(device) => (&mut device.task).await,
                        None => std::future::pending().await,
                    }
                } => {
                    let device = self.trakt_device.take().expect("pending Trakt device task");
                    self.state.signing_in = false;
                    self.state.trakt_device = None;
                    let result = match result {
                        Ok(Ok(token)) => self.finish_trakt_sign_in(device.client_id.clone(), token).await,
                        Ok(Err(error)) => Err(display(error)),
                        Err(_) => Err("Trakt sign-in stopped. Start again in Settings.".into()),
                    };
                    self.state.trakt_issue = result.err();
                    self.emit();
                }
                result = async {
                    match self.pending_trakt.as_mut() {
                        Some(pending) => (&mut pending.0).await,
                        None => std::future::pending().await,
                    }
                } => {
                    self.pending_trakt = None;
                    match result {
                        Ok(poll) => self.accept_trakt(poll),
                        Err(_) => self.next_trakt = Instant::now() + Duration::from_secs(30),
                    }
                    self.refresh_presence().await;
                    self.emit();
                }
                result = async {
                    match self.pending_metadata.as_mut() {
                        Some(pending) => (&mut pending.task).await,
                        None => std::future::pending().await,
                    }
                } => {
                    let pending = self.pending_metadata.take().expect("pending metadata task");
                    if let Ok(details) = result {
                        self.cache_metadata(pending.key.clone(), details);
                        self.refresh_presence().await;
                        self.emit();
                    }
                }
                Some(result) = self.pending_local.join_next_with_id(), if !self.local_tasks.is_empty() => {
                    match result {
                        Ok((id, report)) => {
                            self.local_tasks.remove(&id);
                            self.accept_local(report);
                        }
                        Err(error) => {
                            if let Some(source) = self.local_tasks.remove(&error.id()) {
                                let schedule = self.local_schedule.get_mut(&source).unwrap();
                                schedule.complete(Instant::now(), &Err(Failure::Network(source.name())));
                                self.store_report(source, Err(Failure::Network(source.name())));
                            }
                        }
                    }
                    self.refresh_presence().await;
                    self.emit();
                }
                Some(source) = self.event_receive.recv(), if !self.state.demo => {
                    if self.local_connected(source) {
                        let pending = self.local_tasks.values().any(|value| *value == source);
                        if let Some(schedule) = self.local_schedule.get_mut(&source) {
                            schedule.hint(Instant::now(), pending);
                        }
                    }
                }
                () = sleep_until(deadline), if !self.state.demo => {
                    self.expire_trakt_sign_in(Instant::now());
                    self.poll().await;
                    self.emit();
                }
            }
        }
        let _ = self.discord.clear().await;
    }

    fn emit(&mut self) {
        let instant = Instant::now();
        let seconds = now();
        if self
            .nuvio_rejection
            .is_some_and(|(_, expiry)| !expiry.active(instant, seconds))
        {
            self.nuvio_rejection = None;
        }
        let mut reports = Vec::with_capacity(self.reports.len());
        for (&source, item) in &self.reports {
            let expiry = if source == Source::Nuvio {
                let Some(expiry) = self.tracking_expiry.get(&source) else {
                    continue;
                };
                Some(*expiry)
            } else {
                self.outage_deadlines.get(&source).copied()
            };
            if let Some(state) = PlaybackState::current(item, seconds) {
                reports.push(ReportState {
                    source,
                    state,
                    end: item.end,
                    expiry,
                });
            }
        }
        self.output.send_replace(Published {
            state: self.state.clone(),
            reports,
            rejection: self.nuvio_rejection,
        });
    }

    fn store(&self) -> Result<&Store, String> {
        self.store
            .as_ref()
            .ok_or_else(|| storage::Error::Settings.to_string())
    }

    fn load_settings(&mut self, store: Result<Store, storage::Error>) {
        self.state.settings_ready = true;
        let settings = store.and_then(|store| {
            let settings = store.settings();
            self.store = Some(store);
            settings
        });
        match settings {
            Ok(settings) => {
                self.state.snooze_needs_resume =
                    matches!(settings.snooze, Some(Snooze::UntilNextTitle));
                self.state.settings = settings;
            }
            Err(error) => {
                // A missing file is a first launch. A read error may hide a
                // saved snooze, device selection or opt-out from sharing.
                self.state.settings.sharing = false;
                self.state.startup_issue = Some(error.to_string());
            }
        }
    }

    fn load_accounts(&mut self) {
        let Some(store) = &self.store else { return };
        let trakt_account = self.trakt_account();
        // macOS keeps all entries in one protected file. Other platforms
        // read independent credential manager entries directly.
        #[cfg(target_os = "macos")]
        let mut store = store.startup_credentials();
        let plex = store.secret::<plex::Credentials>(storage::PLEX);
        let jellyfin = store.secret::<jellyfin::Credentials>(storage::JELLYFIN);
        let emby = store.secret::<jellyfin::Credentials>(storage::EMBY);
        let kodi = store.secret::<kodi::Credentials>(storage::KODI);
        let trakt = store.secret::<trakt::Token>(&trakt_account);
        #[cfg(not(feature = "movier"))]
        let keys = store.secret::<metadata::Credentials>(storage::METADATA);
        self.plex = self
            .load_result(Source::Plex, plex)
            .map(|value| plex::Plex::new(self.http.clone(), value));
        self.jellyfin = self
            .load_result(Source::Jellyfin, jellyfin)
            .map(|value| jellyfin::Jellyfin::new(self.http.clone(), value));
        self.emby = self
            .load_result(Source::Emby, emby)
            .map(|value| jellyfin::Jellyfin::new_emby(self.http.clone(), value));
        self.kodi = self
            .load_result(Source::Kodi, kodi)
            .map(|value| kodi::Kodi::new(self.http.clone(), value));
        self.trakt = self.load_result(Source::Trakt, trakt);
        #[cfg(not(feature = "movier"))]
        {
            match keys {
                Ok(keys) => self.credentials = keys.unwrap_or_default(),
                Err(error) => self.state.startup_issue = Some(error.to_string()),
            }
            self.state.tmdb_saved = self.credentials.saved();
            self.state.tmdb_configured =
                self.state.tmdb_saved || !self.bundled_tmdb.trim().is_empty();
        }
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
        if let Action::SourcePriority { order, .. } = &action
            && (order.len() != Source::PRIORITY.len()
                || !Source::PRIORITY.iter().all(|source| order.contains(source)))
        {
            return Err("Include every playback service exactly once.".into());
        }
        #[cfg(feature = "movier")]
        if let Action::InvalidateArtwork = &action {
            self.pending_metadata = None;
            self.cache.clear();
            self.state.metadata = Metadata::default();
            if !self.state.demo {
                self.refresh_presence().await;
            }
            #[cfg(feature = "movier-local")]
            if self.state.demo {
                self.refresh_sample().await;
            }
            return Ok(None);
        }
        if self.state.demo {
            match action {
                Action::ReadLog { .. } => {
                    return Ok(Some(
                        "Fixture playback is active. Real accounts and Discord are isolated."
                            .into(),
                    ));
                }
                Action::Share { enabled } => self.state.settings.sharing = enabled,
                Action::SourcePriority {
                    order,
                    prefer_playing,
                } => {
                    self.state.settings.source_priority = order;
                    self.state.settings.prefer_playing = prefer_playing;
                }
                Action::Appearance { appearance } => self.state.settings.appearance = appearance,
                _ => {}
            }
            return Ok(None);
        }
        match action {
            Action::PlexPin { legacy } => {
                self.cancel_plex_pin();
                // New browser sign-ins use a unique device key and client ID.
                // Legacy manually-entered credentials are never silently converted.
                let client = uuid::Uuid::new_v4().to_string();
                let account = if legacy {
                    plex::account::Account::new_legacy(self.http.clone(), client)
                } else {
                    plex::account::Account::new_jwt(self.http.clone(), client).map_err(display)?
                };
                let pin = account.create_pin().await.map_err(display)?;
                let url = account.browser_url(&pin);
                let deadline = Instant::now() + Duration::from_secs(pin.expires_in.clamp(1, 600));
                self.plex_sign_in = Some(Box::pin(Self::check_plex_pin(account, pin, deadline)));
                self.state.plex_signing_in = true;
                self.report(Source::Plex, Status::Checking, None);
                return Ok(Some(url.to_string()));
            }
            Action::CancelPlexPin => self.cancel_plex_pin(),
            Action::PlexSelect { server } => {
                let options = self
                    .plex_candidates
                    .iter()
                    .find(|candidate| candidate.choice.id == server)
                    .map(|candidate| candidate.candidates.as_slice())
                    .ok_or("Select a server returned by Plex.")?;
                let (credential, client) =
                    plex::Plex::select_server(&self.http, options).await.ok_or(
                        "Could not reach the selected Plex server over a direct secure connection.",
                    )?;
                self.save_plex(credential, client).await?;
            }
            Action::Plex {
                server,
                username,
                token,
            } => {
                let credential =
                    plex::Credentials::new(&server, &token, &username).map_err(display)?;
                let client = plex::Plex::new(self.http.clone(), credential.clone());
                client.verify_connection().await.map_err(display)?;
                self.save_plex(credential, client).await?;
            }
            Action::Kodi {
                server,
                username,
                password,
            } => {
                let credential =
                    kodi::Credentials::new(&server, username, password).map_err(display)?;
                let client = kodi::Kodi::new(self.http.clone(), credential.clone());
                client.watching().await.map_err(display)?;
                self.store()?
                    .save_secret(storage::KODI, &credential)
                    .map_err(display)?;
                self.kodi = Some(client);
                self.connection(Source::Kodi, true);
                self.restart().await;
            }
            Action::Emby {
                server,
                username,
                password,
            } => {
                let login = jellyfin::Jellyfin::sign_in_emby(self.http.clone(), &server)
                    .map_err(display)?;
                let credential = login
                    .authenticate_password(&username, &password)
                    .await
                    .map_err(display)?;
                let mut client =
                    jellyfin::Jellyfin::new_emby(self.http.clone(), credential.clone());
                client.watching().await.map_err(display)?;
                self.store()?
                    .save_secret(
                        storage::EMBY,
                        client.refreshed_credential().unwrap_or(&credential),
                    )
                    .map_err(display)?;
                client.credential_saved();
                self.emby = Some(client);
                self.connection(Source::Emby, true);
                self.restart().await;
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
                self.quick = None;
                self.state.quick_code = None;
                self.state.jellyfin_issue = None;
                let client =
                    jellyfin::Jellyfin::sign_in(self.http.clone(), &server).map_err(display)?;
                let challenge = client.initiate().await.map_err(display)?;
                self.state.quick_code = Some(challenge.code.clone());
                let deadline = Instant::now() + Duration::from_secs(120);
                self.quick = Some(Box::pin(Self::check_quick(client, challenge, deadline)));
            }
            Action::CancelJellyfin => {
                self.quick = None;
                self.state.quick_code = None;
                self.state.jellyfin_issue = None;
            }
            Action::Trakt { client } => {
                self.cancel_trakt_sign_in();
                self.state.trakt_issue = None;
                let flow = trakt::SignIn::new(&client);
                let url = flow.url();
                self.sign_in = Some(flow);
                self.state.signing_in = true;
                return Ok(Some(url.into()));
            }
            Action::TraktDevice { client } => {
                self.cancel_trakt_sign_in();
                self.state.trakt_issue = None;
                let client_id = trakt::client_id(&client).to_owned();
                let provider = trakt::Trakt::new(self.http.clone(), client_id.clone());
                let grant = provider.device_code().await.map_err(display)?;
                self.state.trakt_device = Some(grant.prompt.clone());
                self.state.signing_in = true;
                self.trakt_device = Some(PendingTraktDevice {
                    client_id,
                    task: tokio::spawn(async move { provider.poll_device(grant).await }),
                });
            }
            Action::TraktDevicePage => {
                let prompt = self
                    .state
                    .trakt_device
                    .as_ref()
                    .ok_or("Start QR sign-in first.")?;
                return Ok(Some(prompt.verification_url.clone()));
            }
            Action::CancelTrakt => {
                self.cancel_trakt_sign_in();
                self.state.trakt_issue = None;
            }
            Action::Disconnect { source } => {
                let account = match source {
                    Source::Plex => storage::PLEX.into(),
                    Source::Jellyfin => storage::JELLYFIN.into(),
                    Source::Emby => storage::EMBY.into(),
                    Source::Kodi => storage::KODI.into(),
                    Source::Trakt => self.trakt_account(),
                    Source::Nuvio => {
                        return Err("Stop the receiver in Connections.".into());
                    }
                };
                self.store()?.delete_secret(&account).map_err(display)?;
                self.finish_disconnect(source).await?;
            }
            Action::PlaybackDevice { source, device } => {
                if !matches!(source, Source::Plex | Source::Jellyfin | Source::Emby) {
                    return Err("This service does not support playback device filtering.".into());
                }
                if let Some(id) = device.as_ref()
                    && !self
                        .state
                        .playback_devices
                        .get(&source)
                        .is_some_and(|choices| choices.iter().any(|choice| &choice.id == id))
                {
                    return Err("Choose a discovered playback device.".into());
                }
                self.preferences(|settings| {
                    if let Some(id) = device {
                        settings.device_filters.insert(source, id);
                    } else {
                        settings.device_filters.remove(&source);
                    }
                })?;
                self.reports.remove(&source);
                self.outage_deadlines.remove(&source);
                self.restart().await;
            }
            Action::Source { source } => {
                self.preferences(|prefs| prefs.source = source)?;
                // Reports and pending polls belong to their provider, not the
                // presentation choice. Re-evaluate priority and expiry in place.
                self.refresh_presence().await;
            }
            Action::SourcePriority {
                order,
                prefer_playing,
            } => {
                self.preferences(|prefs| {
                    prefs.source_priority = order;
                    prefs.prefer_playing = prefer_playing;
                })?;
                if self.state.settings.source.is_none() {
                    self.refresh_presence().await;
                }
            }
            Action::Snooze { duration } => {
                let state = match duration {
                    SnoozeDuration::HalfHour => Snooze::Timed {
                        until: now() + 30 * 60,
                    },
                    SnoozeDuration::Hour => Snooze::Timed {
                        until: now() + 60 * 60,
                    },
                    SnoozeDuration::UntilNextTitle => Snooze::UntilNextTitle,
                };
                let persisted = self.preferences(|settings| settings.snooze = Some(state));
                self.state.settings.snooze = Some(state);
                self.state.snooze_needs_resume = false;
                self.snoozed_titles.clear();
                if matches!(state, Snooze::UntilNextTitle)
                    && let Some(item) = &self.state.playback
                {
                    self.snoozed_titles.insert(item.source, item.clone());
                }
                let _ = self.discord.clear().await;
                self.state.discord_preview = None;
                persisted?;
            }
            Action::ResumeSharing => {
                self.end_snooze()?;
                self.refresh_presence().await;
            }
            Action::ClearPlayback => {
                // Let outstanding polls finish credential renewal and backoff,
                // but only show playback observed after this action.
                self.cleared_polls = self.local_tasks.values().copied().collect();
                if self.pending_trakt.is_some() {
                    self.cleared_polls.insert(Source::Trakt);
                }
                self.tracking_cleared_at = Some(Instant::now());
                self.nuvio_rejection = None;
                self.reports.clear();
                self.tracking_expiry.clear();
                self.outage_deadlines.clear();
                self.refresh_presence().await;
            }
            Action::UiLanguage { language } => {
                self.preferences(|settings| settings.ui_language = language)?;
                #[cfg(feature = "movier")]
                {
                    self.pending_metadata = None;
                    self.cache.clear();
                    self.refresh_presence().await;
                }
            }
            Action::Appearance { appearance } => {
                self.preferences(|settings| settings.appearance = appearance)?;
            }
            Action::ShowPaused { enabled } => {
                let persisted = self.preferences(|settings| settings.show_paused = enabled);
                if !enabled {
                    self.state.settings.show_paused = false;
                }
                self.refresh_presence().await;
                persisted?;
            }
            Action::Share { enabled } => {
                // Apply an opt-out immediately, even if saving it fails. Keep
                // playback detection and any pending credential renewals alive.
                if !enabled {
                    self.state.settings.sharing = false;
                    self.state.discord_preview = None;
                    let _ = self.discord.clear().await;
                }
                self.preferences(|prefs| prefs.sharing = enabled)?;
                if enabled {
                    self.refresh_presence().await;
                }
            }
            Action::DiscordVisibility { visibility } => {
                let persisted =
                    self.preferences(|settings| settings.presence_visibility = visibility);
                if persisted.is_err() {
                    // Only apply changes that hide additional details.
                    let current = &mut self.state.settings.presence_visibility;
                    current.hide_episode_name |= visibility.hide_episode_name;
                    current.hide_rating |= visibility.hide_rating;
                    current.hide_progress |= visibility.hide_progress;
                }
                self.refresh_presence().await;
                persisted?;
            }
            Action::DismissSetup => {
                self.preferences(|settings| settings.setup_dismissed = true)?;
            }
            Action::DiscordIds { movie, series } => {
                let movie = validated_id(&movie, discord::MOVIE_ID)?;
                let series = validated_id(&series, discord::SERIES_ID)?;
                self.preferences(|prefs| {
                    prefs.movie_id = movie;
                    prefs.series_id = series;
                })?;
                self.refresh_presence().await;
            }
            #[cfg(not(feature = "movier"))]
            Action::Metadata { tmdb } => {
                let mut keys = self.credentials.clone();
                if let Some(value) = tmdb {
                    keys.tmdb_key = value.trim().into();
                }
                if !keys.saved() {
                    self.store()?
                        .delete_secret(storage::METADATA)
                        .map_err(display)?;
                } else {
                    self.store()?
                        .save_secret(storage::METADATA, &keys)
                        .map_err(display)?;
                }
                self.credentials = keys;
                self.state.tmdb_saved = self.credentials.saved();
                self.state.tmdb_configured =
                    self.state.tmdb_saved || !self.bundled_tmdb.trim().is_empty();
                self.pending_metadata = None;
                self.cache.clear();
                self.refresh_presence().await;
            }
            #[cfg(feature = "movier")]
            Action::Metadata { .. } | Action::InvalidateArtwork => {
                return Err("Metadata is managed by the server.".into());
            }
            Action::ExportDiagnostics { include_media } => {
                use std::fmt::Write;
                let mut result = format!(
                    "ReelSignal {}\nPlatform: {} / {}\nDiscord: {:?}\n",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    self.state.discord,
                );
                for source in Source::PRIORITY {
                    let _ = writeln!(
                        result,
                        "{}: {:?}",
                        source.name(),
                        self.state.services[&source].status
                    );
                }
                for (previous, heading) in [
                    (false, "Current events (UTC)"),
                    (true, "Previous events (UTC)"),
                ] {
                    let log = self
                        .store()?
                        .read_log_with_media(previous, include_media)
                        .map_err(display)?;
                    if !log.is_empty() {
                        let _ = writeln!(result, "\n{heading}\n{log}");
                    }
                }
                return Ok(Some(result));
            }
            Action::ReadLog { previous } => {
                return self
                    .store()?
                    .read_log_with_media(previous, true)
                    .map(Some)
                    .map_err(display);
            }
            Action::UpdateQuiescence { active } => {
                self.update_quiescent = active;
                if active {
                    let _ = self.discord.clear().await;
                    self.state.discord_preview = None;
                } else {
                    self.requeue_local();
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

    async fn finish_disconnect(&mut self, source: Source) -> Result<(), String> {
        match source {
            Source::Plex => {
                self.plex = None;
                self.cancel_plex_pin();
            }
            Source::Jellyfin => {
                self.jellyfin = None;
                self.quick = None;
                self.state.quick_code = None;
                self.state.jellyfin_issue = None;
            }
            Source::Emby => self.emby = None,
            Source::Kodi => self.kodi = None,
            Source::Trakt => {
                self.pending_trakt = None;
                self.trakt = None;
                self.trakt_failures = 0;
                self.cancel_trakt_sign_in();
            }
            Source::Nuvio => unreachable!(),
        }
        self.connection(source, false);
        // The credential has already been deleted. Cancel old provider tasks
        // before any fallible cleanup so they cannot restore that connection.
        self.restart().await;
        if self.state.settings.device_filters.contains_key(&source) {
            self.preferences(|settings| {
                settings.device_filters.remove(&source);
            })?;
        }
        Ok(())
    }

    async fn restart(&mut self) {
        // An old provider result must never reappear after a disconnect,
        // credential/profile change, or device filter change.
        self.pending_local = JoinSet::new();
        self.local_tasks.clear();
        self.plex_events = None;
        self.jellyfin_events = None;
        while self.event_receive.try_recv().is_ok() {}
        let _ = self.discord.clear().await;
        self.discord = Discord::default();
        self.requeue_local();
        self.next_discord = Some(Instant::now());
        self.discord_id.clear();
        self.state.discord_issue = None;
        self.state.discord_retry_at = None;
        self.state.discord_preview = None;
        self.pending_metadata = None;
        self.state.playback = None;
        self.state.metadata = Metadata::default();
        self.state.message = "Nothing playing".into();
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
        // Playback, discovered devices and retry deadlines belong to one
        // account. Replacing it must leave other providers' backoff intact.
        self.reports.remove(&source);
        self.outage_deadlines.remove(&source);
        self.state.playback_devices.remove(&source);
        if let Some(schedule) = self.local_schedule.get_mut(&source) {
            *schedule = LocalSchedule::new(Instant::now());
        } else if source == Source::Trakt {
            self.next_trakt = Instant::now();
        }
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

    fn cancel_plex_pin(&mut self) {
        self.plex_sign_in = None;
        self.plex_candidates.clear();
        self.state.plex_signing_in = false;
        self.state.plex_servers.clear();
        if self.plex.is_none() {
            self.report(Source::Plex, Status::SignedOut, None);
        }
    }

    async fn check_plex_pin(
        account: plex::account::Account,
        pin: plex::account::Pin,
        deadline: Instant,
    ) -> Result<Vec<plex::account::Server>, String> {
        tokio::time::timeout_at(deadline, async {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                match account.servers(&pin).await {
                    Ok(None) | Err(Failure::Network(_)) => continue,
                    Ok(Some(servers)) if servers.is_empty() => {
                        return Err("No direct secure Plex servers were found. Check your server or use Advanced setup.".to_owned());
                    }
                    Ok(Some(servers)) => return Ok(servers),
                    Err(error) => return Err(error.to_string()),
                }
            }
        }).await.unwrap_or_else(|_| Err("Plex sign-in expired. Start again.".to_owned()))
    }

    fn finish_plex_pin(&mut self, result: Result<Vec<plex::account::Server>, String>) {
        self.state.plex_signing_in = false;
        match result {
            Ok(servers) => {
                self.state.plex_servers =
                    servers.iter().map(|server| server.choice.clone()).collect();
                self.plex_candidates = servers;
                self.report(Source::Plex, Status::Checking, None);
            }
            Err(issue) => self.report(Source::Plex, Status::Unavailable, Some(issue)),
        }
    }

    async fn save_plex(
        &mut self,
        credential: plex::Credentials,
        client: plex::Plex,
    ) -> Result<(), String> {
        self.store()?
            .save_secret(storage::PLEX, &credential)
            .map_err(display)?;
        self.cancel_plex_pin();
        self.plex = Some(client);
        self.connection(Source::Plex, true);
        self.restart().await;
        Ok(())
    }

    async fn save_jellyfin(&mut self, credential: jellyfin::Credentials) -> Result<(), String> {
        self.store()?
            .save_secret(storage::JELLYFIN, &credential)
            .map_err(display)?;
        self.jellyfin = Some(jellyfin::Jellyfin::new(self.http.clone(), credential));
        self.connection(Source::Jellyfin, true);
        self.state.jellyfin_issue = None;
        self.restart().await;
        Ok(())
    }

    async fn check_quick(
        client: jellyfin::Jellyfin,
        challenge: jellyfin::Challenge,
        deadline: Instant,
    ) -> Result<jellyfin::Credentials, String> {
        tokio::time::timeout_at(deadline, async {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                match client.check(&challenge).await {
                    Ok(false) | Err(Failure::Network(_)) => continue,
                    Ok(true) => return client.authenticate_quick(&challenge).await,
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .unwrap_or(Err(Failure::ExpiredQuickConnect))
        .map_err(display)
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
        self.finish_trakt_sign_in(flow.client_id, token).await
    }

    fn expire_trakt_sign_in(&mut self, now: Instant) {
        if self
            .sign_in
            .as_ref()
            .is_some_and(|flow| Instant::from_std(flow.deadline()) <= now)
        {
            self.cancel_trakt_sign_in();
            self.state.trakt_issue = Some(trakt::SIGN_IN_EXPIRED.into());
        }
    }

    fn cancel_trakt_sign_in(&mut self) {
        self.sign_in = None;
        self.trakt_device = None;
        self.state.trakt_device = None;
        self.state.signing_in = false;
    }

    async fn finish_trakt_sign_in(&mut self, client_id: String, token: trakt::Token) -> Reply {
        let account = trakt::account(&client_id);
        let store = self.store()?;
        let previous = store
            .secret::<serde_json::Value>(&account)
            .map_err(display)?;
        store.save_secret(&account, &token).map_err(display)?;
        if let Err(error) = self.preferences(|prefs| {
            prefs.trakt_client = if client_id == trakt::DEFAULT_CLIENT_ID {
                String::new()
            } else {
                client_id
            };
        }) {
            // The vault and settings are separate stores. A failed sign-in
            // must not silently select a different account on the next launch.
            let store = self.store()?;
            match previous {
                Some(value) => store.save_secret(&account, &value),
                None => store.delete_secret(&account),
            }
            .map_err(display)?;
            return Err(error);
        }
        self.pending_trakt = None;
        self.trakt = Some(token);
        self.trakt_failures = 0;
        self.connection(Source::Trakt, true);
        self.state.trakt_issue = None;
        self.restart().await;
        Ok(None)
    }

    fn trakt_account(&self) -> String {
        trakt::account(trakt::client_id(&self.state.settings.trakt_client))
    }

    async fn trakt_watching(client: trakt::Trakt, token: trakt::Token) -> TraktPoll {
        if !token.expires_soon() {
            match client.watching(&token).await {
                Err(Failure::ExpiredTrakt) => {}
                result => return TraktPoll::Report(result),
            }
        }
        match client.refresh(&token).await {
            Ok(token) => TraktPoll::Renewed(client, token),
            Err(error) => TraktPoll::Report(Err(error)),
        }
    }

    fn start_trakt(&mut self) {
        self.next_trakt = Instant::now() + WAIT;
        if self.pending_trakt.is_some() {
            return;
        }
        if let Some(token) = self.trakt.clone() {
            self.cleared_polls.remove(&Source::Trakt);
            let client = trakt::Trakt::new(
                self.http.clone(),
                trakt::client_id(&self.state.settings.trakt_client).into(),
            );
            self.pending_trakt = Some(PendingTraktPoll(tokio::spawn(Self::trakt_watching(
                client, token,
            ))));
        }
    }

    fn accept_trakt(&mut self, poll: TraktPoll) {
        let result = match poll {
            TraktPoll::Report(result) => result,
            TraktPoll::Renewed(client, token) => {
                // The refresh token is single-use. Persist its replacement before
                // starting another request that can stall or be cancelled on quit.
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
                self.pending_trakt = Some(PendingTraktPoll(tokio::spawn(async move {
                    let result = match client.watching(&token).await {
                        // An API rejection does not invalidate the new refresh token.
                        Err(Failure::ExpiredTrakt) => Err(Failure::Unauthorized("Trakt")),
                        result => result,
                    };
                    TraktPoll::Report(result)
                })));
                return;
            }
        };
        let delay = match result {
            Err(Failure::ExpiredTrakt) => {
                self.trakt = None;
                self.connection(Source::Trakt, false);
                self.state.trakt_issue = Some(Failure::ExpiredTrakt.to_string());
                self.trakt_failures = 0;
                if let Some(store) = &self.store {
                    let _ = store.delete_secret(&self.trakt_account());
                }
                WAIT
            }
            result => {
                let delay = if let Ok(item) = &result {
                    self.trakt_failures = 0;
                    item.as_ref().map_or(Duration::from_secs(30), |item| {
                        Duration::from_secs((item.end - now()).clamp(1, 15) as u64)
                    })
                } else {
                    let requested = match &result {
                        Err(Failure::Http { retry_after, .. }) => *retry_after,
                        _ => None,
                    };
                    let fallback = Duration::from_secs(30 * (1_u64 << self.trakt_failures.min(6)));
                    let jitter =
                        Duration::from_secs(u64::from(uuid::Uuid::new_v4().as_bytes()[0] % 6));
                    self.trakt_failures = self.trakt_failures.saturating_add(1);
                    requested
                        .unwrap_or(fallback)
                        .max(Duration::from_secs(30))
                        .saturating_add(jitter)
                };
                self.store_report(Source::Trakt, result);
                delay
            }
        };
        self.next_trakt = Instant::now()
            .checked_add(delay)
            .unwrap_or_else(|| Instant::now() + WAIT);
    }

    fn local_connected(&self, source: Source) -> bool {
        match source {
            Source::Plex => self.plex.is_some(),
            Source::Jellyfin => self.jellyfin.is_some(),
            Source::Emby => self.emby.is_some(),
            Source::Kodi => self.kodi.is_some(),
            _ => false,
        }
    }

    fn next_local_deadline(&self) -> Instant {
        self.local_schedule
            .values()
            .map(|s| s.next)
            .min()
            .unwrap_or_else(|| Instant::now() + WAIT)
    }

    fn requeue_local(&mut self) {
        let now = Instant::now();
        for schedule in self.local_schedule.values_mut() {
            schedule.next = now.max(schedule.retry_until.unwrap_or(now));
            schedule.hinted = false;
        }
    }

    fn start_local(&mut self) {
        if self
            .plex_events
            .as_ref()
            .is_some_and(|task| task.0.is_finished())
        {
            self.plex_events = None;
        }
        if self.plex_events.is_none()
            && let Some(client) = self.plex.clone()
        {
            let sender = self.event_send.clone();
            self.plex_events = Some(ProviderEventTask(tokio::spawn(async move {
                client.playback_hints(sender).await;
            })));
        }
        if self
            .jellyfin_events
            .as_ref()
            .is_some_and(|task| task.0.is_finished())
        {
            self.jellyfin_events = None;
        }
        if self.jellyfin_events.is_none()
            && let Some(client) = self.jellyfin.clone()
        {
            let sender = self.event_send.clone();
            self.jellyfin_events = Some(ProviderEventTask(tokio::spawn(async move {
                client.playback_hints(sender).await;
            })));
        }
        let now = Instant::now();
        for source in LOCAL_SOURCES {
            let schedule = self.local_schedule.get_mut(&source).unwrap();
            if schedule.next > now {
                continue;
            }
            // Each source is single-flight and owns its own retry deadline.
            schedule.next = now + WAIT;
            if self.local_tasks.values().any(|value| *value == source) {
                continue;
            }
            let selected = self.state.settings.device_filters.get(&source).cloned();
            let task = match source {
                Source::Plex => self.plex.clone().map(|mut client| {
                    self.pending_local.spawn(async move {
                        let result = client.watching_filtered(selected.as_deref()).await;
                        LocalPoll::Plex(client, result)
                    })
                }),
                Source::Jellyfin => self.jellyfin.clone().map(|mut client| {
                    self.pending_local.spawn(async move {
                        let result = client.watching_filtered(selected.as_deref()).await;
                        LocalPoll::Jellyfin(client, result)
                    })
                }),
                Source::Emby => self.emby.clone().map(|mut client| {
                    self.pending_local.spawn(async move {
                        let result = client.watching_filtered(selected.as_deref()).await;
                        LocalPoll::Emby(client, result)
                    })
                }),
                Source::Kodi => self.kodi.clone().map(|client| {
                    self.pending_local
                        .spawn(async move { LocalPoll::Kodi(client.watching().await) })
                }),
                _ => None,
            };
            if let Some(task) = task {
                self.cleared_polls.remove(&source);
                schedule.last_started = now;
                self.local_tasks.insert(task.id(), source);
            }
        }
    }

    fn accept_local(&mut self, poll: LocalPoll) {
        let (source, result) = match poll {
            LocalPoll::Plex(mut client, result) => {
                self.state
                    .playback_devices
                    .insert(Source::Plex, client.devices().to_vec());
                if let Some(credential) = client.refreshed_credential()
                    && let Some(store) = &self.store
                {
                    // A renewed token or changed direct address invalidates the old event stream.
                    self.plex_events = None;
                    if store.save_secret(storage::PLEX, credential).is_ok() {
                        client.credential_saved();
                    } else {
                        store.record("Plex", "Could not save a refreshed connection");
                    }
                }
                self.plex = Some(client);
                (Source::Plex, result)
            }
            LocalPoll::Jellyfin(mut client, result) => {
                self.state
                    .playback_devices
                    .insert(Source::Jellyfin, client.devices().to_vec());
                if let Some(credential) = client.refreshed_credential()
                    && let Some(store) = &self.store
                {
                    self.jellyfin_events = None;
                    if store.save_secret(storage::JELLYFIN, credential).is_ok() {
                        client.credential_saved();
                    } else {
                        store.record("Jellyfin", "Could not save a refreshed connection");
                    }
                }
                self.jellyfin = Some(client);
                (Source::Jellyfin, result)
            }
            LocalPoll::Emby(mut client, result) => {
                self.state
                    .playback_devices
                    .insert(Source::Emby, client.devices().to_vec());
                if let Some(credential) = client.refreshed_credential()
                    && let Some(store) = &self.store
                {
                    if store.save_secret(storage::EMBY, credential).is_ok() {
                        client.credential_saved();
                    } else {
                        store.record("Emby", "Could not save a refreshed connection");
                    }
                }
                self.emby = Some(client);
                (Source::Emby, result)
            }
            LocalPoll::Kodi(result) => (Source::Kodi, result),
        };
        self.local_schedule
            .get_mut(&source)
            .unwrap()
            .complete(Instant::now(), &result);
        self.store_report(source, result);
    }

    async fn poll(&mut self) {
        let instant = Instant::now();
        if self.next_local_deadline() <= instant {
            self.start_local();
        }
        if self.next_trakt <= instant {
            self.start_trakt();
        }
        self.refresh_presence().await;
    }

    fn set_tracking_receiver(&mut self, source: Source, enabled: bool) {
        if enabled {
            self.tracking_enabled.insert(source);
        } else {
            self.tracking_enabled.remove(&source);
            self.connection(source, false);
            self.tracking_expiry.remove(&source);
            if source == Source::Nuvio {
                self.nuvio_heartbeat_mode = None;
                self.nuvio_rejection = None;
            }
        }
    }

    fn record_tracking_rejection(&mut self, imdb: Option<String>) {
        // Only the authenticated receiver can submit this command. Keep the
        // optional catalogue identifier confined to the existing log policy.
        let reason = if imdb.is_some() {
            NuvioRejection::MissingEpisode
        } else {
            NuvioRejection::InvalidEvent
        };
        self.nuvio_rejection = Some((
            reason,
            ReportExpiry {
                deadline: Instant::now() + NUVIO_REJECTION_LIFETIME,
                wall_seconds: now() + NUVIO_REJECTION_LIFETIME.as_secs() as i64,
            },
        ));
        if let Some(store) = &self.store {
            if let Some(id) = imdb {
                store.record_media(
                    "Nuvio",
                    "Playback rejected: missing season or episode number (HTTP 404)",
                    storage::MediaDetail::imdb(id),
                );
            } else {
                store.record(
                    "Nuvio",
                    "Playback rejected: invalid player event (HTTP 404)",
                );
            }
        }
    }

    fn apply_tracking(
        &mut self,
        source: Source,
        event: crate::nuvio::Event,
        seconds: i64,
        received_at: Instant,
    ) {
        if self.tracking_cleared_at.is_some_and(|at| received_at < at) {
            return;
        }
        if source == Source::Nuvio {
            self.nuvio_rejection = None;
        }
        // A new paused heartbeat can arrive before the first timer after wake.
        self.expire_tracking(received_at, seconds);
        self.state.services.get_mut(&source).unwrap().connected = true;
        self.report(source, Status::Connected, None);
        // Only an explicit heartbeat signal can safely shorten the deadline.
        // Legacy clients send the same playback paths without periodic updates.
        let heartbeat = source == Source::Nuvio && event.heartbeat;
        if source == Source::Nuvio && self.nuvio_heartbeat_mode != Some(heartbeat) {
            self.nuvio_heartbeat_mode = Some(heartbeat);
            self.record(
                "Nuvio",
                if heartbeat {
                    "Heartbeat advertised (30 seconds)"
                } else {
                    "Heartbeat not advertised"
                },
            );
        }
        let deadline = |legacy: Duration| {
            let lifetime = if heartbeat {
                legacy.min(NUVIO_HEARTBEAT_TIMEOUT)
            } else {
                legacy
            };
            ReportExpiry {
                deadline: received_at + lifetime,
                wall_seconds: seconds.saturating_add(lifetime.as_millis().div_ceil(1000) as i64),
            }
        };
        if let Some(item) = event.playback(source, seconds) {
            self.reports.insert(source, item);
            self.tracking_expiry.insert(
                source,
                deadline(Duration::from_millis(event.remaining_ms())),
            );
        } else if let Some(item) = self.reports.get_mut(&source)
            && item.item_id.as_deref() == Some(event.id.as_str())
        {
            if let Some(position) = event.pause_position() {
                item.paused_at = Some(position.min(item.end - item.start));
                self.tracking_expiry
                    .insert(source, deadline(Duration::from_secs(15 * 60)));
            } else {
                self.reports.remove(&source);
                self.tracking_expiry.remove(&source);
            }
        } else if heartbeat
            && !self.reports.contains_key(&source)
            && let Some(item) = event.paused_playback(source, seconds)
        {
            self.reports.insert(source, item);
            self.tracking_expiry
                .insert(source, deadline(Duration::from_secs(15 * 60)));
        }
    }

    fn expire_tracking(&mut self, instant: Instant, seconds: i64) {
        let store = &self.store;
        self.tracking_expiry.retain(|source, expires| {
            if expires.active(instant, seconds) {
                return true;
            }
            self.reports.remove(source);
            if let Some(store) = store {
                store.record(source.name(), "Playback report expired");
            }
            false
        });
    }

    async fn refresh_presence(&mut self) {
        let current = now();
        let instant = Instant::now();
        self.expire_outages(instant, current);
        self.expire_tracking(instant, current);
        let selected = self.state.settings.source;
        let priority = if selected.is_some() {
            Source::PRIORITY.as_slice()
        } else {
            self.state.settings.source_priority.as_slice()
        };
        let mut item = preferred_playback_in_order(
            |source| {
                self.reports
                    .get(&source)
                    .filter(|item| PlaybackState::current(item, current).is_some())
                    .cloned()
            },
            selected,
            priority,
            self.state.settings.prefer_playing,
        );
        if let Some(item) = &mut item {
            // Deduplicate metadata across independently reporting providers,
            // but never override the preferred source's link or playback clock.
            for &source in priority {
                if source != item.source
                    && let Some(report) = self
                        .reports
                        .get(&source)
                        .filter(|report| PlaybackState::current(report, current).is_some())
                {
                    item.enrich_identity(report);
                }
            }
            if let Some(previous) = &self.state.playback {
                item.enrich_identity(previous);
            }
        }
        if snooze_ended(
            self.state.settings.snooze,
            self.state.snooze_needs_resume,
            &mut self.snoozed_titles,
            item.as_ref(),
            current,
        ) {
            // Keep privacy active if writing the updated preference fails.
            let _ = self.end_snooze();
        }
        let previous_key = self.state.playback.as_ref().map(Playback::metadata_key);
        if previous_key != item.as_ref().map(Playback::metadata_key) {
            self.last_rating_log = None;
            if let Some(item) = &item {
                if let Some(store) = &self.store {
                    store.record_media(
                        item.source.name(),
                        "Active title changed",
                        storage::MediaDetail::playback(item, None),
                    );
                }
            } else {
                self.record(
                    self.state
                        .playback
                        .as_ref()
                        .map_or("Playback", |item| item.source.name()),
                    "Playback stopped",
                );
            }
        } else if let (Some(previous), Some(current)) = (&self.state.playback, &item)
            && previous.paused_at.is_some() != current.paused_at.is_some()
        {
            self.record(
                current.source.name(),
                if current.paused_at.is_some() {
                    "Playback paused"
                } else {
                    "Playback resumed"
                },
            );
        }
        if let (Some(previous), Some(current)) = (&self.state.playback, &item)
            && previous.metadata_key() == current.metadata_key()
            && previous.source == current.source
            && previous.paused_at.is_none()
            && current.paused_at.is_none()
            && previous.start.abs_diff(current.start) >= 5
        {
            self.record(current.source.name(), "Playback position adjusted");
        }
        if let Some(item) = item {
            self.publish(item).await;
        } else {
            self.pending_metadata = None;
            self.state.discord_preview = None;
            let _ = self.discord.clear().await;
            self.state.playback = None;
            self.state.metadata = Metadata::default();
            let issue = match selected {
                Some(source) => self.state.services[&source].issue.clone(),
                None => self
                    .state
                    .settings
                    .source_priority
                    .iter()
                    .find_map(|source| self.state.services[source].issue.clone()),
            };
            self.state.message = issue.unwrap_or_else(|| {
                if selected
                    .is_some_and(|source| self.state.services[&source].status == Status::SignedOut)
                {
                    "Signed out".into()
                } else if self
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
        if !self.update_quiescent
            && (self
                .state
                .playback
                .as_ref()
                .is_none_or(|item| item.paused_at.is_some() && !self.state.settings.show_paused)
                || !self.state.settings.sharing
                || self.state.settings.snooze.is_some())
        {
            let id = self.state.settings.movie_id.clone();
            if self.discord_due(&id, Instant::now()) {
                let result = self.discord.verify(&id).await;
                self.discord_status(&id, result);
            }
        }
    }

    fn end_snooze(&mut self) -> Result<(), String> {
        self.preferences(|settings| settings.snooze = None)?;
        self.state.snooze_needs_resume = false;
        self.snoozed_titles.clear();
        Ok(())
    }

    // Installation quiescence suppresses IPC work, including expired retry timers.
    // Snoozing suppresses publishing only; connection checks continue normally.
    fn discord_deadline(&self) -> Option<Instant> {
        if self.update_quiescent {
            None
        } else {
            self.next_discord
        }
    }

    fn discord_due(&self, id: &str, now: Instant) -> bool {
        self.discord_id != id || self.next_discord.is_some_and(|deadline| deadline <= now)
    }

    fn queue_metadata(&mut self, item: &Playback, key: &str) {
        if self
            .pending_metadata
            .as_ref()
            .is_some_and(|pending| pending.key == key)
        {
            return;
        }
        self.pending_metadata = None;
        #[cfg(feature = "movier")]
        if self
            .lookup
            .access()
            .is_some_and(|d| matches!(d.view().phase, "off" | "locked"))
        {
            self.cache.clear();
            return;
        }
        if self
            .cache
            .get(key)
            .is_some_and(|(_, expires)| *expires > Instant::now())
        {
            return;
        }
        #[cfg(not(feature = "movier"))]
        let lookup = Lookup::new(
            self.http.clone(),
            self.credentials.clone(),
            self.language.clone(),
            &self.bundled_tmdb,
        );
        #[cfg(feature = "movier")]
        let lookup = self.lookup.localized(self.state.settings.ui_language);
        let item = item.clone();
        self.pending_metadata = Some(PendingMetadata {
            key: key.to_owned(),
            task: tokio::spawn(async move { lookup.get(&item).await }),
        });
    }

    fn cache_metadata(&mut self, key: String, details: metadata::Details) {
        #[cfg(feature = "movier")]
        if self
            .lookup
            .access()
            .is_some_and(|d| d.view().issue == Some(crate::gateway::REJECTED))
        {
            self.cache.clear();
        }
        if let Some(issue) = &details.metadata.artwork_issue {
            self.record(
                if self.state.managed_metadata {
                    "Movier"
                } else {
                    "TMDB"
                },
                issue,
            );
        }
        let deadline = Instant::now() + details.ttl;
        crate::providers::cache_put(&mut self.cache, 32, key, (details, deadline));
    }

    async fn publish(&mut self, item: Playback) {
        let key = item.metadata_key();
        self.queue_metadata(&item, &key);
        if item.paused_at.is_none() && item.end <= now() {
            let _ = self.discord.clear().await;
            self.state.playback = None;
            self.state.metadata = Metadata::default();
            self.state.message = "Nothing playing".into();
            self.state.discord_preview = None;
            return;
        }
        let details = self.cache.get(&key).map(|(details, _)| details);
        let rating_log = details.and_then(|details| details.rating_log.clone());
        if let Some(log) = rating_log
            .as_ref()
            .filter(|_| self.last_rating_log != rating_log)
        {
            self.record("Ratings", log);
        }
        self.last_rating_log = rating_log;
        let metadata = details.map_or_else(Metadata::default, |details| details.metadata.clone());
        // Store a public catalogue title only when it resolves or the item changes.
        if let Some(title) = metadata.title.as_deref()
            && (self
                .state
                .playback
                .as_ref()
                .is_none_or(|previous| previous.metadata_key() != key)
                || self.state.metadata.title.as_deref() != Some(title))
            && let Some(store) = &self.store
        {
            store.record_media(
                item.source.name(),
                "Catalogue title resolved",
                storage::MediaDetail::playback(&item, Some(title)),
            );
        }
        let item = item.localized(&metadata);
        self.state.message.clone_from(&item.title);
        self.state.metadata = metadata;
        self.state.discord_preview = None;
        if item.paused_at.is_some() && !self.state.settings.show_paused {
            let _ = self.discord.clear().await;
        } else if self.state.settings.sharing
            && self.state.settings.snooze.is_none()
            && !self.update_quiescent
        {
            let id = match item.content {
                Content::Movie => self.state.settings.movie_id.clone(),
                Content::Episode { .. } => self.state.settings.series_id.clone(),
            };
            let activity = item.activity(
                &self.state.metadata,
                self.state.settings.presence_visibility,
            );
            let due = self.discord_due(&id, Instant::now());
            // Compare against the acknowledged activity on this socket, not
            // the preview. A clear or reconnect must always publish again.
            if self.discord.published(&id, &activity) {
                if due {
                    let result = self.discord.verify(&id).await;
                    self.discord_status(&id, result);
                }
            } else if self.state.discord == Status::Connected || due {
                let result = self.discord.publish(&id, activity.clone()).await;
                self.discord_status(&id, result);
            }
            self.state.discord_preview = Some(DiscordPreview {
                application: self
                    .discord
                    .application_name(&id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| match id.as_str() {
                        discord::MOVIE_ID => "a Movie".into(),
                        discord::SERIES_ID => "a Series".into(),
                        _ => "custom application".into(),
                    }),
                activity,
            });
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

    fn expire_outages(&mut self, instant: Instant, seconds: i64) {
        self.outage_deadlines.retain(|source, expiry| {
            if expiry.active(instant, seconds) {
                return true;
            }
            self.reports.remove(source);
            false
        });
    }

    fn store_report(&mut self, source: Source, result: Result<Option<Playback>, Failure>) {
        let cleared = self.cleared_polls.remove(&source);
        match result {
            Ok(item) => {
                self.outage_deadlines.remove(&source);
                self.report(source, Status::Connected, None);
                if let Some(item) = item.filter(|_| !cleared) {
                    self.reports.insert(source, item);
                } else {
                    self.reports.remove(&source);
                }
            }
            Err(error) => {
                let transient = match &error {
                    Failure::Network(_) | Failure::Response(_) => true,
                    Failure::Http { status, .. } => {
                        status.is_server_error() || status.as_u16() == 429
                    }
                    _ => false,
                };
                if transient && self.reports.contains_key(&source) {
                    self.outage_deadlines
                        .entry(source)
                        .or_insert_with(|| ReportExpiry {
                            deadline: Instant::now() + Duration::from_secs(20),
                            wall_seconds: now() + 20,
                        });
                } else {
                    self.outage_deadlines.remove(&source);
                    self.reports.remove(&source);
                }
                self.report(source, Status::Unavailable, Some(error.to_string()));
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn startup_loads_other_accounts_when_one_entry_is_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let store = Store::for_test(dir.path());
    store.save_secret(storage::PLEX, &"malformed").unwrap();
    let kodi =
        kodi::Credentials::new("http://127.0.0.1:8080", String::new(), String::new()).unwrap();
    store.save_secret(storage::KODI, &kodi).unwrap();
    engine.load_settings(Ok(store));
    engine.load_accounts();
    assert_eq!(
        engine.state.services[&Source::Plex].status,
        Status::Unavailable
    );
    assert!(engine.state.services[&Source::Kodi].connected);
    assert!(!engine.state.services[&Source::Trakt].connected);
    assert_eq!(
        engine.state.startup_issue,
        Some(storage::Error::SecretFormat.to_string())
    );
}

#[cfg(test)]
#[test]
fn unreadable_preferences_never_restore_default_sharing() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    assert!(!engine.state.settings_ready);
    assert!(demo_snapshot().settings_ready);
    engine.load_settings(Ok(Store::for_test(dir.path())));
    assert!(engine.state.settings_ready);
    assert!(engine.state.settings.sharing);
    assert!(engine.state.startup_issue.is_none());

    #[cfg(unix)]
    {
        // A broken settings link is a read error, not a new profile.
        let missing = tempfile::tempdir().unwrap();
        std::fs::create_dir(missing.path().join("config")).unwrap();
        std::os::unix::fs::symlink(
            missing.path().join("offline"),
            missing.path().join("config/settings.json"),
        )
        .unwrap();
        let (mut linked, _) = Engine::new(false, "en-US".into(), String::new());
        linked.load_settings(Ok(Store::for_test(missing.path())));
        assert!(!linked.state.settings.sharing);
        assert!(linked.state.startup_issue.is_some());
        std::fs::write(missing.path().join("offline"), r#"{"sharing":false}"#).unwrap();
        let restored = Store::for_test(missing.path()).settings().unwrap();
        assert!(!restored.sharing);
    }

    engine
        .store()
        .unwrap()
        .save_settings(&engine.state.settings)
        .unwrap();
    std::fs::write(dir.path().join("config/settings.json"), "{").unwrap();
    engine.load_settings(Ok(Store::for_test(dir.path())));
    assert!(!engine.state.settings.sharing);
    assert!(engine.state.startup_issue.is_some());

    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.load_settings(Err(storage::Error::Settings));
    assert!(engine.state.settings_ready);
    assert!(!engine.state.settings.sharing);
}

#[cfg(test)]
#[tokio::test]
async fn privacy_changes_only_restrict_sharing_when_saving_fails() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    // Invalid fixture IDs prevent real Discord IPC. There is no settings store.
    engine.state.settings.movie_id.clear();
    engine.state.settings.series_id.clear();
    engine.state.settings.presence_visibility.hide_progress = true;
    let mut item = demo_snapshot().playback.unwrap();
    engine.store_report(item.source, Ok(Some(item.clone())));
    assert!(
        engine
            .apply(Action::DiscordVisibility {
                visibility: PresenceVisibility {
                    hide_episode_name: true,
                    ..Default::default()
                },
            })
            .await
            .is_err()
    );
    let preview = &engine.state.discord_preview.as_ref().unwrap().activity;
    assert_eq!(preview["state"], "S4 E7");
    assert!(preview.get("timestamps").is_none());

    item.paused_at = Some(20);
    engine.store_report(item.source, Ok(Some(item.clone())));
    assert!(
        engine
            .apply(Action::ShowPaused { enabled: false })
            .await
            .is_err()
    );
    assert!(engine.state.discord_preview.is_none());
    assert!(
        engine
            .apply(Action::ShowPaused { enabled: true })
            .await
            .is_err()
    );
    assert!(!engine.state.settings.show_paused);

    item.paused_at = None;
    engine.store_report(item.source, Ok(Some(item)));
    engine.refresh_presence().await;
    assert!(engine.state.discord_preview.is_some());
    for enabled in [false, true] {
        assert!(engine.apply(Action::Share { enabled }).await.is_err());
        engine.refresh_presence().await;
        assert!(!engine.state.settings.sharing);
        assert!(engine.state.discord_preview.is_none());
        assert!(engine.state.playback.is_some());
    }
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn plex_selection_does_not_wait_for_a_stalled_primary_address() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.store = Some(Store::for_test(dir.path()));
    let slow = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let first = format!("http://{}", slow.local_addr().unwrap());
    let (second, reply) =
        crate::providers::fixture::serve(&[("200 OK", r#"{"MediaContainer":{}}"#)]);
    engine.plex_candidates.push(plex::account::Server {
        choice: plex::account::ServerChoice {
            id: "selected".into(),
            name: "Fixture".into(),
        },
        candidates: vec![
            plex::Credentials::new(&first, "slow", "viewer").unwrap(),
            plex::Credentials::new(second.as_str(), "fast", "viewer").unwrap(),
        ],
    });
    tokio::time::timeout(
        Duration::from_secs(2),
        engine.apply(Action::PlexSelect {
            server: "selected".into(),
        }),
    )
    .await
    .expect("a stalled address must not block the alternative")
    .unwrap();
    let saved: plex::Credentials = engine
        .store()
        .unwrap()
        .secret(storage::PLEX)
        .unwrap()
        .unwrap();
    assert_eq!(saved.server, second);
    assert!(reply.join().unwrap()[0].contains("x-plex-token: fast"));
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn plex_selection_saves_only_the_working_candidate_in_the_fixture_store() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.store = Some(Store::for_test(dir.path()));
    let (first, rejected) = crate::providers::fixture::serve(&[("401 Unauthorized", "{}")]);
    let (second, accepted) =
        crate::providers::fixture::serve(&[("200 OK", r#"{"MediaContainer":{}}"#)]);
    engine.plex_candidates.push(plex::account::Server {
        choice: plex::account::ServerChoice {
            id: "selected".into(),
            name: "Fixture".into(),
        },
        candidates: vec![
            plex::Credentials::new(first.as_str(), "first", "viewer").unwrap(),
            plex::Credentials::new(second.as_str(), "second", "viewer").unwrap(),
        ],
    });
    engine
        .apply(Action::PlexSelect {
            server: "selected".into(),
        })
        .await
        .unwrap();
    let saved: plex::Credentials = engine
        .store()
        .unwrap()
        .secret(storage::PLEX)
        .unwrap()
        .unwrap();
    assert_eq!(saved.server, second);
    assert!(engine.plex_candidates.is_empty());
    assert!(rejected.join().unwrap()[0].contains("x-plex-token: first"));
    assert!(accepted.join().unwrap()[0].contains("x-plex-token: second"));
}

#[cfg(test)]
#[tokio::test]
async fn disconnect_retires_old_tasks_even_when_filter_cleanup_fails() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let source = Source::Plex;
    let mut item = demo_snapshot().playback.unwrap();
    item.source = source;
    engine.connection(source, true);
    engine.store_report(source, Ok(Some(item.clone())));
    engine.store_report(source, Err(Failure::Network("Plex")));
    engine
        .state
        .settings
        .device_filters
        .insert(source, "old".into());
    engine.state.playback_devices.insert(source, vec![]);
    engine.state.playback = Some(item);
    engine.state.discord_preview = Some(DiscordPreview {
        application: "fixture".into(),
        activity: serde_json::Value::Null,
    });
    engine.state.plex_signing_in = true;
    let task = engine.pending_local.spawn(std::future::pending());
    engine.local_tasks.insert(task.id(), source);
    let backoff = Instant::now() + WAIT;
    engine.next_trakt = backoff;
    for provider in [source, Source::Kodi] {
        engine
            .local_schedule
            .get_mut(&provider)
            .unwrap()
            .retry_until = Some(backoff);
    }
    // No store is available for the secondary settings write.
    assert!(engine.finish_disconnect(source).await.is_err());
    assert!(!engine.state.services[&source].connected);
    assert!(!engine.state.plex_signing_in);
    assert!(engine.pending_local.is_empty() && engine.local_tasks.is_empty());
    assert!(engine.reports.is_empty() && engine.outage_deadlines.is_empty());
    assert!(engine.state.playback_devices.is_empty());
    assert!(engine.state.playback.is_none() && engine.state.discord_preview.is_none());
    assert_eq!(engine.next_trakt, backoff);
    assert_eq!(engine.local_schedule[&Source::Kodi].next, backoff);
    assert!(engine.local_schedule[&source].retry_until.is_none());
    tokio::task::yield_now().await;
    assert!(task.is_finished());
}

#[cfg(test)]
#[tokio::test]
async fn slow_local_provider_does_not_block_tracking_and_restart_cancels_result() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.state.settings.sharing = false;
    engine.update_quiescent = true;
    let abandoned = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let credential = plex::Credentials::new(
        &format!("http://{}", abandoned.local_addr().unwrap()),
        "fixture-token",
        "fixture-user",
    )
    .unwrap();
    engine.plex = Some(plex::Plex::new(engine.http.clone(), credential));
    engine.start_local();
    let id = *engine.local_tasks.keys().next().unwrap();
    engine.set_tracking_receiver(Source::Nuvio, true);
    let event = crate::nuvio::Event::parse(
        "movie",
        "tt1234567",
        "action=start&currentTime=1000&duration=60000.json",
    )
    .unwrap();
    engine.apply_tracking(Source::Nuvio, event, now(), Instant::now());
    tokio::time::timeout(Duration::from_millis(250), engine.refresh_presence())
        .await
        .expect("tracking must not wait on a slow local provider");
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Nuvio
    );
    assert_eq!(engine.local_tasks.get(&id), Some(&Source::Plex));
    engine.restart().await;
    assert!(engine.pending_local.is_empty());
    assert!(engine.local_tasks.is_empty());
}

#[cfg(test)]
#[tokio::test]
async fn slow_plex_and_retry_after_do_not_delay_kodi_playback() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.state.settings.sharing = false;
    engine.update_quiescent = true;
    let abandoned = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let credential = plex::Credentials::new(
        &format!("http://{}", abandoned.local_addr().unwrap()),
        "fixture-token",
        "viewer",
    )
    .unwrap();
    engine.plex = Some(plex::Plex::new(engine.http.clone(), credential));
    let (address, fixture) = crate::providers::fixture::serve(&[
        (
            "200 OK",
            r#"{"id":1,"result":[{"playerid":1,"type":"video"}]}"#,
        ),
        (
            "200 OK",
            r#"{"id":1,"result":{"speed":1,"time":{"hours":0,"minutes":1,"seconds":0},"totaltime":{"hours":0,"minutes":45,"seconds":0}}}"#,
        ),
        (
            "200 OK",
            r#"{"id":1,"result":{"item":{"id":123,"type":"movie","label":"Kodi movie"}}}"#,
        ),
    ]);
    let credentials =
        kodi::Credentials::new(address.as_str(), String::new(), String::new()).unwrap();
    engine.kodi = Some(kodi::Kodi::new(engine.http.clone(), credentials));
    engine.start_local();
    let (id, report) = tokio::time::timeout(
        Duration::from_secs(1),
        engine.pending_local.join_next_with_id(),
    )
    .await
    .expect("Kodi must not wait for Plex")
    .unwrap()
    .unwrap();
    assert_eq!(engine.local_tasks.remove(&id), Some(Source::Kodi));
    engine.accept_local(report);
    engine.refresh_presence().await;
    engine.emit();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Kodi);
    assert!(
        engine
            .local_tasks
            .values()
            .any(|source| *source == Source::Plex)
    );
    let now = Instant::now();
    let kodi_deadline = engine.local_schedule[&Source::Kodi].next;
    let plex_schedule = engine.local_schedule.get_mut(&Source::Plex).unwrap();
    plex_schedule.complete(
        now,
        &Err(Failure::Http {
            provider: "Plex",
            status: reqwest::StatusCode::TOO_MANY_REQUESTS,
            retry_after: Some(Duration::from_secs(300)),
        }),
    );
    plex_schedule.hint(now, false);
    assert!(plex_schedule.next >= now + Duration::from_secs(300));
    assert_eq!(engine.local_schedule[&Source::Kodi].next, kodi_deadline);
    assert!(kodi_deadline <= now + Duration::from_secs(3));
    engine.restart().await;
    assert!(engine.local_tasks.is_empty());
    fixture.join().unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn stopping_playback_cancels_pending_metadata() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.state.settings.sharing = false;
    engine.update_quiescent = true;
    engine
        .discord_id
        .clone_from(&engine.state.settings.movie_id);
    engine.next_discord = None;
    let source = Source::Trakt;
    let item = Playback {
        source,
        title: "Playback fixture".into(),
        year: None,
        imdb: None,
        tmdb: None,
        content: Content::Movie,
        link: Url::parse("https://example.test/watch").unwrap(),
        start: now(),
        end: now() + 600,
        paused_at: None,
        item_id: None,
    };
    engine.store_report(source, Ok(Some(item.clone())));
    let task = tokio::spawn(std::future::pending::<metadata::Details>());
    let abort_handle = task.abort_handle();
    engine.pending_metadata = Some(PendingMetadata {
        key: item.metadata_key(),
        task,
    });

    tokio::time::timeout(Duration::from_millis(250), engine.refresh_presence())
        .await
        .expect("playback must not await enrichment");
    assert!(engine.state.playback.is_some());
    engine.store_report(source, Ok(None));
    engine.refresh_presence().await;
    assert!(engine.state.playback.is_none());
    assert!(engine.pending_metadata.is_none());
    tokio::task::yield_now().await;
    assert!(abort_handle.is_finished());
}

#[cfg(test)]
#[tokio::test]
async fn provider_outage_grace_cannot_extend_and_stop_clears_immediately() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let item = demo_snapshot().playback.unwrap();
    let source = item.source;
    engine.store_report(source, Ok(Some(item.clone())));
    engine.store_report(source, Err(Failure::Network("provider")));
    let expiry = engine.outage_deadlines[&source];
    assert!(engine.reports.contains_key(&source));
    engine.store_report(source, Err(Failure::Network("provider")));
    assert_eq!(engine.outage_deadlines[&source], expiry);
    engine.expire_outages(expiry.deadline, now());
    assert!(!engine.reports.contains_key(&source));
    engine.store_report(source, Ok(Some(item)));
    engine.store_report(source, Err(Failure::Network("provider")));
    engine.store_report(source, Ok(None));
    assert!(!engine.reports.contains_key(&source));
    assert!(!engine.outage_deadlines.contains_key(&source));
}

#[cfg(test)]
#[tokio::test]
async fn cancelling_plex_browser_sign_in_drops_pending_server_discovery() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.state.plex_signing_in = true;
    let (started, waiting) = oneshot::channel();
    let (finish, servers) = oneshot::channel();
    engine.plex_sign_in = Some(Box::pin(async move {
        started.send(()).unwrap();
        servers.await.unwrap()
    }));
    let worker = tokio::spawn(engine.run_commands());
    tokio::time::timeout(Duration::from_secs(1), async {
        waiting.await.unwrap();
        handle.action(Action::CancelPlexPin).await.unwrap();
    })
    .await
    .unwrap();
    assert!(finish.send(Ok(Vec::new())).is_err());
    assert!(!handle.snapshot().plex_signing_in);
    assert_eq!(
        handle.snapshot().services[&Source::Plex].status,
        Status::SignedOut
    );
    drop(handle);
    worker.await.unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn quick_connect_can_be_cancelled_during_a_stalled_approval_check() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    let worker = tokio::spawn(engine.run_commands());
    let login = async {
        handle
            .action(Action::JellyfinQuick { server })
            .await
            .unwrap();
        assert_eq!(handle.snapshot().quick_code.as_deref(), Some("123456"));
    };
    let issue_code = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 2048];
        stream.read_exact(&mut request[..4]).await.unwrap();
        let body = r#"{"Code":"123456","Secret":"fixture"}"#;
        stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        stream.shutdown().await.unwrap();
        let _ = stream.read_to_end(&mut Vec::new()).await;
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(login, issue_code)
    })
    .await
    .unwrap();
    let (mut stalled, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut request = [0; 4];
    stalled.read_exact(&mut request).await.unwrap();
    assert_eq!(&request, b"GET ");
    tokio::time::timeout(
        Duration::from_millis(500),
        handle.action(Action::CancelJellyfin),
    )
    .await
    .expect("cancel must not wait for the server")
    .unwrap();
    assert!(handle.snapshot().quick_code.is_none());
    assert!(!handle.snapshot().services[&Source::Jellyfin].connected);
    drop(handle);
    worker.await.unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn pending_trakt_poll_does_not_delay_tracking_or_restart() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.state.settings.sharing = false;
    engine.update_quiescent = true;
    engine.next_trakt = Instant::now() + WAIT;
    let task = tokio::spawn(std::future::pending::<TraktPoll>());
    let abort = task.abort_handle();
    engine.pending_trakt = Some(PendingTraktPoll(task));
    engine.restart().await;
    // Unrelated preference changes must not discard a possibly rotated token.
    assert!(!abort.is_finished());
    let worker = tokio::spawn(engine.run_commands());
    tokio::time::timeout(Duration::from_millis(250), async {
        handle.tracking_receiver(Source::Nuvio, true).await.unwrap();
        let event = crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            "action=start&currentTime=1000&duration=60000.json",
        )
        .unwrap();
        handle
            .tracking_event(Source::Nuvio, event, Instant::now(), now())
            .await
            .unwrap();
    })
    .await
    .expect("Nuvio events must not wait on Trakt");
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Nuvio);
    drop(handle);
    worker.await.unwrap();
    tokio::task::yield_now().await;
    assert!(abort.is_finished());
}

#[cfg(test)]
#[tokio::test]
async fn changing_presence_settings_keeps_provider_streams_and_selects_live_reports() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.store = Some(Store::for_test(dir.path()));
    engine.update_quiescent = true;
    engine.state.settings.sharing = false;
    let mut item = demo_snapshot().playback.unwrap();
    for source in [Source::Plex, Source::Kodi] {
        item.source = source;
        engine.store_report(source, Ok(Some(item.clone())));
    }
    let stream = tokio::spawn(std::future::pending());
    let stream_id = stream.id();
    engine.plex_events = Some(ProviderEventTask(stream));
    let task = engine.pending_local.spawn(std::future::pending());
    engine.local_tasks.insert(task.id(), Source::Plex);
    let deadline = Instant::now() + Duration::from_secs(8);
    engine.local_schedule.get_mut(&Source::Plex).unwrap().next = deadline;
    for (source, expected) in [
        (Some(Source::Kodi), Some(Source::Kodi)),
        (Some(Source::Jellyfin), None),
        (None, Some(Source::Plex)),
    ] {
        engine.apply(Action::Source { source }).await.unwrap();
        assert_eq!(
            engine.state.playback.as_ref().map(|item| item.source),
            expected
        );
    }
    let mut order = Source::PRIORITY.to_vec();
    order.reverse();
    engine
        .apply(Action::SourcePriority {
            order,
            prefer_playing: true,
        })
        .await
        .unwrap();
    assert_eq!(engine.state.playback.as_ref().unwrap().source, Source::Kodi);
    engine
        .apply(Action::DiscordIds {
            movie: "1234".into(),
            series: "5678".into(),
        })
        .await
        .unwrap();
    assert_eq!(engine.state.playback.unwrap().source, Source::Kodi);
    assert_eq!(engine.plex_events.as_ref().unwrap().0.id(), stream_id);
    assert!(engine.local_tasks.contains_key(&task.id()));
    assert_eq!(engine.local_schedule[&Source::Plex].next, deadline);
}

#[cfg(test)]
#[tokio::test]
async fn burst_of_tracking_and_settings_changes_preserves_manual_selection_and_privacy() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    // Use the command loop and real preference store without opening Discord,
    // restoring accounts or permitting any external metadata requests.
    engine.update_quiescent = true;
    engine.load_settings(Ok(Store::for_test(dir.path())));
    assert!(!engine.state.settings.setup_dismissed);
    assert_eq!(engine.state.settings.source, None);
    for source in Source::PRIORITY {
        if source == Source::Nuvio {
            continue;
        }
        let mut item = demo_snapshot().playback.unwrap();
        item.source = source;
        item.title = format!("Fixture {}", source.name());
        item.paused_at = (source == Source::Plex).then_some(120);
        engine.store_report(source, Ok(Some(item)));
    }
    let worker = tokio::spawn(engine.run_commands());
    let event = || {
        let mut event = crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            "action=start&currentTime=2000&duration=3600000.json",
        )
        .unwrap();
        event.heartbeat = true;
        event
    };
    let source = Source::Nuvio;
    handle.tracking_receiver(source, true).await.unwrap();
    handle
        .action(Action::Share { enabled: false })
        .await
        .unwrap();
    handle
        .action(Action::Source {
            source: Some(Source::Kodi),
        })
        .await
        .unwrap();
    let arrival = Instant::now();
    let mut senders = JoinSet::new();
    // More producers than the command queue can hold, including a concurrent
    // change to Automatic priority while a specific provider is pinned.
    for index in 0..96 {
        let client = handle.clone();
        senders.spawn(async move {
            if index == 48 {
                client
                    .action(Action::SourcePriority {
                        order: Source::PRIORITY.to_vec(),
                        prefer_playing: true,
                    })
                    .await
                    .unwrap();
            } else {
                client
                    .tracking_event(source, event(), arrival, now())
                    .await
                    .unwrap();
            }
            let state = client.snapshot();
            assert_eq!(state.playback.unwrap().source, Source::Kodi);
            assert!(!state.settings.sharing);
            assert!(state.discord_preview.is_none());
        });
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(result) = senders.join_next().await {
            result.unwrap();
        }
    })
    .await
    .unwrap();
    let state = handle.snapshot();
    assert_eq!(state.active_sources.len(), 6);
    assert!(!serde_json::to_string(&state).unwrap().contains("tt1234567"));
    handle
        .action(Action::Source { source: None })
        .await
        .unwrap();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Nuvio);
    handle.tracking_receiver(source, false).await.unwrap();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Jellyfin);
    handle.tracking_receiver(source, true).await.unwrap();
    handle.action(Action::ClearPlayback).await.unwrap();
    handle
        .tracking_event(source, event(), arrival, now())
        .await
        .unwrap();
    assert!(handle.snapshot().active_sources.is_empty());
    handle
        .tracking_event(source, event(), Instant::now(), now())
        .await
        .unwrap();
    assert_eq!(handle.snapshot().playback.unwrap().source, source);
    let report = handle
        .action(Action::ExportDiagnostics {
            include_media: false,
        })
        .await
        .unwrap()
        .unwrap();
    assert!(!report.contains("tt1234567"));
    assert!(!report.contains("Fixture Kodi"));
    handle.action(Action::Quit).await.unwrap();
    worker.await.unwrap();
    assert!(handle.action(Action::ClearPlayback).await.is_err());
    let (mut fresh, _) = Engine::new(false, "en-US".into(), String::new());
    fresh.load_settings(Ok(Store::for_test(dir.path())));
    assert!(fresh.state.settings.prefer_playing);
    assert!(!fresh.state.settings.sharing);
    assert!(fresh.state.playback.is_none());
}

#[cfg(test)]
#[tokio::test]
async fn source_priority_is_validated_and_saved_together_without_overriding_manual_selection() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    let action = || {
        serde_json::from_str::<Action>(
            r#"{
        "action":"source_priority","order":["Kodi","Plex","Jellyfin","Emby","Nuvio","Trakt"],
        "prefer_playing":true
    }"#,
        )
        .unwrap()
    };
    // A failed write cannot leave half a preference applied.
    assert!(engine.apply(action()).await.is_err());
    assert!(!engine.state.settings.prefer_playing);
    assert_eq!(engine.state.settings.source_priority, Source::PRIORITY);
    engine.store = Some(Store::for_test(dir.path()));
    engine.state.settings.source = Some(Source::Plex);
    let mut item = demo_snapshot().playback.unwrap();
    item.source = Source::Plex;
    item.paused_at = Some(30);
    engine.store_report(Source::Plex, Ok(Some(item.clone())));
    item.source = Source::Kodi;
    item.paused_at = None;
    engine.store_report(Source::Kodi, Ok(Some(item)));
    engine.refresh_presence().await;
    engine.apply(action()).await.unwrap();
    assert_eq!(engine.state.playback.as_ref().unwrap().source, Source::Plex);
    let mut repeated = Source::PRIORITY.to_vec();
    repeated[0] = Source::Plex;
    for order in [vec![Source::Plex], repeated] {
        assert!(
            engine
                .apply(Action::SourcePriority {
                    order,
                    prefer_playing: false
                })
                .await
                .is_err()
        );
    }
    let saved = engine.store().unwrap().settings().unwrap();
    assert_eq!(saved.source, Some(Source::Plex));
    assert_eq!(saved.source_priority[0], Source::Kodi);
    assert!(saved.prefer_playing);
    engine.apply(Action::Source { source: None }).await.unwrap();
    assert_eq!(engine.state.playback.unwrap().source, Source::Kodi);
}

#[cfg(test)]
#[tokio::test]
async fn source_priority_preserves_same_title_snooze_and_retires_stale_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.store = Some(Store::for_test(dir.path()));
    engine.update_quiescent = true;
    let mut item = demo_snapshot().playback.unwrap();
    item.imdb = Some("tt1234567".into());
    for source in [Source::Plex, Source::Trakt] {
        item.source = source;
        engine.store_report(source, Ok(Some(item.clone())));
    }
    engine.refresh_presence().await;
    engine
        .apply(Action::Snooze {
            duration: SnoozeDuration::UntilNextTitle,
        })
        .await
        .unwrap();
    let mut order = Source::PRIORITY.to_vec();
    order.reverse();
    engine
        .apply(Action::SourcePriority {
            order,
            prefer_playing: false,
        })
        .await
        .unwrap();
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Trakt
    );
    assert!(engine.state.settings.snooze.is_some());

    let task = tokio::spawn(std::future::pending::<metadata::Details>());
    let stale = task.abort_handle();
    engine.pending_metadata = Some(PendingMetadata {
        key: item.metadata_key(),
        task,
    });
    engine.state.metadata.title = Some("Old metadata".into());
    item.source = Source::Kodi;
    item.imdb = Some("tt7654321".into());
    let new_key = item.metadata_key();
    engine.store_report(Source::Kodi, Ok(Some(item)));
    let mut order = Source::PRIORITY.to_vec();
    order.swap(0, 4);
    engine
        .apply(Action::SourcePriority {
            order,
            prefer_playing: false,
        })
        .await
        .unwrap();
    tokio::task::yield_now().await;
    assert!(stale.is_finished());
    assert_eq!(engine.pending_metadata.as_ref().unwrap().key, new_key);
    assert!(engine.state.metadata.title.is_none());
    assert_eq!(engine.state.playback.unwrap().source, Source::Kodi);
    assert!(engine.state.settings.snooze.is_none());
}

#[cfg(test)]
#[tokio::test]
async fn source_priority_ignores_expired_playback_and_orders_idle_issues() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.store = Some(Store::for_test(dir.path()));
    engine.update_quiescent = true;
    let mut expired = demo_snapshot().playback.unwrap();
    expired.end = now() - 1;
    engine.store_report(Source::Trakt, Ok(Some(expired)));
    engine.store_report(Source::Plex, Err(Failure::Network("Plex")));
    engine.store_report(Source::Kodi, Err(Failure::Network("Kodi")));
    let mut order = Source::PRIORITY.to_vec();
    order.reverse();
    engine
        .apply(Action::SourcePriority {
            order,
            prefer_playing: true,
        })
        .await
        .unwrap();
    assert!(engine.state.playback.is_none());
    assert_eq!(engine.state.message, Failure::Network("Kodi").to_string());
}

#[cfg(test)]
#[tokio::test]
async fn a_connected_alternative_does_not_hide_a_signed_out_manual_source() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.state.settings.sharing = false;
    engine.connection(Source::Plex, true);
    engine.state.settings.source = Some(Source::Trakt);
    engine.refresh_presence().await;
    assert_eq!(engine.state.message, "Signed out");
    engine.state.settings.source = None;
    engine.refresh_presence().await;
    assert_eq!(engine.state.message, "Nothing playing");
}

#[cfg(test)]
#[tokio::test]
async fn trakt_recovers_after_outage_without_switching_the_manual_source() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.state.settings.sharing = false;
    engine.update_quiescent = true;
    engine.state.settings.source = Some(Source::Trakt);
    engine.connection(Source::Trakt, true);
    let item = demo_snapshot().playback.unwrap();
    let mut alternate = item.clone();
    alternate.source = Source::Nuvio;
    engine.store_report(Source::Nuvio, Ok(Some(alternate)));
    engine.store_report(Source::Trakt, Ok(Some(item.clone())));
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Trakt
    );
    engine.store_report(Source::Trakt, Err(Failure::Network("Trakt")));
    let expiry = engine.outage_deadlines[&Source::Trakt];
    assert_eq!(
        engine.state.services[&Source::Trakt].status,
        Status::Unavailable
    );
    assert!(engine.state.services[&Source::Trakt].connected);
    engine.store_report(
        Source::Trakt,
        Err(Failure::Http {
            provider: "Trakt",
            status: reqwest::StatusCode::TOO_MANY_REQUESTS,
            retry_after: Some(Duration::from_secs(300)),
        }),
    );
    assert_eq!(engine.outage_deadlines[&Source::Trakt], expiry);
    engine.expire_outages(expiry.deadline, now());
    engine.refresh_presence().await;
    assert!(engine.state.playback.is_none());
    assert_eq!(engine.state.settings.source, Some(Source::Trakt));
    engine.store_report(Source::Trakt, Ok(Some(item)));
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Trakt
    );
    assert_eq!(
        engine.state.services[&Source::Trakt].status,
        Status::Connected
    );
    assert!(engine.outage_deadlines.is_empty());
    engine.store_report(Source::Trakt, Ok(None));
    engine.refresh_presence().await;
    assert!(engine.state.playback.is_none());
    assert_eq!(engine.state.settings.source, Some(Source::Trakt));
    engine.state.settings.source = None;
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Nuvio
    );
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn trakt_persists_rotated_credentials_before_a_slow_watching_request() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.store = Some(Store::for_test(dir.path()));
    engine.state.settings.trakt_client = "fixture".into();
    let account = engine.trakt_account();
    let expired = serde_json::from_value(serde_json::json!({
        "access_token":"previous","refresh_token":"old","created_at":1,"expires_in":60
    }))
    .unwrap();
    let replacement = serde_json::json!({
        "access_token":"next","refresh_token":"replacement","created_at":now(),"expires_in":3600
    });
    let (auth, served) = crate::providers::fixture::serve(&[("200 OK", &replacement.to_string())]);
    let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Url::parse(&format!("http://{}", stalled.local_addr().unwrap())).unwrap();
    let client = trakt::Trakt::fixture(auth, api);
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        Engine::trakt_watching(client, expired),
    )
    .await
    .expect("renewal must not wait for playback");
    engine.accept_trakt(result);
    assert_eq!(served.join().unwrap().len(), 1);
    let _watch = tokio::time::timeout(Duration::from_secs(2), stalled.accept())
        .await
        .unwrap()
        .unwrap();
    engine.apply(Action::Quit).await.unwrap();
    drop(engine);
    let saved = Store::for_test(dir.path())
        .secret::<serde_json::Value>(&account)
        .unwrap()
        .unwrap();
    assert!(saved["refresh_token"] == replacement["refresh_token"]);
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn trakt_keeps_the_new_refresh_token_if_watching_is_unauthorized() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.store = Some(Store::for_test(dir.path()));
    engine.state.settings.trakt_client = "fixture".into();
    engine.connection(Source::Trakt, true);
    let token = serde_json::from_value(serde_json::json!({
        "access_token":"next","refresh_token":"replacement","created_at":now(),"expires_in":3600
    }))
    .unwrap();
    let (url, server) = crate::providers::fixture::serve(&[("401 Unauthorized", "{}")]);
    engine.accept_trakt(TraktPoll::Renewed(
        trakt::Trakt::fixture(url.clone(), url),
        token,
    ));
    let mut pending = engine.pending_trakt.take().unwrap();
    engine.accept_trakt((&mut pending.0).await.unwrap());
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(
        engine.state.services[&Source::Trakt].status,
        Status::Unavailable
    );
    assert!(engine.trakt.is_some());
    assert!(
        engine
            .store()
            .unwrap()
            .secret::<trakt::Token>(&engine.trakt_account())
            .unwrap()
            .is_some()
    );
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn failed_trakt_sign_in_does_not_install_or_replace_saved_credentials() {
    for existing in [false, true] {
        let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
        let dir = tempfile::tempdir().unwrap();
        engine.store = Some(Store::for_test(dir.path()));
        // A directory at the settings path makes the atomic replacement fail
        // without affecting the independent temporary credential store.
        std::fs::create_dir_all(dir.path().join("config/settings.json")).unwrap();
        let client = trakt::DEFAULT_CLIENT_ID;
        let account = trakt::account(client);
        let previous = existing.then(|| {
            serde_json::json!({
                "access_token": "previous", "refresh_token": "fixture",
                "created_at": 1, "expires_in": 3600
            })
        });
        if let Some(old) = &previous {
            engine.store().unwrap().save_secret(&account, old).unwrap();
        }
        let incoming = serde_json::from_value(serde_json::json!({
            "access_token": "replacement", "refresh_token": "fixture",
            "created_at": 2, "expires_in": 3600
        }))
        .unwrap();
        assert!(
            engine
                .finish_trakt_sign_in(client.into(), incoming)
                .await
                .is_err()
        );
        assert!(engine.trakt.is_none());
        let stored = engine
            .store()
            .unwrap()
            .secret::<serde_json::Value>(&account)
            .unwrap();
        assert!(
            stored == previous,
            "a failed sign-in changed the stored account"
        );
    }
}

#[cfg(test)]
#[tokio::test]
async fn abandoned_browser_sign_in_expires_without_a_callback_and_can_restart() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let start = || Action::Trakt {
        client: "fixture".into(),
    };
    engine.apply(start()).await.unwrap();
    let deadline = Instant::from_std(engine.sign_in.as_ref().unwrap().deadline());
    let wrong = Url::parse("reelsignal://trakt?code=fixture&state=invalid").unwrap();
    assert!(engine.callback(wrong).await.is_err());
    engine.expire_trakt_sign_in(deadline - Duration::from_secs(1));
    assert!(engine.state.signing_in);
    engine.expire_trakt_sign_in(deadline);
    assert!(engine.sign_in.is_none());
    assert!(!engine.state.signing_in);
    assert_eq!(
        engine.state.trakt_issue.as_deref(),
        Some(trakt::SIGN_IN_EXPIRED)
    );
    engine.apply(start()).await.unwrap();
    assert!(engine.state.signing_in);
    assert!(engine.state.trakt_issue.is_none());
}

#[cfg(test)]
#[tokio::test]
async fn cancelling_trakt_device_sign_in_aborts_its_pending_task() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let task = tokio::spawn(std::future::pending::<Result<trakt::Token, Failure>>());
    let abort = task.abort_handle();
    engine.trakt_device = Some(PendingTraktDevice {
        client_id: "fixture".into(),
        task,
    });
    engine.state.signing_in = true;
    engine.cancel_trakt_sign_in();
    tokio::task::yield_now().await;
    assert!(abort.is_finished());
    assert!(engine.trakt_device.is_none());
    assert!(!engine.state.signing_in);
    assert!(engine.state.trakt_device.is_none());
}

fn snooze_ended(
    snooze: Option<Snooze>,
    needs_resume: bool,
    previous: &mut HashMap<Source, Playback>,
    playing: Option<&Playback>,
    now: i64,
) -> bool {
    match snooze {
        Some(Snooze::Timed { until }) => return now >= until,
        Some(Snooze::UntilNextTitle) if !needs_resume => {}
        _ => return false,
    }
    let Some(item) = playing else { return false };
    // Remember one identity per provider for this snooze only. A fallback
    // can report the same episode while another server loses its external IDs.
    let mut next = item.clone();
    if let Some(prior) = previous.get(&item.source)
        && prior.same_provider_item(item)
    {
        if next.valid_imdb().is_none() {
            next.imdb.clone_from(&prior.imdb);
        }
        if next.valid_tmdb().is_none() {
            next.tmdb = prior.tmdb;
        }
    } else if !previous
        .values()
        .any(|prior| next.enrich_identity(prior) || prior.title_identity() == next.title_identity())
    {
        return true;
    }
    previous.insert(next.source, next);
    false
}

#[cfg(test)]
#[tokio::test]
async fn snooze_survives_provider_id_changes_and_gaps_until_a_different_episode() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.store = Some(Store::for_test(dir.path()));
    engine.update_quiescent = true;
    let mut item = demo_snapshot().playback.unwrap();
    item.source = Source::Plex;
    item.item_id = Some("42".into());
    engine.store_report(item.source, Ok(Some(item.clone())));
    engine.refresh_presence().await;
    engine
        .apply(Action::Snooze {
            duration: SnoozeDuration::UntilNextTitle,
        })
        .await
        .unwrap();
    for (source, imdb, tmdb) in [
        (Source::Plex, Some("tt1234567"), None),
        (Source::Plex, None, None),
        // A server can lose its Guid before Trakt reports the same episode.
        (Source::Trakt, Some("tt1234567"), None),
        (Source::Plex, None, None),
        (Source::Plex, Some("tt1234567"), Some(101)),
        (Source::Jellyfin, None, Some(101)),
        (Source::Jellyfin, None, None),
        (Source::Plex, Some("tt1234567"), None),
    ] {
        engine.store_report(item.source, Ok(None));
        engine.refresh_presence().await;
        item.source = source;
        item.imdb = imdb.map(str::to_owned);
        item.tmdb = tmdb;
        engine.store_report(item.source, Ok(Some(item.clone())));
        engine.refresh_presence().await;
        assert!(matches!(
            engine.state.settings.snooze,
            Some(Snooze::UntilNextTitle)
        ));
        assert!(engine.store().unwrap().settings().unwrap().snooze.is_some());
    }
    if let Content::Episode { number, .. } = &mut item.content {
        *number += 1;
    }
    engine.store_report(item.source, Ok(Some(item)));
    engine.refresh_presence().await;
    assert!(engine.state.settings.snooze.is_none());
    assert!(engine.store().unwrap().settings().unwrap().snooze.is_none());
}

#[cfg(test)]
#[test]
fn snooze_expires_at_the_deadline_or_the_next_distinct_title() {
    let timed = Some(Snooze::Timed { until: 101 });
    let mut previous = HashMap::new();
    assert!(!snooze_ended(timed, false, &mut previous, None, 100));
    assert!(snooze_ended(timed, false, &mut previous, None, 101));
    let title = Some(Snooze::UntilNextTitle);
    let mut item = demo_snapshot().playback.unwrap();
    assert!(snooze_ended(title, false, &mut previous, Some(&item), 100));
    assert!(!snooze_ended(title, true, &mut previous, Some(&item), 100));
    previous.insert(item.source, item.clone());
    assert!(!snooze_ended(title, false, &mut previous, None, 100));
    assert!(!snooze_ended(title, false, &mut previous, Some(&item), 100));
    item.title = "Another show".into();
    assert!(snooze_ended(title, false, &mut previous, Some(&item), 100));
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
        settings_ready: true,
        active_sources: HashMap::from([(Source::Trakt, PlaybackState::Playing)]),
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
        paused_at: None,
        item_id: None,
    });
    state
}

#[cfg(test)]
mod discord_retry_tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn stable_playback_only_probes_on_the_heartbeat_and_changes_publish_immediately() {
        let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
        let (discord, frames) = discord::recording_session(discord::SERIES_ID);
        engine.discord = discord;
        let mut item = demo_snapshot().playback.unwrap();
        engine.store_report(item.source, Ok(Some(item.clone())));
        engine.refresh_presence().await;
        let heartbeat = engine.next_discord;
        for _ in 0..20 {
            engine.refresh_presence().await;
        }
        let unchanged = engine.next_discord == heartbeat;
        engine.next_discord = Some(Instant::now());
        engine.refresh_presence().await;
        item.paused_at = Some(300);
        engine.state.settings.show_paused = true;
        engine.store_report(item.source, Ok(Some(item)));
        engine.refresh_presence().await;
        engine.discord.clear().await.unwrap();
        drop(engine);
        // Initial activity, one health check, pause, clear.
        assert_eq!(frames.await.unwrap(), [1, 3, 1, 1]);
        assert!(unchanged);
    }

    #[tokio::test]
    async fn snoozed_playback_advances_discord_deadline_without_publishing() {
        let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
        engine.state.settings.sharing = true;
        engine.state.settings.snooze = Some(Snooze::Timed { until: now() + 600 });
        // An invalid application ID cannot open Discord IPC in this fixture.
        engine.state.settings.movie_id = "invalid".into();
        let item = demo_snapshot().playback.unwrap();
        engine.store_report(item.source, Ok(Some(item)));
        engine.next_discord = Some(Instant::now() - Duration::from_secs(1));
        engine.refresh_presence().await;
        assert!(engine.state.playback.is_some());
        assert!(engine.state.discord_preview.is_none());
        assert!(engine.state.settings.snooze.is_some());
        assert!(engine.discord_deadline().is_none());
        assert_eq!(engine.state.discord, Status::Unavailable);

        engine.next_discord = Some(Instant::now());
        engine.update_quiescent = true;
        assert!(engine.discord_deadline().is_none());
        engine.update_quiescent = false;
        assert!(engine.discord_deadline().is_some());
    }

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

#[cfg(test)]
#[tokio::test]
async fn restored_receiver_accepts_first_start_with_every_other_provider_signed_out() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    // Keep this cold-start fixture off the real keyring and Discord IPC.
    engine.state.settings.sharing = false;
    engine.discord_id = discord::MOVIE_ID.into();
    engine.next_discord = None;
    let worker = tokio::spawn(engine.run_commands());
    let first_start = || {
        crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            "action=start&currentTime=3000&duration=120000.json",
        )
        .unwrap()
    };
    assert!(
        handle
            .tracking_event(Source::Nuvio, first_start(), Instant::now(), now())
            .await
            .is_err()
    );

    handle.tracking_receiver(Source::Nuvio, true).await.unwrap();
    let waiting = handle.snapshot();
    assert!(waiting.services.values().all(|service| !service.connected));
    assert!(waiting.playback.is_none());

    handle
        .tracking_event(Source::Nuvio, first_start(), Instant::now(), now())
        .await
        .unwrap();
    let playing = handle.snapshot();
    assert_eq!(playing.playback.unwrap().source, Source::Nuvio);
    assert!(playing.services[&Source::Nuvio].connected);
    assert_eq!(playing.services[&Source::Nuvio].status, Status::Connected);
    assert!(
        [
            Source::Trakt,
            Source::Plex,
            Source::Jellyfin,
            Source::Emby,
            Source::Kodi
        ]
        .iter()
        .all(|source| !playing.services[source].connected)
    );

    handle
        .tracking_receiver(Source::Nuvio, false)
        .await
        .unwrap();
    assert!(handle.snapshot().playback.is_none());
    assert!(!handle.snapshot().services[&Source::Nuvio].connected);
    drop(handle);
    worker.await.unwrap();
}

#[cfg(test)]
#[test]
fn tracking_report_expires_queued_start() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let received_at = Instant::now();
    let start = || {
        crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            "action=start&currentTime=1000&duration=3000.json",
        )
        .unwrap()
    };
    engine.set_tracking_receiver(Source::Nuvio, true);
    engine.apply_tracking(Source::Nuvio, start(), 100, received_at);
    assert_eq!(engine.reports[&Source::Nuvio].source, Source::Nuvio);
    engine.expire_tracking(received_at + Duration::from_secs(2), 102);
    assert!(!engine.reports.contains_key(&Source::Nuvio));
}

#[cfg(test)]
#[tokio::test]
async fn nuvio_rejection_is_transient_and_only_available_with_an_enabled_receiver() {
    for demo in [true, false] {
        let (mut engine, handle) = Engine::new(demo, "en-US".into(), String::new());
        engine.update_quiescent = true;
        let worker = tokio::spawn(engine.run_commands());
        assert!(handle.tracking_rejected(None).await.is_err());
        assert!(handle.snapshot().nuvio_rejection.is_none());
        let enabled = handle.tracking_receiver(Source::Nuvio, true).await;
        if demo {
            assert!(enabled.is_err());
            assert!(
                handle
                    .tracking_rejected(Some("tt1234567".into()))
                    .await
                    .is_err()
            );
            assert!(handle.snapshot().nuvio_rejection.is_none());
        } else {
            enabled.unwrap();
            handle
                .tracking_rejected(Some("tt1234567".into()))
                .await
                .unwrap();
            let snapshot = serde_json::to_value(handle.snapshot()).unwrap();
            assert_eq!(snapshot["nuvio_rejection"], "MissingEpisode");
            assert!(!snapshot.to_string().contains("tt1234567"));
            assert!(snapshot["settings"].get("nuvio_rejection").is_none());
            let event = crate::nuvio::Event::parse(
                "movie",
                "tt7654321",
                "action=start&currentTime=1000&duration=60000.json",
            )
            .unwrap();
            handle
                .tracking_event(Source::Nuvio, event, Instant::now(), now())
                .await
                .unwrap();
            assert!(handle.snapshot().nuvio_rejection.is_none());
            handle.tracking_rejected(None).await.unwrap();
            assert_eq!(
                serde_json::to_value(handle.snapshot()).unwrap()["nuvio_rejection"],
                "InvalidEvent"
            );
            handle.action(Action::ClearPlayback).await.unwrap();
            assert!(handle.snapshot().nuvio_rejection.is_none());
            handle.tracking_rejected(None).await.unwrap();
            handle
                .tracking_receiver(Source::Nuvio, false)
                .await
                .unwrap();
            assert!(handle.snapshot().nuvio_rejection.is_none());
        }
        drop(handle);
        worker.await.unwrap();
    }
}

#[cfg(test)]
#[test]
fn nuvio_rejection_expires_on_either_clock_without_affecting_the_receiver() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.set_tracking_receiver(Source::Nuvio, true);
    for suspended in [false, true] {
        engine.record_tracking_rejection(None);
        engine.emit();
        assert!(handle.snapshot().nuvio_rejection.is_some());
        let (_, expiry) = engine.nuvio_rejection.as_mut().unwrap();
        if suspended {
            expiry.wall_seconds = now();
        } else {
            expiry.deadline = Instant::now();
        }
        engine.emit();
        assert!(handle.snapshot().nuvio_rejection.is_none());
        assert!(engine.tracking_enabled.contains(&Source::Nuvio));
    }
}

#[cfg(test)]
#[tokio::test]
async fn diagnostics_keep_rejected_episode_details_local_until_explicit_export() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    let dir = tempfile::tempdir().unwrap();
    engine.load_settings(Ok(Store::for_test(dir.path())));
    engine.set_tracking_receiver(Source::Nuvio, true);
    engine.record_tracking_rejection(Some("tt1234567".into()));
    engine.record_tracking_rejection(None);
    let generic = engine
        .apply(Action::ExportDiagnostics {
            include_media: false,
        })
        .await
        .unwrap()
        .unwrap();
    let local = engine
        .apply(Action::ReadLog { previous: false })
        .await
        .unwrap()
        .unwrap();
    let detailed = engine
        .apply(Action::ExportDiagnostics {
            include_media: true,
        })
        .await
        .unwrap()
        .unwrap();
    assert!(generic.contains("missing season or episode number (HTTP 404)"));
    assert!(generic.contains("invalid player event (HTTP 404)"));
    assert!(!generic.contains("tt1234567"));
    assert_eq!(local.contains("IMDb tt1234567"), !cfg!(feature = "movier"));
    assert_eq!(
        detailed.contains("IMDb tt1234567"),
        !cfg!(feature = "movier")
    );
    assert!(engine.reports.is_empty());
    drop(handle);
}

#[cfg(test)]
#[test]
fn nuvio_starts_resumes_pauses_stops_and_expires_missing_stop() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let instant = Instant::now();
    let event = |id, action, position| {
        crate::nuvio::Event::parse(
            "movie",
            id,
            &format!("action={action}&currentTime={position}&duration=12000.json"),
        )
        .unwrap()
    };
    let id = "tt1234567";
    engine.set_tracking_receiver(Source::Nuvio, true);
    assert!(!engine.state.services[&Source::Nuvio].connected);
    engine.apply_tracking(Source::Nuvio, event(id, "start", 4000), 100, instant);
    assert!(engine.state.services[&Source::Nuvio].connected);
    assert_eq!(engine.reports[&Source::Nuvio].end, 108);
    engine.apply_tracking(
        Source::Nuvio,
        event("tt7654321", "stop", 12000),
        101,
        instant,
    );
    assert!(engine.reports.contains_key(&Source::Nuvio));
    engine.apply_tracking(Source::Nuvio, event(id, "pause", 5000), 101, instant);
    assert_eq!(engine.reports[&Source::Nuvio].paused_at, Some(5));
    engine.apply_tracking(Source::Nuvio, event(id, "start", 5000), 104, instant);
    assert_eq!(engine.reports[&Source::Nuvio].start, 99);
    assert_eq!(engine.reports[&Source::Nuvio].paused_at, None);
    engine.apply_tracking(Source::Nuvio, event(id, "stop", 7000), 106, instant);
    assert!(!engine.reports.contains_key(&Source::Nuvio));
    engine.apply_tracking(Source::Nuvio, event(id, "start", 11900), 110, instant);
    engine.expire_tracking(instant + Duration::from_millis(99), 110);
    assert!(engine.reports.contains_key(&Source::Nuvio));
    engine.expire_tracking(instant + Duration::from_millis(100), 110);
    assert!(!engine.reports.contains_key(&Source::Nuvio));
    engine.apply_tracking(Source::Nuvio, event(id, "start", 4000), 111, instant);
    engine.set_tracking_receiver(Source::Nuvio, false);
    assert!(!engine.state.services[&Source::Nuvio].connected);
    assert!(!engine.reports.contains_key(&Source::Nuvio));
    assert!(engine.tracking_expiry.is_empty());
}

#[cfg(test)]
#[test]
fn nuvio_heartbeat_expiry_and_paused_recovery_follow_client_signal() {
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    let received = Instant::now();
    let source = Source::Nuvio;
    let event = |action, position, heartbeat| {
        let mut event = crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            &format!("action={action}&currentTime={position}&duration=3600000.json"),
        )
        .unwrap();
        event.heartbeat = heartbeat;
        event
    };
    let time = |seconds| received + Duration::from_secs(seconds);
    engine.set_tracking_receiver(source, true);
    // Old clients send events only; a pause alone must not create playback.
    engine.apply_tracking(source, event("pause", 1000, false), 100, time(0));
    assert!(!engine.reports.contains_key(&source));
    engine.apply_tracking(source, event("start", 1000, false), 100, time(0));
    engine.expire_tracking(time(100), 200);
    assert!(engine.reports.contains_key(&source));
    engine.apply_tracking(source, event("pause", 101000, false), 200, time(100));
    engine.expire_tracking(time(200), 300);
    assert!(engine.reports.contains_key(&source));
    engine.expire_tracking(time(1000), 1100);
    assert!(!engine.reports.contains_key(&source));

    // Recover while paused without waiting for a resume event.
    engine.apply_tracking(source, event("pause", 101000, true), 1100, time(1000));
    assert_eq!(engine.reports[&source].paused_at, Some(101));
    engine.apply_tracking(source, event("pause", 101000, true), 1130, time(1030));
    engine.expire_tracking(time(1119), 1219);
    assert!(engine.reports.contains_key(&source));
    engine.expire_tracking(time(1120), 1220);
    assert!(!engine.reports.contains_key(&source));
    // Playing heartbeats also extend the deadline, and a stop removes immediately.
    engine.apply_tracking(source, event("start", 101000, true), 1220, time(1120));
    engine.apply_tracking(source, event("start", 131000, true), 1250, time(1150));
    engine.expire_tracking(time(1239), 1339);
    assert!(engine.reports.contains_key(&source));
    engine.expire_tracking(time(1240), 1340);
    assert!(!engine.reports.contains_key(&source));
    engine.apply_tracking(source, event("start", 131000, true), 1340, time(1240));
    engine.apply_tracking(source, event("stop", 132000, true), 1341, time(1241));
    assert!(!engine.reports.contains_key(&source));
    // A subsequent unmarked event uses the legacy deadline again.
    engine.apply_tracking(source, event("start", 1000, true), 1400, time(1300));
    engine.apply_tracking(source, event("start", 2000, false), 1401, time(1301));
    engine.expire_tracking(time(1392), 1492);
    assert!(engine.reports.contains_key(&source));
}

#[cfg(test)]
#[tokio::test]
async fn active_sources_only_exposes_live_provider_states_in_manual_mode() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.state.settings.source = Some(Source::Plex);
    engine.state.settings.sharing = false;
    let mut item = demo_snapshot().playback.unwrap();
    for source in [Source::Plex, Source::Kodi, Source::Jellyfin, Source::Trakt] {
        item.source = source;
        item.title = format!("Private {}", source.name());
        item.paused_at = (source == Source::Kodi).then_some(0);
        item.end = if source == Source::Trakt {
            now() - 1
        } else {
            now() + 300
        };
        engine.store_report(source, Ok(Some(item.clone())));
    }
    engine.refresh_presence().await;
    // An unrelated command can emit a snapshot before the outage timer runs.
    engine.outage_deadlines.insert(
        Source::Jellyfin,
        ReportExpiry {
            deadline: Instant::now(),
            wall_seconds: now() + 20,
        },
    );
    engine.emit();
    let snapshot = handle.snapshot();
    assert_eq!(snapshot.playback.unwrap().source, Source::Plex);
    assert_eq!(
        serde_json::to_value(snapshot.active_sources).unwrap(),
        serde_json::json!({"Plex":"Playing", "Kodi":"Paused"})
    );
    engine.apply(Action::ClearPlayback).await.unwrap();
    engine.emit();
    assert!(handle.snapshot().active_sources.is_empty());
}

#[cfg(test)]
#[tokio::test]
async fn demo_priority_changes_remain_in_memory_and_keep_the_fixture_report() {
    let (engine, handle) = Engine::new(true, "en-US".into(), String::new());
    let worker = tokio::spawn(engine.run());
    let mut order = Source::PRIORITY.to_vec();
    order.reverse();
    handle
        .action(Action::SourcePriority {
            order: order.clone(),
            prefer_playing: true,
        })
        .await
        .unwrap();
    let snapshot = handle.snapshot();
    assert_eq!(snapshot.settings.source_priority, order);
    assert!(snapshot.settings.prefer_playing);
    assert_eq!(
        serde_json::to_value(snapshot.active_sources).unwrap(),
        serde_json::json!({"Trakt":"Playing"})
    );
    drop(handle);
    worker.await.unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn expired_heartbeat_cannot_leave_a_title_in_an_unrelated_snapshot() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.set_tracking_receiver(Source::Nuvio, true);
    let mut event = crate::nuvio::Event::parse(
        "movie",
        "tt1234567",
        "action=start&currentTime=1000&duration=3600000.json",
    )
    .unwrap();
    event.heartbeat = true;
    engine.apply_tracking(Source::Nuvio, event, now(), Instant::now());
    engine.refresh_presence().await;
    engine.emit();
    assert!(handle.snapshot().playback.is_some());
    let wake = handle.snapshot.borrow().read(Instant::now(), now() + 120);
    assert!(wake.playback.is_none() && !wake.nuvio_playback_active);
    // The machine suspended while a command was running. Its reply is sent
    // before the event loop has a chance to process the overdue timer.
    engine
        .tracking_expiry
        .get_mut(&Source::Nuvio)
        .unwrap()
        .wall_seconds = now() - 1;
    engine.emit();
    let state = handle.snapshot();
    assert!(!state.nuvio_playback_active);
    assert!(state.playback.is_none());
    assert_eq!(state.message, "Nothing playing");
}

#[cfg(test)]
#[tokio::test]
async fn provider_grace_does_not_restore_stale_paused_activity_after_sleep() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    let mut item = demo_snapshot().playback.unwrap();
    item.source = Source::Plex;
    item.paused_at = Some(30);
    engine.store_report(Source::Plex, Ok(Some(item.clone())));
    engine.store_report(Source::Plex, Err(Failure::Network("Plex")));
    item.source = Source::Emby;
    item.paused_at = None;
    engine.store_report(Source::Emby, Ok(Some(item)));
    engine.refresh_presence().await;
    engine.emit();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Plex);
    let expiry = engine.outage_deadlines[&Source::Plex];
    for (instant, wall) in [
        (expiry.deadline, now()),
        (Instant::now(), expiry.wall_seconds),
    ] {
        let wake = handle.snapshot.borrow().read(instant, wall);
        assert!(wake.playback.is_none());
        assert!(!wake.active_sources.contains_key(&Source::Plex));
        assert!(wake.active_sources.contains_key(&Source::Emby));
    }
    engine
        .outage_deadlines
        .get_mut(&Source::Plex)
        .unwrap()
        .wall_seconds = now();
    engine.refresh_presence().await;
    engine.emit();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Emby);
    engine.state.settings.source = Some(Source::Plex);
    engine.refresh_presence().await;
    engine.emit();
    assert!(handle.snapshot().playback.is_none());
}

#[cfg(test)]
#[tokio::test]
async fn suspended_receiver_expires_stale_activity_before_the_next_heartbeat() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    let source = Source::Nuvio;
    engine.set_tracking_receiver(source, true);
    let event = |id, action, heartbeat| {
        let mut event = crate::nuvio::Event::parse(
            "movie",
            id,
            &format!("action={action}&currentTime=1000&duration=3600000.json"),
        )
        .unwrap();
        event.heartbeat = heartbeat;
        event
    };
    // Simulate a machine whose monotonic clock did not advance during sleep.
    let received = Instant::now();
    let before_sleep = now() - 120;
    for action in ["start", "pause"] {
        engine.apply_tracking(
            source,
            event("tt1234567", action, true),
            before_sleep,
            received,
        );
        engine.emit();
        assert!(!handle.snapshot().nuvio_playback_active);
        assert!(!handle.snapshot().active_sources.contains_key(&source));
        engine.refresh_presence().await;
        assert!(engine.state.playback.is_none());
    }

    engine.apply_tracking(
        source,
        event("tt1234567", "start", true),
        before_sleep,
        received,
    );
    engine.apply_tracking(source, event("tt7654321", "pause", true), now(), received);
    engine.refresh_presence().await;
    let paused = engine.state.playback.as_ref().unwrap();
    assert_eq!(paused.imdb.as_deref(), Some("tt7654321"));
    assert_eq!(paused.paused_at, Some(1));

    engine.apply_tracking(
        source,
        event("tt1234567", "start", false),
        before_sleep,
        received,
    );
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.unwrap().imdb.as_deref(),
        Some("tt1234567")
    );
}

#[cfg(test)]
#[tokio::test]
async fn clear_playback_ignores_older_polls_and_queued_receiver_events() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.set_tracking_receiver(Source::Nuvio, true);
    engine.connection(Source::Kodi, true);
    engine.connection(Source::Trakt, true);
    let item = demo_snapshot().playback.unwrap();
    engine.store_report(Source::Trakt, Ok(Some(item.clone())));
    engine.refresh_presence().await;
    engine.report(Source::Trakt, Status::Checking, None);
    let received = Instant::now() - Duration::from_secs(1);
    let mut local = item.clone();
    local.source = Source::Kodi;
    let task = engine
        .pending_local
        .spawn(async move { LocalPoll::Kodi(Ok(Some(local))) });
    engine.local_tasks.insert(task.id(), Source::Kodi);
    engine.pending_trakt = Some(PendingTraktPoll(tokio::spawn(async move {
        TraktPoll::Report(Ok(Some(item)))
    })));
    engine.next_trakt = Instant::now() + WAIT;
    engine.apply(Action::ClearPlayback).await.unwrap();
    let worker = tokio::spawn(engine.run_commands());
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = handle.snapshot();
            if [Source::Kodi, Source::Trakt]
                .iter()
                .all(|source| snapshot.services[source].status == Status::Connected)
            {
                assert!(snapshot.playback.is_none());
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let start = || {
        crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            "action=start&currentTime=1000&duration=60000.json",
        )
        .unwrap()
    };
    handle
        .tracking_event(Source::Nuvio, start(), received, now())
        .await
        .unwrap();
    assert!(handle.snapshot().playback.is_none());
    handle
        .tracking_event(Source::Nuvio, start(), Instant::now(), now())
        .await
        .unwrap();
    assert_eq!(handle.snapshot().playback.unwrap().source, Source::Nuvio);
    drop(handle);
    worker.await.unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn clear_playback_discards_stale_reports_without_disconnecting() {
    let (mut engine, handle) = Engine::new(false, "en-US".into(), String::new());
    engine.update_quiescent = true;
    engine.state.settings.sharing = false;
    engine.set_tracking_receiver(Source::Nuvio, true);
    engine.connection(Source::Trakt, true);
    let instant = Instant::now();
    let event = |action| {
        crate::nuvio::Event::parse(
            "movie",
            "tt1234567",
            &format!("action={action}&currentTime=1000&duration=120000.json"),
        )
        .unwrap()
    };
    engine.apply_tracking(Source::Nuvio, event("start"), now(), instant);
    engine.apply_tracking(Source::Nuvio, event("pause"), now(), instant);
    let mut trakt = engine.reports[&Source::Nuvio].clone();
    trakt.source = Source::Trakt;
    engine.store_report(Source::Trakt, Ok(Some(trakt.clone())));
    engine.refresh_presence().await;
    assert!(engine.state.playback.is_some());
    engine.emit();
    assert!(handle.snapshot().nuvio_playback_active);
    assert_eq!(
        serde_json::to_value(handle.snapshot().active_sources).unwrap(),
        serde_json::json!({"Nuvio":"Paused","Trakt":"Paused"})
    );
    engine.apply(Action::ClearPlayback).await.unwrap();
    assert!(engine.state.playback.is_none());
    engine.emit();
    assert!(!handle.snapshot().nuvio_playback_active);
    assert!(engine.state.discord_preview.is_none());
    assert!(engine.reports.is_empty());
    assert!(engine.tracking_expiry.is_empty());
    assert!(engine.tracking_enabled.contains(&Source::Nuvio));
    assert!(engine.state.services[&Source::Nuvio].connected);
    assert!(engine.state.services[&Source::Trakt].connected);
    assert!(!engine.state.settings.sharing);
    engine.refresh_presence().await;
    assert!(engine.state.playback.is_none());
    // A later poll or event restores actual playback without reconnecting.
    engine.store_report(Source::Trakt, Ok(Some(trakt)));
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Trakt
    );
    engine.apply(Action::ClearPlayback).await.unwrap();
    engine.apply_tracking(Source::Nuvio, event("start"), now(), Instant::now());
    engine.refresh_presence().await;
    assert_eq!(
        engine.state.playback.as_ref().unwrap().source,
        Source::Nuvio
    );
}

#[cfg(all(test, feature = "movier", unix))]
#[tokio::test]
async fn movier_reuses_cached_activity_and_drops_stale_locale_before_publication() {
    let reply = r#"{"status":"ok","data":{"title":"Localisée","episodeTitle":"Épisode","year":2011,"poster":"https://image.tmdb.org/t/p/w500/s.jpg","still":"https://image.tmdb.org/t/p/w500/e.jpg"},"issues":[]}"#;
    let (url, worker) = crate::providers::fixture::serve(&[("200 OK", reply)]);
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _) = Engine::new(false, "en-US".into(), String::new());
    engine.store = Some(Store::for_test(dir.path()));
    engine.lookup = Lookup::connect(
        &url.origin().ascii_serialization(),
        &format!("rsapp_{}", "a".repeat(43)),
        "en-US",
    );
    let (discord, frames) = discord::recording_session(discord::SERIES_ID);
    engine.discord = discord;
    let mut item = demo_snapshot().playback.unwrap();
    item.tmdb = Some(1399);
    let key = item.metadata_key();
    let stale = tokio::spawn(std::future::pending::<metadata::Details>());
    let abort = stale.abort_handle();
    engine.pending_metadata = Some(PendingMetadata {
        key: key.clone(),
        task: stale,
    });
    engine.store_report(item.source, Ok(Some(item.clone())));
    engine
        .apply(Action::UiLanguage {
            language: storage::UiLanguage::Fr,
        })
        .await
        .unwrap();
    let mut pending = engine.pending_metadata.take().unwrap();
    let details = tokio::time::timeout(Duration::from_secs(3), &mut pending.task)
        .await
        .unwrap()
        .unwrap();
    assert!(abort.is_finished());
    assert!(worker.join().unwrap()[0].contains("language=fr-FR"));
    engine.cache_metadata(key, details);
    for i in 0..25 {
        item.start -= i;
        engine.store_report(item.source, Ok(Some(item.clone())));
        engine.refresh_presence().await;
        assert!(engine.pending_metadata.is_none());
    }
    let activity = &engine.state.discord_preview.as_ref().unwrap().activity;
    assert_eq!(activity["details"], "Localisée (2011)");
    assert_eq!(activity["state"], "S4 E7 · Épisode");
    assert_eq!(
        activity["assets"]["large_image"],
        "https://image.tmdb.org/t/p/w500/s.jpg"
    );
    engine.store_report(item.source, Ok(None));
    engine.refresh_presence().await;
    assert!(engine.state.discord_preview.is_none());
    drop(engine);
    assert_eq!(frames.await.unwrap().last(), Some(&1));
}
