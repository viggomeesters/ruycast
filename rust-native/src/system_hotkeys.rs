//! Whether macOS uses a hotkey itself, from the table behind Keyboard
//! Shortcuts in System Settings. Reading only; nothing is changed there.
use serde_json::Value;

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;
const SPACE: u64 = 49;
const LEFT: u64 = 123;
const RIGHT: u64 = 124;
const DOWN: u64 = 125;
const UP: u64 = 126;
/// What macOS uses until the user changes it. Such an entry is often absent
/// from the table, or there without its keys.
const DEFAULTS: [(&str, u64, u64); 18] = [
    ("28", 20, COMMAND | SHIFT),
    ("29", 20, COMMAND | SHIFT | CONTROL),
    ("30", 21, COMMAND | SHIFT),
    ("31", 21, COMMAND | SHIFT | CONTROL),
    ("184", 23, COMMAND | SHIFT),
    ("32", UP, CONTROL),
    ("34", UP, CONTROL | SHIFT),
    ("33", DOWN, CONTROL),
    ("35", DOWN, CONTROL | SHIFT),
    ("79", LEFT, CONTROL),
    ("80", LEFT, CONTROL | SHIFT),
    ("81", RIGHT, CONTROL),
    ("82", RIGHT, CONTROL | SHIFT),
    ("52", 2, COMMAND | OPTION),
    ("60", SPACE, CONTROL),
    ("61", SPACE, CONTROL | OPTION),
    ("64", SPACE, COMMAND),
    ("65", SPACE, COMMAND | OPTION),
];
/// These two do nothing with one input source.
const SOURCES: [&str; 2] = ["60", "61"];

fn name(entry: &str) -> &'static str {
    match entry {
        "64" => "Spotlight",
        "65" => "Finder search",
        "60" | "61" => "switching the input source",
        "28" | "29" | "30" | "31" | "184" => "screenshots",
        "32" | "33" | "34" | "35" => "Mission Control",
        "79" | "80" | "81" | "82" => "switching spaces",
        "52" => "hiding the Dock",
        "160" => "Launchpad",
        "162" => "Accessibility controls",
        "175" => "Do Not Disturb",
        _ => "a keyboard shortcut of macOS",
    }
}
/// Key code and modifiers of a hotkey that macOS could use too: one key with
/// modifiers of either side.
fn keys(hotkey: &str) -> Option<(u64, u64)> {
    let canonical = rustcast_core::shortcut(hotkey).ok()?;
    let mut parts: Vec<_> = canonical.split('+').collect();
    let key = parts.pop()?;
    let modifiers = parts.iter().try_fold(0, |all, part| {
        Some(all | match *part {
            "cmd" | "left-cmd" | "right-cmd" => COMMAND,
            "alt" | "right-alt" => OPTION,
            "ctrl" => CONTROL,
            "shift" => SHIFT,
            _ => return None,
        })
    })?;
    let key = if key == "backspace" { "delete" } else { key };
    let code = (0..=127u16).find(|code| crate::recorder::key_name(*code) == Some(key))?;
    Some((u64::from(code), modifiers))
}
/// What macOS says about its own hotkeys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// `AppleSymbolicHotKeys`.
    pub entries: Value,
    /// Input sources to switch between.
    pub sources: usize,
}
impl Table {
    /// What in macOS has this hotkey.
    pub fn used_by(&self, hotkey: &str) -> Option<&'static str> {
        let wanted = keys(hotkey)?;
        let known = self.entries.as_object();
        let stored = known.into_iter().flatten().map(|(entry, value)| (entry.as_str(), Some(value)));
        let untouched = DEFAULTS.iter().map(|(entry, ..)| *entry).filter(|entry| known.is_none_or(|known| !known.contains_key(*entry))).map(|entry| (entry, None));
        untouched.chain(stored).find_map(|(entry, value)| {
            let on = value.is_none_or(|value| value["enabled"] == true || value["enabled"] == 1);
            let own = value.and_then(|value| {
                let parameters = &value["value"]["parameters"];
                Some((parameters[1].as_u64()?, parameters[2].as_u64()? & (SHIFT | CONTROL | OPTION | COMMAND)))
            });
            let used = own.or_else(|| DEFAULTS.iter().find(|(name, ..)| *name == entry).map(|(_, key, modifiers)| (*key, *modifiers)))?;
            let works = self.sources > 1 || !SOURCES.contains(&entry);
            (on && works && used == wanted).then(|| name(entry))
        })
    }
    /// As it is for this user now; the defaults when it cannot be read.
    pub fn read() -> Self {
        let sources = setting("com.apple.HIToolbox", "AppleEnabledInputSources");
        // The emoji picker and the accent menu are in this list too.
        let sources = sources.as_array().into_iter().flatten().filter(|source| source["InputSourceKind"] != "Non Keyboard Input Method").count();
        Self { entries: setting("com.apple.symbolichotkeys", "AppleSymbolicHotKeys"), sources }
    }
}
fn setting(domain: &str, key: &str) -> Value {
    use objc2::{rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSJSONSerialization, NSJSONWritingOptions, NSString};
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFPreferencesAppSynchronize(domain: &NSString) -> u8;
        fn CFPreferencesCopyAppValue(key: &NSString, domain: &NSString) -> *mut AnyObject;
    }
    objc2::rc::autoreleasepool(|_| {
        let (domain, key) = (NSString::from_str(domain), NSString::from_str(key));
        // SAFETY: both strings live through the calls, and the copied property
        // list belongs to the caller. It is checked before it is written as JSON.
        let data = unsafe {
            CFPreferencesAppSynchronize(&domain);
            let value = Retained::from_raw(CFPreferencesCopyAppValue(&key, &domain))?;
            if !NSJSONSerialization::isValidJSONObject(&value) {
                return None;
            }
            NSJSONSerialization::dataWithJSONObject_options_error(&value, NSJSONWritingOptions::empty()).ok()?
        };
        serde_json::from_slice(&data.to_vec()).ok()
    })
    .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn entry(on: bool, key: u64, modifiers: u64) -> Value {
        json!({"enabled":on,"value":{"type":"standard","parameters":[32,key,modifiers]}})
    }
    fn used(hotkey: &str, entries: &Value, sources: usize) -> Option<&'static str> {
        Table { entries: entries.clone(), sources }.used_by(hotkey)
    }
    #[test]
    fn the_hotkeys_of_macos_are_found_when_they_are_on() {
        let off = json!({"64":entry(false, SPACE, COMMAND)});
        assert_eq!(used("cmd+space", &off, 1), None);
        let moved = json!({"64":entry(true, SPACE, OPTION),"61":{"enabled":1,"value":{"parameters":[32,49,786432]}}});
        assert_eq!(used("alt+space", &moved, 2), Some("Spotlight"));
        assert_eq!(used("cmd+space", &moved, 2), None);
        assert_eq!(used("ctrl+alt+space", &moved, 2), Some("switching the input source"));
        assert_eq!(used("ctrl+alt+space", &moved, 1), None, "there is nothing to switch to");
        for not in ["double:cmd", "not a hotkey"] {
            assert_eq!(used(not, &moved, 2), None);
        }
    }
    #[test]
    fn what_nobody_changed_is_not_in_the_table_and_still_works() {
        for table in [Value::Null, json!({})] {
            for (hotkey, name) in [
                ("cmd+space", "Spotlight"),
                ("left-cmd+space", "Spotlight"),
                ("shift+cmd+3", "screenshots"),
                ("ctrl+shift+cmd+4", "screenshots"),
                ("shift+cmd+5", "screenshots"),
                ("ctrl+up", "Mission Control"),
                ("ctrl+left", "switching spaces"),
                ("alt+cmd+d", "hiding the Dock"),
            ] {
                assert_eq!(used(hotkey, &table, 1), Some(name), "{hotkey}");
            }
            assert_eq!(used("alt+space", &table, 1), None);
            assert_eq!((used("ctrl+space", &table, 1), used("ctrl+space", &table, 2)), (None, Some("switching the input source")));
        }
        // Turned off or on without its keys, as System Settings also writes it.
        assert_eq!(used("ctrl+up", &json!({"32":{"enabled":0}}), 1), None);
        assert_eq!(used("ctrl+up", &json!({"32":{"enabled":1}}), 1), Some("Mission Control"));
        // The arrows have the function flag in the table.
        assert_eq!(used("ctrl+up", &json!({"32":entry(true, UP, 8650752)}), 1), Some("Mission Control"));
    }
    #[test]
    fn the_table_of_this_mac_can_be_read() {
        let table = Table::read();
        assert!(table.entries.is_null() || table.entries.is_object());
    }
}
