//! A hotkey that something else has: what is said about it, and taking it over
//! in the document that is about to be saved. `hotkey_owner` finds who has it.
use crate::presentation::{kind_label, shortcut};
use rustcast_core::{
    hotkey_owner::{all, holders, same, short_name, Holder, Owner, NAME},
    Command, Config,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The button that takes a hotkey over, and its own keys.
pub const TAKE: &str = "Use Here Instead";
pub const TAKE_KEYS: &str = "⇧⌘↵";
/// How every refusal of a recorded hotkey ends.
const ANOTHER: &str = "ecord another hotkey.";

/// What was on screen when the user chose to take a hotkey over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The hotkey that was asked for.
    pub key: String,
    holders: Vec<Holder>,
    pub text: String,
    /// What VoiceOver says at the button, or nothing when Ruycast itself
    /// needs the hotkey.
    pub offer: Option<String>,
}
/// Whether this is a refusal of a recorded hotkey.
pub fn is_refusal(error: &str) -> bool {
    error.ends_with(ANOTHER)
}
/// The hotkey field of `owner`: its object in the document, and its name.
fn field<'a>(document: &'a mut Value, owner: &Owner) -> Option<(&'a mut serde_json::Map<String, Value>, &'static str)> {
    match owner {
        Owner::Launcher => Some((document.as_object_mut()?, "launcherHotkey")),
        Owner::Clipboard => Some((document.as_object_mut()?, "clipboardHotkey")),
        Owner::Command(id) => {
            let command = document["commands"].as_array_mut()?.iter_mut().find(|command| command["id"] == id.as_str())?;
            Some((command.as_object_mut()?, "hotkey"))
        }
    }
}
/// Refuses the new hotkey of `own` in this document when something else has
/// it. When the user `accepted` exactly this conflict, the others lose it
/// here, so that one save changes all of them. Only their hotkey goes.
/// `shown` are the commands as the list has them.
pub fn settle(document: &mut Value, own: &Owner, accepted: Option<&Conflict>, shown: &[Command]) -> Result<(), Conflict> {
    let Some((found, _)) = find(document, own, shown) else { return Ok(()) };
    if found.offer.is_none() || accepted != Some(&found) {
        return Err(found);
    }
    for holder in &found.holders {
        if let Some((fields, name)) = field(document, &holder.owner) {
            fields.remove(name);
            // The same one from an import would show as inactive, and be in the
            // way when the imported hotkeys are turned on.
            if fields.get("importedHotkey").and_then(Value::as_str).is_some_and(|imported| same(imported, &holder.hotkey)) {
                fields.remove("importedHotkey");
            }
        }
        // Another spelling of the same press stays as macOS knows it: it
        // cannot give the hotkey out again before the old one is gone.
        if same(&holder.hotkey, &found.key) {
            if let Some((fields, name)) = field(document, own) {
                fields.insert(name.into(), holder.hotkey.clone().into());
            }
        }
    }
    Ok(())
}
fn find(document: &mut Value, own: &Owner, shown: &[Command]) -> Option<(Conflict, String)> {
    let key = field(document, own).and_then(|(fields, name)| fields.get(name)?.as_str().map(str::to_owned))?;
    // A document that cannot be read is refused by the save itself.
    let mut config: Config = serde_json::from_value(document.clone()).ok()?;
    if let Owner::Command(id) = own {
        config.commands.iter().find(|command| command.id == *id && command.enabled != Some(false))?;
    }
    let holders = holders(&config, &key, own);
    if holders.is_empty() {
        return None;
    }
    as_shown(&mut config, shown);
    let clash = sentence(&config, &key, &holders)?;
    let names = commands(&config, &holders).map(|command| name(&config, command)).collect::<Vec<_>>();
    let ruycast = names.len() < holders.len();
    let names = listed(&names);
    let (they, lose) = if holders.len() == 1 { ("it", "loses its hotkey") } else { ("they", "lose their hotkeys") };
    let text = if ruycast { format!("{clash} R{ANOTHER}") } else { format!("{clash} Use it here and {they} {lose}, or r{ANOTHER}") };
    let offer = (!ruycast).then(|| format!("{names} {lose}."));
    Some((Conflict { key, holders, text, offer }, clash))
}
/// Gives the commands the names of the list: a file in the script folder has
/// its own, and the configuration can hold an older one.
fn as_shown(config: &mut Config, shown: &[Command]) {
    for command in shown {
        match config.commands.iter_mut().find(|saved| saved.id == command.id) {
            Some(saved) => {
                saved.title.clone_from(&command.title);
                saved.aliases.clone_from(&command.aliases);
            }
            None => config.commands.push(command.clone()),
        }
    }
}
/// Why a command cannot be turned on or come back with the hotkey it has.
pub fn blocked(document: &mut Value, id: &str, shown: &[Command]) -> Option<String> {
    let (_, clash) = find(document, &Owner::Command(id.into()), shown)?;
    Some(format!("{clash} Change one of the two hotkeys first."))
}
/// Turns the refusal of macOS for the hotkey that was just recorded into one
/// about its field. Another hotkey is not for this form to repair.
pub fn refused(error: String, key: Option<&str>) -> String {
    let Some(key) = key else { return error };
    let Some(status) = rustcast_core::shortcut(key).ok().and_then(|key| error.strip_prefix(&format!("Hotkey {key} is unavailable ("))?.split_once(')')).map(|(status, _)| status) else {
        return error;
    };
    let shown = shortcut(key).0;
    // The one status that says who: something else registered it first.
    if status == "-9878" {
        format!("macOS or another app uses {shown}. R{ANOTHER}")
    } else {
        format!("macOS does not give out {shown} ({status}). R{ANOTHER}")
    }
}
/// The hotkeys that this refusal is about, with their commands, and the reason
/// of macOS for the first one that is not simply taken.
fn unavailable(config: &Config, error: &str) -> Option<(String, bool, Option<String>)> {
    let refused: Vec<_> = all(config)
        .filter_map(|(owner, key)| {
            let canonical = rustcast_core::shortcut(key).ok()?;
            let status = error.split_once(&format!("Hotkey {canonical} is unavailable ("))?.1.split_once(')')?.0;
            let name = match &owner {
                Owner::Launcher => "the launcher".to_owned(),
                Owner::Clipboard => "Clipboard History".to_owned(),
                Owner::Command(id) => config.commands.iter().find(|command| command.id == *id).map(|command| name(config, command))?,
            };
            Some((format!("{} of {name}", shortcut(key).0), status))
        })
        .collect();
    if refused.is_empty() {
        return None;
    }
    let names = listed(&refused.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>());
    let reason = refused.iter().map(|(_, status)| *status).find(|status| *status != "-9878").map(str::to_owned);
    Some((names, refused.len() == 1, reason))
}
/// Which hotkeys of this configuration are off because macOS does not give
/// them out, or nothing when the error is about something else. What is off
/// goes first: a narrow launcher does not show the rest.
pub fn lost(config: &Config, error: &str) -> Option<String> {
    let (names, one, reason) = unavailable(config, error)?;
    let (are, them, they) = if one { ("is", "it", "It comes back when it is") } else { ("are", "them", "They come back when they are") };
    let why = match reason {
        None => format!("macOS or another app uses {them}"),
        Some(status) => format!("macOS does not give {them} out ({status})"),
    };
    Some(format!("{names} {are} off: {why}. {they} free."))
}
/// Turns the refusal of macOS for a hotkey of this configuration into one that
/// names its command. Another error stays as it is.
pub fn named(config: &Config, error: String) -> String {
    let Some((names, one, reason)) = unavailable(config, &error) else { return error };
    let who = match reason {
        None => format!("macOS or another app uses {names}."),
        Some(status) => format!("macOS does not give out {names} ({status})."),
    };
    format!("{who} Change {} first.", if one { "that hotkey" } else { "those hotkeys" })
}
/// The same for a document that could not be saved.
pub fn unsaved(document: &Value, error: String) -> String {
    match serde_json::from_value(document.clone()) {
        Ok(config) => named(&config, error),
        Err(_) => error,
    }
}
fn commands<'a>(config: &'a Config, holders: &'a [Holder]) -> impl Iterator<Item = &'a Command> {
    holders.iter().filter_map(|holder| match &holder.owner {
        Owner::Command(id) => config.commands.iter().find(|command| command.id == *id),
        _ => None,
    })
}
/// Who has the key. What Ruycast needs itself goes first: that decides.
fn sentence(config: &Config, key: &str, holders: &[Holder]) -> Option<String> {
    let ruycast = holders.iter().find(|holder| !matches!(holder.owner, Owner::Command(_)));
    let first = ruycast.or(holders.first())?;
    let shown = shortcut(key).0;
    let pressed = same(key, &first.hotkey);
    // The other tap, or the same hotkey.
    let subject = if pressed { shown } else { format!("{shown} cannot be used next to {}, which", shortcut(&first.hotkey).0) };
    Some(match first.owner {
        Owner::Launcher => format!("{subject} opens the launcher."),
        Owner::Clipboard => format!("{subject} opens Clipboard History."),
        Owner::Command(_) => format!("{subject} is used by {}.", listed(&commands(config, holders).map(|command| name(config, command)).collect::<Vec<_>>())),
    })
}
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [others @ .., last] => format!("{} and {last}", others.join(", ")),
    }
}
/// The name of a command, with what tells it from others with that name.
fn name(config: &Config, command: &Command) -> String {
    let title = short_name(&command.title);
    let namesakes: Vec<_> = config.commands.iter().filter(|other| other.id != command.id && short_name(&other.title).to_lowercase() == title.to_lowercase()).collect();
    if namesakes.is_empty() {
        return format!("“{title}”");
    }
    let kind = |command: &Command| kind_label(&command.kind);
    let alias = |command: &Command| command.aliases.first().cloned();
    // The text of a snippet can be private or long; its keyword is neither.
    let place = |command: &Command| if command.kind == "snippet" { command.keyword.clone() } else { Some(command.target.clone()) };
    let detail = if namesakes.iter().all(|other| kind(other) != kind(command)) {
        kind(command).to_owned()
    } else if let Some(own) = alias(command) {
        own
    } else if let Some(own) = place(command).filter(|own| own.chars().count() <= NAME && namesakes.iter().all(|other| place(other).as_ref() != Some(own))) {
        own
    } else {
        command.id.clone()
    };
    format!("“{title}” ({})", short_name(&detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settle(document: &mut Value, own: &Owner, accepted: Option<&Conflict>) -> Result<(), Conflict> {
        super::settle(document, own, accepted, &[])
    }
    fn blocked(document: &mut Value, id: &str) -> Option<String> {
        super::blocked(document, id, &[])
    }
    fn command(id: &str, title: &str, key: &str) -> Value {
        json!({"id":id,"title":title,"kind":"app","target":format!("com.example.{id}"),"hotkey":key,"aliases":[format!("{id}-alias")],"keywordNote":null})
    }
    fn document(commands: Vec<Value>) -> Value {
        let mut value = rustcast_core::default_config();
        value["commands"] = commands.into_iter().map(|mut command| {
            command.as_object_mut().unwrap().remove("keywordNote");
            command
        }).collect();
        value
    }
    fn own() -> Owner {
        Owner::Command("own".into())
    }
    fn refusal(value: &Value) -> Conflict {
        settle(&mut value.clone(), &own(), None).unwrap_err()
    }
    #[test]
    fn the_other_command_is_named_and_loses_only_its_hotkey_when_that_was_chosen() {
        let mut value = document(vec![command("other", "Sketchpad", "right-cmd+v"), command("own", "Own", "right-cmd+v")]);
        let before = value.clone();
        let conflict = refusal(&value);
        assert_eq!(conflict.text, "R⌘ V is used by “Sketchpad”. Use it here and it loses its hotkey, or record another hotkey.");
        assert_eq!(conflict.offer.as_deref(), Some("“Sketchpad” loses its hotkey."));
        assert!(is_refusal(&conflict.text));
        assert_eq!(settle(&mut value, &own(), None), Err(conflict.clone()));
        assert_eq!(value, before, "asking changes nothing");
        settle(&mut value, &own(), Some(&conflict)).unwrap();
        let mut expected = before;
        expected["commands"][0].as_object_mut().unwrap().remove("hotkey");
        assert_eq!(value, expected);
        rustcast_core::validate(&value).unwrap();
        settle(&mut value, &own(), None).unwrap();
    }
    #[test]
    fn an_answer_about_another_situation_takes_nothing() {
        let first = document(vec![command("other", "Sketchpad", "cmd+j"), command("own", "Own", "cmd+j")]);
        let conflict = refusal(&first);
        for (id, title) in [("third", "Third"), ("third", "Sketchpad"), ("other", "Renamed")] {
            let mut value = document(vec![command(id, title, "cmd+j"), command("own", "Own", "cmd+j")]);
            let before = value.clone();
            let now = settle(&mut value, &own(), Some(&conflict)).unwrap_err();
            assert_ne!(now, conflict);
            assert_eq!(value, before);
        }
        // Nobody has it any more: the choice is a normal save.
        let mut free = document(vec![command("other", "Sketchpad", "cmd+k"), command("own", "Own", "cmd+j")]);
        let before = free.clone();
        settle(&mut free, &own(), Some(&conflict)).unwrap();
        assert_eq!(free, before);
    }
    #[test]
    fn the_hotkeys_of_ruycast_are_named_and_never_offered() {
        let config = rustcast_core::default_config();
        for (key, words) in [("launcherHotkey", "opens the launcher. Record another hotkey."), ("clipboardHotkey", "opens Clipboard History. Record another hotkey.")] {
            let mut value = document(vec![command("own", "Own", config[key].as_str().unwrap())]);
            let conflict = refusal(&value);
            assert!(conflict.text.ends_with(words) && conflict.offer.is_none(), "{}", conflict.text);
            assert_eq!(settle(&mut value, &own(), Some(&conflict)), Err(conflict.clone()));
        }
        // The launcher may take one from a command, not from the clipboard.
        let mut value = document(vec![command("other", "Sketchpad", "cmd+j")]);
        value["launcherHotkey"] = json!("cmd+j");
        let conflict = settle(&mut value.clone(), &Owner::Launcher, None).unwrap_err();
        settle(&mut value, &Owner::Launcher, Some(&conflict)).unwrap();
        assert!(value["commands"][0].get("hotkey").is_none());
        value["launcherHotkey"] = value["clipboardHotkey"].clone();
        assert!(settle(&mut value, &Owner::Launcher, None).unwrap_err().offer.is_none());
    }
    #[test]
    fn an_imported_hotkey_goes_when_it_is_the_one_that_is_taken() {
        for (imported, stays) in [("cmd+delete", false), ("cmd+k", true)] {
            let mut value = document(vec![command("other", "Sketchpad", "cmd+backspace"), command("own", "Own", "cmd+delete")]);
            value["commands"][0]["importedHotkey"] = json!(imported);
            let conflict = refusal(&value);
            settle(&mut value, &own(), Some(&conflict)).unwrap();
            assert!(value["commands"][0].get("hotkey").is_none());
            assert_eq!(value["commands"][0].get("importedHotkey").is_some(), stays, "{imported}");
        }
    }
    #[test]
    fn a_command_has_the_name_of_the_list() {
        let value = document(vec![command("script", "Old name", "cmd+j"), command("own", "Own", "cmd+j")]);
        let config: Config = serde_json::from_value(value.clone()).unwrap();
        let mut shown = config.commands;
        shown[0].title = "New name".into();
        let conflict = super::settle(&mut value.clone(), &own(), None, &shown).unwrap_err();
        assert!(conflict.text.starts_with("⌘ J is used by “New name”.") && conflict.offer.as_deref() == Some("“New name” loses its hotkey."), "{conflict:?}");
        assert!(super::blocked(&mut value.clone(), "own", &shown).unwrap().contains("“New name”"));
        // One that has no entry in the file can still have the same name.
        shown.push(Command { id: "found".into(), title: "New name".into(), kind: "script".into(), ..shown[0].clone() });
        assert!(super::settle(&mut value.clone(), &own(), None, &shown).unwrap_err().text.contains("“New name” (Application)"));
    }
    #[test]
    fn a_single_and_a_double_tap_name_each_other() {
        let mut value = document(vec![command("a", "Left", "double:left-ctrl"), command("b", "Both", "double:ctrl"), command("own", "Own", "ctrl+left-control")]);
        let conflict = refusal(&value);
        assert_eq!(conflict.text, "⌃ cannot be used next to 2× ⌃, which is used by “Left” and “Both”. Use it here and they lose their hotkeys, or record another hotkey.");
        settle(&mut value, &own(), Some(&conflict)).unwrap();
        rustcast_core::validate(&value).unwrap();
        assert_eq!(value["commands"][2]["hotkey"], "ctrl+left-control");
    }
    #[test]
    fn another_spelling_of_one_press_keeps_the_registered_one() {
        let mut value = document(vec![command("other", "Sketchpad", "cmd+backspace"), command("own", "Own", "cmd+delete")]);
        let conflict = refusal(&value);
        settle(&mut value, &own(), Some(&conflict)).unwrap();
        assert_eq!(value["commands"][1]["hotkey"], "cmd+backspace");
    }
    #[test]
    fn a_command_that_is_off_or_on_the_other_side_is_no_conflict() {
        let mut value = document(vec![command("other", "Sketchpad", "cmd+j"), command("own", "Own", "cmd+j")]);
        for index in [0, 1] {
            let mut off = value.clone();
            off["commands"][index]["enabled"] = json!(false);
            settle(&mut off, &own(), None).unwrap();
            assert!(off["commands"][0].get("hotkey").is_some());
        }
        value["commands"][1]["hotkey"] = json!("right-cmd+j");
        settle(&mut value, &own(), None).unwrap();
        value["commands"][1]["hotkey"] = json!("cmd+j");
        assert_eq!(blocked(&mut value, "own").unwrap(), "⌘ J is used by “Sketchpad”. Change one of the two hotkeys first.");
        assert!(blocked(&mut document(vec![command("own", "Own", "cmd+j")]), "own").is_none());
    }
    #[test]
    fn commands_with_one_name_are_told_apart_and_odd_names_stay_readable() {
        let text = |others: Vec<Value>| {
            let mut commands = others;
            commands.push(command("own", "Own", "cmd+j"));
            refusal(&document(commands)).text
        };
        let snippet = |id: &str, extra: Value| {
            let mut value = json!({"id":id,"title":"Tool","kind":"snippet","target":"private text"});
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            value
        };
        let first = |text: String| text.split(". Use it").next().unwrap().to_owned();
        assert_eq!(first(text(vec![command("a", "Tool", "cmd+j"), snippet("b", json!({}))])), "⌘ J is used by “Tool” (Application)");
        assert_eq!(first(text(vec![command("a", "Tool", "cmd+j"), command("b", "tool", "cmd+k")])), "⌘ J is used by “Tool” (a-alias)");
        assert_eq!(first(text(vec![snippet("a", json!({"hotkey":"cmd+j","keyword":";a"})), snippet("b", json!({}))])), "⌘ J is used by “Tool” (;a)");
        assert_eq!(first(text(vec![snippet("snippet.a", json!({"hotkey":"cmd+j"})), snippet("b", json!({}))])), "⌘ J is used by “Tool” (snippet.a)");
        let long = text(vec![command("a", &format!("\u{202e}Line\none {}", "é".repeat(200)), "cmd+j")]);
        assert!(long.contains("“Line one éé") && long.contains("…”") && long.chars().count() < 190, "{long}");
    }
    #[test]
    fn hotkeys_that_did_not_come_back_name_their_commands() {
        let config: Config = serde_json::from_value(document(vec![command("a", "Sketchpad", "alt+cmd+j"), command("b", "Notebook", "cmd+k")])).unwrap();
        let error = |key: &str, status: i32| format!("Hotkey {key} is unavailable ({status}); choose another binding.");
        assert_eq!(lost(&config, &error("alt+cmd+j", -9878)).unwrap(), "⌥ ⌘ J of “Sketchpad” is off: macOS or another app uses it. It comes back when it is free.");
        assert_eq!(lost(&config, &format!("{} {}", error("alt+cmd+j", -9878), error("cmd+k", -9878))).unwrap(), "⌥ ⌘ J of “Sketchpad” and ⌘ K of “Notebook” are off: macOS or another app uses them. They come back when they are free.");
        assert_eq!(lost(&config, &error("cmd+k", -50)).unwrap(), "⌘ K of “Notebook” is off: macOS does not give it out (-50). It comes back when it is free.");
        let launcher = rustcast_core::shortcut(&config.launcher_hotkey).unwrap();
        assert!(lost(&config, &error(&launcher, -9878)).unwrap().contains(" of the launcher is off:"));
        assert!(lost(&config, "Keyboard configuration is pending.").is_none());
        assert_eq!(named(&config, error("alt+cmd+j", -9878)), "macOS or another app uses ⌥ ⌘ J of “Sketchpad”. Change that hotkey first.");
        assert_eq!(named(&config, format!("{} {}", error("alt+cmd+j", -9878), error("cmd+k", -50))), "macOS does not give out ⌥ ⌘ J of “Sketchpad” and ⌘ K of “Notebook” (-50). Change those hotkeys first.");
        assert_eq!(named(&config, "Busy.".into()), "Busy.");
    }
    #[test]
    fn macos_is_named_only_for_the_hotkey_of_this_form() {
        let error = || "Hotkey right-cmd+v is unavailable (-9878); choose another binding.".to_owned();
        assert_eq!(refused(error(), Some("Right-Cmd+V")), "macOS or another app uses R⌘ V. Record another hotkey.");
        assert_eq!(refused(error(), Some("cmd+v")), error());
        assert_eq!(refused(error(), None), error());
        assert_eq!(refused(error().replace("-9878", "-50"), Some("right-cmd+v")), "macOS does not give out R⌘ V (-50). Record another hotkey.");
    }
}
