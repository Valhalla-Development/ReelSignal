use crate::{Content, Playback, Source};
use url::Url;

const MAX_DURATION_MS: u64 = 8 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Pause,
    Stop,
}

pub struct Event {
    pub action: Action,
    pub heartbeat: bool,
    pub id: String,
    imdb: String,
    content: Content,
    position_ms: u64,
    duration_ms: u64,
}

impl Event {
    /// The Nuvio 3.5.9 player resource puts the timing fields in a path segment.
    pub fn parse(kind: &str, id: &str, timing: &str) -> Option<Self> {
        let id = id.replace("%3A", ":").replace("%3a", ":");
        let mut parts = id.split(':');
        let imdb = parts.next()?;
        let digits = imdb.strip_prefix("tt")?;
        if !(7..=12).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let content = match kind {
            "movie" => Content::Movie,
            "series" => Content::Episode {
                season: parts.next()?.parse::<u16>().ok()?.into(),
                number: parts.next()?.parse::<u16>().ok()?.into(),
                title: None,
            },
            _ => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        let mut action = None;
        let mut position_ms = None;
        let mut duration_ms = None;
        for extra in timing.strip_suffix(".json")?.split('&') {
            match extra.split_once('=')? {
                ("action", value) if action.is_none() => {
                    action = Some(match value {
                        "start" => Action::Start,
                        "pause" => Action::Pause,
                        "stop" => Action::Stop,
                        _ => return None,
                    })
                }
                ("currentTime", value) if position_ms.is_none() => {
                    position_ms = Some(value.parse().ok()?)
                }
                ("duration", value) if duration_ms.is_none() => {
                    duration_ms = Some(value.parse().ok()?)
                }
                _ => return None,
            }
        }
        let (action, position_ms, duration_ms) = (action?, position_ms?, duration_ms?);
        if (action == Action::Start && duration_ms == 0) || duration_ms > MAX_DURATION_MS {
            return None;
        }
        Some(Self {
            action,
            heartbeat: false,
            imdb: imdb.into(),
            id,
            content,
            position_ms,
            duration_ms,
        })
    }

    pub fn pause_position(&self) -> Option<i64> {
        (self.action == Action::Pause)
            .then_some((self.position_ms / 1000).min(i64::MAX as u64) as i64)
    }

    pub fn remaining_ms(&self) -> u64 {
        self.duration_ms.saturating_sub(self.position_ms)
    }

    pub fn playback(&self, source: Source, seconds: i64) -> Option<Playback> {
        if self.action != Action::Start {
            return None;
        }
        self.active_playback(source, seconds)
    }

    /// A heartbeat-enabled receiver can restore an already paused player.
    pub fn paused_playback(&self, source: Source, seconds: i64) -> Option<Playback> {
        if self.action != Action::Pause {
            return None;
        }
        self.active_playback(source, seconds)
    }

    fn active_playback(&self, source: Source, seconds: i64) -> Option<Playback> {
        if self.remaining_ms() == 0 {
            return None;
        }
        Some(Playback {
            source,
            title: match self.content {
                Content::Movie => format!("Movie on {}", source.name()),
                Content::Episode { .. } => format!("Series on {}", source.name()),
            },
            year: None,
            imdb: Some(self.imdb.clone()),
            tmdb: None,
            content: self.content.clone(),
            link: Url::parse(&format!("https://www.imdb.com/title/{}/", self.imdb)).ok()?,
            start: seconds - (self.position_ms / 1000) as i64,
            end: seconds + self.remaining_ms().div_ceil(1000) as i64,
            paused_at: self.pause_position(),
            item_id: Some(self.id.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_reordered_extras_and_zero_duration_only_for_pause_and_stop() {
        for action in ["pause", "stop"] {
            let event = Event::parse(
                "movie",
                "tt1234567",
                &format!("duration=0&action={action}&currentTime=200.json"),
            )
            .unwrap();
            assert!(event.playback(Source::Nuvio, 123).is_none());
        }
        assert!(
            Event::parse(
                "movie",
                "tt1234567",
                "duration=0&action=start&currentTime=0.json"
            )
            .is_none()
        );
        assert!(
            Event::parse(
                "movie",
                "tt1234567",
                "duration=25&action=start&action=stop&currentTime=0.json"
            )
            .is_none()
        );
    }

    #[test]
    fn accepts_only_imdb_movies_and_episodes_with_bounded_timing() {
        let start = Event::parse(
            "series",
            "tt1234567%3A2%3A3",
            "action=start&currentTime=4000&duration=12000.json",
        )
        .unwrap();
        let item = start.playback(Source::Nuvio, 100).unwrap();
        assert_eq!((item.start, item.end), (96, 108));
        assert_eq!(
            item.content,
            Content::Episode {
                season: 2,
                number: 3,
                title: None
            }
        );
        assert!(
            Event::parse(
                "movie",
                "tt1234567:2:3",
                "action=start&currentTime=0&duration=42.json"
            )
            .is_none()
        );
        assert!(
            Event::parse(
                "movie",
                "tt1234567",
                "action=watched&currentTime=0&duration=42.json"
            )
            .is_none()
        );
        assert!(
            Event::parse(
                "movie",
                "tt1234567",
                "action=start&currentTime=0&duration=999999999999.json"
            )
            .is_none()
        );
    }
}
