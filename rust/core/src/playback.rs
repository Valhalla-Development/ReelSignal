use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Source {
    Plex,
    Jellyfin,
    Trakt,
}

impl Source {
    pub const PRIORITY: [Self; 3] = [Self::Plex, Self::Jellyfin, Self::Trakt];

    pub fn name(self) -> &'static str {
        match self {
            Self::Plex => "Plex",
            Self::Jellyfin => "Jellyfin",
            Self::Trakt => "Trakt",
        }
    }

    fn fallback_art(self) -> &'static str {
        match self {
            Self::Plex => {
                "https://www.plex.tv/wp-content/themes/plex/assets/img/favicons/plex-192.png"
            }
            Self::Jellyfin => {
                "https://raw.githubusercontent.com/jellyfin/jellyfin-ux/master/logos/PNG-4x/jellyfin-icon--color-on-dark.png"
            }
            Self::Trakt => "trakt",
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
    pub item_id: Option<String>,
}

impl Playback {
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

    pub fn activity(&self, metadata: &Metadata) -> Value {
        let details = match self.year {
            Some(year) => format!("{} ({year})", self.title),
            None => self.title.clone(),
        };
        let state = match &self.content {
            Content::Movie => metadata
                .rating
                .filter(|r| (0.0..=10.0).contains(&r.value))
                .map(|rating| {
                    let attribution = if rating.tmdb { " · TMDB" } else { "" };
                    format!("⭐ {:.1}{attribution}", rating.value)
                }),
            Content::Episode {
                season,
                number,
                title,
            } => {
                let label = format!("S{season} E{number}");
                Some(match nonempty(title.as_deref()) {
                    Some(title) => format!("{label} · {title}"),
                    None => label,
                })
            }
        };
        let mut activity = json!({
            "type": 3,
            "status_display_type": 2,
            "details": details,
            "timestamps": {"start": self.start, "end": self.end},
            "assets": {
                "large_image": metadata.poster.as_deref().unwrap_or_else(|| self.source.fallback_art()),
                "small_image": metadata.still.as_deref().unwrap_or("play"),
            },
            "buttons": [{"label": format!("View on {}", self.source.name()), "url": self.link}],
        });
        if let Some(state) = state {
            activity["state"] = json!(state);
        }
        activity
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Metadata {
    pub title: Option<String>,
    pub episode_title: Option<String>,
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

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            item_id: Some("1".into()),
        }
    }

    #[test]
    fn automatic_uses_priority_and_an_explicit_source_never_falls_back() {
        let playing = |source| (source != Source::Plex).then(|| movie(source));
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
    fn movie_activity_keeps_discord_wire_format_and_labels_rating() {
        let metadata = Metadata {
            rating: Some(Rating {
                value: 8.26,
                tmdb: true,
            }),
            ..Default::default()
        };
        let activity = movie(Source::Plex).activity(&metadata);
        assert_eq!(activity["type"], 3);
        assert_eq!(activity["status_display_type"], 2);
        assert_eq!(activity["details"], "Arrival (2016)");
        assert_eq!(activity["state"], "⭐ 8.3 · TMDB");
        assert_eq!(activity["timestamps"], json!({"start": 500, "end": 700}));
        assert_eq!(activity["buttons"][0]["label"], "View on Plex");
        assert!(
            !movie(Source::Plex)
                .activity(&Metadata::default())
                .as_object()
                .unwrap()
                .contains_key("state")
        );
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
        assert_eq!(localized.activity(&metadata)["state"], "S4 E7 · Translated");
    }
}
