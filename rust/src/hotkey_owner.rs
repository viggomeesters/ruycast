//! Who uses a hotkey. The one rule for the check of the configuration, for the
//! app and for the command line.
use crate::{shortcut, Config};
use serde::{Deserialize, Serialize};

/// What a hotkey does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    Launcher,
    Clipboard,
    /// The ID of a command.
    Command(String),
}
/// Something with a hotkey that cannot be used twice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub owner: Owner,
    /// As it is written in the configuration.
    pub hotkey: String,
}
/// Two keys that cannot tell a single tap from a double tap.
pub(crate) const TAPS: [(&str, [&str; 2]); 3] = [
    ("ctrl+left-control", ["double:ctrl", "double:left-ctrl"]),
    ("alt+left-option", ["double:alt", "double:left-alt"]),
    ("fn", ["double:fn", "double:fn"]),
];

/// Two names of the same key on the keyboard.
fn pressed(key: &str) -> Option<String> {
    let key = shortcut(key).ok()?;
    Some(match key.strip_suffix("+backspace") {
        Some(modifiers) => format!("{modifiers}+delete"),
        None => key,
    })
}
/// The same press. `cmd` and `right-cmd` are two hotkeys that work side by side.
pub fn same(a: &str, b: &str) -> bool {
    pressed(a).is_some_and(|a| pressed(b) == Some(a))
}
fn clash(a: &str, b: &str) -> bool {
    a == b || TAPS.iter().any(|(single, doubles)| (a == *single && doubles.contains(&b)) || (b == *single && doubles.contains(&a)))
}
/// All that have a hotkey now, without commands that are turned off.
pub fn all(config: &Config) -> impl Iterator<Item = (Owner, &str)> {
    [(Owner::Launcher, config.launcher_hotkey.as_str()), (Owner::Clipboard, config.clipboard_hotkey.as_str())]
        .into_iter()
        .chain(config.commands.iter().filter(|command| command.enabled != Some(false)).filter_map(|command| Some((Owner::Command(command.id.clone()), command.hotkey.as_deref()?))))
}
/// Who has to lose its hotkey before `own` can use `key`.
pub fn holders(config: &Config, key: &str, own: &Owner) -> Vec<Holder> {
    let Some(key) = pressed(key) else { return vec![] };
    all(config)
        .filter(|(owner, other)| owner != own && pressed(other).is_some_and(|other| clash(&key, &other)))
        .map(|(owner, hotkey)| Holder { owner, hotkey: hotkey.to_owned() })
        .collect()
}
/// The refusal of a configuration in which a hotkey is there twice. `keys` are
/// written the same way, or are a single and a double tap of one key.
pub(crate) fn twice(config: &Config, keys: &[&str]) -> String {
    let names: Vec<_> = all(config)
        .filter(|(_, key)| shortcut(key).is_ok_and(|key| keys.contains(&key.as_str())))
        .map(|(owner, _)| match owner {
            Owner::Launcher => "the launcher".to_owned(),
            Owner::Clipboard => "clipboard history".to_owned(),
            Owner::Command(id) => {
                let title = config.commands.iter().find(|command| command.id == id).map_or("", |command| &command.title);
                format!("“{}” ({})", short_name(title), shortened(&id, ID))
            }
        })
        .collect();
    let (last, others) = names.split_last().map_or(("", &[][..]), |(last, others)| (last.as_str(), others));
    format!("used by {} and {last}.", others.join(", "))
}

/// A name in a question or a title, with nothing in it that is not seen: no
/// marks that turn the text around, and on one line.
pub fn shown_name(title: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{2061}'..='\u{2064}' | '\u{206a}'..='\u{206f}' | '\u{e0000}'..='\u{e007f}');
    let text: String = crate::clean_title(title)
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() { "Unnamed".into() } else { text }
}

/// A longer name does not fit in the lines of a message.
pub const NAME: usize = 40;
/// An ID is typed again on the command line, so it is cut later.
const ID: usize = 80;
/// The same, short enough for a sentence.
pub fn short_name(title: &str) -> String {
    shortened(title, NAME)
}
fn shortened(title: &str, limit: usize) -> String {
    let name = shown_name(title);
    if name.chars().count() <= limit {
        return name;
    }
    format!("{}…", name.chars().take(limit - 1).collect::<String>().trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn document(keys: &[(&str, &str)]) -> Value {
        let mut value = crate::default_config();
        value["commands"] = keys.iter().map(|(id, key)| json!({"id":id,"title":format!("Tool {id}"),"kind":"app","target":"com.example.tool","hotkey":key})).collect();
        value
    }
    fn owners(value: &Value, key: &str, own: &str) -> Vec<Owner> {
        let config: Config = serde_json::from_value(value.clone()).unwrap();
        holders(&config, key, &Owner::Command(own.into())).into_iter().map(|holder| holder.owner).collect()
    }
    fn command(id: &str) -> Owner {
        Owner::Command(id.into())
    }
    #[test]
    fn every_spelling_of_the_same_press_has_the_same_owner() {
        let value = document(&[("a", "shift+right-cmd+v"), ("b", "cmd+backspace"), ("c", "double:left-ctrl"), ("d", "fn")]);
        assert_eq!(owners(&value, "Right-Cmd+Shift+V", "x"), [command("a")]);
        assert_eq!(owners(&value, "cmd+delete", "x"), [command("b")]);
        assert_eq!(owners(&value, "ctrl+left-control", "x"), [command("c")]);
        assert_eq!(owners(&value, "double:fn", "x"), [command("d")]);
        assert!(owners(&value, "right-cmd+shift+v", "a").is_empty(), "its own hotkey is free");
        assert!(owners(&value, "not a key", "x").is_empty());
        let launcher = value["launcherHotkey"].as_str().unwrap();
        assert_eq!(owners(&value, launcher, "x"), [Owner::Launcher]);
        assert_eq!(owners(&value, value["clipboardHotkey"].as_str().unwrap(), "x"), [Owner::Clipboard]);
    }
    #[test]
    fn the_sides_of_command_and_a_command_that_is_off_are_no_owner() {
        let mut value = document(&[("a", "cmd+v")]);
        assert!(owners(&value, "right-cmd+v", "x").is_empty() && owners(&value, "left-cmd+v", "x").is_empty());
        assert_eq!(owners(&value, "cmd+v", "x"), [command("a")]);
        value["commands"][0]["enabled"] = json!(false);
        assert!(owners(&value, "cmd+v", "x").is_empty());
    }
    #[test]
    fn a_refused_configuration_names_everyone_who_has_the_hotkey() {
        let refusal = |value: &Value| crate::validate(value).unwrap_err();
        assert_eq!(refusal(&document(&[("a", "right-cmd+v"), ("b", "right-cmd+v")])), "Duplicate hotkey: right-cmd+v is used by “Tool a” (a) and “Tool b” (b).");
        let mut odd = document(&[("a", "cmd+j"), ("b\u{1b}[2J\nc", "cmd+j")]);
        odd["commands"][0]["title"] = json!(format!("Tool {}", "é".repeat(300)));
        let refused = refusal(&odd);
        assert!(refused.contains("“Tool éé") && refused.contains("…” (a) and “Tool b") && refused.ends_with("(b [2J c).") && refused.chars().count() < 140, "{refused:?}");
        odd["commands"][1]["id"] = json!("b".repeat(300));
        assert!(refusal(&odd).contains("bbb…).") && refusal(&odd).chars().count() < 220, "{}", refusal(&odd));
        let mut value = document(&[]);
        value["clipboardHotkey"] = value["launcherHotkey"].clone();
        assert!(refusal(&value).ends_with("is used by the launcher and clipboard history."), "{}", refusal(&value));
        let taps = refusal(&document(&[("a", "double:left-alt"), ("b", "alt+left-option")]));
        assert_eq!(taps, "Choose a single or double tap for alt+left-option. Both are used by “Tool a” (a) and “Tool b” (b).");
    }
}
