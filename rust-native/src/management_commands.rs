//! Standard management commands. Saved IDs or builtin targets override defaults.
use rustcast_core::{builtins, Command};
/// What Ruycast adds to the saved commands.
pub fn system(saved: &[Command]) -> Vec<Command> {
    let mut commands: Vec<_> = builtins::standard()
        .filter(|b| !saved.iter().any(|c| c.id == b.id || (c.kind == b.kind && c.target == b.target)))
        .map(builtins::Builtin::command)
        .collect();
    let search = crate::fallback::web_search();
    commands.extend((!saved.iter().any(|c| c.id == search.id)).then_some(search));
    commands
}
pub fn catalog(saved: &[Command]) -> Vec<Command> {
    saved.iter().cloned().chain(system(saved)).collect()
}
pub fn dashboard(command: &Command) -> bool {
    builtins::runs(command, builtins::Run::Dashboard)
}
/// Match AppState.perform's pre-attempt validation, including Foundation whitespace.
pub fn validate_input(command: &Command, values: &serde_json::Value) -> Result<(), String> {
    if values
        .as_object()
        .is_none_or(|m| m.values().any(|v| !v.is_string()))
    {
        return Err("Input values must be strings.".into());
    }
    if let Some(prompt) = &command.input_prompt {
        let input = values["input"].as_str().unwrap_or("");
        let empty = objc2::rc::autoreleasepool(|_| {
            objc2_foundation::NSString::from_str(input)
                .stringByTrimmingCharactersInSet(
                    &objc2_foundation::NSCharacterSet::whitespaceAndNewlineCharacterSet(),
                )
                .is_empty()
        });
        if empty {
            return Err(format!("Enter {prompt}."));
        }
    }
    crate::execution::budget(command, values["input"].as_str())
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    #[test]
    fn defaults_keep_their_order_and_saved_overrides() {
        let defaults = system(&[]);
        assert_eq!(defaults.iter().map(|c|c.id.as_str()).collect::<Vec<_>>(), [
            "builtin.settings", "builtin.dashboard", "builtin.welcome", "builtin.open-config", "builtin.reload-config", "builtin.restart", "builtin.system-monitor",
            "builtin.open-webcam", "builtin.window-search", "builtin.menu-actions", "builtin.safari-tabs", "builtin.search-files", "builtin.apple-shortcuts",
            "window.top-half", "window.bottom-half", "window.top-left-quarter", "window.top-right-quarter",
            "window.bottom-left-quarter", "window.bottom-right-quarter", "window.center", "window.almost-maximize",
            "builtin.save-window-arrangement", "quicklink.web-search",
        ]);
        assert!(!defaults.iter().any(|c|matches!(c.target.as_str(), "lock-screen"|"processes")));
        let saved: Vec<Command> = serde_json::from_value(serde_json::json!([
            {"id":"my-dashboard","title":"Mine","kind":"builtin","target":"analytics","enabled":false},
            {"id":"builtin.settings","title":"Overridden ID","kind":"url","target":"https://example.test"},
            {"id":"custom","title":"First","kind":"builtin","target":"open-config","aliases":["custom-config"]},
            {"id":"existing.monitor","title":"My Monitor","kind":"builtin","target":"system-monitor"}
        ])).unwrap();
        assert!(!system(&saved).iter().any(|command|command.target=="system-monitor"));
        let catalog = catalog(&saved);
        assert_eq!(serde_json::to_value(&catalog[..saved.len()]).unwrap(), serde_json::to_value(&saved).unwrap());
        assert_eq!(catalog.len(), 23);
        assert!(!catalog.iter().any(|c|matches!(c.id.as_str(),"builtin.dashboard"|"builtin.open-config"|"builtin.system-monitor")));
        for command in &catalog {
            assert_eq!(catalog.iter().filter(|c|c.id==command.id).count(),1);
        }
    }
    /// Every command that Ruycast brings itself, as the user meets it: where it
    /// comes from, its names, its symbol and what may start it.
    fn recorded() -> Vec<String> {
        let mut document = rustcast_core::default_config();
        let shipped = rustcast_core::validate(&document).unwrap().commands;
        for builtin in builtins::switches() {
            crate::optional_commands::set(&mut document, builtin.target, true).unwrap();
        }
        let added = rustcast_core::validate(&document).unwrap().commands.split_off(shipped.len());
        let retired: Vec<_> = builtins::ALL.iter().filter(|b| b.offer == builtins::Offer::Retired)
            .map(|b| Command { id: "own".into(), title: "Own".into(), ..b.command() }).collect();
        let line = |offer: &str, c: &Command| {
            use crate::outside::{refused, Caller};
            let icon = match crate::presentation::icon(c) {
                crate::presentation::Icon::Symbol(name) => name.to_owned(),
                crate::presentation::Icon::Window(layout) => format!("window {layout}"),
                _ => "other".into(),
            };
            let mut about = vec![];
            if let Some(prompt) = &c.input_prompt { about.push(format!("asks {prompt}")); }
            if refused(c, Caller::Link).is_none() { about.push("link".into()); }
            if refused(c, Caller::Mcp).is_none() { about.push("mcp".into()); }
            if crate::fallback::input(c, &shipped).is_some() { about.push("fallback".into()); }
            if crate::actions::service_binding(c) { about.push("binds".into()); }
            format!("{offer}|{}|{}|{}|{}|{}|{icon}|{}", c.id, c.kind, c.target, c.title, c.aliases.join(","), about.join(","))
        };
        let rows = |offer: &'static str, commands: &[Command]| -> Vec<String> {
            commands.iter().filter(|c| offer != "configuration" || ["builtin", "window"].contains(&c.kind.as_str())).map(|c| line(offer, c)).collect()
        };
        [rows("configuration", &shipped), rows("standard", &system(&[])), rows("optional", &added), rows("retired", &retired)].concat()
    }
    /// What people have and may have bound must not change. A new command may
    /// stand anywhere between these.
    const RECORDED: &str = "\
configuration|clipboard|builtin|clipboard|Clipboard History|clip|doc.on.clipboard|\n\
configuration|window.left-half|window|left-half|Left Half|left-half|window left-half|link,mcp\n\
configuration|window.right-half|window|right-half|Right Half|right-half|window right-half|link,mcp\n\
configuration|window.first-third|window|first-third|First Third|first-third|window first-third|link,mcp\n\
configuration|window.center-third|window|center-third|Center Third|center-third|window center-third|link,mcp\n\
configuration|window.last-third|window|last-third|Last Third|last-third|window last-third|link,mcp\n\
configuration|window.first-two-thirds|window|first-two-thirds|First Two Thirds|first-two-thirds|window first-two-thirds|link,mcp\n\
configuration|window.last-two-thirds|window|last-two-thirds|Last Two Thirds|last-two-thirds|window last-two-thirds|link,mcp\n\
configuration|window.maximize|window|maximize|Maximize|maximize|window maximize|link,mcp\n\
configuration|window.restore|window|restore|Restore|restore|window restore|link,mcp\n\
configuration|window.next-screen|window|next-screen|Next Screen|next-screen|window next-screen|link,mcp\n\
configuration|window.previous-screen|window|previous-screen|Previous Screen|previous-screen|window previous-screen|link,mcp\n\
configuration|builtin.snippets|builtin|snippets|Search Snippets||text.quote|link,mcp\n\
configuration|builtin.quicklinks|builtin|quicklinks|Search Quicklinks||link|link,mcp\n\
configuration|builtin.create-snippet|builtin|create-snippet|Create Snippet||text.badge.plus|\n\
configuration|builtin.create-quicklink|builtin|create-quicklink|Create Quicklink||link.badge.plus|\n\
standard|builtin.settings|builtin|settings|Ruycast Settings|settings,preferences,manage,beheer,instellingen|gearshape|link,mcp,binds\n\
standard|builtin.dashboard|builtin|analytics|Ruycast Dashboard|analytics,dashboard,activity|chart.bar|link,mcp,binds\n\
standard|builtin.open-config|builtin|open-config|Open Configuration|open-config|doc.text|binds\n\
standard|builtin.reload-config|builtin|reload-config|Reload Configuration|reload-config|arrow.clockwise|binds\n\
standard|builtin.restart|builtin|restart|Restart Ruycast|restart,reload-ruycast,herstart|power|binds\n\
standard|builtin.system-monitor|builtin|system-monitor|System Monitor|system-monitor|gauge|link,mcp,binds\n\
standard|builtin.open-webcam|builtin|open-webcam|Open Webcam|webcam,camera,open-webcam|video|binds\n\
standard|builtin.window-search|builtin|switch-windows|Search Windows|windows,switch-windows|macwindow.on.rectangle|link,mcp,binds\n\
standard|builtin.menu-actions|builtin|search-menu-items|Search Menu Actions|menu-actions,menu-items|menubar.rectangle|link,mcp,binds\n\
standard|builtin.safari-tabs|builtin|search-safari-tabs|Search Safari Tabs|tabs,safari-tabs,tabbladen|safari|binds\n\
standard|builtin.search-files|builtin|search-files|Search Files|files,search-files|doc.text.magnifyingglass|link,mcp,fallback,binds\n\
standard|builtin.apple-shortcuts|builtin|apple-shortcuts|Search Apple Shortcuts|apple-shortcuts,opdrachten|square.stack.3d.up|binds\n\
standard|window.top-half|window|top-half|Top Half||window top-half|link,mcp,binds\n\
standard|window.bottom-half|window|bottom-half|Bottom Half||window bottom-half|link,mcp,binds\n\
standard|window.top-left-quarter|window|top-left-quarter|Top Left Quarter||window top-left-quarter|link,mcp,binds\n\
standard|window.top-right-quarter|window|top-right-quarter|Top Right Quarter||window top-right-quarter|link,mcp,binds\n\
standard|window.bottom-left-quarter|window|bottom-left-quarter|Bottom Left Quarter||window bottom-left-quarter|link,mcp,binds\n\
standard|window.bottom-right-quarter|window|bottom-right-quarter|Bottom Right Quarter||window bottom-right-quarter|link,mcp,binds\n\
standard|window.center|window|center|Center||window center|link,mcp,binds\n\
standard|window.almost-maximize|window|almost-maximize|Almost Maximize||window almost-maximize|link,mcp,binds\n\
standard|builtin.save-window-arrangement|builtin|save-window-arrangement|Save Window Arrangement||rectangle.3.group|asks Name,binds\n\
standard|quicklink.web-search|url|https://duckduckgo.com/?q={query}|Search the Web||magnifyingglass|link,mcp,fallback,binds\n\
optional|builtin.search-files|builtin|search-files|Search Files|files|doc.text.magnifyingglass|link,mcp,fallback,binds\n\
optional|builtin.kill-process|builtin|kill-process|Quit Process|kill,processes|xmark.octagon|\n\
optional|builtin.lock-screen|builtin|lock-screen|Lock Screen|lock|lock|link,mcp\n\
optional|builtin.utility-set-text|builtin|utility-set-text|Set Text|set-text|square.and.pencil|asks Text\n\
optional|builtin.utility-paste-text|builtin|utility-paste-text|Paste Text|paste-text|text.insert|\n\
optional|builtin.utility-text-history|builtin|utility-text-history|Text History|text-history|clock.arrow.circlepath|\n\
optional|builtin.utility-generate-password|builtin|utility-generate-password|Generate Password|password|key|\n\
optional|builtin.utility-generate-username|builtin|utility-generate-username|Generate Username|username|person|\n\
optional|builtin.utility-generate-credentials|builtin|utility-generate-credentials|Generate Username and Password|credentials|person.badge.key|\n\
optional|builtin.utility-password-history|builtin|utility-password-history|Password History|password-history|lock.rectangle.stack|\n\
optional|builtin.utility-username-history|builtin|utility-username-history|Username History|username-history|person.2|\n\
retired|own|builtin|utility-password|Own||key|\n\
retired|own|builtin|utility-username|Own||person|\n\
retired|own|builtin|utility-generate-password-characters|Own||key|\n\
";
    #[test]
    fn the_catalogue_people_already_have_does_not_change() {
        let now = recorded();
        let kept: Vec<_> = now.iter().filter(|line| RECORDED.lines().any(|known| known == *line)).cloned().collect();
        assert_eq!(kept, RECORDED.lines().collect::<Vec<_>>(), "\n{}\n", now.join("\n"));
    }
    #[test]
    fn every_symbol_can_be_drawn_and_different_commands_look_different() {
        use objc2_app_kit::NSImage;
        use objc2_foundation::NSString;
        let mut seen = std::collections::HashSet::new();
        for builtin in builtins::ALL.iter().filter(|b| b.run != builtins::Run::Layout) {
            let symbol = builtin.symbol;
            assert!(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None).is_some(), "{symbol}");
            assert_eq!(crate::presentation::icon(&builtin.command()), crate::presentation::Icon::Symbol(symbol));
            // The older generators are variants of the current ones.
            assert!(builtin.offer == builtins::Offer::Retired || seen.insert(symbol), "{} shares {symbol}", builtin.target);
        }
    }
}
