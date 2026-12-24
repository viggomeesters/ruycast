//! Snippets and quicklinks: building one from options and guarding its kind.
use super::{
    arguments::{wrong, Parsed},
    Failure,
};
use serde_json::{json, Value};
use std::io::{IsTerminal, Read};

/// The kinds a command path works on; `None` for commands that take any kind.
pub fn kinds(path: &str) -> Option<(&'static str, &'static [&'static str])> {
    match path.split(' ').next() {
        Some("snippets") => Some(("snippet", &["snippet"])),
        Some("quicklinks") => Some(("quicklink", &["url", "path"])),
        _ => None,
    }
}
/// Searches in this mode are complete: no result cap and no discovered items.
pub fn list_request(mode: &str, query: &str) -> Value {
    json!({"op":"search","query":query,"mode":mode,"limit":0})
}
pub fn require_kind(path: &str, command: &Value) -> Result<(), String> {
    let Some((name, kinds)) = kinds(path) else { return Ok(()) };
    let kind = command["kind"].as_str().unwrap_or("missing");
    if kinds.contains(&kind) {
        return Ok(());
    }
    Err(format!("{} is not a {name}; its kind is {kind}.", command["id"].as_str().unwrap_or("This command")))
}
pub fn show(path: &str, config: &Value, id: &str) -> Result<Value, String> {
    let wanted = id.to_lowercase();
    let same = |value: &Value| value.as_str().is_some_and(|name| name.to_lowercase() == wanted);
    let command = config["commands"].as_array().into_iter().flatten()
        .find(|command| same(&command["id"]) || command["aliases"].as_array().is_some_and(|aliases| aliases.iter().any(same)))
        .ok_or_else(|| format!("Unknown command: {id}"))?;
    require_kind(path, command)?;
    Ok(json!({"ok":true,"result":command}))
}
/// The command described by `add` options, without an ID unless one was given.
/// `None` when the caller passed a JSON object instead.
pub fn from_options(parsed: &Parsed, stdin: impl FnOnce() -> Result<String, Failure>) -> Result<Option<Value>, Failure> {
    let spec = parsed.spec;
    let described = spec.options.iter().any(|option| option.name != "--expect-sha256" && parsed.has(option.name));
    if parsed.optional(0).is_some() {
        return if described { Err(wrong(spec, "Give either a JSON object or options, not both.")) } else { Ok(None) };
    }
    let Some(title) = parsed.option("--name") else {
        return Err(wrong(spec, "--name NAME is required, or a JSON object."));
    };
    let mut command = if spec.path == "snippets add" {
        let text = match parsed.option("--text") {
            Some(text) if text != "-" => text.to_owned(),
            _ => stdin()?,
        };
        json!({"kind":"snippet","target":text})
    } else {
        match (parsed.option("--url"), parsed.option("--path")) {
            (Some(url), None) => json!({"kind":"url","target":url}),
            (None, Some(path)) => json!({"kind":"path","target":path}),
            _ => return Err(wrong(spec, "Give one of --url URL or --path PATH.")),
        }
    };
    command["title"] = json!(title);
    for (option, field) in [
        ("--id", "id"), ("--keyword", "keyword"), ("--output", "snippetOutput"), ("--app", "applicationID"), ("--hotkey", "hotkey"),
    ] {
        if let Some(value) = parsed.option(option) {
            command[field] = json!(value);
        }
    }
    let aliases = parsed.all("--alias").collect::<Vec<_>>();
    if !aliases.is_empty() {
        command["aliases"] = json!(aliases);
    }
    Ok(Some(command))
}
pub fn text_from_stdin() -> Result<String, Failure> {
    const LIMIT: u64 = 1_048_576;
    let input = std::io::stdin();
    if input.is_terminal() {
        return Err(Failure::usage("Give --text TEXT, or pipe the text in."));
    }
    let mut text = String::new();
    input.take(LIMIT + 1).read_to_string(&mut text).map_err(|error| format!("Cannot read the text: {error}"))?;
    if text.len() as u64 > LIMIT {
        return Err("The text is larger than 1 MiB.".into());
    }
    // The newline that ends a piped line is not part of the text.
    if text.ends_with('\n') {
        text.truncate(text.len() - if text.ends_with("\r\n") { 2 } else { 1 });
    }
    Ok(text)
}
/// A readable ID that no configured ID or alias uses yet.
pub fn assign_id(command: &mut Value, configured: &[Value]) {
    if !command["id"].is_null() {
        return;
    }
    let mut name = String::new();
    for letter in command["title"].as_str().unwrap_or_default().to_lowercase().chars() {
        if letter.is_alphanumeric() {
            name.push(letter);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let prefix = if command["kind"] == "snippet" { "snippet" } else { "quicklink" };
    let name = name.trim_end_matches('-');
    let base = format!("{prefix}.{}", if name.is_empty() { "new" } else { name });
    let taken = |id: &str| configured.iter().any(|other| {
        std::iter::once(&other["id"]).chain(other["aliases"].as_array().into_iter().flatten())
            .any(|name| name.as_str().is_some_and(|name| name.to_lowercase() == id))
    });
    let id = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}"))).find(|id| !taken(id));
    command["id"] = json!(id);
}

/// The ID behind an ID or alias. Apps found on this Mac are not in the
/// configuration; `commands --all` gives their IDs.
pub fn favorite(config: &Value, name: &str, add: bool) -> std::result::Result<String, String> {
    let same = |text: &Value| text.as_str().is_some_and(|text| text.eq_ignore_ascii_case(name));
    let commands = config["commands"].as_array().into_iter().flatten();
    let saved = commands.into_iter().find(|command| same(&command["id"]) || command["aliases"].as_array().is_some_and(|aliases| aliases.iter().any(same)));
    if let Some(id) = saved.and_then(|command| command["id"].as_str()) {
        return Ok(id.into());
    }
    let standard = rustcast_core::builtins::ALL.iter().find(|builtin| {
        builtin.offer == rustcast_core::builtins::Offer::Standard && std::iter::once(&builtin.id).chain(builtin.aliases).any(|known| known.eq_ignore_ascii_case(name))
    });
    if let Some(builtin) = standard {
        return Ok(builtin.id.into());
    }
    let elsewhere = name.starts_with("discovered.") || name.starts_with(rustcast_core::script_folder::ID_PREFIX);
    if add && !elsewhere {
        return Err(format!("Unknown command: {name}. See ruycast commands --all."));
    }
    Ok(name.into())
}
pub fn favorites(config: &Value) -> Value {
    let commands = config["commands"].as_array();
    let title = |id: &str| {
        let saved = commands.into_iter().flatten().find(|command| command["id"] == id).and_then(|command| command["title"].as_str());
        saved.or_else(|| rustcast_core::builtins::ALL.iter().find(|builtin| builtin.id == id).map(|builtin| builtin.title)).unwrap_or("")
    };
    let ids = config["favorites"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let rows: Vec<_> = ids.enumerate().map(|(index, id)| json!({"place":index + 1,"id":id,"title":title(id)})).collect();
    json!({"ok":true,"result":rows})
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::arguments::{parse, Request};
    fn build(line: &[&str], stdin: &str) -> Result<Option<Value>, Failure> {
        let words = line.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        let Request::Run(parsed) = parse(&words)? else { panic!("{line:?}") };
        from_options(&parsed, || Ok(stdin.to_owned()))
    }
    #[test]
    fn options_make_valid_commands_with_unique_readable_ids() {
        let mut config = rustcast_core::default_config();
        for (line, id) in [
            (&["snippets", "add", "--name", "Best regards!", "--keyword", ";br", "--text", "Hi\n{cursor}", "--alias", "br", "--output", "teams"][..], "snippet.best-regards"),
            (&["snippets", "add", "--name", "Best  regards"], "snippet.best-regards-2"),
            (&["quicklinks", "add", "--name", "Kaart", "--url", "https://example.invalid/?q={query}", "--app", "com.apple.Safari", "--hotkey", "ctrl+alt+m"], "quicklink.kaart"),
            (&["quicklinks", "add", "--name", "Æ", "--path", "~/Documents", "--id", "docs.mine"], "docs.mine"),
        ] {
            let mut command = build(line, "from stdin").unwrap().unwrap();
            let commands = config["commands"].as_array_mut().unwrap();
            assign_id(&mut command, commands);
            assert_eq!(command["id"], id);
            commands.push(command);
        }
        let config = rustcast_core::validate(&config).unwrap();
        let find = |id: &str| config.commands.iter().find(|command| command.id == id).unwrap();
        assert_eq!(find("snippet.best-regards").target, "Hi\n{cursor}");
        assert_eq!(find("snippet.best-regards-2").target, "from stdin");
        assert_eq!(find("quicklink.kaart").application_id.as_deref(), Some("com.apple.Safari"));
        assert_eq!(find("docs.mine").kind, "path");
    }
    #[test]
    fn json_stays_possible_but_does_not_mix_with_options() {
        assert!(build(&["snippets", "add", "{}", "--expect-sha256", "x"], "").unwrap().is_none());
        for line in [
            &["snippets", "add", "{}", "--name", "x"][..], &["snippets", "add"], &["quicklinks", "add", "--name", "x"],
            &["quicklinks", "add", "--name", "x", "--url", "https://e.invalid", "--path", "/"],
        ] {
            assert_eq!(build(line, "").unwrap_err().code, crate::cli::EXIT_USAGE, "{line:?}");
        }
    }
    #[test]
    fn show_and_remove_refuse_another_kind() {
        let config = json!({"commands":[{"id":"my.script","kind":"script"},{"id":"Snip","kind":"snippet","aliases":["Sn"]},{"id":"p","kind":"path"}]});
        assert_eq!(show("snippets show", &config, "sn").unwrap()["result"]["id"], "Snip");
        assert_eq!(show("quicklinks show", &config, "p").unwrap()["result"]["id"], "p");
        assert_eq!(show("snippets show", &config, "my.script").unwrap_err(), "my.script is not a snippet; its kind is script.");
        assert!(show("quicklinks show", &config, "Snip").is_err());
        assert!(require_kind("config remove", &config["commands"][0]).is_ok());
    }
}
