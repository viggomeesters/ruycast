//! Worker-only discovery of macOS System Settings panes (#1991).
//!
//! macOS 13 and later ship each System Settings pane as an ExtensionKit
//! extension. Panes that accept `x-apple.systempreferences:` URLs declare it in
//! their Info.plist, so reading those declarations covers every installed pane
//! on the running macOS version instead of a hand-kept list that drifts. Only
//! bundle metadata is read; no extension code is loaded.
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSBundle, NSDictionary, NSNumber, NSString, NSURL};
use rustcast_core::Command;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub const EXTENSIONS_ROOT: &str = "/System/Library/ExtensionKit/Extensions";
pub const ID_PREFIX: &str = "settings.";
pub const URL_PREFIX: &str = "x-apple.systempreferences:";
const EXTENSION_POINT: &str = "com.apple.Settings.extension.ui";
/// Panes whose bundle exposes only an internal name; the sidebar title is
/// computed at runtime by System Settings itself.
const KNOWN_TITLES: &[(&str, &str, &[&str])] = &[
    (
        "com.apple.Battery-Settings.extension",
        "Battery",
        &["Energy Saver", "Energy"],
    ),
    ("com.apple.HeadphoneSettings", "Headphones", &["AirPods"]),
];
const MAX_EXTENSIONS: usize = 2000;

/// True for a discovered System Settings pane command.
pub fn is_pane(command: &Command) -> bool {
    command.kind == "url"
        && command.id.starts_with(ID_PREFIX)
        && command.target.starts_with(URL_PREFIX)
}

pub fn scan(root: &Path, stop: &AtomicBool) -> Result<Vec<Command>, String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        // An older macOS without ExtensionKit panes simply has none to offer.
        return Ok(vec![]);
    };
    let mut panes = Vec::new();
    for (count, entry) in entries.enumerate() {
        if stop.load(Ordering::Acquire) {
            return Err("App discovery cancelled.".into());
        }
        if count >= MAX_EXTENSIONS {
            break;
        }
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        // macOS keeps its pages here itself; a link could lead anywhere.
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) || path.extension().is_none_or(|e| e != "appex") {
            continue;
        }
        if let Some(command) = autoreleasepool(|_| pane(&path)) {
            panes.push(command);
        }
    }
    panes.sort_by(|a, b| a.id.cmp(&b.id));
    panes.dedup_by(|a, b| a.id == b.id);
    panes.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
    Ok(panes)
}

type Info = NSDictionary<NSString, AnyObject>;

fn dictionary(value: Option<Retained<AnyObject>>) -> Option<Retained<Info>> {
    let dictionary = value?.downcast::<NSDictionary>().ok()?;
    // Info.plist dictionaries are keyed by strings; lookups only pass NSString keys
    // and every value is downcast before use.
    Some(unsafe { Retained::cast_unchecked(dictionary) })
}

fn value(dictionary: &Info, key: &str) -> Option<Retained<AnyObject>> {
    dictionary.objectForKey(&NSString::from_str(key))
}

fn string(value: Option<Retained<AnyObject>>) -> Option<String> {
    value?
        .downcast::<NSString>()
        .ok()
        .map(|s| s.to_string().trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Apple titles use typographic characters (non-breaking hyphen in "Wi‑Fi",
/// no-break space in "Apple Pay"); aliases add the plain spellings people type.
fn aliases(title: &str, extra: &[&str]) -> Vec<String> {
    let plain: String = title
        .chars()
        .filter(|c| *c != '\u{00ad}')
        .map(|c| match c {
            '\u{2010}' | '\u{2011}' => '-',
            '\u{00a0}' => ' ',
            c => c,
        })
        .collect();
    let mut aliases = vec![];
    for alias in [
        plain.clone(),
        plain.replace('-', ""),
        format!("{plain} Settings"),
    ]
    .into_iter()
    .chain(extra.iter().map(|a| (*a).to_owned()))
    {
        if alias != title && !aliases.contains(&alias) {
            aliases.push(alias);
        }
    }
    aliases
}

fn pane(path: &Path) -> Option<Command> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
    let bundle = NSBundle::bundleWithURL(&url)?;
    let info = bundle.infoDictionary()?;
    let attributes = dictionary(value(&info, "EXAppExtensionAttributes"))?;
    if string(value(&attributes, "EXExtensionPointIdentifier")).as_deref() != Some(EXTENSION_POINT)
    {
        return None;
    }
    // Panes that do not opt into the URL scheme cannot be opened directly.
    let settings = dictionary(value(&attributes, "SettingsExtensionAttributes"))?;
    let opens = value(&settings, "allowsXAppleSystemPreferencesURLScheme")
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .is_some_and(|n| n.boolValue());
    if !opens {
        return None;
    }
    let id = string(value(&info, "CFBundleIdentifier"))?;
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
    {
        return None;
    }
    let known = KNOWN_TITLES.iter().find(|(pane, _, _)| *pane == id);
    // objectForInfoDictionaryKey prefers the localized InfoPlist value.
    let title = match known {
        Some((_, title, _)) => (*title).to_owned(),
        None => {
            string(bundle.objectForInfoDictionaryKey(&NSString::from_str("CFBundleDisplayName")))?
        }
    };
    let aliases = aliases(&title, known.map_or(&[], |(_, _, extra)| extra));
    Some(Command {
        id: format!("{ID_PREFIX}{id}"),
        title,
        kind: "url".into(),
        target: format!("{URL_PREFIX}{id}"),
        aliases,
        hotkey: None,
        imported_hotkey: None,
        input_prompt: None,
        keyword: None,
        arguments: vec![],
        enabled: None,
        timeout: None,
        application_id: None,
        snippet_output: None,
        windows: vec![],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let id = autoreleasepool(|_| objc2_foundation::NSUUID::new().UUIDString().to_string());
            let p = std::env::temp_dir().join(format!("ruycast-settings-{id}"));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn appex(&self, name: &str, id: &str, point: &str, opens: bool, display: Option<&str>) {
            let root = self.0.join(format!("{name}.appex/Contents"));
            fs::create_dir_all(&root).unwrap();
            let display = display
                .map(|d| format!("<key>CFBundleDisplayName</key><string>{d}</string>"))
                .unwrap_or_default();
            let opens = if opens { "<true/>" } else { "<false/>" };
            fs::write(root.join("Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundlePackageType</key><string>XPC!</string><key>CFBundleName</key><string>{name}</string>{display}<key>EXAppExtensionAttributes</key><dict><key>EXExtensionPointIdentifier</key><string>{point}</string><key>SettingsExtensionAttributes</key><dict><key>allowsXAppleSystemPreferencesURLScheme</key>{opens}</dict></dict></dict></plist>")).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn discovers_url_openable_settings_panes_with_display_names() {
        let t = Temp::new();
        t.appex(
            "DisplaysExt",
            "com.apple.Displays-Settings.extension",
            EXTENSION_POINT,
            true,
            Some("Displays"),
        );
        t.appex(
            "PowerPreferences",
            "com.apple.Battery-Settings.extension",
            EXTENSION_POINT,
            true,
            Some("PowerPreferences"),
        );
        t.appex(
            "HomePrivacy",
            "com.apple.Home.PrivacySettingsExtension",
            EXTENSION_POINT,
            false,
            Some("Home"),
        );
        t.appex(
            "Worker",
            "com.apple.some.worker",
            "com.apple.mlhost.worker",
            true,
            Some("Worker"),
        );
        t.appex(
            "Nameless",
            "com.apple.Nameless-Settings.extension",
            EXTENSION_POINT,
            true,
            None,
        );
        fs::create_dir_all(t.0.join("NotAnExtension.app")).unwrap();
        let panes = scan(&t.0, &AtomicBool::new(false)).unwrap();
        let rows: Vec<_> = panes
            .iter()
            .map(|c| (c.title.as_str(), c.id.as_str(), c.target.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "Battery",
                    "settings.com.apple.Battery-Settings.extension",
                    "x-apple.systempreferences:com.apple.Battery-Settings.extension"
                ),
                (
                    "Displays",
                    "settings.com.apple.Displays-Settings.extension",
                    "x-apple.systempreferences:com.apple.Displays-Settings.extension"
                ),
            ]
        );
        assert!(panes.iter().all(is_pane));
        assert_eq!(
            panes[0].aliases,
            ["Battery Settings", "Energy Saver", "Energy"]
        );
        assert_eq!(panes[1].aliases, ["Displays Settings"]);
        assert_eq!(
            aliases("Wi\u{2011}Fi", &[]),
            ["Wi-Fi", "WiFi", "Wi-Fi Settings"]
        );
        assert_eq!(
            aliases("Wallet & Apple\u{a0}Pay", &[]),
            ["Wallet & Apple Pay", "Wallet & Apple Pay Settings"]
        );
        assert_eq!(
            aliases("Toegangs\u{ad}scherm", &[]),
            ["Toegangsscherm", "Toegangsscherm Settings"]
        );
    }

    #[test]
    fn non_boolean_url_flag_is_skipped_and_panes_are_not_quicklinks_or_editable() {
        let t = Temp::new();
        let root = t.0.join("OddExt.appex/Contents");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.apple.Odd-Settings.extension</string><key>CFBundleDisplayName</key><string>Odd</string><key>EXAppExtensionAttributes</key><dict><key>EXExtensionPointIdentifier</key><string>{EXTENSION_POINT}</string><key>SettingsExtensionAttributes</key><dict><key>allowsXAppleSystemPreferencesURLScheme</key><array/></dict></dict></dict></plist>")).unwrap();
        assert!(scan(&t.0, &AtomicBool::new(false)).unwrap().is_empty());
        t.appex(
            "DisplaysExt",
            "com.apple.Displays-Settings.extension",
            EXTENSION_POINT,
            true,
            Some("Displays"),
        );
        let pane = scan(&t.0, &AtomicBool::new(false)).unwrap().remove(0);
        let ids: Vec<_> = crate::action_menu::available_actions(&crate::action_menu::Context::launcher(Some(&pane), false))
            .into_iter()
            .map(|i| i.id)
            .collect();
        for hidden in ["edit", "set-alias", "set-hotkey", "disable"] {
            assert!(!ids.contains(&hidden), "{hidden} offered: {ids:?}");
        }
        assert!(!crate::session::LauncherScope::Quicklinks.matches(&pane));
        assert_eq!(
            crate::presentation::row_kind_label(&pane.id, &pane.kind),
            "System Settings"
        );
    }

    #[test]
    fn missing_extension_root_offers_no_panes_and_stop_cancels() {
        let t = Temp::new();
        assert!(scan(&t.0.join("absent"), &AtomicBool::new(false))
            .unwrap()
            .is_empty());
        t.appex(
            "DisplaysExt",
            "com.apple.Displays-Settings.extension",
            EXTENSION_POINT,
            true,
            Some("Displays"),
        );
        assert!(scan(&t.0, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn installed_mac_offers_displays_pane() {
        let root = Path::new(EXTENSIONS_ROOT);
        // Only macOS versions without ExtensionKit panes are skipped.
        if !root.exists() {
            return;
        }
        let panes = scan(root, &AtomicBool::new(false)).unwrap();
        assert!(panes.iter().any(|c| c.target
            == "x-apple.systempreferences:com.apple.Displays-Settings.extension"
            && !c.title.is_empty()));
        assert!(panes.len() >= 20, "{} panes", panes.len());
    }
}
