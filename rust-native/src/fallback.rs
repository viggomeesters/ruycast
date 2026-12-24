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
        "builtin" if rustcast_core::builtins::of(command).is_some_and(|builtin| builtin.fallback) => Some(Input::Files),
        "url" => {
            let command = rustcast_core::placeholder::nested(command, commands).ok()?;
            let plan = crate::templates::Plan::parse(&command, Default::default()).ok()?;
            match plan.fields() {
                [field] if field.options.is_empty() && !field.secret => Some(Input::Field(field.id.clone())),
                _ => None,
            }
        }
        "script" if crate::script_arguments::asks(command) => match crate::script_arguments::fields(command).ok()??.as_slice() {
            [field] if field.options.is_empty() && !field.secret => Some(Input::Field(field.id.clone())),
            _ => None,
        },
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
/// Settings changes one command and leaves every other ID in the list as it
/// is, also an ID that is unknown or disabled now.
fn configured(config: &Config) -> Vec<String> {
    config.fallbacks.clone().unwrap_or_else(|| vec![WEB_SEARCH.into()])
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Choice {
    pub id: String,
    pub title: String,
    /// The setting after turning this one on or off.
    pub toggled: Vec<String>,
    /// The setting after moving it one place up, unless it is the first.
    pub raised: Option<Vec<String>>,
}
/// What Settings shows: the chosen fallbacks in order, and the commands that
/// could be added.
pub fn choices(config: &Config) -> (Vec<Choice>, Vec<Choice>) {
    let ids = configured(config);
    let at = |id: &str| ids.iter().position(|known| known.eq_ignore_ascii_case(id));
    let chosen = commands(config);
    let shown = chosen
        .iter()
        .enumerate()
        .map(|(index, command)| Choice {
            id: command.id.clone(),
            title: command.title.clone(),
            toggled: ids.iter().filter(|id| !id.eq_ignore_ascii_case(&command.id)).cloned().collect(),
            raised: index.checked_sub(1).and_then(|above| {
                let mut next = ids.clone();
                next.swap(at(&chosen[above].id)?, at(&command.id)?);
                Some(next)
            }),
        })
        .collect();
    let mut rest: Vec<_> = crate::management_commands::catalog(&config.commands)
        .into_iter()
        .filter(|c| c.enabled != Some(false) && at(&c.id).is_none() && input(c, &config.commands).is_some())
        .map(|c| Choice { toggled: ids.iter().cloned().chain([c.id.clone()]).collect(), id: c.id, title: c.title, raised: None })
        .collect();
    if ids.len() >= MOST {
        rest.clear();
    }
    rest.sort_by_key(|choice| choice.title.to_lowercase());
    (shown, rest)
}
/// The most that a configuration may hold.
const MOST: usize = 10;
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
    fn a_script_takes_the_typed_text_only_when_it_asks_for_one_thing() {
        let ask = |arguments: serde_json::Value, prompt: Option<&str>| input(&serde_json::from_value(json!({"id":"s","title":"S","kind":"script","target":"/bin/x","arguments":arguments,"inputPrompt":prompt})).unwrap(), &[]);
        assert_eq!(ask(json!(["{input}"]), Some("Text")), Some(Input::Field("input".into())));
        assert_eq!(ask(json!(["{argument name=\"Who\"}"]), None), Some(Input::Field("Who".into())));
        assert_eq!(ask(json!(["{input}", "{argument name=\"Who\"}"]), Some("Text")), None);
        assert_eq!(ask(json!(["{argument name=\"Key\" type=\"password\"}"]), None), None);
        assert_eq!(ask(json!(["{argument name=\"Tone\" options=\"a, b\"}"]), None), None);
        assert_eq!(ask(json!(["x"]), None), None);
    }
    #[test]
    fn settings_change_one_choice_and_keep_the_ids_they_do_not_show() {
        let config = config(Some(json!(["gone", "files", "off", "add"])));
        let (chosen, rest) = choices(&config);
        let ids = |list: &[Choice]| list.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!((ids(&chosen), ids(&rest)), (vec!["files".into(), "add".into()], vec!["maps".into(), WEB_SEARCH.into()]));
        assert_eq!(chosen[0].raised, None);
        assert_eq!(chosen[1].raised.as_ref().unwrap(), &["gone", "add", "off", "files"]);
        assert_eq!(chosen[1].toggled, ["gone", "files", "off"]);
        assert_eq!(rest[0].toggled, ["gone", "files", "off", "add", "maps"]);
    }
    #[test]
    fn web_search_can_go_and_come_back_and_a_full_list_offers_nothing() {
        let (chosen, _) = choices(&config(None));
        assert_eq!(chosen[0].toggled, Vec::<String>::new());
        let (chosen, rest) = choices(&config(Some(json!([]))));
        assert!(chosen.is_empty());
        assert_eq!(rest.iter().find(|c| c.id == WEB_SEARCH).unwrap().toggled, [WEB_SEARCH]);
        let full: Vec<_> = (0..MOST).map(|i| format!("gone{i}")).collect();
        assert!(choices(&config(Some(json!(full)))).1.is_empty());
    }
    #[test]
    fn a_password_is_never_asked_from_the_search_text() {
        let secret = Command { target: r#"https://a.test/{argument name="Token" type="password"}"#.into(), ..web_search() };
        assert!(input(&secret, &[]).is_none() && input(&web_search(), &[]).is_some());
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
        use crate::action_menu::{available_actions, Context};
        let ids = |command| available_actions(&Context::launcher(command, false)).into_iter().map(|item| item.id).collect::<Vec<_>>();
        let without_a_row = ids(None);
        assert!(without_a_row.contains(&"new-snippet") && without_a_row.contains(&"new-quicklink"));
        assert_eq!(ids(Some(&row)), [vec!["open"], without_a_row].concat());
    }
}
