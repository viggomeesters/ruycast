//! Standard management commands. Saved IDs or builtin targets override defaults.
use rustcast_core::Command;
pub fn system(saved: &[Command]) -> Vec<Command> {
    let mut remaining = crate::management_rest::commands(saved);
    let mut commands = Vec::new();
    if let Some(index) = remaining.iter().position(|command| command.target == "settings") {
        commands.push(remaining.remove(index));
    }
    commands.extend([("builtin.dashboard", "Ruycast Dashboard", "analytics", vec!["analytics", "dashboard", "activity"])]
        .into_iter().filter(|(id,_,target,_)| !saved.iter().any(|c| c.id==*id || (c.kind=="builtin" && c.target==*target)))
        .map(|(id,title,target,aliases)| serde_json::from_value(serde_json::json!({"id":id,"title":title,"kind":"builtin","target":target,"aliases":aliases})).expect("static management command")));
    commands.extend(remaining);
    commands.extend(crate::system_search::commands(saved));
    commands.extend(windows().filter(|c| !saved.iter().any(|s| s.id == c.id || (s.kind == "window" && s.target == c.target))));
    let save = "save-window-arrangement";
    commands.extend([(ARRANGE_ID, "Save Window Arrangement", save, "Name")]
        .into_iter().filter(|(id, _, target, _)| !saved.iter().any(|c| c.id == *id || (c.kind == "builtin" && c.target == *target)))
        .map(|(id, title, target, prompt)| serde_json::from_value(serde_json::json!({"id":id,"title":title,"kind":"builtin","target":target,"inputPrompt":prompt})).expect("static management command")));
    let search = crate::fallback::web_search();
    commands.extend((!saved.iter().any(|c| c.id == search.id)).then_some(search));
    commands
}
const ARRANGE_ID: &str = "builtin.save-window-arrangement";
/// Layouts added after the first configurations were written. The older ones
/// are ordinary saved commands, so removing one of those stays possible.
fn windows() -> impl Iterator<Item = Command> {
    [
        ("Top Half", "top-half"),
        ("Bottom Half", "bottom-half"),
        ("Top Left Quarter", "top-left-quarter"),
        ("Top Right Quarter", "top-right-quarter"),
        ("Bottom Left Quarter", "bottom-left-quarter"),
        ("Bottom Right Quarter", "bottom-right-quarter"),
        ("Center", "center"),
        ("Almost Maximize", "almost-maximize"),
    ]
    .into_iter()
    .map(|(title, target)| {
        serde_json::from_value(serde_json::json!({"id":format!("window.{target}"),"title":title,"kind":"window","target":target}))
            .expect("static window command")
    })
}
pub fn is_window_default(command: &Command) -> bool {
    windows().any(|c| c.id == command.id && c.kind == command.kind && c.target == command.target)
}

pub fn catalog(saved: &[Command]) -> Vec<Command> {
    saved.iter().cloned().chain(system(saved)).collect()
}
pub fn dashboard(command: &Command) -> bool {
    command.kind == "builtin" && command.target == "analytics"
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
    fn original_nine_defaults_keep_source_order_and_saved_overrides() {
        let defaults = system(&[]);
        assert_eq!(defaults.iter().map(|c|c.id.as_str()).collect::<Vec<_>>(), [
            "builtin.settings", "builtin.dashboard", "builtin.open-config", "builtin.reload-config", "builtin.restart", "builtin.system-monitor",
            "builtin.open-webcam", "builtin.window-search", "builtin.menu-actions", "builtin.safari-tabs", "builtin.apple-shortcuts",
            "window.top-half", "window.bottom-half", "window.top-left-quarter", "window.top-right-quarter",
            "window.bottom-left-quarter", "window.bottom-right-quarter", "window.center", "window.almost-maximize",
            "builtin.save-window-arrangement", "quicklink.web-search",
        ]);
        assert!(!defaults.iter().any(|c|matches!(c.target.as_str(), "lock-screen"|"search-files"|"processes")));
        let saved: Vec<Command> = serde_json::from_value(serde_json::json!([
            {"id":"my-dashboard","title":"Mine","kind":"builtin","target":"analytics","enabled":false},
            {"id":"builtin.settings","title":"Overridden ID","kind":"url","target":"https://example.test"},
            {"id":"custom","title":"First","kind":"builtin","target":"open-config","aliases":["custom-config"]},
            {"id":"existing.monitor","title":"My Monitor","kind":"builtin","target":"system-monitor"}
        ])).unwrap();
        assert!(!system(&saved).iter().any(|command|command.target=="system-monitor"));
        let catalog = catalog(&saved);
        assert_eq!(serde_json::to_value(&catalog[..saved.len()]).unwrap(), serde_json::to_value(&saved).unwrap());
        assert_eq!(catalog.len(), 21);
        assert!(!catalog.iter().any(|c|matches!(c.id.as_str(),"builtin.dashboard"|"builtin.open-config"|"builtin.system-monitor")));
        for command in &catalog {
            assert_eq!(catalog.iter().filter(|c|c.id==command.id).count(),1);
        }
    }
}
