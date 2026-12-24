//! One symbol for each built-in action, by target. Lists and the launcher
//! both take it from here through `presentation::icon`.
const SYMBOLS: [(&str, &str); 31] = [
    ("clipboard", "doc.on.clipboard"),
    ("snippets", "text.quote"),
    ("quicklinks", "link"),
    ("create-snippet", "text.badge.plus"),
    ("create-quicklink", "link.badge.plus"),
    ("settings", "gearshape"),
    ("analytics", "chart.bar"),
    ("open-config", "doc.text"),
    ("reload-config", "arrow.clockwise"),
    ("restart", "power"),
    ("search-files", "doc.text.magnifyingglass"),
    ("search-menu-items", "menubar.rectangle"),
    ("switch-windows", "macwindow.on.rectangle"),
    ("search-safari-tabs", "safari"),
    ("apple-shortcuts", "square.stack.3d.up"),
    ("kill-process", "xmark.octagon"),
    ("system-monitor", "gauge"),
    ("lock-screen", "lock"),
    ("open-webcam", "video"),
    ("save-window-arrangement", "rectangle.3.group"),
    ("utility-set-text", "square.and.pencil"),
    ("utility-paste-text", "text.insert"),
    ("utility-text-history", "clock.arrow.circlepath"),
    ("utility-password", "key"),
    ("utility-generate-password", "key"),
    ("utility-generate-password-characters", "key"),
    ("utility-username", "person"),
    ("utility-generate-username", "person"),
    ("utility-generate-credentials", "person.badge.key"),
    ("utility-password-history", "lock.rectangle.stack"),
    ("utility-username-history", "person.2"),
];
pub fn symbol(target: &str) -> &'static str {
    SYMBOLS.iter().find(|(known, _)| *known == target).map_or("command", |(_, symbol)| symbol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSString;
    #[test]
    fn every_built_in_action_has_a_symbol_that_macos_can_draw() {
        for (target, symbol) in SYMBOLS {
            let config = serde_json::json!({"id":"own","title":"Own","kind":"builtin","target":target,"inputPrompt":"Text"});
            let mut document = rustcast_core::default_config();
            document["commands"] = serde_json::json!([config]);
            rustcast_core::validate(&document).unwrap_or_else(|error| panic!("{target}: {error}"));
            assert!(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None).is_some(), "{symbol}");
        }
        let shipped = crate::management_commands::catalog(&rustcast_core::validate(&rustcast_core::default_config()).unwrap().commands);
        for command in shipped.iter().filter(|c| c.kind == "builtin") {
            assert_ne!(symbol(&command.target), "command", "{} has no symbol of its own", command.target);
        }
        for item in &crate::optional_commands::ALL {
            assert_ne!(symbol(item.target), "command", "{} has no symbol of its own", item.target);
        }
    }
    #[test]
    fn different_actions_look_different() {
        // The older generators are variants of the current ones.
        let variants = ["utility-password", "utility-generate-password-characters", "utility-username"];
        let mut seen = std::collections::HashSet::new();
        for (target, symbol) in SYMBOLS.iter().filter(|(target, _)| !variants.contains(target)) {
            assert!(seen.insert(symbol), "{target} shares {symbol}");
        }
    }
}
