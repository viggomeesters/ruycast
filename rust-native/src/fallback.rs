//! Commands offered with the typed text when nothing matches it well.
use rustcast_core::{Command, Config};

/// The shipped web search. Saving a quicklink with this ID replaces it.
pub const WEB_SEARCH: &str = "quicklink.web-search";
const PREFIX: &str = "system.fallback:";

pub fn web_search() -> Command {
    serde_json::from_value(serde_json::json!({
        "id": WEB_SEARCH, "title": "Search the Web", "kind": "url",
        "target": "https://duckduckgo.com/?q={query}"
    }))
    .expect("fixed quicklink")
}
/// The shipped definition itself, not one the user saved under its ID.
pub fn is_shipped(command: &Command) -> bool {
    let shipped = web_search();
    command.id == shipped.id && command.kind == shipped.kind && command.target == shipped.target
}
/// Where the typed text goes in this command, or none when it takes no text.
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Files,
    Field(String),
}
pub fn input(command: &Command, commands: &[Command]) -> Option<Input> {
    match command.kind.as_str() {
        "builtin" if command.target == "search-files" => Some(Input::Files),
        "url" => {
            let command = rustcast_core::placeholder::nested(command, commands).ok()?;
            let plan = crate::templates::Plan::parse(&command, Default::default()).ok()?;
            match plan.fields() {
                [field] if field.options.is_empty() => Some(Input::Field(field.id.clone())),
                _ => None,
            }
        }
        "script" if command.input_prompt.is_some() => Some(Input::Field("input".into())),
        _ => None,
    }
}
/// The configured fallbacks that exist, are enabled and take text, in order.
pub fn commands(config: &Config) -> Vec<Command> {
    let shipped = [WEB_SEARCH.to_owned()];
    let all = crate::management_commands::catalog(&config.commands);
    config
        .fallbacks
        .as_deref()
        .unwrap_or(&shipped)
        .iter()
        .filter_map(|id| all.iter().find(|c| c.id.eq_ignore_ascii_case(id)))
        .filter(|c| c.enabled != Some(false) && input(c, &config.commands).is_some())
        .cloned()
        .collect()
}
/// `Search the Web for “typed text”`. The row has an ID of its own, so the
/// command itself may also be among the results.
pub fn row(command: &Command, query: &str) -> Command {
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    Command {
        id: format!("{PREFIX}{}", command.id),
        title: format!("{} for “{query}”", command.title),
        aliases: vec![],
        hotkey: None,
        imported_hotkey: None,
        ..command.clone()
    }
}
/// The command behind a fallback row.
pub fn command_id(row: &Command) -> Option<&str> {
    row.id.strip_prefix(PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(fallbacks: Option<serde_json::Value>) -> Config {
        let mut value = rustcast_core::default_config();
        value["commands"] = json!([
            {"id":"maps","title":"Maps","kind":"url","target":"https://example.com/{Place}"},
            {"id":"plain","title":"Plain","kind":"url","target":"https://example.com/"},
            {"id":"two","title":"Two","kind":"url","target":"https://example.com/{a}/{b}"},
            {"id":"add","title":"Add Task","kind":"script","target":"/usr/bin/true","arguments":["{input}"],"inputPrompt":"Task"},
            {"id":"files","title":"Search Files","kind":"builtin","target":"search-files"},
            {"id":"off","title":"Off","kind":"url","target":"https://example.com/{q}","enabled":false}
        ]);
        if let Some(fallbacks) = fallbacks {
            value["fallbacks"] = fallbacks;
        }
        rustcast_core::validate(&value).unwrap()
    }
    fn ids(config: &Config) -> Vec<String> {
        commands(config).into_iter().map(|c| c.id).collect()
    }
    #[test]
    fn only_configured_commands_that_take_text_are_offered_in_order() {
        assert_eq!(ids(&config(None)), [WEB_SEARCH]);
        assert!(ids(&config(Some(json!([])))).is_empty());
        let all = json!(["files", "plain", "two", "off", "gone", "add", "maps"]);
        assert_eq!(ids(&config(Some(all))), ["files", "add", "maps"]);
        assert_eq!(input(&config(None).commands[0], &[]), Some(Input::Field("Place".into())));
    }
    #[test]
    fn a_saved_quicklink_replaces_the_shipped_web_search() {
        let mut config = config(None);
        config.commands.push(Command { target: "https://example.org/?s={query}".into(), ..web_search() });
        let found = commands(&config);
        assert_eq!(found[0].target, "https://example.org/?s={query}");
        assert!(is_shipped(&web_search()) && !is_shipped(&found[0]));
    }
    #[test]
    fn a_row_names_the_typed_text_and_offers_creation_but_no_edits() {
        let row = row(&web_search(), " rust  lang ");
        assert_eq!(row.title, "Search the Web for “rust lang”");
        assert_eq!(command_id(&row), Some(WEB_SEARCH));
        // No website icon: showing the row must not contact the site.
        assert!(matches!(crate::presentation::icon(&row), crate::presentation::Icon::Symbol(_)));
        assert!(matches!(crate::presentation::icon(&web_search()), crate::presentation::Icon::Symbol(_)));
        let items = crate::actions::items(Some(&row), false);
        let ids = |items: Vec<crate::actions::Item>| items.into_iter().map(|i| i.id).collect::<Vec<_>>();
        let without_a_row = ids(crate::actions::items(None, false));
        assert!(without_a_row.contains(&"new-snippet") && without_a_row.contains(&"new-quicklink"));
        assert_eq!(ids(items), [vec!["open"], without_a_row].concat());
    }
}
