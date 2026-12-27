//! Persisted UI preferences: storage keys, endpoint history, quick commands,
//! language mapping and AI settings snapshots.

use fadb_domain::{AdbEndpoint, AiSettings};

use crate::{
    i18n::Language,
    quick_commands::{QuickCommand, QuickCommandStore},
};

pub(super) const RECENT_ENDPOINTS_STORAGE_KEY: &str = "fadb.recent_adb_endpoints";
pub(super) const AI_SETTINGS_STORAGE_KEY: &str = "fadb.ai_settings";
pub(super) const QUICK_COMMANDS_STORAGE_KEY: &str = "fadb.shell_quick_commands";
/// Storage key for the screenshot output directory (empty = default).
pub(super) const SCREENSHOT_DIRECTORY_STORAGE_KEY: &str = "fadb.screenshot_directory";
/// Storage key for the screenshots panel's capture-on-open toggle (default on).
pub(super) const SCREENSHOT_AUTO_CAPTURE_STORAGE_KEY: &str = "fadb.screenshot_auto_capture";
/// Storage key for the continuous-capture shot count (1..=1000).
pub(super) const SCREENSHOT_CONTINUOUS_COUNT_STORAGE_KEY: &str = "fadb.screenshot_continuous_count";
/// Storage key for the continuous-capture interval in seconds (1..=3600).
pub(super) const SCREENSHOT_CONTINUOUS_INTERVAL_STORAGE_KEY: &str =
    "fadb.screenshot_continuous_interval_seconds";
/// Storage key for the light/dark theme choice ("dark" or "light").
pub(super) const THEME_STORAGE_KEY: &str = "fadb.theme";
/// Storage key for the interface language choice ("zh" or "en").
pub(super) const LANGUAGE_STORAGE_KEY: &str = "fadb.language";
pub(super) const MAX_RECENT_ENDPOINTS: usize = 8;
/// Storage key remembering whether the navigation rail is collapsed.
pub(super) const NAVIGATION_COLLAPSED_STORAGE_KEY: &str = "fadb.navigation_collapsed";
/// Storage key for the terminal's connect-on-open toggle (default on).
pub(super) const TERMINAL_AUTO_CONNECT_STORAGE_KEY: &str = "fadb.terminal_auto_connect";
/// Storage key for the files panel's size column unit (default MB).
pub(super) const FILE_SIZE_UNIT_STORAGE_KEY: &str = "fadb.file_size_unit";

/// One remembered network endpoint.
///
/// Only [`Self::pinned`] entries are written to storage: a device used for
/// long-term debugging can be kept, while DHCP addresses that change every
/// day stay session-only and are gone after the app exits. The flattened
/// shape also reads the old format (a bare endpoint object), which
/// deserializes as unpinned and is therefore dropped on the next save.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) struct RememberedEndpoint {
    #[serde(flatten)]
    pub(super) endpoint: AdbEndpoint,
    #[serde(default)]
    pub(super) pinned: bool,
}

pub(super) fn load_quick_commands(storage: Option<&dyn eframe::Storage>) -> QuickCommandStore {
    let Some(serialized) =
        storage.and_then(|storage| storage.get_string(QUICK_COMMANDS_STORAGE_KEY))
    else {
        return QuickCommandStore::default();
    };
    // A stored (possibly emptied) list always wins over the seed defaults;
    // only unreadable data falls back to them.
    match serde_json::from_str::<Vec<QuickCommand>>(&serialized) {
        Ok(commands) => QuickCommandStore {
            commands,
            ..QuickCommandStore::default()
        },
        Err(error) => {
            tracing::warn!(%error, "stored quick commands were unreadable; using defaults");
            QuickCommandStore::default()
        }
    }
}

/// Persisted representation of the interface language choice.
pub(super) const fn language_storage_code(language: Language) -> &'static str {
    match language {
        Language::Chinese => "zh",
        Language::English => "en",
    }
}

/// Parses a stored language code; unknown values fall back to Chinese.
pub(super) fn language_from_storage(stored: &str) -> Language {
    if stored == "en" {
        Language::English
    } else {
        Language::Chinese
    }
}

pub(super) fn load_recent_endpoints(
    storage: Option<&dyn eframe::Storage>,
) -> Vec<RememberedEndpoint> {
    let Some(serialized) =
        storage.and_then(|storage| storage.get_string(RECENT_ENDPOINTS_STORAGE_KEY))
    else {
        return Vec::new();
    };
    // The serde default reads the legacy bare-endpoint array too; those
    // entries arrive unpinned and are filtered out, so an old build's
    // history does not turn into permanent state.
    serde_json::from_str::<Vec<RememberedEndpoint>>(&serialized)
        .unwrap_or_default()
        .into_iter()
        .filter(|known| known.pinned)
        .filter_map(|known| {
            AdbEndpoint::new(known.endpoint.host(), known.endpoint.port())
                .ok()
                .map(|endpoint| RememberedEndpoint {
                    endpoint,
                    pinned: true,
                })
        })
        .take(MAX_RECENT_ENDPOINTS)
        .collect()
}

/// Records a successful endpoint, keeping any pin the user set on it before.
pub(super) fn remember_endpoint(recent: &mut Vec<RememberedEndpoint>, endpoint: AdbEndpoint) {
    let pinned = recent
        .iter()
        .find(|known| known.endpoint == endpoint)
        .is_some_and(|known| known.pinned);
    recent.retain(|known| known.endpoint != endpoint);
    recent.insert(0, RememberedEndpoint { endpoint, pinned });
    trim_recent_endpoints(recent);
}

/// Caps the list at [`MAX_RECENT_ENDPOINTS`] without letting throwaway DHCP
/// endpoints push out devices the user explicitly kept.
pub(super) fn trim_recent_endpoints(recent: &mut Vec<RememberedEndpoint>) {
    while recent.len() > MAX_RECENT_ENDPOINTS {
        if let Some(index) = recent.iter().rposition(|known| !known.pinned) {
            recent.remove(index);
        } else {
            recent.pop();
        }
    }
}

pub(super) fn load_ai_settings(storage: Option<&dyn eframe::Storage>) -> Option<AiSettings> {
    let serialized = storage.and_then(|storage| storage.get_string(AI_SETTINGS_STORAGE_KEY))?;
    let settings = serde_json::from_str::<AiSettings>(&serialized).ok()?;
    settings.is_usable().then_some(settings)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn loading_storage_keeps_only_pinned_endpoints() {
        let mut storage = MemoryStorage::default();
        eframe::Storage::set_string(
            &mut storage,
            RECENT_ENDPOINTS_STORAGE_KEY,
            r#"[{"host":"10.0.0.1","port":5555,"pinned":true},
                {"host":"10.0.0.2","port":5555,"pinned":false},
                {"host":"10.0.0.3","port":5555}]"#
                .to_owned(),
        );
        let loaded = load_recent_endpoints(Some(&storage));
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].endpoint.host(), "10.0.0.1");
        assert!(loaded[0].pinned);
    }

    #[test]
    fn language_storage_round_trips_and_falls_back_to_chinese() {
        assert_eq!(language_storage_code(Language::Chinese), "zh");
        assert_eq!(language_storage_code(Language::English), "en");
        assert_eq!(language_from_storage("zh"), Language::Chinese);
        assert_eq!(language_from_storage("en"), Language::English);
        assert_eq!(language_from_storage("fr"), Language::Chinese);
        assert_eq!(language_from_storage(""), Language::Chinese);
    }

    #[test]
    fn legacy_endpoint_history_parses_as_unpinned() {
        // 0.8.18 stored a bare endpoint array; those entries must read as
        // unpinned so they expire at the end of the session instead of
        // becoming permanent history.
        let legacy = r#"[{"host":"192.168.1.20","port":5555}]"#;
        let parsed: Vec<RememberedEndpoint> =
            serde_json::from_str(legacy).expect("legacy shape parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].endpoint.host(), "192.168.1.20");
        assert_eq!(parsed[0].endpoint.port(), 5555);
        assert!(!parsed[0].pinned);
    }

    #[test]
    fn pinned_endpoints_round_trip_through_storage_json() {
        let kept = vec![RememberedEndpoint {
            endpoint: endpoint("10.0.0.2"),
            pinned: true,
        }];
        let serialized = serde_json::to_string(&kept).expect("serializes");
        assert!(serialized.contains("\"pinned\":true"));
        let parsed: Vec<RememberedEndpoint> =
            serde_json::from_str(&serialized).expect("round-trips");
        assert_eq!(parsed, kept);
    }

    #[test]
    fn reconnecting_keeps_the_endpoint_pin_and_moves_it_to_the_front() {
        let pinned = endpoint("10.0.0.10");
        let other = endpoint("10.0.0.11");
        let mut recent = vec![
            RememberedEndpoint {
                endpoint: other,
                pinned: false,
            },
            RememberedEndpoint {
                endpoint: pinned.clone(),
                pinned: true,
            },
        ];
        remember_endpoint(&mut recent, pinned.clone());
        assert_eq!(recent[0].endpoint, pinned);
        assert!(recent[0].pinned, "reconnect must not clear the pin");
        assert_eq!(recent.len(), 2);
    }

    #[test]
    fn trim_evicts_unpinned_endpoints_before_pinned_ones() {
        let pinned_host = format!("10.0.0.{}", MAX_RECENT_ENDPOINTS - 1);
        let mut recent: Vec<RememberedEndpoint> = (0..MAX_RECENT_ENDPOINTS)
            .map(|index| RememberedEndpoint {
                endpoint: endpoint(&format!("10.0.0.{index}")),
                pinned: index + 1 == MAX_RECENT_ENDPOINTS,
            })
            .collect();
        remember_endpoint(&mut recent, endpoint("10.0.1.1"));
        remember_endpoint(&mut recent, endpoint("10.0.1.2"));
        assert_eq!(recent.len(), MAX_RECENT_ENDPOINTS);
        assert!(
            recent
                .iter()
                .any(|known| known.pinned && known.endpoint.host() == pinned_host),
            "the pinned endpoint survives a burst of DHCP addresses"
        );
    }

    fn endpoint(host: &str) -> AdbEndpoint {
        AdbEndpoint::new(host, 5555).expect("valid endpoint")
    }

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn flush(&mut self) {}
    }
}
