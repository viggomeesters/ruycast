//! Settings share the configuration writer and its keyboard staging transaction.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::hotkey_conflict::{self, Conflict};
use rustcast_core::hotkey_owner::Owner;
/// The frozen SettingsTheme colors, shared by native management surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub background: [f64; 3],
    pub ink: [f64; 3],
    pub muted: [f64; 3],
    pub accent: [f64; 3],
}
impl Palette {
    pub fn new(dark: bool, graphite: bool) -> Self {
        Self {
            background: if graphite {
                [0.15; 3]
            } else if dark {
                [0.10, 0.12, 0.17]
            } else {
                [0.98, 0.97, 0.94]
            },
            ink: if dark {
                [0.96, 0.95, 0.91]
            } else {
                [0.18, 0.20, 0.25]
            },
            muted: if dark {
                [0.68, 0.71, 0.77]
            } else {
                [0.42, 0.44, 0.48]
            },
            accent: if dark {
                [1., 0.66, 0.35]
            } else {
                [0.64, 0.30, 0.08]
            },
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipboardStatus {
    pub count: usize,
    pub paused: bool,
    pub pause_error: Option<String>,
    pub cleanup_error: Option<String>,
    pub warning: Option<String>,
    pub recovery: Option<String>,
}
impl ClipboardStatus {
    pub fn error(&self) -> Option<&str> {
        self.pause_error
            .as_deref()
            .or(self.cleanup_error.as_deref())
            .or(self.warning.as_deref())
            .or(self.recovery.as_deref())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub navigation_revision: u64,
    pub tab: String,
    pub revision: u64,
    pub epoch: u64,
    pub dismissal: u64,
    pub configuration: Value,
    pub directory: String,
    pub path: String,
    pub busy: bool,
    pub message: String,
    /// The hotkey that was refused, while `message` is about that and it can
    /// be taken over.
    pub offer: Option<Offer>,
    pub clipboard: Option<ClipboardStatus>,
    /// Who pauses the shortcuts, while secure input does; only in General.
    pub paused: Option<String>,
    /// Days that the command log keeps failures.
    pub failure_days: i64,
    /// Chosen fallbacks in order, and what could be added; only in General.
    pub fallbacks: (Vec<crate::fallback::Choice>, Vec<crate::fallback::Choice>),
    /// Only while the guide of a first start is open.
    pub guide: Option<crate::first_run::Guide>,
}
impl Surface {
    /// The folder whose scripts are commands, and the one without a setting.
    pub fn script_folders(&self) -> [std::path::PathBuf; 2] {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        [self.configuration["scriptFolder"].as_str(), None]
            .map(|setting| rustcast_core::script_folder::named(setting, std::path::Path::new(&self.path), &home))
    }
}
/// A hotkey of Ruycast itself that a command has now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// The setting that gets it.
    pub key: String,
    pub conflict: Conflict,
}
#[derive(Clone, Debug)]
pub enum Operation {
    ClipboardPause(bool),
    FailureDays(i64),
    Set { key: String, value: Value },
    /// The user takes over the hotkey that was offered.
    Take(Offer),
    Reload,
    Directory(String),
    Feedback(String),
    /// Another step of the guide, or only a new look at what it shows.
    Guide(Option<usize>),
}
/// A new hotkey for the launcher or the clipboard history. Gives the conflict
/// back when a command has it, unless the user `accepted` exactly that one.
pub fn set_hotkey(store: &mut crate::profile::ConfigStore, key: &str, value: &str, accepted: Option<&Conflict>) -> Result<Result<Option<String>, Conflict>, String> {
    let own = match key {
        "launcherHotkey" => Owner::Launcher,
        "clipboardHotkey" => Owner::Clipboard,
        _ => return Err("Invalid setting.".into()),
    };
    store.reload_limited(Some(32_000_000))?;
    let mut document: Value = serde_json::from_slice(store.snapshot()).map_err(|_| "Configuration could not be read.")?;
    document[key] = value.into();
    if let Err(conflict) = hotkey_conflict::settle(&mut document, &own, accepted, &store.current().commands) {
        return Ok(Err(conflict));
    }
    store.save(&document).map(|receipt| Ok(receipt.warning)).map_err(|error| hotkey_conflict::refused(error, Some(value)))
}
/// Only these fields are writable from General. Preserve unknown fields and
/// commands from the latest accepted snapshot rather than serializing Config.
pub fn update(
    store: &mut crate::profile::ConfigStore,
    key: &str,
    value: Value,
) -> Result<Option<String>, String> {
    match key {
        "hyperKeyEnabled" | "separateCommandKeys" | "menuBarVisible" | "snippetExpansionEnabled" | "calculator" | "showSuggestions" | "weeklyErrors" | "weeklyErrorText" | "pausedShortcutsNotice" if value.is_boolean() => {}
        "clipboard" if value.is_object() => {}
        "fallbacks" if value.as_array().is_some_and(|ids| ids.iter().all(Value::is_string)) => {}
        "theme"
            if value
                .as_str()
                .is_some_and(|v| ["system", "light", "dark", "graphite"].contains(&v)) => {}
        // Null goes back to the folder next to the configuration.
        "scriptFolder" if value.is_null() || value.as_str().is_some_and(|folder| folder.starts_with('/')) => {}
        "optionalCommand" if value["target"].is_string() && value["enabled"].is_boolean() => {}
        _ => return Err("Invalid setting.".into()),
    }
    let mut document: Value =
        serde_json::from_slice(store.snapshot()).map_err(|_| "Configuration could not be read.")?;
    if key == "optionalCommand" {
        let target = value["target"].as_str().unwrap_or_default();
        let on = crate::optional_commands::set(&mut document, target, value["enabled"] == true)?;
        if let Some(reason) = on.and_then(|id| hotkey_conflict::blocked(&mut document, &id, &store.current().commands)) {
            return Err(reason);
        }
    } else if value.is_null() {
        document.as_object_mut().ok_or("Configuration could not be read.")?.remove(key);
    } else {
        document[key] = value;
    }
    Ok(store.save(&document).map_err(|error| hotkey_conflict::unsaved(&document, error))?.warning)
}

#[cfg(test)]
mod tests {
    use super::Palette;
    use crate::layout_rules::{contrast, min_contrast};
    #[test]
    fn every_theme_is_readable_on_its_own_background() {
        for (dark, graphite) in [(false, false), (true, false), (true, true)] {
            let palette = Palette::new(dark, graphite);
            assert!(contrast(palette.ink, palette.background) >= 7., "text, dark {dark}, graphite {graphite}");
            for (name, color) in [("muted", palette.muted), ("accent", palette.accent)] {
                assert!(contrast(color, palette.background) >= min_contrast(false), "{name}, dark {dark}, graphite {graphite}");
            }
        }
    }
}
