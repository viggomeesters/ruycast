//! Utilities domain. The serialized host owns this value; native effects and
//! Keychain access are injected so tests never inspect a personal pasteboard or
//! password entry. Password values never enter command metadata.
use rustcast_core::{
    builtins::{History, Run, Utility},
    Command,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: usize = 12_000_000;
pub const KEYCHAIN_SERVICE: &str = "viggo-raycast-utilities";
pub const KEYCHAIN_ACCOUNT: &str = "password-history";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub value: String,
    pub created: String,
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
    fn read_passwords(&mut self) -> Result<Option<Vec<u8>>>;
    fn save_passwords(&mut self, bytes: &[u8]) -> Result<()>;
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
    Copy { text: String, secret: bool },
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
            50
        } else {
            100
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

pub struct Utilities<S> {
    storage: S,
    selected: HashMap<String, (Kind, Entry)>,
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
            selected: HashMap::new(),
        }
    }
    pub fn take_publication_warning(&mut self) -> Option<String> {
        self.storage.take_publication_warning()
    }
    fn profile(&mut self) -> Result<Profile> {
        let Some(bytes) = self.storage.read_profile()? else {
            return Ok(Profile::default());
        };
        if bytes.len() > MAX_BYTES {
            return Err("Utilities history is too large to load.".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| {
            "Utilities history could not be read. Keep the file and restore a valid copy.".into()
        })
    }
    fn save(&mut self, profile: &Profile) -> Result<()> {
        let bytes =
            serde_json::to_vec(profile).map_err(|_| "Could not encode utilities history.")?;
        self.storage.save_profile(&bytes)
    }
    fn passwords(&mut self) -> Result<Vec<Entry>> {
        let Some(bytes) = self.storage.read_passwords()? else {
            return Ok(vec![]);
        };
        if bytes.len() > MAX_BYTES {
            return Err("Password history is too large to load.".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| {
            "Password history has an invalid format. The Keychain entry was preserved.".into()
        })
    }
    pub fn commands(&mut self, mode: &str, query: &str) -> Result<Vec<Command>> {
        let Some(kind) = Kind::mode(mode) else {
            return Ok(vec![]);
        };
        let entries = match kind {
            Kind::Text => self.profile()?.text_history,
            Kind::Username => self.profile()?.username_history,
            Kind::Password => self.passwords()?,
        };
        self.selected.retain(|_, (old, _)| *old != kind);
        let mut rows = vec![];
        for (index, entry) in entries.into_iter().take(kind.limit()).enumerate() {
            let title = if kind == Kind::Password {
                format!("Password · {}", entry.created)
            } else if kind == Kind::Text {
                // One line; a long text also says how long it is.
                let short = preview(&entry.value);
                let length = entry.value.graphemes(true).count();
                if short.ends_with('…') && short.graphemes(true).count() > 100 {
                    format!("{short} · {length} characters")
                } else {
                    short
                }
            } else {
                preview(&entry.value)
            };
            if !query.is_empty() && !self.storage.title_matches(&title, query) {
                continue;
            }
            let token = format!(
                "{:x}",
                Sha256::digest(format!("{}:{index}:{}", kind.label(), entry.created))
            );
            let command = serde_json::from_value(json!({"id":format!("utility.history.{token}"),"title":title,"kind":"builtin","target":format!("utility.history:{token}")}))
                .map_err(|_| "Could not prepare history command.")?;
            self.selected.insert(token, (kind, entry));
            rows.push(command);
        }
        Ok(rows)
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
        let incoming: Profile =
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
                if !existing.iter().any(|old| old.value == entry.value) {
                    existing.push(entry);
                    added += 1;
                }
            }
            existing.truncate(100);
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
                profile.text_history.retain(|entry| entry.value != input);
                profile.text_history.insert(
                    0,
                    Entry {
                        value: input.into(),
                        created: self.storage.created(),
                    },
                );
                profile.text_history.truncate(100);
                self.save(&profile)?;
                Ok(Effect::Saved("Text saved"))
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
                let entry = Entry {
                    value: text.clone(),
                    created: self.storage.created(),
                };
                let mut entries = self.passwords()?;
                entries.insert(0, entry);
                entries.truncate(50);
                let data = serde_json::to_vec(&entries)
                    .map_err(|_| "Could not encode password history.")?;
                self.storage.save_passwords(&data)?;
                Ok(Effect::Copy { text, secret: true })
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
                // Keychain password history alone.
                let created = self.storage.created();
                let profile = match (&username, &password) {
                    (Some(username), None) => {
                        let mut profile = self.profile()?;
                        profile.username_history.insert(
                            0,
                            Entry { value: username.clone(), created: created.clone() },
                        );
                        profile.username_history.truncate(100);
                        Some(profile)
                    }
                    _ => None,
                };
                let passwords = match &password {
                    Some(password) => {
                        let mut entries = self.passwords()?;
                        entries.insert(0, Entry { value: password.clone(), created });
                        entries.truncate(50);
                        Some(
                            serde_json::to_vec(&entries)
                                .map_err(|_| "Could not encode password history.")?,
                        )
                    }
                    None => None,
                };
                if let Some(profile) = &profile {
                    self.save(profile)?;
                }
                if let Some(data) = &passwords {
                    self.storage.save_passwords(data)?;
                }
                // Generated values never enter clipboard history, so even a
                // lone username is a concealed copy.
                let secret = true;
                let text = [username, password].into_iter().flatten().collect::<Vec<_>>().join("\n");
                Ok(Effect::Copy { text, secret })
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
                    Entry {
                        value: text.clone(),
                        created: self.storage.created(),
                    },
                );
                profile.username_history.truncate(100);
                self.save(&profile)?;
                Ok(Effect::Copy {
                    text,
                    secret: false,
                })
            }
            // One text of a history.
            Some(Utility::History(_)) | None => {
                let token = target
                    .strip_prefix("utility.history:")
                    .ok_or("This history item expired. Search again.")?;
                let (typing, token) = match token.strip_prefix("type:") {
                    Some(token) => (true, token),
                    None => (false, token),
                };
                let (kind, entry) = self
                    .selected
                    .get(token)
                    .cloned()
                    .ok_or("This history item expired. Search again.")?;
                if typing {
                    if kind != Kind::Text {
                        return Err("Only Text History entries can be typed.".into());
                    }
                    Ok(Effect::Type(entry.value))
                } else if kind == Kind::Text {
                    let mut profile = self.profile()?;
                    profile.saved_text = Some(entry.value);
                    self.save(&profile)?;
                    Ok(Effect::Saved("Active text changed"))
                } else {
                    Ok(Effect::Copy {
                        text: entry.value,
                        secret: kind == Kind::Password,
                    })
                }
            }
        }
    }
}

/// The command that types a history row without changing the saved text,
/// or None for any other row. Only Text History offers it; execution
/// refuses the other kinds.
pub fn type_command(row: &rustcast_core::Command) -> Option<rustcast_core::Command> {
    let token = row.id.strip_prefix("utility.history.")?;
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
        passwords: Option<Vec<u8>>,
        password_writes: usize,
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
        fn read_passwords(&mut self) -> Result<Option<Vec<u8>>> {
            Ok(self.passwords.clone())
        }
        fn save_passwords(&mut self, bytes: &[u8]) -> Result<()> {
            if self.fail_write {
                return Err("owned Keychain write failed".into());
            }
            self.passwords = Some(bytes.into());
            self.password_writes += 1;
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
    fn password_is_persisted_before_concealed_effect_and_never_in_metadata() {
        let mut utilities = Utilities::new(Memory::default());
        let Effect::Copy { text, secret } = utilities.execute("utility-password", None).unwrap()
        else {
            panic!("copy effect missing")
        };
        assert!(secret);
        assert_eq!(text, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX");
        assert!(utilities.storage.profile.is_none());
        let rows = utilities.commands("password-history", "").unwrap();
        let metadata = serde_json::to_string(&rows).unwrap();
        assert!(!metadata.contains(&text));
        assert_eq!(rows[0].title, "Password · 2026-11-01T12:34:56Z");
        assert!(matches!(
            utilities.execute(&rows[0].target, None).unwrap(),
            Effect::Copy { secret: true, .. }
        ));
        utilities.storage.fail_write = true;
        let before = utilities.storage.passwords.clone();
        assert!(utilities.execute("utility-password", None).is_err());
        assert_eq!(utilities.storage.passwords, before);
        utilities.storage.fail_random = true;
        assert!(utilities.execute("utility-password", None).is_err());
        assert_eq!(utilities.storage.passwords, before);
    }
    #[test]
    fn malformed_keychain_is_preserved_and_emits_no_copy() {
        let original = b"invalid owned entry".to_vec();
        let mut utilities = Utilities::new(Memory {
            passwords: Some(original.clone()),
            ..Memory::default()
        });
        assert!(utilities.execute("utility-password", None).is_err());
        assert_eq!(utilities.storage.passwords, Some(original));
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
        let copy = |effect: Effect| match effect {
            Effect::Copy { text, secret } => (text, secret),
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
        let passwords: Vec<Entry> =
            serde_json::from_slice(utilities.storage.passwords.as_ref().unwrap()).unwrap();
        assert_eq!(passwords.len(), 3);
        assert!(passwords[0].value == lines[1]);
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
        assert_eq!(broken.storage.password_writes, 1);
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
                } => {
                    assert!(text == expected, "copy output mismatch");
                    assert_eq!(actual, secret);
                }
                _ => panic!("expected copy effect"),
            }
        }
        let old = Entry {
            value: "fixture-old-password".into(),
            created: "2000-01-01T00:00:00Z".into(),
        };
        let memory = Memory {
            passwords: Some(serde_json::to_vec(std::slice::from_ref(&old)).unwrap()),
            ..Memory::default()
        };
        let mut utilities = Utilities::new(memory);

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
            passwords: utilities.storage.passwords.clone(),
            password_writes: utilities.storage.password_writes,
            ..Memory::default()
        });
        assert_paste(
            reopened.execute("utility-paste-text", None).unwrap(),
            "second",
        );

        assert_copy(
            utilities.execute("utility-password", None).unwrap(),
            "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX",
            true,
        );
        let passwords: Vec<Entry> =
            serde_json::from_slice(utilities.storage.passwords.as_ref().unwrap()).unwrap();
        assert_eq!(passwords.len(), 2);
        assert!(passwords[1] == old);
        assert_eq!(utilities.storage.password_writes, 1);
        let password_commands = utilities.commands("password-history", "").unwrap();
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

        utilities.storage.passwords = Some(b"malformed".to_vec());
        let writes = utilities.storage.password_writes;
        let malformed = utilities.execute("utility-password", None).err().unwrap();
        assert!(malformed.contains("preserved"));
        assert_eq!(
            utilities.storage.passwords.as_deref(),
            Some(b"malformed".as_slice())
        );
        assert_eq!(utilities.storage.password_writes, writes);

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
}
