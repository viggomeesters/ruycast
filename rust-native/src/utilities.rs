//! Utilities domain. The serialized host owns this value and native effects
//! are injected, so tests never inspect a personal pasteboard. Passwords are
//! only made and listed here: `password_history.rs` has the Keychain, because
//! macOS may let that wait. Their values never enter command metadata.
use rustcast_core::{
    builtins::{History, Run, Utility},
    Command,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use unicode_segmentation::UnicodeSegmentation;

type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: usize = 12_000_000;
pub const KEYCHAIN_SERVICE: &str = "viggo-raycast-utilities";
pub const KEYCHAIN_ACCOUNT: &str = "password-history";
pub const PASSWORD_LIMIT: usize = 50;
const TEXT_LIMIT: usize = 100;
/// The longest name of a text, in characters as a person counts them.
const NAME_LIMIT: usize = 100;
/// Stands for a text that is not shown.
const MASK: &str = "••••";

/// No Debug: `value` never gets into an error or a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub value: String,
    pub created: String,
    /// The name that a person gave this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    /// Masked: only the name, or the length, is shown. The file still has the
    /// text itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    secret: bool,
}
impl Entry {
    pub fn new(value: impl Into<String>, created: impl Into<String>) -> Self {
        Self { value: value.into(), created: created.into(), label: None, secret: false }
    }
    /// The name on one line; none when it has no visible part.
    fn name(&self) -> Option<String> {
        self.label.as_deref().and_then(one_line_name)
    }
    /// A person did something with this text, so newer ones do not push it out.
    fn chosen(&self) -> bool {
        self.secret || self.label.is_some()
    }
    /// What it is called in a message: its name, never its text.
    fn called(&self) -> String {
        self.name().map_or_else(|| "Text".into(), |name| format!("“{name}”"))
    }
    /// The title and the line behind it in Text History.
    fn shown(&self) -> (String, Option<String>) {
        let content = if self.secret {
            let count = self.value.graphemes(true).count();
            format!("{MASK} · {count} character{}", if count == 1 { "" } else { "s" })
        } else {
            described(&self.value)
        };
        match self.name() {
            Some(name) => (name, Some(content)),
            None => (content, None),
        }
    }
}
/// What the launcher shows besides the title of a Text History row, and what
/// its menu needs to know. Never the text of a masked entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub name: Option<String>,
    pub masked: bool,
    pub subtitle: Option<String>,
}
/// One change of a Text History entry, named by the ID of its row.
pub enum TextChange {
    Name { row: String, name: String },
    Mask { row: String, masked: bool },
    Delete { row: String },
    Restore(RemovedText),
}
/// A deleted text with its place, for undo.
#[derive(Clone, PartialEq, Eq)]
pub struct RemovedText {
    entry: Entry,
    index: usize,
    /// It was the text that Paste Text types.
    saved: bool,
}
impl RemovedText {
    pub fn bytes(&self) -> usize {
        self.entry.value.len() + self.entry.label.as_ref().map_or(0, String::len) + 256
    }
    /// The removal in the menu, as in “Undo Delete Text”.
    pub fn label(&self) -> String {
        format!("Delete {}", self.entry.called())
    }
}
/// Nothing of the text, also not in a failed test.
impl std::fmt::Debug for RemovedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemovedText")
    }
}
pub struct Changed {
    /// The row to select, unless the text is gone.
    pub row: Option<String>,
    pub removed: Option<RemovedText>,
    pub message: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_text: Option<String>,
    pub text_history: Vec<Entry>,
    pub username_history: Vec<Entry>,
}

/// Storage methods must preserve invalid input on failure. `save_profile` must
/// use the shared private atomic writer and report uncertain publication to its
/// caller; callers must not blindly retry an uncertain write.
pub trait Storage {
    fn read_profile(&mut self) -> Result<Option<Vec<u8>>>;
    fn save_profile(&mut self, bytes: &[u8]) -> Result<()>;
    fn random(&mut self, count: usize) -> Result<Vec<u8>>;
    fn created(&mut self) -> String;
    fn title_matches(&self, title: &str, query: &str) -> bool;
    fn take_publication_warning(&mut self) -> Option<String> {
        None
    }
}

#[derive(PartialEq, Eq)]
pub enum Effect {
    Saved(&'static str),
    Paste(String),
    /// Type one Text History entry; Paste Text's saved text stays as it is.
    Type(String),
    /// `keep` goes into the password history once the text was copied.
    Copy { text: String, secret: bool, keep: Option<Entry> },
}
// Deliberately no Debug implementation: an execution error/log must never
// accidentally print the contents of Copy or Paste.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Password,
    Username,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Password => "password",
            Self::Username => "username",
        }
    }
    fn limit(self) -> usize {
        if self == Self::Password {
            PASSWORD_LIMIT
        } else {
            TEXT_LIMIT
        }
    }
    fn mode(mode: &str) -> Option<Self> {
        rustcast_core::builtins::history(mode).map(|history| match history {
            History::Text => Self::Text,
            History::Password => Self::Password,
            History::Username => Self::Username,
        })
    }
}

/// Who asked for a list. Each keeps the rows of its own last one: what the
/// command line or an assistant searches takes nothing from the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    Launcher,
    Outside,
}
pub struct Utilities<S> {
    storage: S,
    selected: [HashMap<String, (Kind, Entry)>; 2],
    tokens: Tokens,
    gone: Gone,
}
/// Rows whose value is no longer in the file, for whoever kept their titles.
pub type Gone = Arc<Mutex<Vec<String>>>;
/// The tokens that were given out. The first one of an entry is made from its
/// place and time, never from its text: a text that can be guessed, such as an
/// account number, could be found back from a hash. An entry keeps its token
/// when it moves, and no other entry gets it, also not one of the same second.
#[derive(Default)]
struct Tokens {
    given: HashMap<Identity, String>,
    taken: HashSet<String>,
}
/// Kind, value and time of an entry as a hash that stays in memory, and a
/// number for one that is in the history more than once.
type Identity = ([u8; 32], usize);
impl Tokens {
    fn of(&mut self, kind: Kind, entries: &[Entry], index: usize) -> String {
        let entry = &entries[index];
        let own = Sha256::digest(format!("{}:{}:{}", kind.label(), entry.created, entry.value));
        let twin = entries[..index].iter().filter(|other| other.created == entry.created && other.value == entry.value).count();
        if let Some(token) = self.given.get(&(own.into(), twin)) {
            return token.clone();
        }
        let mut token = format!("{:x}", Sha256::digest(format!("{}:{index}:{}", kind.label(), entry.created)));
        while !self.taken.insert(token.clone()) {
            token = format!("{:x}", Sha256::digest(&token));
        }
        self.given.insert((own.into(), twin), token.clone());
        token
    }
}
/// The stored password history; one that cannot be read stays as it is.
pub fn decode_passwords(bytes: Option<Vec<u8>>) -> Result<Vec<Entry>> {
    let Some(bytes) = bytes else {
        return Ok(vec![]);
    };
    if bytes.len() > MAX_BYTES {
        return Err("Password history is too large to load.".into());
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "Password history has an invalid format. The Keychain entry was preserved.".into())
}
pub fn encode_passwords(entries: &[Entry]) -> Result<Vec<u8>> {
    serde_json::to_vec(entries).map_err(|_| "Could not encode password history.".into())
}
/// Whether running this command makes a password.
pub fn makes_password(target: &str) -> bool {
    matches!(
        rustcast_core::builtins::get(target).map(|builtin| builtin.run),
        Some(Run::Utility(Utility::Password | Utility::GeneratePassword | Utility::GenerateCharacters | Utility::GenerateCredentials))
    )
}
pub(crate) fn valid_profile(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Profile>(bytes).is_ok()
}
impl<S: Storage> Utilities<S> {
    pub(crate) fn storage_mut(&mut self) -> &mut S {
        &mut self.storage
    }
    pub fn new(storage: S) -> Self {
        Self {
            storage,
            selected: Default::default(),
            tokens: Tokens::default(),
            gone: Gone::default(),
        }
    }
    pub fn gone(&self) -> Gone {
        self.gone.clone()
    }
    pub fn take_publication_warning(&mut self) -> Option<String> {
        self.storage.take_publication_warning()
    }
    fn profile(&mut self) -> Result<Profile> {
        let profile = match self.storage.read_profile()? {
            None => Profile::default(),
            Some(bytes) if bytes.len() > MAX_BYTES => return Err("Utilities history is too large to load.".into()),
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| "Utilities history could not be read. Keep the file and restore a valid copy.")?,
        };
        self.forget(&profile);
        Ok(profile)
    }
    /// Drops every row, whoever was given it, whose text or username is not in
    /// the file any more: deleted, pushed out, or removed by another process.
    fn forget(&mut self, profile: &Profile) {
        let mut gone = vec![];
        for rows in &mut self.selected {
            rows.retain(|token, (kind, entry)| {
                let history = match kind {
                    Kind::Text => &profile.text_history,
                    Kind::Username => &profile.username_history,
                    Kind::Password => return true,
                };
                let there = history.iter().any(|other| other.value == entry.value);
                if !there {
                    gone.push(format!("{ROW}{token}"));
                }
                there
            });
        }
        if !gone.is_empty() {
            self.gone.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).append(&mut gone);
        }
    }
    fn save(&mut self, profile: &Profile) -> Result<()> {
        let bytes =
            serde_json::to_vec(profile).map_err(|_| "Could not encode utilities history.")?;
        self.storage.save_profile(&bytes)?;
        self.forget(profile);
        Ok(())
    }
    /// The text or username history. `password_commands` lists the passwords.
    pub fn commands(&mut self, mode: &str, query: &str) -> Result<Vec<Command>> {
        self.commands_for(Caller::Outside, mode, query)
    }
    pub fn commands_for(&mut self, caller: Caller, mode: &str, query: &str) -> Result<Vec<Command>> {
        let Some(kind) = Kind::mode(mode) else {
            return Ok(vec![]);
        };
        let entries = match kind {
            Kind::Text => self.profile()?.text_history,
            Kind::Username => self.profile()?.username_history,
            Kind::Password => return Err("Password history is read from the Keychain.".into()),
        };
        self.list(caller, kind, entries, query)
    }
    pub fn password_commands(&mut self, entries: Vec<Entry>, query: &str) -> Result<Vec<Command>> {
        self.passwords_for(Caller::Outside, entries, query)
    }
    pub fn passwords_for(&mut self, caller: Caller, entries: Vec<Entry>, query: &str) -> Result<Vec<Command>> {
        self.list(caller, Kind::Password, entries, query)
    }
    fn list(&mut self, caller: Caller, kind: Kind, mut entries: Vec<Entry>, query: &str) -> Result<Vec<Command>> {
        self.selected[caller as usize].retain(|_, (old, _)| *old != kind);
        entries.truncate(kind.limit());
        let mut rows = vec![];
        for (index, entry) in entries.iter().enumerate() {
            let (title, found) = match kind {
                Kind::Password => {
                    let title = format!("Password · {}", entry.created);
                    let found = self.storage.title_matches(&title, query);
                    (title, found)
                }
                Kind::Username => {
                    let title = preview(&entry.value);
                    let found = self.storage.title_matches(&title, query);
                    (title, found)
                }
                Kind::Text => {
                    let (title, content) = entry.shown();
                    // A masked text is only found by its name: finding it by
                    // what is in it, or by its length, would tell what it is.
                    let found = if entry.secret {
                        content.is_some() && self.storage.title_matches(&title, query)
                    } else {
                        [Some(&title), content.as_ref()].into_iter().flatten().any(|part| self.storage.title_matches(part, query))
                    };
                    (title, found)
                }
            };
            if !query.is_empty() && !found {
                continue;
            }
            let token = self.tokens.of(kind, &entries, index);
            let command = serde_json::from_value(json!({"id":format!("{ROW}{token}"),"title":title,"kind":"builtin","target":format!("utility.history:{token}")}))
                .map_err(|_| "Could not prepare history command.")?;
            self.selected[caller as usize].insert(token, (kind, entry.clone()));
            rows.push(command);
        }
        Ok(rows)
    }
    /// The entry of a row that the launcher or somebody else was given. A token
    /// is of one entry, so it does not matter in whose list it is found.
    fn listed(&self, token: &str) -> Option<&(Kind, Entry)> {
        self.selected.iter().find_map(|rows| rows.get(token))
    }
    /// What the launcher needs besides the rows of its last Text History list.
    pub fn notes(&self) -> HashMap<String, Note> {
        self.selected[Caller::Launcher as usize]
            .iter()
            .filter(|(_, (kind, _))| *kind == Kind::Text)
            .map(|(token, (_, entry))| (format!("{ROW}{token}"), Note { name: entry.name(), masked: entry.secret, subtitle: entry.shown().1 }))
            .collect()
    }
    /// Names, masks, deletes or brings back one text. The entry is looked up
    /// in the file as it is now, because another process may have changed it.
    pub fn change(&mut self, change: TextChange) -> Result<Changed> {
        let row = match change {
            TextChange::Restore(removed) => return self.restore(removed),
            TextChange::Name { ref row, .. } | TextChange::Mask { ref row, .. } | TextChange::Delete { ref row } => row,
        };
        let (_, listed) = row
            .strip_prefix(ROW)
            .and_then(|token| self.listed(token))
            .filter(|(kind, _)| *kind == Kind::Text)
            .cloned()
            .ok_or(EXPIRED)?;
        let mut profile = self.profile()?;
        let index = profile
            .text_history
            .iter()
            .position(|entry| entry.value == listed.value && entry.created == listed.created)
            .ok_or("This text is no longer in the history. Search again.")?;
        let entry = &mut profile.text_history[index];
        let mut removed = None;
        let message = match change {
            TextChange::Name { name, .. } => {
                entry.label = checked_name(&name)?;
                entry.name().map_or_else(|| "Name removed.".into(), |name| format!("Text named “{name}”."))
            }
            TextChange::Mask { masked, .. } => {
                entry.secret = masked;
                format!("{} {}.", entry.called(), if masked { "masked" } else { "is shown again" })
            }
            TextChange::Delete { .. } | TextChange::Restore(_) => {
                let entry = profile.text_history.remove(index);
                // Otherwise the deleted text would stay in the file, and Paste
                // Text would still type it.
                let saved = profile.saved_text.as_ref() == Some(&entry.value);
                if saved {
                    profile.saved_text = None;
                }
                let more = if saved { " Paste Text has no text now." } else { "" };
                let message = format!("{} deleted.{more}", entry.called());
                removed = Some(RemovedText { entry, index, saved });
                message
            }
        };
        self.save(&profile)?;
        let row = removed.is_none().then(|| self.row_id(&profile.text_history, index));
        Ok(Changed { row, removed, message })
    }
    fn row_id(&mut self, history: &[Entry], index: usize) -> String {
        format!("{ROW}{}", self.tokens.of(Kind::Text, history, index))
    }
    fn restore(&mut self, RemovedText { entry, index, saved }: RemovedText) -> Result<Changed> {
        let mut profile = self.profile()?;
        if saved && profile.saved_text.is_none() {
            profile.saved_text = Some(entry.value.clone());
        }
        let mut message = format!("{} is back.", entry.called());
        let value = entry.value.clone();
        let history = &mut profile.text_history;
        if let Some(again) = history.iter_mut().find(|other| other.value == value) {
            // Saved again since: it only gets back what it lost.
            again.secret |= entry.secret;
            again.label = again.label.take().or(entry.label);
        } else {
            while history.len() >= TEXT_LIMIT {
                let oldest = history.iter().rposition(|entry| !entry.chosen()).ok_or("Not brought back: all 100 texts in Text History have a name or a mask.")?;
                history.remove(oldest);
                message.push_str(" The history was full, so the oldest text without a name or a mask is gone.");
            }
            history.insert(index.min(history.len()), entry);
        }
        self.save(&profile)?;
        let history = &profile.text_history;
        let row = history.iter().position(|other| other.value == value).map(|at| self.row_id(history, at));
        Ok(Changed { row, removed: None, message })
    }
    pub fn import_profile(&mut self, value: Value) -> Result<Value> {
        let fields = value.as_object().ok_or("Invalid utilities import.")?;
        if fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "savedText" | "textHistory" | "usernameHistory"
            )
        }) {
            return Err("Unsupported utilities import field.".into());
        }
        let mut incoming: Profile =
            serde_json::from_value(value).map_err(|_| "Invalid utilities import.")?;
        if incoming
            .saved_text
            .as_ref()
            .is_some_and(|v| v.len() > 100_000)
            || incoming.text_history.len() > 100
            || incoming.username_history.len() > 100
            || incoming
                .text_history
                .iter()
                .chain(&incoming.username_history)
                .any(|e| e.value.len() > 100_000 || !valid_created(&e.created))
        {
            return Err("Invalid utilities import.".into());
        }
        for entry in &mut incoming.text_history {
            entry.label = entry.label.take().map_or(Ok(None), |name| checked_name(&name)).map_err(|_| "Invalid utilities import.")?;
        }
        // Only texts have a name or a mask.
        for entry in &mut incoming.username_history {
            (entry.label, entry.secret) = (None, false);
        }
        let mut profile = self.profile()?;
        if profile.saved_text.is_none() {
            profile.saved_text = incoming.saved_text;
        }
        let mut added = 0;
        for (existing, incoming) in [
            (&mut profile.text_history, incoming.text_history),
            (&mut profile.username_history, incoming.username_history),
        ] {
            for entry in incoming {
                // An import fills free places and pushes nothing out.
                if existing.len() < TEXT_LIMIT && !existing.iter().any(|old| old.value == entry.value) {
                    existing.push(entry);
                    added += 1;
                }
            }
        }
        self.save(&profile)?;
        Ok(
            json!({"added":added,"textHistory":profile.text_history.len(),"usernameHistory":profile.username_history.len()}),
        )
    }
    pub fn execute(&mut self, target: &str, input: Option<&str>) -> Result<Effect> {
        let utility = rustcast_core::builtins::get(target).and_then(|builtin| match builtin.run {
            Run::Utility(utility) => Some(utility),
            _ => None,
        });
        match utility {
            Some(Utility::SetText) => {
                let input = input.ok_or("Enter the text to save.")?;
                if input.len() > 100_000 {
                    return Err("Saved text must be smaller than 100 KB.".into());
                }
                let mut profile = self.profile()?;
                profile.saved_text = Some(input.into());
                let history = &mut profile.text_history;
                let mut entry = Entry::new(input, self.storage.created());
                // The same text again keeps its name and its mask.
                if let Some(old) = history.iter().find(|old| old.value == input) {
                    (entry.label, entry.secret) = (old.label.clone(), old.secret);
                }
                history.retain(|entry| entry.value != input);
                history.insert(0, entry);
                // The oldest text without a name or a mask leaves first. With
                // 100 of those the new text is the only one that can go.
                while history.len() > TEXT_LIMIT {
                    let oldest = history.iter().rposition(|entry| !entry.chosen()).unwrap_or(0);
                    history.remove(oldest);
                }
                let kept = history.first().is_some_and(|entry| entry.value == input);
                self.save(&profile)?;
                Ok(Effect::Saved(if kept {
                    "Text saved"
                } else {
                    "Text saved, but not kept in Text History: all 100 texts there have a name or a mask"
                }))
            }
            Some(Utility::PasteText) => {
                let text = self
                    .profile()?
                    .saved_text
                    .filter(|s| !s.is_empty())
                    .ok_or("Save text first with Set Text… (⌘T).")?;
                Ok(Effect::Paste(text))
            }
            Some(Utility::Password) => {
                let bytes = self.storage.random(24)?;
                if bytes.len() != 24 {
                    return Err("Could not generate a password.".into());
                }
                let text = password(&bytes);
                let entry = Entry::new(text.clone(), self.storage.created());
                Ok(Effect::Copy { text, secret: true, keep: Some(entry) })
            }
            Some(Utility::GenerateUsername)
            | Some(Utility::GeneratePassword)
            | Some(Utility::GenerateCharacters)
            | Some(Utility::GenerateCredentials) => {
                let mut draw = Draw { storage: &mut self.storage, bytes: vec![] };
                let username = match utility {
                    Some(Utility::GenerateUsername) | Some(Utility::GenerateCredentials) => {
                        Some(readable_username(&mut draw)?)
                    }
                    _ => None,
                };
                let password = match utility {
                    Some(Utility::GeneratePassword) | Some(Utility::GenerateCredentials) => {
                        Some(word_password(&mut draw)?)
                    }
                    Some(Utility::GenerateCharacters) => Some(character_password(&mut draw)?),
                    _ => None,
                };
                // One operation may write once (Authority): the username
                // history only for a lone username; with a password, the
                // password history alone, after the copy.
                let created = self.storage.created();
                if let (Some(username), None) = (&username, &password) {
                    let mut profile = self.profile()?;
                    profile.username_history.insert(
                        0,
                        Entry::new(username.clone(), created.clone()),
                    );
                    profile.username_history.truncate(100);
                    self.save(&profile)?;
                }
                let keep = password.clone().map(|value| Entry::new(value, created));
                // Generated values never enter clipboard history, so even a
                // lone username is a concealed copy.
                let secret = true;
                let text = [username, password].into_iter().flatten().collect::<Vec<_>>().join("\n");
                Ok(Effect::Copy { text, secret, keep })
            }
            Some(Utility::Username) => {
                let bytes = self.storage.random(4)?;
                if bytes.len() != 4 {
                    return Err("Could not generate a username.".into());
                }
                let words = [
                    "amber", "atlas", "cedar", "luna", "moss", "north", "raven", "river", "solar",
                    "violet",
                ];
                let text = format!(
                    "{}-{}-{:02x}{:02x}",
                    words[usize::from(bytes[0]) % words.len()],
                    words[usize::from(bytes[1]) % words.len()],
                    bytes[2],
                    bytes[3]
                );
                let mut profile = self.profile()?;
                profile.username_history.insert(
                    0,
                    Entry::new(text.clone(), self.storage.created()),
                );
                profile.username_history.truncate(100);
                self.save(&profile)?;
                Ok(Effect::Copy {
                    text,
                    secret: false,
                    keep: None,
                })
            }
            // One text of a history.
            Some(Utility::History(_)) | None => {
                let token = target
                    .strip_prefix("utility.history:")
                    .ok_or(EXPIRED)?;
                let (typing, token) = match token.strip_prefix("type:") {
                    Some(token) => (true, token),
                    None => (false, token),
                };
                // The file decides, not what was listed: reading it forgets
                // the rows of what is no longer in it.
                let kept = match self.listed(token) {
                    Some((Kind::Text | Kind::Username, _)) => Some(self.profile()?),
                    _ => None,
                };
                let (kind, entry) = self.listed(token).cloned().ok_or(EXPIRED)?;
                if typing {
                    if kind != Kind::Text {
                        return Err("Only Text History entries can be typed.".into());
                    }
                    Ok(Effect::Type(entry.value))
                } else if kind == Kind::Text {
                    let mut profile = kept.ok_or(EXPIRED)?;
                    profile.saved_text = Some(entry.value);
                    self.save(&profile)?;
                    Ok(Effect::Saved("Active text changed"))
                } else {
                    Ok(Effect::Copy {
                        text: entry.value,
                        secret: kind == Kind::Password,
                        keep: None,
                    })
                }
            }
        }
    }
}

/// The start of the ID of every row of a history.
pub const ROW: &str = "utility.history.";
pub const EXPIRED: &str = "This history item expired. Search again.";
fn one_line_name(name: &str) -> Option<String> {
    let name = rustcast_core::clean_title(name);
    (!name.trim().is_empty()).then(|| preview(&name))
}
/// The name to save; none for an empty one.
fn checked_name(name: &str) -> Result<Option<String>> {
    let name = one_line_name(name);
    if name.as_ref().is_some_and(|name| name.graphemes(true).count() > NAME_LIMIT) {
        return Err(format!("{NAME_TOO_LONG} {NAME_LIMIT} characters."));
    }
    Ok(name)
}
pub const NAME_TOO_LONG: &str = "A name can have at most";
/// A text on one line; a long one also says how long it is.
fn described(text: &str) -> String {
    let short = preview(text);
    if short.ends_with('…') && short.graphemes(true).count() > 100 {
        format!("{short} · {} characters", text.graphemes(true).count())
    } else {
        short
    }
}

/// The command that types a history row without changing the saved text,
/// or None for any other row. Only Text History offers it; execution
/// refuses the other kinds.
pub fn type_command(row: &rustcast_core::Command) -> Option<rustcast_core::Command> {
    let token = row.id.strip_prefix(ROW)?;
    if row.target != format!("utility.history:{token}") {
        return None;
    }
    let mut command = row.clone();
    command.target = format!("utility.history:type:{token}");
    Some(command)
}
pub fn preview(text: &str) -> String {
    // Swift splits Characters, not scalars: a whitespace-led composed
    // character (for example SPACE + combining acute) is removed as a whole.
    let mut compact = String::with_capacity(text.len().min(100_000));
    let mut separator = false;
    for grapheme in text.graphemes(true) {
        if grapheme.chars().next().is_some_and(char::is_whitespace) {
            separator = !compact.is_empty();
        } else {
            if separator {
                compact.push(' ');
            }
            compact.push_str(grapheme);
            separator = false;
        }
    }
    if compact.is_empty() {
        return "(empty)".into();
    }
    let mut graphemes = compact.graphemes(true);
    let mut value = graphemes.by_ref().take(100).collect::<String>();
    if graphemes.next().is_some() {
        value.push('…');
    }
    value
}
fn valid_created(value: &str) -> bool {
    // Use the same native formatter/default options as the frozen Swift source,
    // rather than approximating its accepted date grammar with RFC3339.
    objc2::rc::autoreleasepool(|_| {
        objc2_foundation::NSISO8601DateFormatter::new()
            .dateFromString(&objc2_foundation::NSString::from_str(value))
            .is_some()
    })
}
/// 256 short, distinct, easy-to-type words: one secure byte picks one.
const WORDS: [&str; 256] = [
    "acorn", "amber", "anchor", "apple", "apron", "arch", "arrow", "aspen", "atlas", "autumn",
    "badge", "bakery", "bamboo", "banjo", "barley", "basil", "beacon", "bean", "beaver",
    "berry", "birch", "bison", "blossom", "bluff", "bonsai", "border", "breeze", "brick",
    "bridge", "brook", "bubble", "bucket", "bugle", "butter", "cabin", "cactus", "camel",
    "candle", "canoe", "canyon", "carbon", "cargo", "carrot", "castle", "cedar", "cello",
    "cherry", "chess", "cider", "cinder", "citrus", "clover", "cobalt", "cocoa", "comet",
    "copper", "coral", "cotton", "coyote", "crane", "crater", "cricket", "crystal", "cypress",
    "daisy", "dawn", "delta", "denim", "desert", "dolphin", "dove", "dragon", "drum", "dune",
    "eagle", "easel", "echo", "elbow", "ember", "emerald", "falcon", "fable", "feather",
    "fennel", "fern", "fiddle", "fig", "finch", "fjord", "flame", "flint", "forest", "fossil",
    "fox", "frost", "galaxy", "garden", "garnet", "gecko", "geyser", "ginger", "glacier",
    "globe", "gopher", "granite", "grape", "gravel", "grove", "guitar", "hammock", "harbor",
    "harvest", "hazel", "heron", "hickory", "honey", "horizon", "hornet", "iris", "island",
    "ivory", "jasmine", "jelly", "juniper", "kayak", "kettle", "kiwi", "koala", "ladder",
    "lagoon", "lantern", "laurel", "lemon", "lily", "lime", "linen", "lizard", "lobster",
    "lotus", "lumen", "lynx", "magnet", "mango", "maple", "marble", "meadow", "melon",
    "meteor", "mint", "mist", "mocha", "moose", "mosaic", "moss", "nectar", "nickel", "nutmeg",
    "oak", "oasis", "ocean", "olive", "onyx", "orbit", "orchid", "otter", "owl", "paddle",
    "panda", "papaya", "parrot", "pastel", "peach", "pebble", "pecan", "pepper", "pigeon",
    "pine", "pixel", "planet", "plum", "polar", "poppy", "prairie", "pumpkin", "quartz",
    "quill", "rabbit", "radar", "raven", "reef", "ribbon", "river", "robin", "rocket",
    "saddle", "saffron", "salmon", "satin", "shadow", "shell", "sierra", "silver", "slate",
    "sparrow", "spruce", "squid", "stone", "summit", "sunset", "swan", "tango", "thistle",
    "thunder", "tiger", "timber", "topaz", "tulip", "tundra", "turtle", "umber", "valley",
    "velvet", "violet", "walnut", "walrus", "willow", "window", "winter", "wolf", "yarrow",
    "zebra", "zephyr", "zinnia", "basin", "bramble", "cashew", "chalk", "cliff", "cloud",
    "ferry", "glade", "harp", "hedge", "jade", "kelp", "lilac", "lark", "mesa", "nova", "opal",
    "pearl", "quail", "rain", "sage", "tide", "wren",
];

/// Readable generators (#2038). Every draw is unbiased: bytes outside the
/// largest multiple of the range are skipped.
struct Draw<'a, S: Storage> {
    storage: &'a mut S,
    bytes: Vec<u8>,
}
impl<S: Storage> Draw<'_, S> {
    fn byte(&mut self) -> Result<u8> {
        if self.bytes.is_empty() {
            // The Keychain-backed storage serves 24-byte requests.
            self.bytes = self.storage.random(24)?;
            if self.bytes.len() != 24 {
                return Err("Could not generate a random value.".into());
            }
        }
        Ok(self.bytes.pop().expect("refilled"))
    }
    /// A uniform value in 0..range (range ≤ 256).
    fn below(&mut self, range: u16) -> Result<u16> {
        let limit = 256 - 256 % range;
        loop {
            let value = u16::from(self.byte()?);
            if value < limit {
                return Ok(value % range);
            }
        }
    }
    fn word(&mut self) -> Result<&'static str> {
        Ok(WORDS[usize::from(self.byte()?)])
    }
    fn digits(&mut self, count: usize) -> Result<String> {
        (0..count)
            .map(|_| Ok(char::from(b'0' + self.below(10)? as u8)))
            .collect()
    }
}
fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}
const GAMER_ADJECTIVES: [&str; 64] = [
    "Arctic", "Atomic", "Blazing", "Bold", "Brave", "Chaos", "Cosmic", "Crimson", "Cyber",
    "Dark", "Dire", "Electric", "Epic", "Feral", "Fierce", "Frozen", "Ghost", "Golden", "Grim",
    "Hyper", "Iron", "Lethal", "Lone", "Lunar", "Mad", "Mega", "Mighty", "Mystic", "Neon",
    "Night", "Nova", "Phantom", "Pixel", "Primal", "Quantum", "Rapid", "Rebel", "Rogue",
    "Royal", "Ruthless", "Savage", "Scarlet", "Shadow", "Silent", "Sly", "Sonic", "Spectral",
    "Steel", "Storm", "Swift", "Thunder", "Titan", "Toxic", "Turbo", "Ultra", "Venom",
    "Vicious", "Void", "Wicked", "Wild", "Wired", "Xeno", "Zen", "Zero",
];
const GAMER_NOUNS: [&str; 64] = [
    "Archer", "Assassin", "Bandit", "Beast", "Blade", "Bolt", "Brawler", "Cobra", "Comet",
    "Corsair", "Coyote", "Dagger", "Demon", "Dragon", "Drifter", "Eagle", "Falcon", "Fang",
    "Fox", "Gamer", "Wraith", "Giant", "Gladiator", "Golem", "Griffin", "Hawk", "Hornet",
    "Hunter", "Hydra", "Jaguar", "Joker", "Knight", "Kraken", "Lancer", "Legend", "Lion",
    "Lynx", "Mage", "Mamba", "Maverick", "Monk", "Ninja", "Nomad", "Outlaw", "Panther",
    "Phoenix", "Pirate", "Raider", "Ranger", "Raven", "Reaper", "Rider", "Rocket", "Ronin",
    "Samurai", "Shark", "Sniper", "Spartan", "Specter", "Striker", "Tiger", "Viking", "Viper",
    "Wolf",
];
/// ShadowViper42: a gamer tag of letters and digits only, from 64 adjectives,
/// 64 nouns and two digits (about 19 bits; a name, not a secret).
fn readable_username<S: Storage>(draw: &mut Draw<'_, S>) -> Result<String> {
    let adjective = GAMER_ADJECTIVES[usize::from(draw.below(64)?)];
    let noun = GAMER_NOUNS[usize::from(draw.below(64)?)];
    Ok(format!("{adjective}{noun}{}", draw.digits(2)?))
}
/// Cedar-River-Moss-Atlas-47: four words (32 bits) and two digits, with
/// capitals, digits and a separator for sites that ask for them. Kept short to
/// type; the character password is the stronger choice.
fn word_password<S: Storage>(draw: &mut Draw<'_, S>) -> Result<String> {
    let mut parts = (0..4)
        .map(|_| draw.word().map(capitalized))
        .collect::<Result<Vec<_>>>()?;
    parts.push(draw.digits(2)?);
    Ok(parts.join("-"))
}
/// k7pm-x3rt-9vqd-h2wn: 16 characters from 31 that cannot be confused
/// (no 0/o, 1/l/i), about 79 bits.
const CHARACTERS: &[u8; 31] = b"abcdefghjkmnpqrstuvwxyz23456789";
fn character_password<S: Storage>(draw: &mut Draw<'_, S>) -> Result<String> {
    let mut groups = vec![];
    for _ in 0..4 {
        let group = (0..4)
            .map(|_| Ok(char::from(CHARACTERS[usize::from(draw.below(31)?)])))
            .collect::<Result<String>>()?;
        groups.push(group);
    }
    Ok(groups.join("-"))
}
fn password(bytes: &[u8]) -> String {
    // Exactly24 secure bytes encode to32 URL-safe characters, without padding.
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(32);
    for chunk in bytes.chunks_exact(3) {
        let value = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        for shift in [18, 12, 6, 0] {
            out.push(char::from(ALPHABET[((value >> shift) & 63) as usize]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Memory {
        profile: Option<Vec<u8>>,
        fail_write: bool,
        fail_random: bool,
    }
    impl Storage for Memory {
        fn read_profile(&mut self) -> Result<Option<Vec<u8>>> {
            Ok(self.profile.clone())
        }
        fn save_profile(&mut self, bytes: &[u8]) -> Result<()> {
            if self.fail_write {
                return Err("owned publication failed".into());
            }
            self.profile = Some(bytes.into());
            Ok(())
        }
        fn random(&mut self, count: usize) -> Result<Vec<u8>> {
            if self.fail_random {
                Err("owned secure random failed".into())
            } else {
                Ok((0..count).map(|n| n as u8).collect())
            }
        }
        fn created(&mut self) -> String {
            "2026-11-01T12:34:56Z".into()
        }
        fn title_matches(&self, title: &str, query: &str) -> bool {
            title.to_lowercase().contains(&query.to_lowercase())
        }
    }
    #[test]
    fn legacy_profile_import_preserves_active_text_order_and_invalid_bytes() {
        let mut utilities = Utilities::new(Memory::default());
        utilities
            .execute("utility-set-text", Some("current"))
            .unwrap();
        let incoming = json!({"savedText":"incoming","textHistory":[{"value":"current","created":"2026-10-31T00:00:00Z"},{"value":"earlier","created":"2026-10-30T00:00:00Z"}],"usernameHistory":[]});
        assert_eq!(utilities.import_profile(incoming).unwrap()["added"], 1);
        let profile = utilities.profile().unwrap();
        assert_eq!(profile.saved_text.as_deref(), Some("current"));
        assert_eq!(
            profile
                .text_history
                .iter()
                .map(|e| e.value.as_str())
                .collect::<Vec<_>>(),
            ["current", "earlier"]
        );
        let before = utilities.storage.profile.clone();
        assert!(utilities.import_profile(json!({"textHistory":[]})).is_err());
        assert_eq!(utilities.storage.profile, before);
        assert!(utilities
            .import_profile(json!({"passwordHistory":[]}))
            .is_err());
        assert_eq!(utilities.storage.profile, before);
        utilities.storage.profile = Some(b"{broken legacy data".to_vec());
        assert!(utilities
            .execute("utility-set-text", Some("replacement"))
            .is_err());
        assert_eq!(
            utilities.storage.profile.as_deref(),
            Some(b"{broken legacy data".as_slice())
        );
    }
    #[test]
    fn password_is_concealed_kept_after_the_copy_and_never_in_metadata() {
        let mut utilities = Utilities::new(Memory::default());
        let Effect::Copy { text, secret, keep: Some(entry) } = utilities.execute("utility-password", None).unwrap()
        else {
            panic!("copy effect missing")
        };
        assert!(secret);
        assert_eq!(text, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX");
        assert!(utilities.storage.profile.is_none() && entry.value == text);
        assert!(utilities.commands("password-history", "").is_err());
        let rows = utilities.password_commands(vec![entry], "").unwrap();
        let metadata = serde_json::to_string(&rows).unwrap();
        assert!(!metadata.contains(&text));
        assert_eq!(rows[0].title, "Password · 2026-11-01T12:34:56Z");
        assert!(matches!(
            utilities.execute(&rows[0].target, None).unwrap(),
            Effect::Copy { secret: true, keep: None, .. }
        ));
        utilities.storage.fail_random = true;
        assert!(utilities.execute("utility-password", None).is_err());
    }
    #[test]
    fn every_command_that_makes_a_password_keeps_it() {
        for builtin in rustcast_core::builtins::ALL.iter().filter(|b| matches!(b.run, Run::Utility(_))) {
            let kept = matches!(Utilities::new(Memory::default()).execute(builtin.target, Some("text")), Ok(Effect::Copy { keep: Some(_), .. }));
            assert_eq!(makes_password(builtin.target), kept, "{}", builtin.target);
        }
    }
    #[test]
    fn history_selection_expires_on_same_kind_refresh_and_keeps_other_kind() {
        let mut utilities = Utilities::new(Memory::default());
        utilities
            .execute("utility-set-text", Some("first"))
            .unwrap();
        let target = utilities.commands("text-history", "").unwrap()[0]
            .target
            .clone();
        utilities.execute("utility-username", None).unwrap();
        utilities.commands("username-history", "").unwrap();
        assert!(utilities.execute(&target, None).is_ok());
        utilities.commands("text-history", "missing").unwrap();
        assert!(utilities.execute(&target, None).is_err());
    }
    #[test]
    fn a_text_history_entry_types_without_changing_the_saved_text() {
        let mut utilities = Utilities::new(Memory::default());
        utilities.execute("utility-set-text", Some("NL91 ABNA 0417 1643 00")).unwrap();
        utilities.execute("utility-set-text", Some("Main Street 1")).unwrap();
        let long = "x".repeat(150);
        utilities.execute("utility-set-text", Some(&long)).unwrap();
        let rows = utilities.commands("text-history", "").unwrap();
        assert_eq!(rows[0].title, format!("{}… · 150 characters", "x".repeat(100)));
        assert!(rows.iter().all(|row| type_command(row).is_some()));
        let older = type_command(&rows[2]).unwrap();
        assert!(older.target.starts_with("utility.history:type:"));
        match utilities.execute(&older.target, None).unwrap() {
            Effect::Type(text) => assert!(text == "NL91 ABNA 0417 1643 00"),
            _ => panic!("expected a type effect"),
        }
        match utilities.execute("utility-paste-text", None).unwrap() {
            Effect::Paste(text) => assert!(text == long, "saved text is unchanged"),
            _ => panic!("expected paste effect"),
        }
        utilities.execute("utility-username", None).unwrap();
        let usernames = utilities.commands("username-history", "").unwrap();
        let forged = type_command(&usernames[0]).unwrap();
        assert!(utilities.execute(&forged.target, None).is_err(), "only text rows type");
        utilities.execute("utility-set-text", Some("Wait…")).unwrap();
        assert_eq!(utilities.commands("text-history", "").unwrap()[0].title, "Wait…");
    }
    #[test]
    fn readable_generators_use_words_or_unambiguous_groups_and_conceal_passwords() {
        let mut utilities = Utilities::new(Memory::default());
        let mut kept = vec![];
        let mut copy = |effect: Effect| match effect {
            Effect::Copy { text, secret, keep } => {
                kept.extend(keep.map(|entry| entry.value));
                (text, secret)
            }
            _ => panic!("expected a copy"),
        };
        let (username, secret) = copy(utilities.execute("utility-generate-username", None).unwrap());
        assert_eq!(username, "LunarGladiator10");
        assert!(username.chars().all(|c| c.is_ascii_alphanumeric()), "a gamer tag has no separators");
        assert!(secret, "generated values stay out of clipboard history");
        let (password, secret) = copy(utilities.execute("utility-generate-password", None).unwrap());
        assert_eq!(password, "Bluff-Blossom-Bison-Birch-98");
        assert!(secret);
        let (characters, secret) =
            copy(utilities.execute("utility-generate-password-characters", None).unwrap());
        assert_eq!(characters, "2zyx-wvut-srqp-nmkj");
        assert!(secret);
        assert!(!characters.contains(['0', '1', 'o', 'l', 'i']));
        let (both, secret) = copy(utilities.execute("utility-generate-credentials", None).unwrap());
        assert!(secret, "a username with its password is concealed too");
        let lines: Vec<&str> = both.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(!lines[0].contains('-'));
        assert_eq!(lines[1].split('-').count(), 5, "four words and two digits");
        // Both histories keep what was generated; passwords stay out of the profile.
        let profile: Profile = serde_json::from_slice(utilities.storage.profile.as_ref().unwrap()).unwrap();
        assert_eq!(profile.username_history.len(), 1, "only the lone username: one write per operation");
        let stored = serde_json::to_string(&profile.username_history).unwrap();
        assert!(!stored.contains(&password) && !stored.contains(lines[1]));
        assert!(kept == [password.as_str(), characters.as_str(), lines[1]]);
        assert!(WORDS.iter().all(|w| w.len() <= 8 && w.chars().all(|c| c.is_ascii_lowercase())));
        assert_eq!(WORDS.iter().collect::<std::collections::HashSet<_>>().len(), 256);
        for list in [&GAMER_ADJECTIVES, &GAMER_NOUNS] {
            assert_eq!(list.iter().collect::<std::collections::HashSet<_>>().len(), 64);
            assert!(list.iter().all(|w| w.len() <= 9 && w.chars().all(|c| c.is_ascii_alphabetic())));
        }
        assert!(GAMER_NOUNS.iter().all(|noun| !GAMER_ADJECTIVES.contains(noun)), "no GhostGhost tags");
        let failing = Memory { fail_random: true, ..Memory::default() };
        assert!(Utilities::new(failing).execute("utility-generate-credentials", None).is_err());
        // Credentials never touch the profile, so a broken one does not matter.
        let broken = Memory { profile: Some(b"broken".to_vec()), ..Memory::default() };
        let mut broken = Utilities::new(broken);
        assert!(broken.execute("utility-generate-credentials", None).is_ok());
        assert!(broken.storage.profile.as_deref() == Some(&b"broken"[..]));
    }
    #[test]
    fn preview_counts_graphemes_and_collapses_whitespace() {
        let text = "👩‍👩‍👧‍👦".repeat(101);
        assert_eq!(preview(&text), format!("{}…", "👩‍👩‍👧‍👦".repeat(100)));
        assert_eq!(preview(" \n\t "), "(empty)");
        assert_eq!(preview(" a\n b\t c "), "a b c");
        assert_eq!(preview("a \u{301}b"), "a b");
    }

    #[test]
    fn original_utility_acceptance_scenarios_remain_in_rust() {
        fn assert_paste(effect: Effect, expected: &str) {
            match effect {
                Effect::Paste(value) => assert!(value == expected, "paste output mismatch"),
                _ => panic!("expected paste effect"),
            }
        }
        fn assert_copy(effect: Effect, expected: &str, secret: bool) {
            match effect {
                Effect::Copy {
                    text,
                    secret: actual,
                    ..
                } => {
                    assert!(text == expected, "copy output mismatch");
                    assert_eq!(actual, secret);
                }
                _ => panic!("expected copy effect"),
            }
        }
        let old = Entry::new("fixture-old-password", "2000-01-01T00:00:00Z");
        let mut utilities = Utilities::new(Memory::default());

        let missing = utilities.execute("utility-paste-text", None).err().unwrap();
        assert!(missing.contains("Set Text"));
        utilities
            .execute("utility-set-text", Some("first\nline"))
            .unwrap();
        utilities
            .execute("utility-set-text", Some("second"))
            .unwrap();
        utilities
            .execute("utility-set-text", Some("first\nline"))
            .unwrap();
        let text = utilities.commands("text-history", "").unwrap();
        assert_eq!(text.len(), 2);
        assert_eq!(text[0].title, "first line");
        utilities.execute(&text[1].target, None).unwrap();
        assert_paste(
            utilities.execute("utility-paste-text", None).unwrap(),
            "second",
        );

        let persisted_profile = utilities.storage.profile.clone();
        let mut reopened = Utilities::new(Memory {
            profile: persisted_profile,
            ..Memory::default()
        });
        assert_paste(
            reopened.execute("utility-paste-text", None).unwrap(),
            "second",
        );

        let Effect::Copy { text, secret: true, keep: Some(entry) } =
            utilities.execute("utility-password", None).unwrap()
        else {
            panic!("expected a concealed copy that is kept")
        };
        assert!(text == "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX" && entry.value == text);
        let stored = encode_passwords(&[entry, old]).unwrap();
        let passwords = decode_passwords(Some(stored)).unwrap();
        let password_commands = utilities.password_commands(passwords, "").unwrap();
        let payload = serde_json::to_string(&password_commands).unwrap();
        assert!(!payload.contains("fixture-old-password"));
        assert!(!payload.contains("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"));
        assert_copy(
            utilities
                .execute(&password_commands[1].target, None)
                .unwrap(),
            "fixture-old-password",
            true,
        );

        assert_copy(
            utilities.execute("utility-username", None).unwrap(),
            "amber-atlas-0203",
            false,
        );
        assert_eq!(
            utilities
                .commands("username-history", "amber")
                .unwrap()
                .len(),
            1
        );

        assert!(decode_passwords(Some(b"malformed".to_vec())).err().unwrap().contains("preserved"));

        let stamp = "2026-10-25T00:00:00Z";
        let imported = utilities.import_profile(json!({"savedText":"older imported text","textHistory":[{"value":"imported history","created":stamp}],"usernameHistory":[]})).unwrap();
        assert_eq!(imported["added"], 1);
        let replay = utilities.import_profile(json!({"textHistory":[{"value":"imported history","created":stamp}],"usernameHistory":[]})).unwrap();
        assert_eq!(replay["added"], 0);
        assert_paste(
            utilities.execute("utility-paste-text", None).unwrap(),
            "second",
        );

        let profile = utilities.storage.profile.as_ref().unwrap();
        assert!(!String::from_utf8_lossy(profile).contains("password"));
        assert!(!String::from_utf8_lossy(profile).contains("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"));
    }

    const PRIVATE: &str = "Quiet Harbour 77";
    fn row(utilities: &mut Utilities<Memory>, query: &str, at: usize) -> String {
        utilities.commands_for(Caller::Launcher, "text-history", query).unwrap()[at].id.clone()
    }
    /// Three texts, oldest first; the first is masked.
    fn with_a_masked_text(name: &str) -> Utilities<Memory> {
        let mut utilities = Utilities::new(Memory::default());
        for text in [PRIVATE, "Plain words", "Last words"] {
            utilities.execute("utility-set-text", Some(text)).unwrap();
        }
        let row = row(&mut utilities, "", 2);
        utilities.change(TextChange::Mask { row: row.clone(), masked: true }).unwrap();
        utilities.change(TextChange::Name { row, name: name.into() }).unwrap();
        utilities
    }
    #[test]
    fn a_masked_text_shows_its_name_or_length_and_is_only_found_by_its_name() {
        for name in ["", "Mooring place"] {
            let mut utilities = with_a_masked_text(name);
            let rows = utilities.commands_for(Caller::Launcher, "text-history", "").unwrap();
            assert_eq!(rows[2].title, if name.is_empty() { "•••• · 16 characters" } else { name });
            let note = utilities.notes().remove(&rows[2].id).unwrap();
            assert_eq!(note.subtitle.as_deref(), (!name.is_empty()).then_some("•••• · 16 characters"));
            assert!(note.masked);
            let shown = format!("{} {:?}", serde_json::to_string(&rows).unwrap(), utilities.notes());
            assert!(!shown.contains("Quiet") && !shown.contains("Harbour"));
            for query in ["Quiet", "77", "••••", "16", "characters"] {
                assert!(utilities.commands("text-history", query).unwrap().is_empty(), "{query}");
            }
            assert_eq!(utilities.commands("text-history", "mooring").unwrap().len(), usize::from(!name.is_empty()));
            // Using it still uses the text itself.
            let rows = utilities.commands("text-history", "").unwrap();
            assert!(matches!(utilities.execute(&type_command(&rows[2]).unwrap().target, None).unwrap(), Effect::Type(text) if text == PRIVATE));
            utilities.execute(&rows[2].target, None).unwrap();
            assert!(matches!(utilities.execute("utility-paste-text", None).unwrap(), Effect::Paste(text) if text == PRIVATE));
        }
    }
    #[test]
    fn a_named_text_that_is_not_masked_shows_both_and_is_found_by_both() {
        let mut utilities = with_a_masked_text("Mooring place");
        let id = row(&mut utilities, "", 2);
        utilities.change(TextChange::Mask { row: id.clone(), masked: false }).unwrap();
        for query in ["mooring", "harbour"] {
            let rows = utilities.commands_for(Caller::Launcher, "text-history", query).unwrap();
            assert_eq!((rows.len(), rows[0].title.as_str()), (1, "Mooring place"), "{query}");
            assert_eq!(utilities.notes()[&rows[0].id].subtitle.as_deref(), Some(PRIVATE));
        }
        let long = "a".repeat(NAME_LIMIT + 1);
        let error = utilities.change(TextChange::Name { row: id.clone(), name: long }).err().unwrap();
        assert!(error.starts_with(NAME_TOO_LONG));
        utilities.change(TextChange::Name { row: id, name: " \n ".into() }).unwrap();
        assert_eq!(utilities.commands("text-history", "").unwrap()[2].title, PRIVATE);
        // Without a name or a mask the file is what it always was.
        let stored = String::from_utf8(utilities.storage.profile.clone().unwrap()).unwrap();
        assert!(!stored.contains("label") && !stored.contains("secret"), "{stored}");
    }
    #[test]
    fn row_ids_say_nothing_about_the_text() {
        let ids = |text: &str| {
            let mut utilities = Utilities::new(Memory::default());
            utilities.execute("utility-set-text", Some(text)).unwrap();
            let id = row(&mut utilities, "", 0);
            utilities.change(TextChange::Mask { row: id.clone(), masked: true }).unwrap();
            assert_eq!(row(&mut utilities, "", 0), id, "masking keeps the row");
            id
        };
        assert_eq!(ids(PRIVATE), ids("Another text"));
    }
    #[test]
    fn another_search_takes_nothing_from_the_launcher() {
        let mut utilities = with_a_masked_text("Mooring place");
        let id = row(&mut utilities, "", 2);
        assert_eq!(utilities.commands("text-history", "plain").unwrap().len(), 1);
        assert_eq!(utilities.notes().len(), 3);
        utilities.change(TextChange::Name { row: id.clone(), name: "Harbour office".into() }).unwrap();
        // And the other way around.
        let outside = utilities.commands("text-history", "office").unwrap()[0].target.clone();
        row(&mut utilities, "plain", 0);
        assert!(matches!(utilities.execute(&outside, None).unwrap(), Effect::Saved(_)));
        assert!(utilities.change(TextChange::Name { row: "utility.history.0".into(), name: "a".into() }).is_err());
    }
    /// Every text of this storage has the same second as its time.
    #[test]
    fn a_row_id_is_never_given_to_another_text() {
        let mut utilities = Utilities::new(Memory::default());
        for text in ["first", "second", "third"] {
            utilities.execute("utility-set-text", Some(text)).unwrap();
        }
        let old = utilities.commands_for(Caller::Launcher, "text-history", "").unwrap();
        // The list moves up under the rows that are on screen.
        utilities.change(TextChange::Delete { row: old[0].id.clone() }).unwrap();
        utilities.execute("utility-set-text", Some("newest")).unwrap();
        let new = utilities.commands_for(Caller::Launcher, "text-history", "").unwrap();
        assert_eq!(new.iter().map(|row| row.title.as_str()).collect::<Vec<_>>(), ["newest", "second", "first"]);
        assert_eq!((&new[1].id, &new[2].id), (&old[1].id, &old[2].id), "a text keeps its row");
        assert!(old.iter().all(|row| row.id != new[0].id), "a new text gets a new one");
        // Deleting the row that showed the third text does not hit another one.
        assert!(utilities.change(TextChange::Delete { row: old[0].id.clone() }).is_err());
        assert_eq!(utilities.commands("text-history", "").unwrap().len(), 3);
        utilities.change(TextChange::Delete { row: old[2].id.clone() }).unwrap();
        assert_eq!(utilities.commands("text-history", "").unwrap().iter().map(|row| row.title.as_str()).collect::<Vec<_>>(), ["newest", "second"]);
    }
    /// Deleted, removed by another process, and pushed out by the limit.
    #[test]
    fn a_text_that_left_the_file_is_not_used_and_not_kept_in_memory() {
        for way in ["delete", "outside", "limit"] {
            let mut utilities = with_a_masked_text("");
            let outside = utilities.commands("text-history", "").unwrap();
            let launcher = utilities.commands_for(Caller::Launcher, "text-history", "").unwrap();
            let (used, stays) = (&outside[1], &outside[2]);
            let mut removed = None;
            match way {
                "delete" => removed = utilities.change(TextChange::Delete { row: launcher[1].id.clone() }).unwrap().removed,
                "outside" => {
                    let mut file = utilities.profile().unwrap();
                    file.text_history.remove(1);
                    utilities.storage.profile = Some(serde_json::to_vec(&file).unwrap());
                }
                _ => (0..TEXT_LIMIT).for_each(|index| drop(utilities.execute("utility-set-text", Some(&format!("text {index}"))).unwrap())),
            }
            let before = utilities.storage.profile.clone();
            for target in [&used.target, &type_command(used).unwrap().target] {
                assert_eq!(utilities.execute(target, None).err().unwrap(), EXPIRED, "{way}");
            }
            assert!(utilities.storage.profile == before, "{way}");
            assert!(utilities.selected.iter().all(|rows| rows.values().all(|(_, entry)| entry.value != "Plain words")), "{way}");
            assert!(utilities.gone.lock().unwrap().contains(&used.id), "{way}");
            // The other rows still work, and undo gives the row back.
            assert!(matches!(utilities.execute(&type_command(stays).unwrap().target, None).unwrap(), Effect::Type(text) if text == PRIVATE));
            if let Some(removed) = removed {
                utilities.change(TextChange::Restore(removed)).unwrap();
                assert_eq!(utilities.commands("text-history", "plain").unwrap()[0].id, used.id);
                assert!(matches!(utilities.execute(&used.target, None).unwrap(), Effect::Saved(_)));
            }
        }
    }
    #[test]
    fn undo_in_a_full_history_says_what_it_costs() {
        let mut utilities = with_a_masked_text("Mooring place");
        for index in 3..TEXT_LIMIT {
            utilities.execute("utility-set-text", Some(&format!("text {index}"))).unwrap();
        }
        let id = row(&mut utilities, "", 0);
        let removed = utilities.change(TextChange::Delete { row: id }).unwrap().removed.unwrap();
        // There is room: nothing is lost and nothing is said.
        let changed = utilities.change(TextChange::Restore(removed.clone())).unwrap();
        assert_eq!(changed.message, "Text is back.");
        let id = row(&mut utilities, "", 0);
        utilities.change(TextChange::Delete { row: id }).unwrap();
        utilities.execute("utility-set-text", Some("in its place")).unwrap();
        let changed = utilities.change(TextChange::Restore(removed)).unwrap();
        assert_eq!(changed.message, "Text is back. The history was full, so the oldest text without a name or a mask is gone.");
        let history = utilities.profile().unwrap().text_history;
        assert!(history.len() == TEXT_LIMIT && !history.iter().any(|entry| entry.value == "Plain words"));
        assert!(history.last().unwrap().value == PRIVATE, "a text with a name stays");
    }
    #[test]
    fn deleting_the_text_of_paste_text_clears_it_and_undo_brings_both_back() {
        let mut utilities = with_a_masked_text("Mooring place");
        let rows = utilities.commands("text-history", "").unwrap();
        utilities.execute(&rows[2].target, None).unwrap();
        let before = utilities.storage.profile.clone();
        let ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        let changed = utilities.change(TextChange::Delete { row: rows[2].id.clone() }).unwrap();
        assert_eq!(changed.message, "“Mooring place” deleted. Paste Text has no text now.");
        let removed = changed.removed.unwrap();
        assert_eq!(removed.label(), "Delete “Mooring place”");
        assert!(!format!("{removed:?}").contains("Quiet"));
        assert!(!String::from_utf8(utilities.storage.profile.clone().unwrap()).unwrap().contains("Quiet"));
        assert!(utilities.execute("utility-paste-text", None).is_err());
        // The row is gone: a second delete of it takes nothing else away.
        assert!(utilities.change(TextChange::Delete { row: rows[2].id.clone() }).is_err());
        utilities.change(TextChange::Restore(removed.clone())).unwrap();
        assert!(utilities.storage.profile == before, "name, mask, place and Paste Text are back");
        assert_eq!(utilities.commands("text-history", "").unwrap().iter().map(|row| row.id.clone()).collect::<Vec<_>>(), ids);
        // Another text for Paste Text stays, and nothing is doubled.
        let id = row(&mut utilities, "", 2);
        utilities.change(TextChange::Delete { row: id }).unwrap();
        utilities.execute("utility-set-text", Some(PRIVATE)).unwrap();
        utilities.execute("utility-set-text", Some("Newest words")).unwrap();
        utilities.change(TextChange::Restore(removed)).unwrap();
        let profile = utilities.profile().unwrap();
        assert_eq!(profile.saved_text.as_deref(), Some("Newest words"));
        let again: Vec<_> = profile.text_history.iter().filter(|entry| entry.value == PRIVATE).collect();
        assert!(again.len() == 1 && again[0].secret && again[0].name().as_deref() == Some("Mooring place"));
        // A text without a name is called Text.
        let id = row(&mut utilities, "plain", 0);
        let changed = utilities.change(TextChange::Delete { row: id }).unwrap();
        assert_eq!((changed.message.as_str(), changed.removed.unwrap().label().as_str()), ("Text deleted.", "Delete Text"));
    }
    #[test]
    fn a_chosen_text_outlives_the_limit_and_the_same_text_keeps_its_name_and_mask() {
        let mut utilities = with_a_masked_text("Mooring place");
        for index in 0..TEXT_LIMIT + 5 {
            utilities.execute("utility-set-text", Some(&format!("text {index}"))).unwrap();
        }
        let history = utilities.profile().unwrap().text_history;
        assert_eq!(history.len(), TEXT_LIMIT);
        assert!(history.last().unwrap().value == PRIVATE && !history.iter().any(|entry| entry.value == "Last words"));
        utilities.execute("utility-set-text", Some(PRIVATE)).unwrap();
        let history = utilities.profile().unwrap().text_history;
        assert!(history.len() == TEXT_LIMIT && history[0].value == PRIVATE && history[0].secret && history[0].label.is_some());
        // Nothing is left that may go: the new text only becomes the saved one.
        let mut full = utilities.profile().unwrap();
        full.text_history.iter_mut().for_each(|entry| entry.secret = true);
        utilities.save(&full).unwrap();
        let removed = { let id = row(&mut utilities, "", 5); utilities.change(TextChange::Delete { row: id }).unwrap().removed.unwrap() };
        utilities.execute("utility-set-text", Some("takes the free place")).unwrap();
        let Effect::Saved(said) = utilities.execute("utility-set-text", Some(PRIVATE)).unwrap() else { panic!("not saved") };
        assert_eq!(said, "Text saved");
        utilities.change(TextChange::Restore(removed)).unwrap();
        let Effect::Saved(said) = utilities.execute("utility-set-text", Some("one too many")).unwrap() else { panic!("not saved") };
        assert!(said.contains("not kept in Text History"), "{said}");
        let profile = utilities.profile().unwrap();
        assert_eq!((profile.saved_text.as_deref(), profile.text_history.len()), (Some("one too many"), TEXT_LIMIT));
        assert!(!profile.text_history.iter().any(|entry| entry.value == "one too many"));
        // An import does not push anything out either.
        let import = json!({"textHistory":[{"value":"imported","created":"2026-10-25T00:00:00Z","label":"Own"}],"usernameHistory":[]});
        assert_eq!(utilities.import_profile(import).unwrap()["added"], 0);
    }
    #[test]
    fn an_import_keeps_names_and_masks_of_texts_only() {
        let mut utilities = Utilities::new(Memory::default());
        let entry = json!({"value":PRIVATE,"created":"2026-10-25T00:00:00Z","label":" Mooring\nplace ","secret":true});
        utilities.import_profile(json!({"textHistory":[entry],"usernameHistory":[entry]})).unwrap();
        let profile = utilities.profile().unwrap();
        assert!(profile.text_history[0].secret && profile.text_history[0].label.as_deref() == Some("Mooring place"));
        assert!(!profile.username_history[0].chosen());
        let long = json!({"value":"a","created":"2026-10-25T00:00:00Z","label":"a".repeat(NAME_LIMIT + 1)});
        assert_eq!(utilities.import_profile(json!({"textHistory":[long],"usernameHistory":[]})).err().unwrap(), "Invalid utilities import.");
    }
    /// The entry and the profile as version 0.8.26 has them.
    #[derive(Serialize, Deserialize)]
    struct OldEntry {
        value: String,
        created: String,
    }
    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct OldProfile {
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_text: Option<String>,
        text_history: Vec<OldEntry>,
        username_history: Vec<OldEntry>,
    }
    #[test]
    fn an_older_version_reads_the_file_and_drops_names_and_masks_when_it_saves() {
        let mut utilities = with_a_masked_text("Mooring place");
        let old: OldProfile = serde_json::from_slice(utilities.storage.profile.as_ref().unwrap()).unwrap();
        assert!(old.text_history.len() == 3 && old.text_history[2].value == PRIVATE, "it shows the text itself");
        utilities.storage.profile = Some(serde_json::to_vec(&old).unwrap());
        let profile = utilities.profile().unwrap();
        assert!(profile.text_history.len() == 3 && !profile.text_history.iter().any(Entry::chosen));
    }
}
