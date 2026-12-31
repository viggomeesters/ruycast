//! Shared Rustcast domain logic. The Mac host is a native platform adapter.
pub mod builtins;
pub mod first_run;
pub mod calculator;
pub mod favorites;
pub mod hotkey_owner;
pub mod placeholder;
pub mod placeholder_check;
pub mod script;
pub mod script_code;
pub mod script_folder;
pub mod secure_input;
pub mod link;
pub mod trust;
pub mod weekly_errors;
pub mod product_version;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::{CStr, CString},
    os::raw::c_char,
};

/// In the profile while the app runs; every intended end removes it.
pub const RUN_MARKER: &str = "running.json";
pub const LAYOUTS: &[&str] = &builtins::LAYOUTS;
/// Target of a window command that restores its saved `windows`.
pub const ARRANGEMENT: &str = "arrangement";
/// One window of a saved arrangement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArrangedWindow {
    /// Bundle identifier of the window's application.
    pub app: String,
    /// Part of the window title, used to tell windows of one app apart.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Position and size as fractions of the display's usable area.
    pub frame: Frame,
    /// Display number, counted from the main display.
    #[serde(default)]
    pub display: usize,
    /// Lasting identity of that display; `display` is used without it.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "displayID")]
    pub display_id: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub target: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "importedHotkey")]
    pub imported_hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "inputPrompt"
    )]
    pub input_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "applicationID"
    )]
    pub application_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "snippetOutput"
    )]
    pub snippet_output: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<ArrangedWindow>,
    /// Ask on screen before this script runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<bool>,
    /// Files in the script folder that this command runs. Their exact bytes
    /// need approval. The app fills this in; it is never in config.json.
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "boundFiles")]
    pub bound_files: Vec<script_folder::Bound>,
    /// Present on commands from the script folder; never in config.json.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "folderScript")]
    pub folder_script: Option<Box<script_folder::FolderScript>>,
    /// Password arguments of one run, for the standard input of the script;
    /// never in config.json.
    #[serde(default, skip_serializing_if = "Secrets::is_empty", rename = "secretInput")]
    pub secrets: Secrets,
}
/// Lines that must not end up in a message, a log or a process list.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secrets(pub Vec<String>);
impl Secrets {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secrets({} hidden)", self.0.len())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipboardSettings {
    pub enabled: bool,
    pub limit: usize,
    pub max_text_bytes: usize,
    pub retention_days: u32,
    pub excluded_apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_asset_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_asset_bytes: Option<usize>,
    /// Reads the text in copied images on this Mac; on unless set to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognize_text: Option<bool>,
    /// ⌘C pressed twice adds to the copy before it; off unless set to true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_copies: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutoQuitSettings {
    #[serde(default, skip_serializing_if = "auto_quit_risk_is_false")]
    pub allow_unverified_activity: bool,
    #[serde(default)]
    pub enabled: bool,
    pub minutes: u32,
}
fn auto_quit_risk_is_false(value: &bool) -> bool { !*value }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub launcher_hotkey: String,
    pub clipboard_hotkey: String,
    pub clipboard: ClipboardSettings,
    #[serde(default)]
    pub snippet_expansion_enabled: bool,
    #[serde(default)]
    pub hyper_key_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separate_command_keys: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_bar_visible: Option<bool>,
    /// Bundle identifier -> preference, independent of launcher command IDs.
    /// Missing entries are disabled. This configuration alone never quits apps.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auto_quit: BTreeMap<String, AutoQuitSettings>,
    /// Answers to sums, units, dates and time zones; on unless set to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calculator: Option<bool>,
    /// Command IDs offered with the typed text when nothing matches it well.
    /// Absent means the default web search, an empty list turns it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallbacks: Option<Vec<String>>,
    /// Pinned command IDs, shown in this order while nothing is typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorites: Option<Vec<String>>,
    /// False opens the launcher as a search field only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_suggestions: Option<bool>,
    /// Folder whose scripts appear as commands; `scripts` next to config.json
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_folder: Option<String>,
    /// A notice once a week when commands failed; on unless set to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_errors: Option<bool>,
    /// That notice also has the last error, which can contain paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_error_text: Option<bool>,
    /// A notice when another app keeps shortcuts paused; on unless set to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_shortcuts_notice: Option<bool>,
    pub commands: Vec<Command>,
}
/// Every setting that `config set` takes, by its name in config.json. A test
/// compares this list with the fields of [`Config`].
pub const SETTINGS: &[&str] = &[
    "version",
    "launcherHotkey",
    "clipboardHotkey",
    "clipboard",
    "clipboard.enabled",
    "clipboard.limit",
    "clipboard.maxTextBytes",
    "clipboard.retentionDays",
    "clipboard.excludedApps",
    "clipboard.maxAssetBytes",
    "clipboard.maxTotalAssetBytes",
    "clipboard.recognizeText",
    "clipboard.joinCopies",
    "snippetExpansionEnabled",
    "hyperKeyEnabled",
    "separateCommandKeys",
    "theme",
    "menuBarVisible",
    "autoQuit",
    "calculator",
    "fallbacks",
    "favorites",
    "showSuggestions",
    "scriptFolder",
    "weeklyErrors",
    "weeklyErrorText",
    "pausedShortcutsNotice",
    "commands",
];
/// Names a setting that does not exist, before the reader of the types does,
/// which would list all of them.
fn known_settings(value: &Value) -> Result<(), String> {
    let names = |part: &Value, prefix: &str| -> Vec<String> { part.as_object().into_iter().flatten().map(|(name, _)| format!("{prefix}{name}")).collect() };
    let unknown = names(value, "").into_iter().chain(names(&value["clipboard"], "clipboard.")).find(|name| !SETTINGS.contains(&name.as_str()));
    let Some(name) = unknown else { return Ok(()) };
    let hint = closest(&name, SETTINGS.iter().copied()).map_or_else(String::new, |known| format!(" Did you mean {known}?"));
    Err(format!("Unknown setting: {name}.{hint}"))
}
/// The nearest name, when it is near enough to be a typing mistake.
pub fn closest<'a>(word: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let word = word.to_lowercase();
    let letters = word.chars().count();
    names
        .filter_map(|name| {
            let distance = distance(&word, name);
            let near = distance <= (letters / 3).max(1) && distance < letters;
            let start = letters >= 2 && name.trim_start_matches('-').starts_with(word.trim_start_matches('-'));
            (near || start).then_some((distance, name))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}
/// Edits between two words, counting two swapped neighbours as one.
fn distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.chars().collect::<Vec<_>>(), b.chars().collect::<Vec<_>>());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let change = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = change.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// A title without invisible direction and format marks. Some apps put a
/// LEFT-TO-RIGHT MARK in their display name ("\u{200e}WhatsApp"); it is
/// invisible but breaks search, sorting and duplicate checks. Joiners stay
/// inside a word (emoji sequences, some scripts) and only go at the edges.
pub fn clean_title(title: &str) -> String {
    let dropped = |c: char| {
        matches!(c,
            '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
    };
    let edge = |c: char| c.is_whitespace() || matches!(c, '\u{200C}' | '\u{200D}');
    let kept: String = title.chars().filter(|c| !dropped(*c)).collect();
    kept.trim_matches(edge).to_owned()
}
pub fn default_config() -> Value {
    serde_json::from_str(include_str!("../../config/default.json")).expect("shipped default config")
}
pub fn shortcut(s: &str) -> Result<String, String> {
    let lower = s.to_lowercase();
    if lower == "fn" {
        return Ok(lower);
    }
    if let Some(key) = lower.strip_prefix("double:") {
        if ["ctrl", "alt", "cmd", "shift", "left-ctrl", "right-ctrl", "left-alt",
            "right-alt", "left-cmd", "right-cmd", "left-shift", "right-shift", "fn"].contains(&key)
            || (!key.contains(['+', ':'])
                && !["left-control", "left-option", "backspace"].contains(&key)
                && shortcut(&format!("ctrl+{key}")).is_ok())
        {
            return Ok(lower);
        }
        return Err("Choose a single supported key after double:.".into());
    }
    let mut parts = lower.split('+').collect::<Vec<_>>();
    let key = parts.pop().unwrap_or("");
    let known_key = key.len() == 1
        && (key.as_bytes()[0].is_ascii_alphanumeric() || "[],./-=\\';`".contains(key))
        || [
            "space",
            "tab",
            "return",
            "left",
            "right",
            "up",
            "down",
            "left-control",
            "left-option",
            "delete",
            "backspace",
            "escape",
            "f1",
            "f2",
            "f3",
            "f4",
            "f5",
            "f6",
            "f7",
            "f8",
            "f9",
            "f10",
            "f11",
            "f12",
        ]
        .contains(&key);
    let mut mods = HashSet::new();
    if !known_key
        || parts.is_empty()
        || parts.iter().any(|m| {
            !["ctrl", "alt", "right-alt", "shift", "cmd", "left-cmd", "right-cmd", "fn"].contains(m)
                || !mods.insert(*m)
        })
    {
        return Err(format!("Invalid hotkey: {s}. Use e.g. ctrl+alt+space."));
    }
    if ["cmd", "left-cmd", "right-cmd"]
        .iter()
        .filter(|m| mods.contains(**m))
        .count()
        > 1
    {
        return Err("Choose cmd, left-cmd or right-cmd, not a combination.".into());
    }
    if mods.contains("alt") && mods.contains("right-alt") {
        return Err("Choose alt or right-alt, not both.".into());
    }
    if (key == "left-control" && parts != ["ctrl"])
        || (key == "left-option" && parts != ["alt"])
    {
        return Err("Use Ctrl+Left-Control or Alt+Left-Option for a single modifier tap.".into());
    }
    if mods.contains("fn") && key.strip_prefix('f').is_some_and(|number| number.parse::<u8>().is_ok()) {
        return Err("Use Fn with an ordinary key. macOS does not consistently distinguish Fn with an F-key.".into());
    }
    parts.sort();
    Ok(format!("{}+{key}", parts.join("+")))
}
pub fn validate(value: &Value) -> Result<Config, String> {
    known_settings(value)?;
    let c: Config = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    if c.version != 1 {
        return Err("Unsupported config version; expected 1.".into());
    }
    let mut auto_quit_apps = HashSet::new();
    for (application, preference) in &c.auto_quit {
        if application.split('.').any(|part| part.is_empty())
            || !application
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
            || !auto_quit_apps.insert(application.to_ascii_lowercase())
        {
            return Err("Auto Quit requires unique application bundle identifiers (letters, digits, hyphens and periods).".into());
        }
        if preference.minutes == 0 {
            return Err("Auto Quit minutes must be a positive whole number.".into());
        }
    }
    if !(1..=1000).contains(&c.clipboard.limit)
        || !(1..=1_000_000).contains(&c.clipboard.max_text_bytes)
        || !(1..=365).contains(&c.clipboard.retention_days)
    {
        return Err(
            "Clipboard bounds: limit 1–1000, maxTextBytes 1–1000000, retentionDays 1–365.".into(),
        );
    }
    if c.clipboard
        .max_asset_bytes
        .is_some_and(|n| n == 0 || n > 100_000_000)
        || c.clipboard
            .max_total_asset_bytes
            .is_some_and(|n| n == 0 || n > 1_000_000_000)
    {
        return Err("Clipboard image limits must be positive, maxAssetBytes <=100MB and maxTotalAssetBytes <=1GB.".into());
    }
    if c.theme
        .as_ref()
        .is_some_and(|theme| !["system", "light", "dark", "graphite"].contains(&theme.as_str()))
    {
        return Err("Theme must be system, light, dark or graphite.".into());
    }
    // An ID without a command is allowed: removing a command must stay possible.
    if let Some(ids) = &c.favorites {
        favorites::validate(ids)?;
    }
    if let Some(ids) = &c.fallbacks {
        let mut seen = HashSet::new();
        if ids.len() > 10 || ids.iter().any(|id| id.trim().is_empty() || !seen.insert(id.to_lowercase())) {
            return Err("Fallbacks must be at most 10 different command IDs.".into());
        }
    }
    if c.script_folder.as_ref().is_some_and(|folder| script_folder::expand(folder, std::path::Path::new("/")).is_none()) {
        return Err("The script folder must be an absolute path or start with ~/, without '..'.".into());
    }
    let mut keys = HashSet::new();
    let mut names = HashSet::new();
    let mut keywords = HashSet::new();
    for k in [&c.launcher_hotkey, &c.clipboard_hotkey] {
        if !keys.insert(shortcut(k)?) {
            return Err(duplicate_hotkey(&c, k));
        }
    }
    for cmd in &c.commands {
        if cmd.title.trim().is_empty() || cmd.target.is_empty() {
            return Err("Commands need id, title and target.".into());
        }
        for n in std::iter::once(&cmd.id).chain(cmd.aliases.iter()) {
            if n.trim().is_empty() || n.trim() != n || !names.insert(n.to_lowercase()) {
                return Err(format!("Empty or duplicate command id/alias: {n}"));
            }
        }
        if let Some(output) = &cmd.snippet_output {
            if cmd.kind != "snippet" || !["plain", "teams", "html"].contains(&output.as_str()) {
                return Err("Snippet output must be plain, teams or html on a snippet.".into());
            }
        }
        if let Some(keyword) = &cmd.keyword {
            if cmd.kind != "snippet" || !keywords.insert(keyword.clone()) {
                return Err("Duplicate or non-snippet keyword.".into());
            }
        }
        if let Some(k) = &cmd.hotkey {
            let canonical = shortcut(k)?;
            if cmd.enabled != Some(false) && !keys.insert(canonical) {
                return Err(duplicate_hotkey(&c, k));
            }
        }
        if let Some(k) = &cmd.imported_hotkey {
            shortcut(k)?;
        }
        if cmd.folder_script.is_some() || !cmd.bound_files.is_empty() || !cmd.secrets.is_empty() {
            return Err("folderScript and boundFiles belong to the script folder and cannot be configured.".into());
        }
        if cmd.confirm.is_some() && (cmd.kind != "script" || cmd.id.starts_with("apple-shortcut.")) {
            return Err(format!("confirm works on scripts only, not on {}.", cmd.id));
        }
        if !cmd.windows.is_empty() && (cmd.kind != "window" || cmd.target != ARRANGEMENT) {
            return Err("Only a window arrangement can hold saved windows.".into());
        }
        match cmd.kind.as_str() {
            "app" => {}
            "snippet" => {
                if let Some(keyword) = &cmd.keyword {
                    if keyword.is_empty()
                        || keyword.chars().any(char::is_whitespace)
                        || keyword.chars().count() > 64
                    {
                        return Err(
                            "Snippet keywords must be 1–64 characters without spaces.".into()
                        );
                    }
                }
            }
            "url" => {
                let scheme = cmd.target.split(':').next().unwrap_or("").to_lowercase();
                if !scheme
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphabetic())
                    .unwrap_or(false)
                    || !scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                    || ["javascript", "data"].contains(&scheme.as_str())
                    || !cmd.target.contains(':')
                {
                    return Err(format!("Unsupported URL in {}", cmd.id));
                }
            }
            "path" => {
                if !cmd.target.starts_with('/') && !cmd.target.starts_with("~/") {
                    return Err("Paths must be absolute or start with ~/".into());
                }
            }
            "script" => {
                if (!cmd.target.starts_with('/') && !cmd.target.starts_with("~/"))
                    || !(0.1..=300.).contains(&cmd.timeout.unwrap_or(30.))
                {
                    return Err(
                        "Script needs an absolute executable path and timeout 0.1–300 seconds."
                            .into(),
                    );
                }
            }
            "window" if cmd.target == ARRANGEMENT => {
                let unit = |v: f64| (-1. ..=2.).contains(&v);
                let valid = |w: &ArrangedWindow| {
                    let f = w.frame;
                    !w.app.trim().is_empty() && unit(f.x) && unit(f.y)
                        && f.width > 0. && f.height > 0. && unit(f.width) && unit(f.height)
                };
                if cmd.windows.is_empty() || cmd.windows.len() > 50 || !cmd.windows.iter().all(valid) {
                    return Err(format!("{} needs 1–50 saved windows with an app and a relative frame.", cmd.title));
                }
            }
            "window" => {
                if !LAYOUTS.contains(&cmd.target.as_str()) {
                    return Err(format!("Unknown window layout: {}", cmd.target));
                }
            }
            "builtin" => {
                if builtins::get(&cmd.target).is_none() {
                    return Err(format!("Unknown built-in: {}", cmd.target));
                }
            }
            _ => return Err(format!("Unknown command kind: {}", cmd.kind)),
        }
    }
    for (single, doubles) in hotkey_owner::TAPS {
        if keys.contains(single) && doubles.iter().any(|key| keys.contains(*key)) {
            let both = hotkey_owner::twice(&c, &[single, doubles[0], doubles[1]]);
            return Err(format!("Choose a single or double tap for {single}. Both are {both}"));
        }
    }
    Ok(c)
}
fn duplicate_hotkey(config: &Config, key: &str) -> String {
    let canonical = shortcut(key).unwrap_or_default();
    format!("Duplicate hotkey: {key} is {}", hotkey_owner::twice(config, &[&canonical]))
}
/// Immutable normalized catalog. Rebuilt only when commands change.
pub struct SearchIndex {
    entries: Vec<SearchEntry>,
}
struct SearchEntry {
    id: String,
    title: String,
    aliases: Vec<String>,
    haystack: String,
    words: Vec<String>,
    initials: String,
    title_order: usize,
}
impl SearchIndex {
    pub fn new(commands: &[Command]) -> Self {
        // Resolve stable title/catalog order once at the immutable catalog boundary.
        let mut result = Self {
            entries: commands
                .iter()
                .map(|c| (c, clean_title(&c.title)))
                .map(|(c, clean)| SearchEntry {
                    title_order: 0,
                    words: clean
                        .to_lowercase()
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|w| !w.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    initials: clean
                        .to_lowercase()
                        .split(|c: char| !c.is_alphanumeric())
                        .filter_map(|w| w.chars().next())
                        .collect(),
                    id: c.id.to_lowercase(),
                    title: clean.to_lowercase(),
                    aliases: c
                        .aliases
                        .iter()
                        .chain(c.keyword.iter())
                        .map(|a| clean_title(a).to_lowercase())
                        .collect(),
                    haystack: format!(
                        "{} {} {} {} {}",
                        clean,
                        c.id,
                        if c.kind == "snippet" { "" } else { &c.target },
                        c.aliases.join(" "),
                        c.keyword.as_deref().unwrap_or("")
                    )
                    .to_lowercase(),
                })
                .collect(),
        };
        let mut order = (0..result.entries.len()).collect::<Vec<_>>();
        order.sort_by(|a, b| result.entries[*a].title.cmp(&result.entries[*b].title));
        for (rank, index) in order.into_iter().enumerate() {
            result.entries[index].title_order = rank;
        }
        result
    }
    pub fn search(&self, query: &str) -> Vec<usize> {
        self.search_ranked(query, &[])
    }
    /// Typed in-process entry for the Rust host. The C ABI remains available
    /// for the migration reference; invalid snapshots never reach the scorer.
    pub fn search_with_recency(&self, query: &str, recency: &[f64]) -> Result<Vec<usize>, String> {
        self.search_with_recency_limit(query, recency, 0)
    }
    /// A zero limit returns all matches; nonzero limits preserve the exact prefix.
    pub fn search_with_recency_limit(&self, query: &str, recency: &[f64], limit: usize) -> Result<Vec<usize>, String> {
        if !recency.is_empty()
            && (recency.len() != self.entries.len()
                || recency.iter().any(|v| !v.is_finite() || *v < 0.0))
        {
            return Err("Invalid catalog recency snapshot".into());
        }
        Ok(self.search_ranked_limited(query, recency, &[], limit))
    }
    /// Ranked search in which choices learned for this query rise. Learned
    /// entries never add a result, and an exact ID or alias stays first.
    pub fn search_learned(&self, query: &str, recency: &[f64], learned: &[Learned], limit: usize) -> Vec<usize> {
        self.search_ranked_limited(query, recency, learned, limit)
    }
    /// Whether an entry matches by title, word start or the start of an alias,
    /// and not only by loose letters or by text inside its target.
    pub fn matches_well(&self, query: &str, index: usize) -> bool {
        let q = normalized(query);
        self.entries.get(index).is_some_and(|e| e.tier(&q, &q.split_whitespace().collect::<Vec<_>>()).is_some_and(|tier| tier <= WORD_START)
            || e.aliases.iter().any(|alias| alias.starts_with(&q)))
    }
    /// Whether the query is an entry's exact ID, alias or title.
    pub fn is_exact(&self, query: &str, index: usize) -> bool {
        let q = normalized(query);
        self.entries.get(index).is_some_and(|e| e.id == q || e.title == q || e.aliases.contains(&q))
    }
    fn search_ranked(&self, query: &str, recency: &[f64]) -> Vec<usize> {
        self.search_ranked_limited(query, recency, &[], 0)
    }
    fn search_ranked_limited(&self, query: &str, recency: &[f64], learned: &[Learned], limit: usize) -> Vec<usize> {
        let q = normalized(query);
        if q.is_empty() {
            let count = if limit == 0 { self.entries.len() } else { limit.min(self.entries.len()) };
            return (0..count).collect();
        }
        let terms = q.split_whitespace().collect::<Vec<_>>();
        let mut found = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((e.tier(&q, &terms)?, i)))
            .collect::<Vec<_>>();
        // Exact/prefix/literal matches keep the full established result list.
        // A weak subsequence must not hide a direct title-word typo.
        if found.iter().all(|(score, _)| *score == 5)
            && (4..=64).contains(&q.chars().take(65).count())
            && q.chars().all(char::is_alphanumeric)
        {
            let had_weak = !found.is_empty();
            found.clear();
            found.extend(self.entries.iter().enumerate().filter_map(|(i, e)| {
                // This length check identifies a complete single-word title
                // without re-scanning long strings or storing more index data.
                let whole = e.words.len() == 1 && e.words[0].len() == e.title.len();
                let score = if whole && one_typo(&q, &e.title) {
                    5
                } else if !whole && e.words.iter().any(|word| one_typo(&q, word)) {
                    6
                } else if had_weak && {
                    let mut title = e.title.chars();
                    q.chars().all(|needle| title.any(|c| c == needle))
                } {
                    7
                } else {
                    return None;
                };
                Some((score, i))
            }));
        }
        // Exact alias, chosen repeatedly for exactly this query, exact title,
        // chosen once for this query, the rest. What was chosen for a shorter
        // version of the query only orders items that match equally well.
        let class = |&(tier, index): &(i32, usize)| {
            let known = learned.iter().find(|l| l.index == index);
            match (tier, known) {
                (0, _) => (0, 0.),
                (_, Some(l)) if l.exact && l.weight >= SETTLED => (1, l.weight),
                (1, _) => (2, 0.),
                (_, Some(l)) if l.exact => (3, l.weight),
                (_, known) => (4, known.map_or(0., |l| l.weight)),
            }
        };
        let choice = |a: &(i32, usize), b: &(i32, usize)| {
            if learned.is_empty() {
                return std::cmp::Ordering::Equal;
            }
            let (first, second) = (class(a), class(b));
            let tier = if first.0 == 4 { a.0.cmp(&b.0) } else { std::cmp::Ordering::Equal };
            first.0.cmp(&second.0).then(tier).then_with(|| second.1.total_cmp(&first.1))
        };
        let compare = |a: &(i32, usize), b: &(i32, usize)| {
            choice(a, b)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| {
                    recency
                        .get(b.1)
                        .unwrap_or(&0.0)
                        .total_cmp(recency.get(a.1).unwrap_or(&0.0))
                })
                .then_with(|| {
                    self.entries[a.1]
                        .title_order
                        .cmp(&self.entries[b.1].title_order)
                })
        };
        if limit > 0 && found.len() > limit {
            found.select_nth_unstable_by(limit, compare);
            found.truncate(limit);
        }
        if limit == 0 { found.sort_by(compare); } else { found.sort_unstable_by(compare); }
        found.into_iter().map(|(_, i)| i).collect()
    }
}
/// The form in which a query is matched and learned.
pub fn normalized(query: &str) -> String {
    clean_title(query).to_lowercase()
}
/// The weakest tier that still means the title itself was typed.
const WORD_START: i32 = 3;
/// Weight above which a choice passes an exact title: more than one pick.
const SETTLED: f64 = 1.5;
/// An earlier choice for the typed query, or for the start of it.
#[derive(Clone, Copy, Debug)]
pub struct Learned {
    pub index: usize,
    pub weight: f64,
    pub exact: bool,
}
impl SearchEntry {
    /// 0 exact ID or alias, 1 title, 2 title start, 3 word starts or initials,
    /// 4 literal text anywhere, 5 letters in order.
    fn tier(&self, q: &str, terms: &[&str]) -> Option<i32> {
        let e = self;
        let fuzzy = q.chars().nth(1).is_some();
        Some(if e.id == q || e.aliases.iter().any(|a| a == q) {
            0
        } else if e.title == q {
            1
        } else if e.title.starts_with(q) {
            2
        } else if terms
            .iter()
            .all(|w| e.words.iter().any(|word| word.starts_with(w)))
            || (fuzzy && e.initials.starts_with(q))
        {
            WORD_START
        } else if terms.iter().all(|w| e.haystack.contains(w)) {
            4
        } else if fuzzy && {
            let mut title = e.title.chars();
            q.chars()
                .filter(|c| !c.is_whitespace())
                .all(|needle| title.any(|c| c == needle))
        } {
            5
        } else {
            return None;
        })
    }
}
// One substitution, insertion, deletion or adjacent transposition, in Unicode
// scalars. Iterator comparisons avoid a dynamic-programming matrix/allocation.
fn one_typo(a: &str, b: &str) -> bool {
    let mut a = a.chars();
    let mut b = b.chars();
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (None, Some(_)) => return b.next().is_none(),
            (Some(_), None) => return a.next().is_none(),
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => {
                if a.clone().eq(b.clone())
                    || a.clone().eq(std::iter::once(y).chain(b.clone()))
                    || std::iter::once(x).chain(a.clone()).eq(b.clone())
                {
                    return true;
                }
                return a.next() == Some(y) && b.next() == Some(x) && a.eq(b);
            }
        }
    }
}
pub fn search(commands: &[Command], query: &str) -> Vec<Command> {
    SearchIndex::new(commands)
        .search(query)
        .into_iter()
        .map(|i| commands[i].clone())
        .collect()
}
/// Version of the statically linked C ABI in ruycast_core.h.
#[no_mangle]
pub extern "C" fn rustcast_abi_version() -> u32 {
    1
}

/// # Safety
/// `catalog` must be a live NUL-terminated UTF-8 JSON array for this call.
/// The returned immutable index must be freed exactly once with rustcast_index_free.
#[no_mangle]
pub unsafe extern "C" fn rustcast_index_new(catalog: *const c_char) -> *mut SearchIndex {
    std::panic::catch_unwind(|| {
        if catalog.is_null() {
            return std::ptr::null_mut();
        }
        match serde_json::from_slice::<Vec<Command>>(CStr::from_ptr(catalog).to_bytes()) {
            Ok(commands) => Box::into_raw(Box::new(SearchIndex::new(&commands))),
            Err(_) => std::ptr::null_mut(),
        }
    })
    .unwrap_or(std::ptr::null_mut())
}
/// # Safety
/// Index must be live; query is `length` readable UTF-8 bytes. Output is an owned
/// JSON array of indices, released with rustcast_free. Byte length preserves NULs.
#[no_mangle]
pub unsafe extern "C" fn rustcast_index_search(
    index: *const SearchIndex,
    query: *const u8,
    length: usize,
) -> *mut c_char {
    std::panic::catch_unwind(|| {
        if index.is_null() || query.is_null() {
            return std::ptr::null_mut();
        }
        let Ok(q) = std::str::from_utf8(std::slice::from_raw_parts(query, length)) else {
            return std::ptr::null_mut();
        };
        CString::new(json!((*index).search(q)).to_string())
            .unwrap()
            .into_raw()
    })
    .unwrap_or(std::ptr::null_mut())
}
/// # Safety
/// Index must be live; query is `length` readable UTF-8 bytes. Output, when
/// capacity > 0, is writable for `capacity` usize values and does not alias inputs.
/// Writes at most capacity indices, returns written count, or -1 for invalid input.
/// Swift Int and Rust usize have the same native word layout on supported macOS.
#[no_mangle]
pub unsafe extern "C" fn rustcast_index_search_into(
    index: *const SearchIndex,
    query: *const u8,
    length: usize,
    output: *mut usize,
    capacity: usize,
) -> isize {
    rustcast_index_search_ranked_into(index, query, length, std::ptr::null(), 0, output, capacity)
}
/// # Safety
/// Same requirements as rustcast_index_search_into; recency is either omitted
/// (count 0) or a readable finite nonnegative f64 weight per catalog entry.
#[no_mangle]
pub unsafe extern "C" fn rustcast_index_search_ranked_into(
    index: *const SearchIndex,
    query: *const u8,
    length: usize,
    recency: *const f64,
    recency_count: usize,
    output: *mut usize,
    capacity: usize,
) -> isize {
    std::panic::catch_unwind(|| {
        if index.is_null() || query.is_null() || (capacity > 0 && output.is_null()) {
            return -1;
        }
        let Ok(q) = std::str::from_utf8(std::slice::from_raw_parts(query, length)) else {
            return -1;
        };
        let weights = if recency_count == 0 {
            &[][..]
        } else {
            if recency.is_null() || recency_count != (*index).entries.len() {
                return -1;
            }
            let weights = std::slice::from_raw_parts(recency, recency_count);
            if weights.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return -1;
            }
            weights
        };
        let found = (*index).search_ranked(q, weights);
        let count = found.len().min(capacity);
        if count > 0 {
            std::ptr::copy_nonoverlapping(found.as_ptr(), output, count);
        }
        count as isize
    })
    .unwrap_or(-1)
}
/// # Safety
/// Must receive an unfreed pointer from rustcast_index_new, or null.
#[no_mangle]
pub unsafe extern "C" fn rustcast_index_free(index: *mut SearchIndex) {
    if !index.is_null() {
        drop(Box::from_raw(index))
    }
}
/// Older versions ignore fields they do not know, so new ones stay optional and
/// the stored order stays newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub text: String,
    pub date: String,
    pub source: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "contentType"
    )]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "dataFile")]
    pub data_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fileURLs")]
    pub file_urls: Option<Vec<String>>,
    /// Kept beyond the age and number limits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Text found in an image. Empty means that it was read and holds none.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "recognizedText")]
    pub recognized_text: Option<String>,
}
impl Clip {
    /// A pin does not hold an item of an app that the user has excluded since.
    pub fn held(&self, settings: &ClipboardSettings) -> bool {
        self.pinned && !settings.excluded_apps.contains(&self.source)
    }
}
pub fn history(
    items: &[Clip],
    clip: Option<Clip>,
    settings: &ClipboardSettings,
    now: &str,
) -> Result<Vec<Clip>, String> {
    let now = DateTime::parse_from_rfc3339(now)
        .map_err(|e| e.to_string())?
        .timestamp();
    let mut kept = items
        .iter()
        .filter(|c| {
            c.held(settings)
                || c.text.len() <= settings.max_text_bytes
                    && DateTime::parse_from_rfc3339(&c.date)
                        .map(|d| now - d.timestamp() < i64::from(settings.retention_days) * 86400)
                        .unwrap_or(false)
        })
        .cloned()
        .collect::<Vec<_>>();
    if let Some(mut c) = clip {
        if settings.enabled
            && !c.text.trim().is_empty()
            && c.text.len() <= settings.max_text_bytes
            && !settings.excluded_apps.contains(&c.source)
        {
            kept.retain(|x| {
                let again = x.id == c.id
                    || (x.text == c.text
                        && x.content_type == c.content_type
                        && x.data_file == c.data_file
                        && x.file_urls == c.file_urls);
                // Copying a pinned text again keeps its pin.
                c.pinned |= again && x.pinned;
                !again
            });
            kept.insert(0, c)
        }
    }
    let mut room = settings.limit;
    kept.retain(|c| {
        c.held(settings) || {
            let fits = room > 0;
            room = room.saturating_sub(1);
            fits
        }
    });
    Ok(kept)
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
pub fn layout(f: Frame, name: &str) -> Result<Frame, String> {
    let (x, y, w, h) = match name {
        "left-half" => (0., 0., 0.5, 1.),
        "right-half" => (0.5, 0., 0.5, 1.),
        "top-half" => (0., 0., 1., 0.5),
        "bottom-half" => (0., 0.5, 1., 0.5),
        "top-left-quarter" => (0., 0., 0.5, 0.5),
        "top-right-quarter" => (0.5, 0., 0.5, 0.5),
        "bottom-left-quarter" => (0., 0.5, 0.5, 0.5),
        "bottom-right-quarter" => (0.5, 0.5, 0.5, 0.5),
        "first-third" => (0., 0., 1. / 3., 1.),
        "center-third" => (1. / 3., 0., 1. / 3., 1.),
        "last-third" => (2. / 3., 0., 1. / 3., 1.),
        "first-two-thirds" => (0., 0., 2. / 3., 1.),
        "last-two-thirds" => (1. / 3., 0., 2. / 3., 1.),
        "maximize" => (0., 0., 1., 1.),
        "almost-maximize" => (0.05, 0.05, 0.9, 0.9),
        _ => return Err(format!("Unknown layout: {name}")),
    };
    Ok(within(f, Frame { x, y, width: w, height: h }))
}
/// A frame given as fractions of `screen`, in screen coordinates (y points down).
pub fn within(screen: Frame, part: Frame) -> Frame {
    Frame {
        x: screen.x + screen.width * part.x,
        y: screen.y + screen.height * part.y,
        width: screen.width * part.width,
        height: screen.height * part.height,
    }
}
pub fn dispatch(op: &str, v: Value) -> Result<Value, String> {
    match op {
        "defaults" => Ok(default_config()),
        "validate" => serde_json::to_value(validate(&v)?).map_err(|e| e.to_string()),
        "shortcut" => Ok(json!(shortcut(
            v.as_str().ok_or("Expected a hotkey string.")?
        )?)),
        "search" => {
            let items: Vec<Command> =
                serde_json::from_value(v["commands"].clone()).map_err(|e| e.to_string())?;
            Ok(json!(search(&items, v["query"].as_str().unwrap_or(""))))
        }
        "history" => {
            let items = serde_json::from_value::<Vec<Clip>>(v["items"].clone())
                .map_err(|e| e.to_string())?;
            let s = serde_json::from_value::<ClipboardSettings>(v["settings"].clone())
                .map_err(|e| e.to_string())?;
            let clip = serde_json::from_value::<Option<Clip>>(v["clip"].clone())
                .map_err(|e| e.to_string())?;
            Ok(json!(history(
                &items,
                clip,
                &s,
                v["now"].as_str().ok_or("Missing now")?
            )?))
        }
        "layout" => Ok(json!(layout(
            serde_json::from_value(v["frame"].clone()).map_err(|e| e.to_string())?,
            v["name"].as_str().ok_or("Missing layout")?
        )?)),
        _ => Err(format!("Unknown core operation: {op}")),
    }
}
/// Synchronous C ABI. Inputs are borrowed UTF-8 C strings; caller frees the result.
/// # Safety
/// Non-null pointers must be NUL-terminated strings valid for this call.
/// Null arguments return an owned JSON error response.
#[no_mangle]
pub unsafe extern "C" fn rustcast_call(op: *const c_char, payload: *const c_char) -> *mut c_char {
    let response = std::panic::catch_unwind(|| {
        if op.is_null() || payload.is_null() {
            return Err("Null core argument.".into());
        }
        let op = CStr::from_ptr(op).to_str().map_err(|e| e.to_string())?;
        let v = serde_json::from_slice(CStr::from_ptr(payload).to_bytes())
            .map_err(|e| e.to_string())?;
        dispatch(op, v)
    })
    .unwrap_or_else(|_| Err("Rust core panicked.".into()));
    let value = match response {
        Ok(v) => json!({"ok":true,"result":v}),
        Err(e) => json!({"ok":false,"error":e}),
    };
    CString::new(value.to_string())
        .expect("JSON escapes NUL")
        .into_raw()
}
/// # Safety
/// Pointer must be an unfreed result returned by rustcast_call.
#[no_mangle]
pub unsafe extern "C" fn rustcast_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_settings_are_the_fields_of_the_configuration_and_documented() {
        // Written out, so that a new field does not compile without this.
        let config = Config {
            version: 1, launcher_hotkey: "ctrl+alt+space".into(), clipboard_hotkey: "ctrl+alt+v".into(),
            clipboard: ClipboardSettings {
                enabled: true, limit: 1, max_text_bytes: 1, retention_days: 1, excluded_apps: vec![],
                max_asset_bytes: Some(1), max_total_asset_bytes: Some(1), recognize_text: Some(true), join_copies: Some(true),
            },
            snippet_expansion_enabled: true, hyper_key_enabled: true, separate_command_keys: Some(true), theme: Some("dark".into()), menu_bar_visible: Some(true),
            auto_quit: [("own.app".into(), AutoQuitSettings { allow_unverified_activity: true, enabled: true, minutes: 1 })].into(),
            calculator: Some(true), fallbacks: Some(vec![]), favorites: Some(vec![]), show_suggestions: Some(true), script_folder: Some("~/x".into()), weekly_errors: Some(true), weekly_error_text: Some(true), paused_shortcuts_notice: Some(true), commands: vec![],
        };
        let value = json!(config);
        validate(&value).unwrap();
        let nested = value["clipboard"].as_object().unwrap().keys().map(|name| format!("clipboard.{name}"));
        let fields: std::collections::BTreeSet<_> = value.as_object().unwrap().keys().cloned().chain(nested).collect();
        assert_eq!(fields, SETTINGS.iter().map(|name| name.to_string()).collect());
        let guide = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/CONFIG.md")).unwrap();
        let documented: std::collections::BTreeSet<_> = guide.split_once("| Field | Meaning |").unwrap().1.lines().skip(2).take_while(|line| line.starts_with('|'))
            .flat_map(|line| line.split('|').nth(1).unwrap().split('`').skip(1).step_by(2)).map(str::to_owned).chain(["clipboard".into()]).collect();
        assert_eq!(documented, fields);
    }
    #[test]
    fn a_setting_that_does_not_exist_gets_the_closest_name() {
        for (path, message) in [("/calculater", "Unknown setting: calculater. Did you mean calculator?"), ("/clipboard/recogniseText", "Unknown setting: clipboard.recogniseText. Did you mean clipboard.recognizeText?"), ("/zzz", "Unknown setting: zzz.")] {
            let mut value = default_config();
            let (group, name) = path.rsplit_once('/').unwrap();
            value.pointer_mut(group).unwrap()[name] = json!(true);
            assert_eq!(validate(&value).unwrap_err(), message);
        }
    }
    #[test]
    fn learned_choices_rise_for_their_query_below_an_exact_alias() {
        let commands: Vec<Command> = [("safari", "Safari", ""), ("saf", "Safe Mode", "sm"), ("store", "App Store", ""), ("notes", "Notes", ""), ("archive", "Notes Archive", ""), ("find", "Find Reminders", "")]
            .map(|(id, title, alias)| serde_json::from_value(json!({"id":format!("x.{id}"),"title":title,"kind":"app","target":"t","aliases":if alias.is_empty() {vec![]} else {vec![alias]}})).unwrap())
            .into();
        let index = SearchIndex::new(&commands);
        let searcher = &index;
        let weighted = |query: &str, index: usize, weight: f64| {
            let learned = [Learned { index, weight, exact: true }];
            commands[searcher.search_learned(query, &[], &learned, 1)[0]].id.clone()
        };
        let first = |query: &str, learned: &[(usize, bool)]| {
            let learned: Vec<_> = learned.iter().map(|&(index, exact)| Learned { index, weight: 1., exact }).collect();
            commands[index.search_learned(query, &[], &learned, 1)[0]].id.clone()
        };
        assert_eq!(first("s", &[]), "x.safari");
        // Chosen for exactly this query: above stronger matches.
        assert_eq!(first("s", &[(2, true)]), "x.store");
        // An exact alias stays first.
        assert_eq!(first("sm", &[(2, true)]), "x.saf");
        // One pick stays below an exact title, a repeated one passes it.
        assert_eq!(first("notes", &[(4, true)]), "x.notes");
        assert_eq!(weighted("notes", 4, 2.), "x.archive");
        // Learned from a shorter query: only among equally good matches.
        assert_eq!(first("saf", &[(1, false)]), "x.saf");
        assert_eq!(first("s", &[(2, false)]), "x.safari", "a weaker match stays below");
        assert_eq!(first("note", &[(4, false)]), "x.archive");
        assert_eq!(first("notes", &[(4, false)]), "x.notes");
        // A loose match does not rise on a choice for a shorter query, and a
        // learned item that does not match is never added.
        assert_eq!(first("not", &[(5, false)]), "x.notes");
        assert_eq!(index.search_learned("safari", &[], &[Learned { index: 3, weight: 9., exact: true }], 0), [0]);
        assert!(index.matches_well("notes", 3) && index.matches_well("s", 1) && index.matches_well("arch", 4));
        assert!(!index.matches_well("nts", 3) && !index.matches_well("otes", 3));
    }
    #[test]
    fn layouts_cover_halves_quarters_and_offset_displays() {
        let screen = Frame { x: -1000., y: 100., width: 1000., height: 800. };
        for (name, x, y, width, height) in [
            ("left-half", -1000., 100., 500., 800.),
            ("right-half", -500., 100., 500., 800.),
            ("top-half", -1000., 100., 1000., 400.),
            ("bottom-half", -1000., 500., 1000., 400.),
            ("top-right-quarter", -500., 100., 500., 400.),
            ("bottom-left-quarter", -1000., 500., 500., 400.),
            ("almost-maximize", -950., 140., 900., 720.),
        ] {
            assert_eq!(layout(screen, name).unwrap(), Frame { x, y, width, height }, "{name}");
        }
        assert!(layout(screen, "sideways").is_err());
    }
    #[test]
    fn arrangements_fallbacks_and_calculator_are_optional_and_validated() {
        let mut config = default_config();
        let plain = validate(&config).unwrap();
        assert!(plain.calculator.is_none() && plain.fallbacks.is_none() && plain.favorites.is_none() && plain.show_suggestions.is_none());
        assert!(plain.weekly_errors.is_none() && plain.weekly_error_text.is_none() && plain.paused_shortcuts_notice.is_none());
        config["favorites"] = json!(["app.safari", "no.longer.there"]);
        config["showSuggestions"] = json!(false);
        assert!(!serde_json::to_string(&plain).unwrap().contains("\"windows\""));
        config["calculator"] = json!(false);
        config["fallbacks"] = json!(["app.safari", "no.longer.there"]);
        let window = json!({"app":"com.example.editor","title":"Notes","frame":{"x":0.0,"y":0.0,"width":0.5,"height":1.0},"display":1});
        let arrangement = json!({"id":"arrangement.work","title":"Work","kind":"window","target":"arrangement","windows":[window]});
        let commands = config["commands"].as_array().unwrap().len();
        config["commands"].as_array_mut().unwrap().push(arrangement);
        let valid = validate(&config).unwrap();
        assert_eq!(valid.commands[commands].windows[0].display, 1);
        for (pointer, value) in [
            ("/fallbacks".to_owned(), json!(["a", "A"])),
            ("/favorites".to_owned(), json!(["a", "A"])),
            (format!("/commands/{commands}/windows"), json!([])),
            (format!("/commands/{commands}/windows/0/frame/width"), json!(0)),
            (format!("/commands/{commands}/target"), json!("left-half")),
        ] {
            let mut broken = config.clone();
            *broken.pointer_mut(&pointer).unwrap() = value;
            assert!(validate(&broken).is_err(), "{pointer}");
        }
    }
    #[test]
    fn clean_title_drops_invisible_marks_but_keeps_joined_emoji() {
        assert_eq!(clean_title("\u{200e}WhatsApp"), "WhatsApp");
        assert_eq!(clean_title(" \u{2066}Notes\u{2069}\u{feff} "), "Notes");
        assert_eq!(clean_title("\u{200d}Family 👨\u{200d}👩\u{200d}👧\u{200c}"), "Family 👨\u{200d}👩\u{200d}👧");
        assert_eq!(clean_title("Plain"), "Plain");
        let app: Command = serde_json::from_value(serde_json::json!({
            "id":"app.whatsapp","title":"\u{200e}WhatsApp","kind":"app","target":"net.whatsapp.WhatsApp"
        })).unwrap();
        let catalog = SearchIndex::new(&[app]);
        assert_eq!(catalog.search("whatsapp"), vec![0]);
        assert_eq!(catalog.search("wa"), vec![0]);
    }
    #[test]
    fn limited_ranked_search_is_exact_prefix_including_ties_and_typos() {
        let titles = ["Command", "Command", "Café", "Álpha test", "Quick Note", "Cot", "Cat", "Cut", "Cart", "Act", "cater", "a" ];
        let commands: Vec<Command> = (0..720).map(|i| serde_json::from_value(json!({
            "id": format!("entry-{i}"), "title": titles[i % titles.len()],
            "kind": if i % 3 == 0 { "snippet" } else { "script" }, "target": "x",
            "aliases": if i % 5 == 0 { vec!["alias"] } else { vec![] }
        })).unwrap()).collect();
        let index = SearchIndex::new(&commands);
        let weights: Vec<f64> = (0..commands.len()).map(|i| match i % 4 { 0 => -0.0, 1 => 0.0, 2 => 5.0, _ => 10.0 }).collect();
        for query in ["", " ", "c", "ca", "cat", "catt", "cart", "cta", "quik", "café", "alias", "entry-123", "missing", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
            let expected = index.search_with_recency(query, &weights).unwrap();
            for limit in [0, 1, 2, 7, 100, 719, 720, 1000] {
                let take = if limit == 0 { expected.len() } else { limit };
                assert_eq!(index.search_with_recency_limit(query, &weights, limit).unwrap(), expected.iter().copied().take(take).collect::<Vec<_>>(), "query={query:?}, limit={limit}");
            }
        }
        assert!(index.search_with_recency_limit("cat", &[f64::NAN], 1).is_err());
    }
    #[test]
    #[ignore = "manual synthetic search performance measurement"]
    fn benchmark_search_scenarios() {
        use std::{hint::black_box, time::Instant};
        for size in [500, 1_000, 10_000] {
            let commands: Vec<Command> = (0..size).map(|i| serde_json::from_value(json!({
                "id": format!("command-{i}"), "title": format!("Command project {} item {i}", i % 31),
                "kind": if i % 4 == 0 { "snippet" } else { "script" }, "target": "example",
                "aliases": if i % 7 == 0 { vec!["alias"] } else { vec![] }
            })).unwrap()).collect();
            let index = SearchIndex::new(&commands);
            let weights: Vec<f64> = (0..size).map(|i| (i % 13) as f64).collect();
            for query in ["command", "project 482", "comamnd", "alias"] {
                let expected = index.search_with_recency(query, &weights).unwrap();
                assert_eq!(index.search_with_recency_limit(query, &weights, 100).unwrap(), expected.into_iter().take(100).collect::<Vec<_>>());
                let mut full = Vec::new();
                let mut limited = Vec::new();
                for _ in 0..100 {
                    let start = Instant::now();
                    black_box(index.search_with_recency(black_box(query), &weights).unwrap());
                    full.push(start.elapsed().as_micros());
                    let start = Instant::now();
                    black_box(index.search_with_recency_limit(black_box(query), &weights, 100).unwrap());
                    limited.push(start.elapsed().as_micros());
                }
                full.sort_unstable();
                limited.sort_unstable();
                eprintln!("size={size} query={query:?} full_p50={}us full_p95={}us limit_p50={}us limit_p95={}us", full[49], full[94], limited[49], limited[94]);
            }
        }
    }
    struct IndexGuard(*mut SearchIndex);
    impl Drop for IndexGuard {
        fn drop(&mut self) {
            unsafe { rustcast_index_free(self.0) }
        }
    }

    #[test]
    fn abi_null_call_returns_owned_error_and_null_free_is_safe() {
        let response = unsafe { rustcast_call(std::ptr::null(), std::ptr::null()) };
        assert!(!response.is_null());
        let bytes = unsafe { CStr::from_ptr(response).to_bytes() };
        let value: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(value["ok"], false);
        unsafe {
            rustcast_free(response);
            rustcast_free(std::ptr::null_mut());
            rustcast_index_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn abi_index_search_preserves_capacity_canary_and_error_contract() {
        let commands: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "id":"first", "title":"Same", "kind":"url", "target":"https://example.com" },
            { "id":"second", "title":"Same", "kind":"url", "target":"https://example.com" }
        ])).unwrap();
        let catalog = CString::new(serde_json::to_vec(&commands).unwrap()).unwrap();
        let index = IndexGuard(unsafe { rustcast_index_new(catalog.as_ptr()) });
        assert!(!index.0.is_null());

        let query = b"same";
        let mut output = [777usize; 4];
        let count = unsafe {
            rustcast_index_search_ranked_into(
                index.0,
                query.as_ptr(),
                query.len(),
                std::ptr::null(),
                0,
                output.as_mut_ptr().add(1),
                1,
            )
        };
        assert_eq!(count, 1);
        assert_eq!(output, [777, 0, 777, 777]);

        let invalid = [0xff];
        unsafe {
            assert_eq!(
                rustcast_index_search_ranked_into(
                    index.0,
                    invalid.as_ptr(),
                    1,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0
                ),
                -1
            );
            assert_eq!(
                rustcast_index_search_ranked_into(
                    std::ptr::null(),
                    query.as_ptr(),
                    query.len(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0
                ),
                -1
            );
            assert_eq!(
                rustcast_index_search_ranked_into(
                    index.0,
                    std::ptr::null(),
                    1,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0
                ),
                -1
            );
            let weights = [-1.0, 0.0];
            assert_eq!(
                rustcast_index_search_ranked_into(
                    index.0,
                    query.as_ptr(),
                    query.len(),
                    weights.as_ptr(),
                    weights.len(),
                    std::ptr::null_mut(),
                    0
                ),
                -1
            );
        }
    }

    #[test]
    fn original_imported_abi_version_ranked_and_empty_query_order() {
        assert_eq!(rustcast_abi_version(), 1);
        let catalog = CString::new(
            r#"[{"id":"first","title":"Same","kind":"url","target":"https://example.com"},{"id":"second","title":"Same","kind":"url","target":"https://example.com"}]"#,
        )
        .unwrap();
        let index = IndexGuard(unsafe { rustcast_index_new(catalog.as_ptr()) });
        assert!(!index.0.is_null());
        drop(catalog);

        let recency = [0.0, 5.0];
        let mut output = [usize::MAX; 2];
        let query = b"same";
        let count = unsafe {
            rustcast_index_search_ranked_into(
                index.0,
                query.as_ptr(),
                query.len(),
                recency.as_ptr(),
                recency.len(),
                output.as_mut_ptr(),
                output.len(),
            )
        };
        assert_eq!(count, 2);
        assert_eq!(output, [1, 0]);

        output = [usize::MAX; 2];
        let count = unsafe {
            rustcast_index_search_ranked_into(
                index.0,
                b"".as_ptr(),
                0,
                recency.as_ptr(),
                recency.len(),
                output.as_mut_ptr(),
                output.len(),
            )
        };
        assert_eq!(count, 2);
        assert_eq!(output, [0, 1]);
    }

    #[test]
    fn snippet_output_modes_roundtrip_validate_and_reject_unknown() {
        let source = "Hi 👋\n\nSee [Guide & tips](https://example.com/a_(b)?x=1&y=2)\nGoodbye\n";
        for mode in ["plain", "teams", "html"] {
            let command: Command = serde_json::from_value(serde_json::json!({
                "id": "fixture.rich",
                "title": "Rich",
                "kind": "snippet",
                "target": source,
                "snippetOutput": mode
            }))
            .unwrap();
            let encoded = serde_json::to_vec(&command).unwrap();
            let copy: Command = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(
                serde_json::to_value(&copy).unwrap(),
                serde_json::to_value(&command).unwrap()
            );

            let mut config = default_config();
            config["commands"] = serde_json::json!([command]);
            assert!(validate(&config).is_ok(), "{mode}");
        }

        let mut invalid = default_config();
        invalid["commands"] = serde_json::json!([{
            "id": "bad",
            "title": "Bad",
            "kind": "snippet",
            "target": "x",
            "snippetOutput": "other"
        }]);
        assert!(validate(&invalid).is_err());
    }

    #[test]
    fn original_duplicate_snippet_keyword_is_rejected() {
        let first = json!({
            "id": "w",
            "title": "Word",
            "kind": "snippet",
            "target": "expanded",
            "keyword": "abc"
        });
        let mut config = default_config();
        config["commands"].as_array_mut().unwrap().push(first);
        assert!(validate(&config).is_ok());

        config["commands"].as_array_mut().unwrap().push(json!({
            "id": "w2",
            "title": "Word 2",
            "kind": "snippet",
            "target": "other",
            "keyword": "abc"
        }));
        let error = validate(&config)
            .expect_err("duplicate snippet keywords must be rejected");
        assert_eq!(error, "Duplicate or non-snippet keyword.");
    }

    #[test]
    fn typed_search_respects_capacity_and_rejects_invalid_input() {
        let commands = validate(&default_config()).unwrap().commands;
        let index = SearchIndex::new(&commands);
        let mut output = [usize::MAX; 3];
        unsafe {
            assert_eq!(
                rustcast_index_search_into(&index, b"".as_ptr(), 0, output.as_mut_ptr(), 2),
                2
            );
            assert_eq!(output, [0, 1, usize::MAX]);
            assert_eq!(
                rustcast_index_search_into(&index, b"".as_ptr(), 0, std::ptr::null_mut(), 0),
                0
            );
            assert_eq!(
                rustcast_index_search_into(&index, b"".as_ptr(), 0, std::ptr::null_mut(), 1),
                -1
            );
            assert_eq!(
                rustcast_index_search_into(&index, [255].as_ptr(), 1, output.as_mut_ptr(), 3),
                -1
            );
            assert_eq!(
                rustcast_index_search_into(
                    std::ptr::null(),
                    b"x".as_ptr(),
                    1,
                    output.as_mut_ptr(),
                    3
                ),
                -1
            );
            let weights = vec![f64::NAN; commands.len()];
            assert_eq!(
                rustcast_index_search_ranked_into(
                    &index,
                    b"x".as_ptr(),
                    1,
                    weights.as_ptr(),
                    weights.len(),
                    output.as_mut_ptr(),
                    3
                ),
                -1
            );
            assert_eq!(
                rustcast_index_search_ranked_into(
                    &index,
                    b"x".as_ptr(),
                    1,
                    weights.as_ptr(),
                    1,
                    output.as_mut_ptr(),
                    3
                ),
                -1
            );
        }
    }
    #[test]
    fn original_script_and_settings_validation_rejections() {
        let mut relative_script = default_config();
        relative_script["commands"].as_array_mut().unwrap().push(json!({
            "id": "s",
            "title": "Script",
            "kind": "script",
            "target": "relative"
        }));
        assert!(validate(&relative_script).is_err());

        let mut oversized_clipboard = default_config();
        oversized_clipboard["clipboard"]["limit"] = json!(1001);
        assert!(validate(&oversized_clipboard).is_err());
        assert!(shortcut("ctrl+ctrl+v").is_err());
        assert!(shortcut("space").is_err());
    }

    #[test]
    fn default_is_valid() {
        validate(&default_config()).unwrap();
    }
    #[test]
    fn original_empty_catalog_search_returns_no_commands() {
        let index = SearchIndex::new(&[]);
        assert!(index.search("").is_empty());
    }
    #[test]
    fn original_unicode_scalar_and_expanded_lowercase_search() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"scalar","title":"A Ω B","kind":"url","target":"https://example.com"},
            {"id":"expanded","title":"I x \u{0307}","kind":"url","target":"https://example.com"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        for (query, expected) in [("Ω", "scalar"), ("İ", "expanded")] {
            let ids = index
                .search(query)
                .iter()
                .map(|position| commands[*position].id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(ids, [expected], "query {query}");
        }
    }
    #[test]
    fn original_large_equal_title_ties_preserve_order_and_alias_precedence() {
        let commands: Vec<Command> = (0..128)
            .map(|i| {
                let mut command = json!({
                    "id": format!("tie.{i}"),
                    "title": "Same Title",
                    "kind": "url",
                    "target": "https://example.com"
                });
                if i == 127 {
                    command["aliases"] = json!(["same"]);
                }
                serde_json::from_value(command).unwrap()
            })
            .collect();
        let index = SearchIndex::new(&commands);
        let expected = (0..128).map(|i| format!("tie.{i}")).collect::<Vec<_>>();
        let ids = |positions: Vec<usize>| {
            positions
                .into_iter()
                .map(|position| commands[position].id.as_str())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            ids(index.search("title")),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
        let mut recency = vec![0.0; 128];
        recency[64] = 100.0;
        let same = ids(index.search_with_recency("same", &recency).unwrap());
        assert_eq!(&same[..3], ["tie.127", "tie.64", "tie.0"]);
        assert_eq!(
            ids(index.search("s t")),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn original_go_alias_query_preserves_complete_result_order() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        for _ in 0..100 {
            let temporary = SearchIndex::new(&commands);
            let first_id = temporary
                .search("go")
                .first()
                .map(|position| commands[*position].id.as_str());
            assert_eq!(first_id, Some("z"));
        }
        let index = SearchIndex::new(&commands);
        let ids = index
            .search("go")
            .iter()
            .map(|position| commands[*position].id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["z", "a", "b"]);
    }

    #[test]
    fn original_accented_uppercase_title_query_returns_matching_command() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let ids = index
            .search("ÅNGSTRÖM notes")
            .iter()
            .map(|position| commands[*position].id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["b"]);
    }

    #[test]
    fn original_trimmed_uppercase_query_returns_matching_commands() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let ids = index
            .search(" BETA ")
            .iter()
            .map(|position| commands[*position].id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["z", "c"]);
    }

    #[test]
    fn original_embedded_nul_alias_search_returns_matching_command() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let ids = index
            .search("nul\0alias")
            .iter()
            .map(|position| commands[*position].id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["b"]);
    }

    #[test]
    fn original_nonempty_catalog_missing_query_returns_no_commands() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        assert!(index.search("does not exist").is_empty());
    }

    #[test]
    fn original_blank_queries_preserve_nonempty_catalog_order() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let expected = ["z", "a", "b", "c"];
        let ids = |positions: Vec<usize>| {
            positions
                .into_iter()
                .map(|position| commands[position].id.as_str())
                .collect::<Vec<_>>()
        };

        assert_eq!(ids(index.search("   ")), expected);
        assert_eq!(
            ids(index.search_with_recency("", &[999.0, 0.0, 0.0, 0.0]).unwrap()),
            expected
        );
    }

    #[test]
    fn original_quality_ranking_alias_recency_and_multi_term_search() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"exact","title":"Zulu","kind":"url","target":"https://example.com","aliases":["mt"]},
            {"id":"teams","title":"Microsoft Teams","kind":"url","target":"https://example.com"},
            {"id":"recent","title":"Many Tabs","kind":"url","target":"https://example.com"},
            {"id":"history","title":"Microsoft Teams History","kind":"url","target":"https://example.com"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let ids = |positions: Vec<usize>| {
            positions
                .into_iter()
                .map(|position| commands[position].id.as_str())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            &ids(index.search_with_recency("mt", &[0.0, 0.0, 100.0, 0.0]).unwrap())[..3],
            ["exact", "recent", "teams"]
        );
        assert_eq!(ids(index.search("mic tea"))[0], "teams");
        assert_eq!(ids(index.search("mft"))[0], "teams");
        assert_eq!(
            ids(index.search_with_recency("Microsoft Teams", &[0.0, 0.0, 0.0, 100.0]).unwrap())[0],
            "teams"
        );
    }

    #[test]
    fn duplicate_aliases_and_modifiers_fail() {
        let mut v = default_config();
        v["commands"][1]["aliases"] = json!(["FiNdEr"]);
        assert!(validate(&v).is_err());
        assert!(shortcut("ctrl+ctrl+v").is_err());
        assert_eq!(
            shortcut("ctrl+alt+space").unwrap(),
            shortcut("alt+ctrl+space").unwrap()
        );
        let mut reserved_hotkey = default_config();
        reserved_hotkey["commands"][0]["hotkey"] = json!("alt+ctrl+space");
        assert!(validate(&reserved_hotkey).is_err());
        let mut unsupported_version = default_config();
        unsupported_version["version"] = json!(2);
        assert!(validate(&unsupported_version).is_err());
    }
    #[test]
    fn command_sides_are_independent() {
        let mut legacy = default_config();
        assert_eq!(
            validate(&legacy).unwrap().separate_command_keys,
            Some(false)
        );
        legacy
            .as_object_mut()
            .unwrap()
            .remove("separateCommandKeys");
        assert_eq!(validate(&legacy).unwrap().separate_command_keys, None);
        legacy["separateCommandKeys"] = json!(true);
        assert_eq!(validate(&legacy).unwrap().separate_command_keys, Some(true));
        legacy["separateCommandKeys"] = json!(false);
        assert_eq!(validate(&legacy).unwrap().separate_command_keys, Some(false));
        legacy["separateCommandKeys"] = json!("true");
        assert!(validate(&legacy).is_err());
        assert_eq!(shortcut("cmd+a").unwrap(), "cmd+a");
        assert_eq!(shortcut("RIGHT-CMD+a").unwrap(), "right-cmd+a");
        assert_eq!(shortcut("shift+left-cmd+a").unwrap(), "left-cmd+shift+a");
        for invalid in [
            "cmd+right-cmd+a",
            "left-cmd+right-cmd+a",
            "right-cmd+right-cmd+a",
        ] {
            assert!(shortcut(invalid).is_err());
        }
        let mut v = default_config();
        for (i, binding) in ["cmd+a", "right-cmd+a", "left-cmd+a"].iter().enumerate() {
            v["commands"][i]["hotkey"] = json!(binding);
        }
        validate(&v).unwrap();
        v["commands"][1]["hotkey"] = json!("left-cmd+a");
        assert!(validate(&v).is_err());
    }
    #[test]
    fn rejects_unknown_config_and_relative_scripts() {
        let mut v = default_config();
        v["typo"] = json!(true);
        assert!(validate(&v).is_err());
        v.as_object_mut().unwrap().remove("typo");
        v["commands"][0]["kind"] = json!("script");
        v["commands"][0]["target"] = json!("relative");
        assert!(validate(&v).is_err())
    }
    #[test]
    fn exact_alias_ranks_first() {
        let c = validate(&default_config()).unwrap();
        assert_eq!(search(&c.commands, "finder")[0].id, "app.finder");
    }
    #[test]
    fn search_intent_fixtures() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../Tests/fixtures/search-quality.json")).unwrap();
        let commands: Vec<Command> = serde_json::from_value(fixture["commands"].clone()).unwrap();
        let index = SearchIndex::new(&commands);
        for case in fixture["cases"].as_array().unwrap() {
            let query = case["query"].as_str().unwrap();
            let got = index.search(query);
            assert_eq!(
                got.first().map(|i| commands[*i].id.as_str()),
                case["intended"].as_str(),
                "query {query}"
            );
            assert_eq!(index.search(query), got, "determinism for {query}");
        }
    }
    #[test]
    fn original_256_command_ten_query_index_dispatch_and_abi_parity() {
        let titles = [
            "Microsoft Teams",
            "Open Documentation",
            "Left Half",
            "Project Dashboard",
        ];
        let commands: Vec<Command> = (0..256)
            .map(|i| {
                serde_json::from_value(json!({
                    "id": format!("item.{i}"),
                    "title": format!("{} {i}", titles[i % titles.len()]),
                    "kind": "url",
                    "target": format!("https://example.com/{i}"),
                    "aliases": [format!("a{i}")]
                }))
                .unwrap()
            })
            .collect();
        let index = SearchIndex::new(&commands);
        let queries = [
            "",
            " ",
            "MICROSOFT",
            "a42",
            "item.11",
            "project dashboard",
            "example.com/42",
            "missing",
            "Ångström",
            "a\0b",
        ];

        for query in queries {
            let indices = index.search(query);
            let indexed: Vec<Command> = indices
                .iter()
                .map(|&index| commands[index].clone())
                .collect();
            let indexed = serde_json::to_value(indexed).unwrap();
            let dispatched = dispatch(
                "search",
                json!({"commands": commands, "query": query}),
            )
            .unwrap();
            assert_eq!(dispatched, indexed, "index/dispatch parity for {query:?}");

            let mut abi = vec![usize::MAX; commands.len()];
            let count = unsafe {
                rustcast_index_search_ranked_into(
                    &index,
                    query.as_ptr(),
                    query.len(),
                    std::ptr::null(),
                    0,
                    abi.as_mut_ptr(),
                    abi.len(),
                )
            };
            assert_eq!(count, indices.len() as isize, "ABI result count for {query:?}");
            assert_eq!(&abi[..count as usize], indices, "ABI order for {query:?}");
        }
    }
    #[test]
    fn original_seven_query_index_dispatch_and_abi_parity() {
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"z","title":"Beta","kind":"url","target":"https://example.com/one","aliases":["go"]},
            {"id":"a","title":"Go Alpha","kind":"url","target":"https://example.com/two"},
            {"id":"b","title":"Ångström Notes","kind":"url","target":"https://example.com/three","aliases":["nul\0alias"]},
            {"id":"c","title":"Beta","kind":"url","target":"https://example.com/four"}
        ]))
        .unwrap();
        let index = SearchIndex::new(&commands);
        let queries = [
            "go",
            " BETA ",
            "ÅNGSTRÖM notes",
            "nul\0alias",
            "   ",
            "does not exist",
            "example",
        ];

        for query in queries {
            let indices = index.search(query);
            let indexed: Vec<Command> = indices
                .iter()
                .map(|&index| commands[index].clone())
                .collect();
            let dispatched = dispatch(
                "search",
                json!({"commands": commands, "query": query}),
            )
            .unwrap();
            assert_eq!(
                dispatched,
                serde_json::to_value(indexed).unwrap(),
                "index/dispatch parity for {query:?}"
            );

            let mut abi = vec![usize::MAX; commands.len()];
            let count = unsafe {
                rustcast_index_search_ranked_into(
                    &index,
                    query.as_ptr(),
                    query.len(),
                    std::ptr::null(),
                    0,
                    abi.as_mut_ptr(),
                    abi.len(),
                )
            };
            assert_eq!(count, indices.len() as isize, "ABI result count for {query:?}");
            assert_eq!(&abi[..count as usize], indices, "ABI order for {query:?}");
        }
    }
    #[test]
    fn direct_title_typo_outranks_weak_subsequence_with_higher_recency() {
        let commands: Vec<Command> = [
            ("typo.finder", "Finder"),
            ("typo.distractor", "Find Reminders"),
        ]
        .into_iter()
        .map(|(id, title)| {
            serde_json::from_value(json!({
                "id": id,
                "title": title,
                "kind": "url",
                "target": "https://example.com"
            }))
            .unwrap()
        })
        .collect();
        let index = SearchIndex::new(&commands);
        let results = index.search_with_recency("fnider", &[0.0, 10_000.0]).unwrap();
        let ids: Vec<&str> = results
            .iter()
            .map(|&entry| commands[entry].id.as_str())
            .collect();
        assert_eq!(ids, ["typo.finder", "typo.distractor"]);
    }
    #[test]
    fn original_bounded_typo_fallback_search_cases() {
        fn command(id: &str, title: &str, kind: &str, target: &str, aliases: &[&str]) -> Command {
            serde_json::from_value(json!({
                "id": id,
                "title": title,
                "kind": kind,
                "target": target,
                "aliases": aliases,
            }))
            .unwrap()
        }
        fn ids(commands: &[Command], results: Vec<usize>) -> Vec<&str> {
            results
                .iter()
                .map(|index| commands[*index].id.as_str())
                .collect()
        }

        let commands = vec![
            command("finder", "Finder", "app", "com.apple.finder", &[]),
            command("calendar", "Calendar", "app", "com.apple.iCal", &[]),
            command("alias", "Zulu", "url", "https://example.com", &["fnider"]),
        ];
        let index = SearchIndex::new(&commands);
        assert_eq!(
            ids(
                &commands,
                index.search_with_recency("fnider", &[999.0, 0.0, 0.0]).unwrap()
            ),
            ["alias"]
        );
        assert_eq!(ids(&commands, index.search("calender")), ["calendar"]);

        let ties = vec![
            command("a", "Finder", "url", "https://example.com/a", &[]),
            command("b", "Finder", "url", "https://example.com/b", &[]),
        ];
        let index = SearchIndex::new(&ties);
        assert_eq!(ids(&ties, index.search("fnider")), ["a", "b"]);
        assert_eq!(
            ids(&ties, index.search_with_recency("fnider", &[0.0, 100.0]).unwrap()),
            ["b", "a"]
        );

        let ambiguous = vec![
            command("mail", "Mail", "url", "https://example.com", &[]),
            command("main", "Main", "url", "https://example.com", &[]),
        ];
        let index = SearchIndex::new(&ambiguous);
        assert_eq!(ids(&ambiguous, index.search("maik")), ["mail", "main"]);
        assert_eq!(
            ids(
                &ambiguous,
                index.search_with_recency("maik", &[0.0, 100.0]).unwrap()
            ),
            ["main", "mail"]
        );

        let weak_sequence = vec![
            commands[0].clone(),
            command("reminders", "Reminders", "url", "https://example.com", &[]),
            command(
                "distractor",
                "Find Reminders",
                "url",
                "https://example.com",
                &[],
            ),
        ];
        let index = SearchIndex::new(&weak_sequence);
        assert_eq!(ids(&weak_sequence, index.search("fnider")), ["finder", "distractor"]);
        assert_eq!(
            ids(
                &weak_sequence,
                index
                    .search_with_recency("fnider", &[0.0, 0.0, 999.0])
                    .unwrap()
            ),
            ["finder", "distractor"]
        );
        assert_eq!(
            ids(&weak_sequence, index.search("remidners")),
            ["reminders", "distractor"]
        );
        assert_eq!(
            ids(
                &weak_sequence,
                index
                    .search_with_recency("remidners", &[0.0, 0.0, 999.0])
                    .unwrap()
            ),
            ["reminders", "distractor"]
        );

        let decorated = vec![
            command("plain", "Notes", "url", "https://example.com", &[]),
            command("decorated", "Notes!", "url", "https://example.com", &[]),
        ];
        let index = SearchIndex::new(&decorated);
        assert_eq!(
            ids(&decorated, index.search_with_recency("noets", &[0.0, 999.0]).unwrap()),
            ["plain", "decorated"]
        );
        assert!(index.search("noets!").is_empty());

        let weak = [
            commands.clone(),
            vec![command(
                "weak",
                "Other",
                "url",
                "https://example.com/calender",
                &[],
            )],
        ]
        .concat();
        let index = SearchIndex::new(&weak);
        assert_eq!(ids(&weak, index.search("calender")), ["weak"]);

        let short = vec![command("short", "Cat", "url", "https://example.com", &[])];
        assert!(SearchIndex::new(&short).search("cta").is_empty());

        let unicode = vec![command("word", "Åbcd", "url", "https://example.com", &[])];
        let index = SearchIndex::new(&unicode);
        assert_eq!(ids(&unicode, index.search("Åbdc")), ["word"]);
        assert!(index.search("Åb\u{0301}dc").is_empty());

        for (length, expected) in [(64, true), (65, false)] {
            let title = format!("{}bc", "a".repeat(length - 2));
            let typo = format!("{}cb", "a".repeat(length - 2));
            let long = vec![command("long", &title, "url", "https://example.com", &[])];
            let results = SearchIndex::new(&long).search(&typo);
            assert_eq!(ids(&long, results), if expected { vec!["long"] } else { vec![] });
        }
    }
    #[test]
    fn single_typo_matches_independent_edit_neighborhood() {
        fn strings(n: usize) -> Vec<String> {
            let mut all = vec![String::new()];
            let mut row = vec![String::new()];
            for _ in 0..n {
                row = row
                    .iter()
                    .flat_map(|s| ['a', 'b', 'Ω'].map(|c| format!("{s}{c}")))
                    .collect();
                all.extend(row.clone());
            }
            all
        }
        let samples = strings(4);
        for a in &samples {
            let chars = a.chars().collect::<Vec<_>>();
            let mut neighbors = std::collections::HashSet::from([a.clone()]);
            for i in 0..=chars.len() {
                for c in ['a', 'b', 'Ω'] {
                    let mut t = chars.clone();
                    t.insert(i, c);
                    neighbors.insert(t.iter().collect::<String>());
                }
                if i == chars.len() {
                    continue;
                }
                let mut t = chars.clone();
                t.remove(i);
                neighbors.insert(t.iter().collect::<String>());
                for c in ['a', 'b', 'Ω'] {
                    let mut t = chars.clone();
                    t[i] = c;
                    neighbors.insert(t.iter().collect::<String>());
                }
                if i + 1 < chars.len() {
                    let mut t = chars.clone();
                    t.swap(i, i + 1);
                    neighbors.insert(t.iter().collect::<String>());
                }
            }
            for b in &samples {
                assert_eq!(one_typo(a, b), neighbors.contains(b), "{a:?} vs {b:?}");
            }
        }
    }
    #[test]
    fn invalid_ipc_json_is_error_not_panic() {
        unsafe {
            let op = CString::new("validate").unwrap();
            let input = CString::new("{").unwrap();
            let r = rustcast_call(op.as_ptr(), input.as_ptr());
            let s = CStr::from_ptr(r).to_str().unwrap();
            assert!(s.contains("\"ok\":false"));
            rustcast_free(r)
        }
    }
    #[test]
    fn negative_display_coordinates() {
        let frame = Frame {
            x: -3440.,
            y: -200.,
            width: 3440.,
            height: 1400.,
        };
        let f = layout(frame, "last-two-thirds").unwrap();
        assert!((f.x - (-3440. + 3440. / 3.)).abs() < 0.01);
        assert!((f.width - (3440. * 2. / 3.)).abs() < 0.01);
        assert!(layout(frame, "other").is_err());
    }
    #[test]
    fn history_bounds_expiry_and_secrets() {
        let s = ClipboardSettings {
            enabled: true,
            limit: 2,
            max_text_bytes: 20,
            retention_days: 1,
            excluded_apps: vec!["secret".into()],
            max_asset_bytes: None,
            max_total_asset_bytes: None,
            recognize_text: None,
            join_copies: None,
        };
        let now = "2026-10-24T10:00:00Z";
        let clip = |id: &str, text: &str, date: &str, source: &str| Clip {
            id: id.into(),
            text: text.into(),
            date: date.into(),
            source: source.into(),
            content_type: None,
            ..Clip::default()
        };
        let b = clip("b", "b", now, "app");
        let a = clip("a", "a", now, "app");
        let expired = clip("expired", "expired", "2026-10-23T09:00:00Z", "app");
        let ordered = history(&[b, a.clone(), expired], Some(a.clone()), &s, now).unwrap();
        assert_eq!(
            ordered.iter().map(|item| item.text.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            serde_json::to_value(&ordered).unwrap(),
            serde_json::to_value([a.clone(), clip("b", "b", now, "app")]).unwrap()
        );
        assert!(history(&[], Some(clip("blocked", "password", now, "secret")), &s, now)
            .unwrap()
            .is_empty());
        assert!(history(
            &[clip("expired-secret", "hello", now, "secret")],
            None,
            &s,
            "2026-10-26T11:00:00Z"
        )
        .unwrap()
        .is_empty());

        for rejected in [
            clip("password", "password", now, "secret"),
            clip("oversized", &"x".repeat(21), now, "app"),
            clip("blank", "  ", now, "app"),
        ] {
            let unchanged = history(&ordered, Some(rejected), &s, now).unwrap();
            assert_eq!(
                serde_json::to_value(&unchanged).unwrap(),
                serde_json::to_value(&ordered).unwrap()
            );
        }
    }
    #[test]
    fn pins_outlive_the_limits_until_their_app_is_excluded() {
        let mut settings = ClipboardSettings {
            enabled: true,
            limit: 2,
            max_text_bytes: 20,
            retention_days: 1,
            excluded_apps: vec![],
            max_asset_bytes: None,
            max_total_asset_bytes: None,
            recognize_text: None,
            join_copies: None,
        };
        let now = "2026-10-24T10:00:00Z";
        let clip = |id: &str, date: &str, pinned| Clip { id: id.into(), text: id.into(), date: date.into(), source: "app".into(), pinned, ..Clip::default() };
        let old = "2026-01-01T10:00:00Z";
        let items = [clip("a", now, false), clip("b", now, false), clip("c", now, false), clip("pin", old, true), clip("old", old, false)];
        let ids = |items: &[Clip]| items.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&history(&items, None, &settings, now).unwrap()), ["a", "b", "pin"]);
        // Copying the pinned text again moves it up and keeps the pin.
        let mut again = clip("again", now, false);
        again.text = "pin".into();
        let kept = history(&items, Some(again), &settings, now).unwrap();
        assert_eq!(ids(&kept), ["again", "a", "b"]);
        assert!(kept[0].pinned);
        settings.excluded_apps.push("app".into());
        assert_eq!(ids(&history(&items, None, &settings, now).unwrap()), ["a", "b"]);
    }
    #[test]
    fn history_files_of_older_and_newer_versions_read_each_other() {
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct Older { id: String, text: String, date: String, source: String }
        let older = r#"[{"id":"1","text":"x","date":"2026-10-24T10:00:00Z","source":"app"}]"#;
        let mut items: Vec<Clip> = serde_json::from_str(older).unwrap();
        assert!(!items[0].pinned && items[0].recognized_text.is_none());
        assert_eq!(serde_json::to_value(&items).unwrap(), serde_json::from_str::<Value>(older).unwrap());
        items[0].pinned = true;
        items[0].recognized_text = Some("words".into());
        let bytes = serde_json::to_vec(&items).unwrap();
        assert_eq!(serde_json::from_slice::<Vec<Older>>(&bytes).unwrap()[0].text, "x");
    }
}
