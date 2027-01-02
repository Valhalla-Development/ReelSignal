use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_segmentation::UnicodeSegmentation;
use url::Url;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Source {
    Plex,
    Jellyfin,
    Emby,
    Kodi,
    Trakt,
    Nuvio,
}

impl Source {
    pub const PRIORITY: [Self; 6] = [
        Self::Nuvio,
        Self::Plex,
        Self::Jellyfin,
        Self::Emby,
        Self::Kodi,
        Self::Trakt,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Plex => "Plex",
            Self::Jellyfin => "Jellyfin",
            Self::Emby => "Emby",
            Self::Kodi => "Kodi",
            Self::Trakt => "Trakt",
            Self::Nuvio => "Nuvio",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    Movie,
    Episode {
        season: i64,
        number: i64,
        title: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Playback {
    pub source: Source,
    pub title: String,
    pub year: Option<i64>,
    pub imdb: Option<String>,
    pub tmdb: Option<i64>,
    pub content: Content,
    pub link: Url,
    pub start: i64,
    pub end: i64,
    pub paused_at: Option<i64>,
    pub item_id: Option<String>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct PresenceVisibility {
    pub hide_episode_name: bool,
    pub hide_rating: bool,
    pub hide_progress: bool,
}

pub(crate) fn valid_imdb_id(id: &str) -> bool {
    id.strip_prefix("tt").is_some_and(|digits| {
        (7..=12).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

impl Playback {
    pub(crate) fn valid_imdb(&self) -> Option<&str> {
        self.imdb.as_deref().filter(|id| valid_imdb_id(id))
    }

    pub(crate) fn valid_tmdb(&self) -> Option<i64> {
        self.tmdb.filter(|id| *id > 0)
    }

    fn kind_key(&self) -> String {
        match self.content {
            Content::Movie => "movie".into(),
            Content::Episode { season, number, .. } => format!("episode:{season}:{number}"),
        }
    }

    pub(crate) fn same_provider_item(&self, other: &Self) -> bool {
        self.source == other.source
            && self.kind_key() == other.kind_key()
            && self
                .item_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
            && self.item_id == other.item_id
    }

    pub fn title_identity(&self) -> String {
        let kind = self.kind_key();
        if let Some(id) = self.valid_imdb() {
            return format!("{kind}:imdb:{id}");
        }
        if let Some(id) = self.valid_tmdb() {
            return format!("{kind}:tmdb:{id}");
        }
        // Only match cross-provider reports using canonical IDs. A shared
        // title or a filename alone can't distinguish remakes and episodes.
        format!(
            "{kind}:{}:{}#{}",
            self.source.name(),
            self.link,
            self.item_id.as_deref().unwrap_or(&self.title)
        )
    }

    pub fn metadata_key(&self) -> String {
        // TMDB can select artwork by its own ID. Keep conflicting explicit IDs
        // isolated even if two reports claim the same IMDb identity.
        match (self.valid_imdb(), self.valid_tmdb()) {
            (Some(_), Some(tmdb)) => format!("{}:tmdb:{tmdb}", self.title_identity()),
            _ => self.title_identity(),
        }
    }

    pub fn enrich_identity(&mut self, other: &Self) -> bool {
        if self.kind_key() != other.kind_key() {
            return false;
        }
        let imdb = self.valid_imdb().zip(other.valid_imdb());
        let tmdb = self.valid_tmdb().zip(other.valid_tmdb());
        if imdb.is_some_and(|(a, b)| a != b) || tmdb.is_some_and(|(a, b)| a != b) {
            return false;
        }
        if imdb.is_none() && tmdb.is_none() {
            return false;
        }
        if self.valid_imdb().is_none() {
            self.imdb = other.valid_imdb().map(str::to_owned);
        }
        if self.valid_tmdb().is_none() {
            self.tmdb = other.valid_tmdb();
        }
        if self.year.is_none() {
            self.year = other.year;
        }
        true
    }

    pub fn localized(mut self, metadata: &Metadata) -> Self {
        self.year = metadata.year.or(self.year);
        if let Some(title) = nonempty(metadata.title.as_deref()) {
            self.title = title.to_owned();
        }
        if let Content::Episode { title, .. } = &mut self.content
            && let Some(episode) = nonempty(metadata.episode_title.as_deref())
        {
            *title = Some(episode.to_owned());
        }
        self
    }

    pub fn activity(&self, metadata: &Metadata, visibility: PresenceVisibility) -> Value {
        let details = match self.year {
            Some(year) => format!("{} ({year})", self.title),
            None => self.title.clone(),
        };
        let state = match &self.content {
            Content::Movie if visibility.hide_rating => None,
            Content::Movie => metadata
                .rating
                .filter(|r| (0.0..=10.0).contains(&r.value))
                .map(|rating| format!("⭐ {:.1}", rating.value)),
            Content::Episode {
                season,
                number,
                title,
            } => {
                let label = format!("S{season} E{number}");
                Some(
                    match nonempty(title.as_deref()).filter(|_| !visibility.hide_episode_name) {
                        Some(title) => format!("{label} · {title}"),
                        None => label,
                    },
                )
            }
        };
        let mut activity = json!({
            "type": 3,
            "status_display_type": 2,
            "details": presence_text(&details),
            "assets": {},

        });
        if self.paused_at.is_some() {
            activity["assets"]["small_image"] = json!("pause");
            activity["assets"]["small_text"] = json!("Paused");
        } else {
            if !visibility.hide_progress {
                activity["timestamps"] = json!({"start": self.start, "end": self.end});
            }
            if let Some(still) = metadata.still.as_deref() {
                activity["assets"]["small_image"] = json!(still);
            }
        }
        let public_link = match self.source {
            Source::Plex | Source::Jellyfin | Source::Emby | Source::Kodi => {
                self.valid_imdb().map(|id| {
                    (
                        "View on IMDb".to_owned(),
                        format!("https://www.imdb.com/title/{id}/"),
                    )
                })
            }
            Source::Nuvio => Some(("View on IMDb".to_owned(), self.link.to_string())),
            Source::Trakt => Some(("View on Trakt".to_owned(), self.link.to_string())),
        };
        if let Some((label, url)) = public_link {
            activity["buttons"] = json!([{"label": label, "url": url}]);
        }
        // Custom applications use the same documented asset keys as the
        // built-in applications. A real poster still takes priority.
        activity["assets"]["large_image"] =
            json!(metadata.poster.as_deref().unwrap_or("reelsignal_playback"));
        let state = match self.paused_at {
            Some(position) => {
                let progress = if visibility.hide_progress {
                    "Paused".to_owned()
                } else {
                    format!(
                        "Paused · {} / {}",
                        duration_label(position),
                        duration_label(self.end - self.start)
                    )
                };
                Some(
                    state.map_or_else(|| progress.clone(), |state| format!("{progress} · {state}")),
                )
            }
            None => state,
        };
        if let Some(state) = state {
            activity["state"] = json!(presence_text(&state));
        }
        activity
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Metadata {
    pub title: Option<String>,
    pub episode_title: Option<String>,
    pub year: Option<i64>,
    pub poster: Option<String>,
    pub still: Option<String>,
    pub rating: Option<Rating>,
    pub artwork_issue: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Rating {
    pub value: f64,
    pub tmdb: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub votes: Option<u64>,
}

pub fn preferred_playback(
    playback: impl Fn(Source) -> Option<Playback>,
    selected: Option<Source>,
) -> Option<Playback> {
    preferred_playback_in_order(playback, selected, &Source::PRIORITY, false)
}

pub(crate) fn preferred_playback_in_order(
    playback: impl Fn(Source) -> Option<Playback>,
    selected: Option<Source>,
    order: &[Source],
    prefer_playing: bool,
) -> Option<Playback> {
    if let Some(source) = selected {
        return playback(source);
    }
    // Retain the highest-priority pause if no service reports active playback.
    let mut paused = None;
    for item in order.iter().copied().filter_map(playback) {
        if !prefer_playing || item.paused_at.is_none() {
            return Some(item);
        }
        paused.get_or_insert(item);
    }
    paused
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn duration_label(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let minutes = seconds / 60;
    let tail = seconds % 60;
    if minutes < 60 {
        format!("{minutes}:{tail:02}")
    } else {
        format!("{}:{:02}:{tail:02}", minutes / 60, minutes % 60)
    }
}

#[cfg(test)]
#[test]
fn duration_uses_hour_format_at_the_boundary() {
    assert_eq!(duration_label(3599), "59:59");
    assert_eq!(duration_label(3600), "1:00:00");
    assert_eq!(duration_label(5030), "1:23:50");
    assert_eq!(duration_label(8638), "2:23:58");
}

fn presence_text(value: &str) -> &str {
    // Leave the full title available locally. Do not cut a UTF-8 character or
    // an extended grapheme cluster to fit Discord’s 128-byte text fields.
    const MAX_BYTES: usize = 128;
    if value.len() <= MAX_BYTES {
        return value;
    }
    let end = value
        .grapheme_indices(true)
        .take_while(|(start, grapheme)| start + grapheme.len() <= MAX_BYTES)
        .last()
        .map_or(0, |(start, grapheme)| start + grapheme.len());
    &value[..end]
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_activity_uses_static_progress_and_restores_episode_art_on_resume() {
        let mut item = movie(Source::Plex);
        item.content = Content::Episode {
            season: 1,
            number: 2,
            title: Some("Episode".into()),
        };
        item.start = 1_000;
        item.end = 2_000;
        let metadata = Metadata {
            still: Some("https://example.test/still.jpg".into()),
            ..Metadata::default()
        };
        item.paused_at = Some(90);
        let activity = item.activity(&metadata, PresenceVisibility::default());
        assert!(activity.get("timestamps").is_none());
        assert_eq!(activity["assets"]["small_image"], "pause");
        assert_eq!(activity["assets"]["small_text"], "Paused");
        assert_eq!(activity["assets"]["large_image"], "reelsignal_playback");
        assert_eq!(activity["state"], "Paused · 1:30 / 16:40 · S1 E2 · Episode");
        item.paused_at = None;
        let resumed = item.activity(&metadata, PresenceVisibility::default());
        assert_eq!(resumed["timestamps"]["end"], 2_000);
        assert_eq!(
            resumed["assets"]["small_image"],
            "https://example.test/still.jpg"
        );
        assert!(resumed["assets"].get("small_text").is_none());
    }

    #[test]
    fn presence_visibility_hides_optional_details_without_mutating_playback() {
        let mut item = movie(Source::Plex);
        item.content = Content::Episode {
            season: 2,
            number: 3,
            title: Some("Spoiler".into()),
        };
        let visibility = PresenceVisibility {
            hide_episode_name: true,
            hide_rating: true,
            hide_progress: true,
        };
        let detail = item.activity(&Metadata::default(), visibility);
        assert_eq!(detail["state"], "S2 E3");
        assert!(detail.get("timestamps").is_none());
        let paused = item.clone();
        item.paused_at = Some(90);
        assert_eq!(
            item.activity(&Metadata::default(), visibility)["state"],
            "Paused · S2 E3"
        );
        assert!(matches!(
            paused.content,
            Content::Episode { title: Some(_), .. }
        ));
    }

    #[test]
    fn truncates_presence_text_at_grapheme_boundaries() {
        let grapheme = "👩‍👩‍👧‍👦";
        let title = format!("{}{}", "a".repeat(120), grapheme);
        assert_eq!(presence_text(&title), "a".repeat(120));
        assert!(presence_text(&grapheme.repeat(20)).len() <= 128);
    }

    fn movie(source: Source) -> Playback {
        Playback {
            source,
            title: "Arrival".into(),
            year: Some(2016),
            imdb: Some("tt2543164".into()),
            tmdb: Some(329865),
            content: Content::Movie,
            link: Url::parse("https://example.com/movie").unwrap(),
            start: 500,
            end: 700,
            paused_at: None,
            item_id: Some("1".into()),
        }
    }

    #[test]
    fn automatic_uses_priority_and_an_explicit_source_never_falls_back() {
        let playing =
            |source| matches!(source, Source::Jellyfin | Source::Trakt).then(|| movie(source));
        assert_eq!(
            preferred_playback(|source| Some(movie(source)), None)
                .unwrap()
                .source,
            Source::Nuvio,
        );
        assert_eq!(
            preferred_playback(playing, None).unwrap().source,
            Source::Jellyfin
        );
        assert_eq!(
            preferred_playback(playing, Some(Source::Trakt))
                .unwrap()
                .source,
            Source::Trakt
        );
        assert!(preferred_playback(playing, Some(Source::Plex)).is_none());
    }

    #[test]
    fn prefer_playing_is_opt_in_and_keeps_priority_within_each_state() {
        let order = [Source::Trakt, Source::Kodi, Source::Plex];
        let choose = |paused: &[Source], manual, prefer| {
            preferred_playback_in_order(
                |source| {
                    let mut item = movie(source);
                    item.paused_at = paused.contains(&source).then_some(20);
                    Some(item)
                },
                manual,
                &order,
                prefer,
            )
            .unwrap()
            .source
        };
        assert_eq!(choose(&[Source::Trakt], None, false), Source::Trakt);
        assert_eq!(choose(&[Source::Trakt], None, true), Source::Kodi);
        assert_eq!(choose(&order, None, true), Source::Trakt);
        assert_eq!(
            choose(&[Source::Trakt], Some(Source::Trakt), true),
            Source::Trakt
        );
    }

    #[test]
    fn malformed_numeric_imdb_ids_do_not_create_public_links_or_merge_titles() {
        for id in [
            "tt1".into(),
            "tt1234567890123".into(),
            format!("tt{}", "1".repeat(8192)),
        ] {
            let mut item = movie(Source::Plex);
            item.imdb = Some(id);
            item.tmdb = None;
            let mut other = item.clone();
            other.source = Source::Jellyfin;
            assert!(
                item.activity(&Metadata::default(), PresenceVisibility::default())
                    .get("buttons")
                    .is_none()
            );
            assert!(!item.enrich_identity(&other));
            assert_ne!(item.metadata_key(), other.metadata_key());
        }
    }

    #[test]
    fn movie_activity_keeps_discord_wire_format() {
        let mut metadata = Metadata {
            rating: Some(Rating {
                value: 8.26,
                tmdb: false,
                votes: None,
            }),
            ..Default::default()
        };
        let activity = movie(Source::Plex).activity(&metadata, PresenceVisibility::default());
        metadata.rating.as_mut().unwrap().tmdb = true;
        assert_eq!(
            movie(Source::Plex).activity(&metadata, PresenceVisibility::default())["state"],
            "⭐ 8.3"
        );
        assert_eq!(activity["type"], 3);
        assert_eq!(activity["status_display_type"], 2);
        assert_eq!(activity["details"], "Arrival (2016)");
        assert_eq!(activity["state"], "⭐ 8.3");
        assert_eq!(activity["timestamps"], json!({"start": 500, "end": 700}));
        assert_eq!(activity["buttons"][0]["label"], "View on IMDb");
        assert_eq!(
            activity["buttons"][0]["url"],
            "https://www.imdb.com/title/tt2543164/"
        );
        let mut private_item = movie(Source::Plex);
        private_item.imdb = None;
        let private_activity = private_item.activity(&metadata, PresenceVisibility::default());
        assert!(private_activity.get("buttons").is_none());
        assert!(private_activity["assets"].get("small_image").is_none());
        assert!(
            !movie(Source::Plex)
                .activity(&Metadata::default(), PresenceVisibility::default())
                .as_object()
                .unwrap()
                .contains_key("state")
        );
    }

    #[test]
    fn shared_asset_keys_apply_to_all_applications_and_preserve_real_posters() {
        let still = "https://image.tmdb.org/t/p/w500/still.jpg";
        let poster = "https://image.tmdb.org/t/p/w500/poster.jpg";
        for source in Source::PRIORITY {
            let item = movie(source);
            let mut metadata = Metadata {
                still: Some(still.into()),
                ..Default::default()
            };
            let activity = item.activity(&metadata, PresenceVisibility::default());
            assert_eq!(activity["assets"]["large_image"], "reelsignal_playback");
            assert_eq!(activity["assets"]["small_image"], still);
            metadata.poster = Some(poster.into());
            assert_eq!(
                item.activity(&metadata, PresenceVisibility::default())["assets"]["large_image"],
                poster
            );
        }
    }

    #[test]
    fn episode_activity_uses_localized_title_and_preserves_item_identity() {
        let mut item = movie(Source::Jellyfin);
        item.content = Content::Episode {
            season: 4,
            number: 7,
            title: Some("Original".into()),
        };
        let metadata = Metadata {
            title: Some("Localized".into()),
            episode_title: Some("Translated".into()),
            ..Default::default()
        };
        let localized = item.clone().localized(&metadata);
        assert_eq!(localized.metadata_key(), item.metadata_key());
        assert_eq!(
            localized.activity(&metadata, PresenceVisibility::default())["state"],
            "S4 E7 · Translated"
        );
    }
    #[test]
    fn cross_provider_metadata_identity_keeps_the_selected_source_and_timing() {
        let mut tracked = movie(Source::Nuvio);
        tracked.imdb = Some("tt1234567".into());
        tracked.tmdb = None;
        tracked.content = Content::Episode {
            season: 2,
            number: 4,
            title: None,
        };
        let mut trakt = tracked.clone();
        trakt.source = Source::Trakt;
        trakt.tmdb = Some(123);
        trakt.link = Url::parse("https://example.test/different").unwrap();
        trakt.start -= 30;
        trakt.end -= 30;
        assert_eq!(tracked.title_identity(), trakt.title_identity());
        let original_times = (tracked.start, tracked.end);
        assert!(tracked.enrich_identity(&trakt));
        assert_eq!(tracked.tmdb, Some(123));
        assert_eq!(tracked.metadata_key(), trakt.metadata_key());
        assert_eq!(tracked.source, Source::Nuvio);
        assert_eq!((tracked.start, tracked.end), original_times);
        assert_eq!(tracked.title_identity(), trakt.title_identity());
        trakt.content = Content::Episode {
            season: 2,
            number: 5,
            title: None,
        };
        assert_ne!(tracked.metadata_key(), trakt.metadata_key());
        assert!(!tracked.enrich_identity(&trakt));
    }

    #[test]
    fn same_title_or_conflicting_ids_never_merge() {
        let mut one = movie(Source::Plex);
        let mut two = movie(Source::Jellyfin);
        one.imdb = None;
        one.tmdb = None;
        two.imdb = None;
        two.tmdb = None;
        assert!(!one.enrich_identity(&two));
        assert_ne!(one.metadata_key(), two.metadata_key());
        one.imdb = Some("tt1234567".into());
        two.imdb = one.imdb.clone();
        one.tmdb = Some(12);
        two.tmdb = Some(34);
        assert!(!one.enrich_identity(&two));
        assert_ne!(one.metadata_key(), two.metadata_key());
        two.tmdb = Some(12);
        two.content = Content::Episode {
            season: 1,
            number: 1,
            title: None,
        };
        assert!(!one.enrich_identity(&two));
    }
}
