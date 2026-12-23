//! Native notifications and tray labels share the webview's translation catalogue.
use reelsignal_core::{engine::Snapshot, storage::UiLanguage};
use std::{collections::HashMap, sync::OnceLock};

const CATALOGUE: &str = include_str!("../ui/i18n.js");
static ENTRIES: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();

fn entries() -> &'static HashMap<String, Vec<String>> {
    ENTRIES.get_or_init(|| {
        // The object is intentionally JSON-compatible so native and webview
        // translations cannot drift or require separate translation files.
        CATALOGUE
            .split_once("const entries = ")
            .and_then(|(_, rest)| rest.split_once(";\n"))
            .and_then(|(json, _)| serde_json::from_str(json).ok())
            .unwrap_or_default()
    })
}

fn language(snapshot: &Snapshot) -> Option<usize> {
    match snapshot.settings.ui_language {
        UiLanguage::Es => Some(0),
        UiLanguage::Fr => Some(1),
        UiLanguage::Vi => Some(2),
        UiLanguage::En => None,
        UiLanguage::System => match snapshot
            .system_locale
            .split(['-', '_'])
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("es") => Some(0),
            Some("fr") => Some(1),
            Some("vi") => Some(2),
            _ => None,
        },
    }
}

pub fn text(snapshot: &Snapshot, key: &str) -> String {
    language(snapshot)
        .and_then(|index| entries().get(key)?.get(index))
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_catalogue_shares_every_locale_and_translates_notifications() {
        assert!(!entries().is_empty());
        assert!(
            entries()
                .values()
                .all(|translations| translations.len() == 3
                    && translations.iter().all(|text| !text.is_empty()))
        );
        let mut snapshot = Snapshot {
            system_locale: "vi-VN".into(),
            ..Default::default()
        };
        assert_eq!(
            text(&snapshot, "ReelSignal update available"),
            "Có bản cập nhật ReelSignal"
        );
        snapshot.settings.ui_language = UiLanguage::Fr;
        assert_eq!(
            text(&snapshot, "ReelSignal update available"),
            "Mise à jour de ReelSignal disponible"
        );
        snapshot.settings.ui_language = UiLanguage::Es;
        assert_eq!(
            text(&snapshot, "Version {version} is available.").replace("{version}", "1.2.3"),
            "La versión 1.2.3 está disponible."
        );
    }
}
