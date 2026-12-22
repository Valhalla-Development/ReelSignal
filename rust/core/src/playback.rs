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
    Stremio,
}

impl Source {
    pub const PRIORITY: [Self; 7] = [
        Self::Nuvio,
        Self::Stremio,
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
            Self::Stremio => "Stremio",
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

impl Playback {
    pub fn title_identity(&self) -> String {
        let id = self
            .imdb
            .as_ref()
            .map(|imdb| format!("imdb:{imdb}"))
            .or_else(|| self.tmdb.map(|tmdb| format!("tmdb:{tmdb}")))
            .unwrap_or_else(|| self.metadata_key());
        match self.content {
            Content::Movie => id,
            Content::Episode { season, number, .. } => format!("{id}:{season}:{number}"),
        }
    }

    pub fn metadata_key(&self) -> String {
        format!(
            "{}#{}",
            self.link,
            self.item_id.clone().unwrap_or_else(|| {
                if self.source == Source::Trakt {
                    String::new()
                } else {
                    format!("{}|{:?}", self.title, self.content)
                }
            })
        )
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

    pub fn activity(
        &self,
        metadata: &Metadata,
        application_id: &str,
        visibility: PresenceVisibility,
    ) -> Value {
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
                self.imdb.as_deref().and_then(|id| {
                    let digits = id.strip_prefix("tt")?;
                    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then(
                        || {
                            (
                                "View on IMDb".to_owned(),
                                format!("https://www.imdb.com/title/{id}/"),
                            )
                        },
                    )
                })
            }
            Source::Nuvio | Source::Stremio => {
                Some(("View on IMDb".to_owned(), self.link.to_string()))
            }
            Source::Trakt => Some(("View on Trakt".to_owned(), self.link.to_string())),
        };
        if let Some((label, url)) = public_link {
            activity["buttons"] = json!([{"label": label, "url": url}]);
        }
        let default_app = matches!(
            application_id,
            crate::discord::MOVIE_ID | crate::discord::SERIES_ID
        );
        if let Some(image) = metadata
            .poster
            .as_deref()
            .or(default_app.then_some("reelsignal_playback"))
        {
            activity["assets"]["large_image"] = json!(image);
        }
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
}

pub fn preferred_playback(
    playback: impl Fn(Source) -> Option<Playback>,
    selected: Option<Source>,
) -> Option<Playback> {
    match selected {
        Some(source) => playback(source),
        None => Source::PRIORITY.into_iter().find_map(playback),
    }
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
        for id in [crate::discord::MOVIE_ID, crate::discord::SERIES_ID] {
            let activity = item.activity(&metadata, id, PresenceVisibility::default());
            assert!(activity.get("timestamps").is_none());
            assert_eq!(activity["assets"]["small_image"], "pause");
            assert_eq!(activity["assets"]["small_text"], "Paused");
            assert_eq!(activity["state"], "Paused · 1:30 / 16:40 · S1 E2 · Episode");
        }
        item.paused_at = None;
        let resumed = item.activity(
            &metadata,
            crate::discord::SERIES_ID,
            PresenceVisibility::default(),
        );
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
        let detail = item.activity(&Metadata::default(), crate::discord::SERIES_ID, visibility);
        assert_eq!(detail["state"], "S2 E3");
        assert!(detail.get("timestamps").is_none());
        let paused = item.clone();
        item.paused_at = Some(90);
        assert_eq!(
            item.activity(&Metadata::default(), crate::discord::SERIES_ID, visibility)["state"],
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
    fn movie_activity_keeps_discord_wire_format() {
        let mut metadata = Metadata {
            rating: Some(Rating {
                value: 8.26,
                tmdb: false,
            }),
            ..Default::default()
        };
        let activity = movie(Source::Plex).activity(
            &metadata,
            crate::discord::MOVIE_ID,
            PresenceVisibility::default(),
        );
        metadata.rating.as_mut().unwrap().tmdb = true;
        assert_eq!(
            movie(Source::Plex).activity(
                &metadata,
                crate::discord::MOVIE_ID,
                PresenceVisibility::default()
            )["state"],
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
        let private_activity = private_item.activity(
            &metadata,
            crate::discord::MOVIE_ID,
            PresenceVisibility::default(),
        );
        assert!(private_activity.get("buttons").is_none());
        assert!(private_activity["assets"].get("small_image").is_none());
        assert!(
            !movie(Source::Plex)
                .activity(
                    &Metadata::default(),
                    crate::discord::MOVIE_ID,
                    PresenceVisibility::default()
                )
                .as_object()
                .unwrap()
                .contains_key("state")
        );
    }

    #[test]
    fn defaults_use_shared_art_and_custom_apps_preserve_real_posters() {
        let still = "https://image.tmdb.org/t/p/w500/still.jpg";
        let poster = "https://image.tmdb.org/t/p/w500/poster.jpg";
        for source in Source::PRIORITY {
            let item = movie(source);
            let mut metadata = Metadata {
                still: Some(still.into()),
                ..Default::default()
            };
            for id in [crate::discord::MOVIE_ID, crate::discord::SERIES_ID] {
                let activity = item.activity(&metadata, id, PresenceVisibility::default());
                assert_eq!(activity["assets"]["large_image"], "reelsignal_playback");
                assert_eq!(activity["assets"]["small_image"], still);
            }
            assert!(
                item.activity(&metadata, "123", PresenceVisibility::default())["assets"]
                    .get("large_image")
                    .is_none()
            );
            metadata.poster = Some(poster.into());
            for id in [crate::discord::MOVIE_ID, crate::discord::SERIES_ID, "123"] {
                assert_eq!(
                    item.activity(&metadata, id, PresenceVisibility::default())["assets"]["large_image"],
                    poster
                );
            }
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
            localized.activity(
                &metadata,
                crate::discord::MOVIE_ID,
                PresenceVisibility::default()
            )["state"],
            "S4 E7 · Translated"
        );
    }
}
