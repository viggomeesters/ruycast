//! User-facing labels shared by the native launcher and its action surfaces.
use crate::theme::size;
use rustcast_core::Command;

/// Display-only icon authority. Never carries snippet bodies, script arguments,
/// shortcut payloads, full quicklink URLs, or clipboard content.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Symbol(&'static str),
    /// A symbol a script names itself; it may not exist.
    Named(String),
    Window(String),
    Application(String),
    Path(String),
    Website {
        origin: String,
        application: Option<String>,
    },
}
pub fn icon(command: &Command) -> Icon {
    if apple_shortcut(command) {
        return Icon::Symbol("square.stack.3d.up.fill");
    }
    if let Some(icon) = command.folder_script.as_ref().and_then(|script| script.icon.clone()) {
        return Icon::Named(icon);
    }
    if crate::answers::is_answer(command) {
        return Icon::Symbol("equal.circle");
    }
    // A symbol, not the website's icon: showing a row must stay offline.
    if crate::fallback::command_id(command).is_some() || crate::fallback::is_shipped(command) {
        return Icon::Symbol("magnifyingglass");
    }
    for (prefix, symbol) in [
        ("system.tab:", "safari"),
        ("system.window:", "macwindow"),
        ("system.menu:", "menubar.rectangle"),
        ("system.kill:", "cpu"),
    ] {
        if command.target.starts_with(prefix) {
            return Icon::Symbol(symbol);
        }
    }
    if crate::system_settings::is_pane(command) {
        return Icon::Application("com.apple.systempreferences".into());
    }
    match command.kind.as_str() {
        "app" => Icon::Application(command.target.clone()),
        "path" => Icon::Path(command.target.clone()),
        "window" if command.target == rustcast_core::ARRANGEMENT => Icon::Symbol("macwindow.on.rectangle"),
        "window" if rustcast_core::LAYOUTS.contains(&command.target.as_str()) => {
            Icon::Window(command.target.clone())
        }
        "url" => website_origin(&command.target)
            .map(|origin| Icon::Website {
                origin,
                application: command.application_id.clone(),
            })
            .unwrap_or(Icon::Symbol("link")),
        "snippet" => Icon::Symbol("text.quote"),
        "script" => Icon::Symbol("terminal"),
        "builtin" => Icon::Symbol(rustcast_core::builtins::of(command).map_or("command", |builtin| builtin.symbol)),
        _ => Icon::Symbol("command"),
    }
}
pub fn website_origin(raw: &str) -> Option<String> {
    use objc2_foundation::{NSString, NSURL};
    let url = NSURL::URLWithString(&NSString::from_str(raw))?;
    let scheme = url.scheme()?.to_string().to_lowercase();
    let host = url.host()?.to_string().to_lowercase();
    if !["http", "https"].contains(&scheme.as_str())
        || host.is_empty()
        || host.contains(['{', '}', '%', ' '])
    {
        return None;
    }
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    let port = url.port().map(|p| format!(":{}", p)).unwrap_or_default();
    Some(format!("{scheme}://{host}{port}/"))
}
/// The room every launcher state keeps to the edges of a normal screen.
pub const SCREEN_MARGIN: f64 = crate::theme::space::XL;
pub fn palette_size(clipboard: bool) -> (f64, f64) {
    if clipboard {
        (1080., 700.)
    } else {
        (size::LAUNCHER_WIDTH, size::LAUNCHER_HEIGHT)
    }
}
/// Where a window of `height` opens on this part of the screen.
pub fn palette_frame(visible: [f64; 4], clipboard: bool, height: f64) -> [f64; 4] {
    let [x, y, w, h] = visible;
    let inset = (w.min(h) / 12.).clamp(0., SCREEN_MARGIN);
    let (base_width, base_height) = palette_size(clipboard);
    let width = base_width.min((w - 2. * inset).max(1.));
    let full_height = base_height.min((h - 2. * inset).max(1.));
    if clipboard {
        return [x + (w - width) / 2., y + (h - full_height) / 2., width, full_height];
    }
    // Every launcher state shares the top edge of the centered full launcher,
    // so the search field opens at one predictable spot on each screen.
    let height = height.min(full_height);
    let top = y + (h + full_height) / 2.;
    [x + (w - width) / 2., top - height, width, height]
}
/// Row label for a command; System Settings panes are not user quicklinks.
pub fn row_kind_label(id: &str, kind: &str) -> &'static str {
    if kind == "url" && id.starts_with(crate::system_settings::ID_PREFIX) {
        "System Settings"
    } else if id == crate::answers::ID {
        "Calculator"
    } else {
        kind_label(kind)
    }
}
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "snippet" => "Snippet",
        "app" => "Application",
        "url" => "Quicklink",
        "path" => "File or Folder",
        "window" => "Window",
        "script" => "Script",
        _ => "Command",
    }
}
pub fn action_title(command: &Command) -> &'static str {
    for (prefix, label) in [
        ("system.kill:", "Quit"),
        ("system.menu:", "Run"),
        ("system.tab:", "Switch to Tab"),
        ("system.window:", "Switch to Window"),
    ] {
        if command.target.starts_with(prefix) {
            return label;
        }
    }
    if apple_shortcut(command) {
        return "Run Shortcut";
    }
    if crate::answers::is_answer(command) {
        return "Copy";
    }
    if command.kind == "snippet" {
        return "Insert Snippet";
    }
    if command.id.starts_with("capture.") {
        return "Save…";
    }
    if command.kind == "script" || command.kind == "window" {
        "Run"
    } else {
        "Open"
    }
}
fn apple_shortcut(command: &Command) -> bool {
    let Some(id) = command.id.strip_prefix("apple-shortcut.") else {
        return false;
    };
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
        && command.kind == "script"
        && command.target == "/usr/bin/shortcuts"
        && command.arguments == ["run", id]
}
pub fn shortcut(value: &str) -> (String, String) {
    let lower = value.to_lowercase();
    if let Some(key) = lower.strip_prefix("double:") {
        let symbol = match key {
            "ctrl" | "left-ctrl" => "⌃",
            "right-ctrl" => "R⌃",
            "alt" | "left-alt" => "⌥",
            "right-alt" => "R⌥",
            "cmd" => "⌘",
            "left-cmd" => "L⌘",
            "right-cmd" => "R⌘",
            "shift" | "left-shift" => "⇧",
            "right-shift" => "R⇧",
            "space" => "␣",
            "fn" => "Fn",
            _ => key,
        };
        return (format!("2× {symbol}"), format!("Double tap {key}"));
    }
    if lower == "fn" {
        return ("Fn".into(), "Fn".into());
    }
    let parts: Vec<_> = lower.split('+').collect();
    let key = parts.last().copied().unwrap_or("");
    let modifiers = &parts[..parts.len().saturating_sub(1)];
    let full = modifiers.len() == 4
        && ["ctrl", "alt", "shift", "cmd"]
            .iter()
            .all(|m| modifiers.contains(m));
    let solo = (key == "left-control" && modifiers == ["ctrl"])
        || (key == "left-option" && modifiers == ["alt"]);
    let mut symbols = Vec::new();
    let mut names = Vec::new();
    if !solo {
        if full {
            symbols.push("✦");
        } else {
            for (modifier, symbol, name) in [
                ("ctrl", "⌃", "Control"),
                ("alt", "⌥", "Option"),
                ("right-alt", "R⌥", "Right Option"),
                ("fn", "Fn", "Fn"),
                ("shift", "⇧", "Shift"),
                ("cmd", "⌘", "Command"),
                ("left-cmd", "L⌘", "Left Command"),
                ("right-cmd", "R⌘", "Right Command"),
            ] {
                if modifiers.contains(&modifier) {
                    symbols.push(symbol);
                    names.push(name);
                }
            }
        }
    }
    let special = match key {
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "return" => "↵",
        "space" => "␣",
        "tab" => "⇥",
        "escape" => "esc",
        "delete" | "backspace" => "⌫",
        "left-control" => "⌃",
        "left-option" => "⌥",
        _ => "",
    };
    let key_symbol = if special.is_empty() {
        key.to_uppercase()
    } else {
        special.to_string()
    };
    let display = if symbols.is_empty() {
        key_symbol
    } else {
        format!("{} {key_symbol}", symbols.join(" "))
    };
    let label = if full {
        format!("Hyper + {key}")
    } else if solo {
        format!(
            "Left {}",
            if key == "left-control" {
                "Control"
            } else {
                "Option"
            }
        )
    } else {
        names.push(key);
        names.join(" + ")
    };
    (display, label)
}

#[cfg(test)]
mod icon_tests {
    use super::*;
    use crate::layout_rules::Frame;
    use serde_json::json;
    #[test]
    fn original_compact_keycaps_and_sided_accessibility_labels() {
        for (input, display) in [
            ("shift+ctrl+alt+cmd+left", "✦ ←"),
            ("cmd+alt+n", "⌥ ⌘ N"),
            ("ctrl+left-control", "⌃"),
            ("ctrl+alt+delete", "⌃ ⌥ ⌫"),
            ("right-cmd+a", "R⌘ A"),
        ] {
            assert_eq!(shortcut(input).0, display, "{input}");
        }
        assert_eq!(shortcut("left-cmd+a").1, "Left Command + a");
    }
    #[test]
    fn icons_never_carry_nonvisual_payloads() {
        for kind in ["snippet", "script", "builtin"] {
            let command:Command=serde_json::from_value(json!({"id":"fixture","title":"Visible name","kind":kind,"target":"PRIVATE-PAYLOAD","arguments":["PRIVATE-ARGUMENT"],"aliases":[]})).unwrap();
            let icon = icon(&command);
            assert!(matches!(icon, Icon::Symbol(_)));
            assert!(!format!("{icon:?}").contains("PRIVATE"));
        }
        let command:Command=serde_json::from_value(json!({"id":"fixture","title":"Visible link","kind":"url","target":"https://user:secret@example.test/private?q=secret#private","aliases":[]})).unwrap();
        assert_eq!(
            icon(&command),
            Icon::Website {
                origin: "https://example.test/".into(),
                application: None
            }
        );
    }
    const SCREENS: [[f64; 4]; 5] = [
        [0., 0., 1440., 900.],
        [-1440., -900., 1440., 900.],
        [1440., 120., 2560., 1415.],
        [0., 0., 640., 480.],
        [0., 0., 1., 1.],
    ];

    #[test]
    fn every_palette_is_centered_inside_its_screen() {
        for screen in SCREENS {
            for (clipboard, height) in [(false, size::LAUNCHER_HEIGHT), (false, size::SEARCH_BAR), (true, 0.)] {
                let palette = Frame::from(palette_frame(screen, clipboard, height));
                assert!(palette.width > 0. && palette.height > 0.);
                assert!(palette.inside(screen.into()), "{palette:?} leaves {screen:?}");
                assert!(palette.shares_center(screen.into()), "{palette:?} in {screen:?}");
            }
        }
    }

    #[test]
    fn the_launcher_opens_at_one_position_per_screen() {
        // #1987: every height shares the same top edge, left edge and width.
        for screen in &SCREENS[..4] {
            let full = Frame::from(palette_frame(*screen, false, size::LAUNCHER_HEIGHT));
            for height in [size::SEARCH_BAR, 200., 300.] {
                let small = Frame::from(palette_frame(*screen, false, height));
                assert!(small.shares_top(full) && small.shares_left(full));
                assert_eq!((small.width, small.height), (full.width, height));
            }
        }
    }
}
