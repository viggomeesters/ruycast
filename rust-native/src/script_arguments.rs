//! Placeholders in the arguments of a script from `config.json`, with the
//! meaning they have in a quicklink. `{argument name="…"}` may stand anywhere.
//! `{selection}`, `{clipboard}` and `{snippet name="…"}` count only as a whole
//! argument, and every other brace is text for the script: programs have
//! braces of their own, such as `{print $1}` or `{date}`.
use crate::templates::{canonical, field_name, Context, Field, Limits, Plan, Sources};
use rustcast_core::{
    placeholder::{self, Modifier},
    script_folder, Command, Secrets,
};
use serde_json::Value;

struct Token<'a> {
    range: std::ops::Range<usize>,
    /// Without braces and modifiers.
    body: &'a str,
    modifiers: Vec<Modifier>,
}
fn tokens(argument: &str) -> impl Iterator<Item = Token<'_>> {
    placeholder::spans(argument).filter_map(|range| {
        let (body, modifiers) = placeholder::modifiers(&argument[range.start + 1..range.end - 1]);
        placeholder::is_argument(body).then_some(Token { range, body, modifiers })
    })
}
/// Whether this command asks for such values.
pub fn asks(command: &Command) -> bool {
    command.kind == "script" && command.folder_script.is_none() && command.arguments.iter().any(|argument| tokens(argument).next().is_some())
}
/// What it asks for, once per name; first the text of an input prompt.
pub fn fields(command: &Command) -> Result<Option<Vec<Field>>, String> {
    if !asks(command) {
        return Ok(None);
    }
    let all: Vec<_> = command.arguments.iter().flat_map(|argument| tokens(argument).map(|token| &argument[token.range])).collect();
    let template = Command { kind: "snippet".into(), target: all.join("\n"), input_prompt: command.input_prompt.clone(), ..Default::default() };
    let fields = Plan::parse(&template, Limits::application())?.fields().to_vec();
    if fields.iter().any(|field| field.id == "input" && command.input_prompt.is_none()) {
        return Err("An argument cannot be called input: that is the text of the input prompt.".into());
    }
    for argument in &command.arguments {
        if let Some(name) = tokens(argument).map(|token| field_name(token.body)).find(|name| secret(&fields, name)) {
            if !alone(argument) {
                return Err(format!("{name} is a password. Give it an argument of its own; the script reads it from its standard input."));
            }
        }
    }
    Ok(Some(fields))
}
fn secret(fields: &[Field], name: &str) -> bool {
    let name = canonical(name);
    fields.iter().any(|field| field.secret && canonical(&field.id) == name)
}
/// The whole argument is one token.
fn alone(argument: &str) -> bool {
    tokens(argument).next().is_some_and(|token| token.range == (0..argument.len()))
}
/// Whether this argument is a password, which the script does not get here.
pub fn is_password(fields: &[Field], argument: &str) -> bool {
    alone(argument) && tokens(argument).any(|token| secret(fields, field_name(token.body)))
}
/// The arguments of one run, and its passwords in the order of the arguments,
/// each once. `rest` gives the value of an argument without such a token.
pub fn fill(command: &Command, fields: &[Field], values: &Value, rest: impl Fn(&str) -> Result<String, String>) -> Result<(Vec<String>, Secrets), String> {
    let inputs = crate::outside::from_fields(fields);
    let filled: Vec<_> = inputs.iter().map(|input| canonical(&input.name)).zip(script_folder::fill(&inputs, values)?).collect();
    let value = |body: &str| {
        let name = canonical(field_name(body));
        filled.iter().find(|(known, _)| *known == name).map(|(_, value)| value.clone()).unwrap_or_default()
    };
    let (mut arguments, mut secrets, mut read) = (vec![], vec![], std::collections::HashSet::new());
    for argument in &command.arguments {
        let mut text = String::new();
        let mut at = 0;
        for token in tokens(argument) {
            text.push_str(&argument[at..token.range.start]);
            text.push_str(&placeholder::apply(value(token.body), &token.modifiers));
            at = token.range.end;
        }
        if is_password(fields, argument) {
            if read.insert(canonical(field_name(tokens(argument).next().expect("a password").body))) {
                secrets.push(text);
            }
        } else if at == 0 {
            arguments.push(rest(argument)?);
        } else {
            text.push_str(&argument[at..]);
            arguments.push(text);
        }
    }
    Ok((arguments, Secrets(secrets)))
}

/// The value that would make an argument start with a dash, so that the program
/// reads it as an option. Modifiers count, and so does a value with more text
/// behind it. What the author of the command wrote is left alone, as are the
/// values that `inputs` allow by themselves.
pub fn dashed<'a>(command: &'a Command, inputs: &'a [script_folder::Input], values: &Value) -> Option<&'a str> {
    if command.kind != "script" || command.folder_script.is_some() {
        return None;
    }
    let typed = values["input"].as_str().unwrap_or("");
    command.arguments.iter().find_map(|argument| {
        let mut at = 0;
        for token in tokens(argument) {
            if token.range.start != at {
                return None;
            }
            at = token.range.end;
            let name = canonical(field_name(token.body));
            let input = inputs.iter().find(|input| canonical(&input.name) == name)?;
            let given = values[&input.name].as_str().unwrap_or("");
            let text = placeholder::apply(given.into(), &token.modifiers);
            if !text.is_empty() {
                let own = !input.options.is_empty() || input.default.as_deref() == Some(given);
                return (text.starts_with('-') && !own).then_some(input.name.as_str());
            }
        }
        let text = crate::templates::typed_input(argument, typed).filter(|_| at == 0)?;
        text.starts_with('-').then_some("input")
    })
}
pub fn reads(command: &Command) -> bool {
    command.kind == "script" && command.folder_script.is_none() && command.arguments.iter().any(|argument| placeholder::is_read(argument))
}
/// Whether the script gets what is copied or selected, also through a snippet.
pub fn reads_copied(command: &Command, commands: &[Command]) -> bool {
    reads(command) && command.arguments.iter().filter(|argument| placeholder::is_read(argument)).any(|argument| {
        let template = Command { kind: "snippet".into(), target: argument.clone(), ..Default::default() };
        placeholder::nested(&template, commands).map_or(true, |whole| placeholder::reads_private(&whole.target))
    })
}
/// The command with the text of `{snippet name="…"}` in place, as far as that
/// is known before a run. Only to judge which files it uses.
pub fn with_snippets(command: &Command, commands: &[Command]) -> Command {
    let mut command = command.clone();
    if !reads(&command) {
        return command;
    }
    for argument in &mut command.arguments {
        if !placeholder::is_read(argument) || placeholder::reads_private(argument) {
            continue;
        }
        let template = Command { kind: "snippet".into(), target: argument.clone(), ..Default::default() };
        let text = placeholder::nested(&template, commands).ok()
            .filter(|whole| !placeholder::reads_private(&whole.target))
            .and_then(|whole| Plan::parse(&whole, Limits::application()).ok()?.render(&[], &Context::current(None)).ok());
        if let Some((text, _)) = text {
            *argument = text;
        }
    }
    command
}
/// What has to be read for one run: templates with their place among the
/// prepared arguments. The places come from the command itself, so nothing
/// that was typed is ever read as a placeholder.
pub struct Reads(Vec<(usize, Command)>);
impl Reads {
    /// `marker` arguments at the start are not passed on.
    pub fn new(command: &Command, marker: usize, commands: &[Command]) -> Result<Self, String> {
        if !reads(command) {
            return Ok(Self(vec![]));
        }
        let fields = fields(command)?.unwrap_or_default();
        let passed = command.arguments.iter().skip(marker).filter(|argument| !is_password(&fields, argument));
        let read = passed.enumerate().filter(|(_, argument)| placeholder::is_read(argument)).map(|(index, argument)| {
            let template = Command { kind: "snippet".into(), target: argument.clone(), ..Default::default() };
            let whole = placeholder::nested(&template, commands)?;
            if let Some(field) = Plan::parse(&whole, Limits::application())?.fields().first() {
                return Err(format!("{argument} asks for {}. A script argument can only use a snippet that asks for nothing.", field.label));
            }
            Ok((index, whole))
        });
        Ok(Self(read.collect::<Result<_, _>>()?))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// One template that needs all that these need.
    pub fn template(&self) -> Command {
        let all: Vec<_> = self.0.iter().map(|(_, template)| template.target.as_str()).collect();
        Command { kind: "snippet".into(), target: all.join("\n"), ..Default::default() }
    }
    pub fn fill(&self, prepared: &mut Command, sources: &Sources) -> Result<(), String> {
        for (index, template) in &self.0 {
            let argument = prepared.arguments.get_mut(*index).ok_or("The arguments of this script changed. Try again.")?;
            *argument = Plan::parse(template, Limits::application())?.render(&[], &Context::with(sources))?.0;
            if argument.contains('\0') {
                return Err("A script argument cannot hold a NUL character.".into());
            }
        }
        crate::execution::budget(prepared, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn script(arguments: &[&str], prompt: Option<&str>) -> Command {
        serde_json::from_value(json!({"id":"s","title":"S","kind":"script","target":"/bin/x","arguments":arguments,"inputPrompt":prompt})).unwrap()
    }
    fn run(command: &Command, values: Value) -> Result<(Vec<String>, Vec<String>), String> {
        crate::execution::prepare(command, &values).map(|ready| (ready.arguments, ready.secrets.0))
    }
    #[test]
    fn only_a_named_argument_is_a_placeholder() {
        for literal in ["{print $1}", "{}", "{Name}", "{query}", "{argument}", "{arguments name=\"x\"}", "{argument name=\"\"}", "{\"argument\": 1}", "{date}", "{time}", "x {clipboard}", "{selection}{selection}", "{snippet}", "a{b", "{{argument}}"] {
            let command = script(&[literal, "{input}", "{print $1}"], Some("Text"));
            assert!(!asks(&command), "{literal}");
            let (arguments, _) = run(&command, json!({"input":"{uuid} typed"})).unwrap();
            assert_eq!(arguments, [literal, "{uuid} typed", "{print $1}"], "an older script works as it did");
        }
    }
    #[test]
    fn values_go_where_they_stand_and_are_never_read_as_placeholders() {
        let command = script(&["awk", r#"{print "{argument name="Who"}"}"#, r#"--to={argument name="Who" | uppercase}"#, r#"{argument name="Tone" options="warm, short" default="warm"}"#, r#"{argument name="Note" optional}"#, "{input}"], Some("Text"));
        let names: Vec<_> = fields(&command).unwrap().unwrap().into_iter().map(|field| field.id).collect();
        assert_eq!(names, ["input", "Who", "Tone", "Note"]);
        let (arguments, secrets) = run(&command, json!({"input":"typed","Who":"{uuid} $(id)"})).unwrap();
        assert_eq!(arguments, ["awk", r#"{print "{uuid} $(id)"}"#, "--to={UUID} $(ID)", "warm", "", "typed"]);
        assert!(secrets.is_empty());
        for (values, wrong) in [(json!({"input":"a"}), "Who"), (json!({"Who":"a"}), "Text"), (json!({"input":"a","Who":"b","Tone":"loud"}), "Tone"), (json!({"input":"a","Who":"b","More":"c"}), "More")] {
            assert!(run(&command, values).unwrap_err().contains(wrong), "{wrong}");
        }
    }
    #[test]
    fn a_password_goes_to_standard_input_and_never_into_an_argument() {
        let command = script(&["login", r#"{argument name="Token" type="password"}"#, r#"{argument name="User" remember}"#, r#"{argument name="Token"}"#], None);
        let known = fields(&command).unwrap().unwrap();
        assert_eq!(known.iter().map(|field| (field.id.as_str(), field.secret, field.remember)).collect::<Vec<_>>(), [("Token", true, false), ("User", false, true)]);
        assert_eq!(run(&command, json!({"Token":"own key","User":"me"})).unwrap(), (vec!["login".into(), "me".into()], vec!["own key".into()]));
        assert!(run(&command, json!({"Token":"two\nlines","User":"me"})).is_err());
        let error = run(&script(&[r#"--key={argument name="Token" type="password"}"#], None), json!({"Token":"own key"})).unwrap_err();
        assert!(error.contains("standard input") && !error.contains("own key"), "{error}");
    }
    #[test]
    fn a_value_in_code_is_only_allowed_when_the_app_limits_it() {
        for (argument, limited) in [(r#"{argument name="V" options="a, b"}"#, true), (r#"{argument name="V" options="a" default="a" | trim}"#, true), (r#"{argument name="V" options=a,b}"#, false), (r#"{argument name="V" options=""}"#, false), (r#"{argument name="V" options=" , "}"#, false), (r#"{argument name="V" options = "a"}"#, false), (r#"{argument name="V"}"#, false)] {
            let command = Command { target: "/bin/sh".into(), ..script(&["-c", &format!("echo {argument}")], None) };
            let refuses = run(&command, json!({"V":"$(id)"})).is_err();
            assert_eq!(refuses, limited, "{argument}");
            assert_eq!(crate::outside::refused(&command, crate::outside::Caller::Mcp).is_none(), limited, "{argument}");
        }
    }
    #[test]
    fn copied_text_is_noticed_also_behind_a_snippet() {
        let snippet = |name: &str, text: &str| serde_json::from_value::<Command>(json!({"id":name,"title":name,"kind":"snippet","target":text})).unwrap();
        let commands = [snippet("Plain", "Hello"), snippet("Copied", "Re: {clipboard}")];
        for (argument, copied) in [("{clipboard | trim}", true), ("{selection}", true), ("{snippet name=\"Copied\"}", true), ("{snippet name=\"Plain\"}", false), ("x {clipboard}", false), ("{input}", false)] {
            assert_eq!(reads_copied(&script(&[argument], Some("Text")), &commands), copied, "{argument}");
        }
    }
    #[test]
    fn links_and_assistants_get_the_same_questions() {
        let command = script(&[r#"{argument name="Who"}"#, r#"{argument name="Token" type="password"}"#], None);
        let inputs = crate::outside::inputs(&command).unwrap();
        assert!(crate::outside::needs_password(&inputs));
        assert!(crate::outside::values(&command, &inputs, &json!({"Who":"a","Token":"b"})).unwrap_err().contains("password"));
        let plain = script(&[r#"{argument name="Who"}"#], None);
        let inputs = crate::outside::inputs(&plain).unwrap();
        assert!(crate::outside::values(&plain, &inputs, &json!({"Who":"--delete"})).unwrap_err().contains("dash"));
        assert_eq!(crate::outside::tool(&plain, &inputs)["inputs"][0]["name"], "Who");
        assert_eq!(crate::outside::form(&plain).unwrap().0[0].id, "Who");
    }
    #[test]
    fn copied_and_selected_text_and_snippets_are_read_only_where_they_were_written() {
        let command = script(&["{clipboard}", r#"{argument name="Token" type="password"}"#, "{clipboard offset=1 | uppercase}", r#"{argument name="Who"}"#, "{selection | trim}", r#"{snippet name="Sign"}"#, "{date}"], None);
        let commands: Vec<Command> = serde_json::from_value(json!([
            {"id":"a","title":"Sign","kind":"snippet","target":"Regards, {snippet name=\"Me\"}"},
            {"id":"b","title":"Me","kind":"snippet","target":"Ada {literal-brace}{clipboard}"},
            {"id":"c","title":"Ask","kind":"snippet","target":"Dear {Name}"},
        ])).unwrap();
        let mut ready = crate::execution::prepare(&command, &json!({"Token":"key","Who":"{selection}"})).unwrap();
        let read = Reads::new(&command, 0, &commands).unwrap();
        let needs = crate::templates::needs(&read.template().target);
        assert!(needs.clipboard && needs.history && needs.selection);
        let sources = Sources { clipboard: Some("now {uuid}".into()), history: vec!["now {uuid}".into(), "before".into()], selection: Some(" chosen ".into()) };
        read.fill(&mut ready, &sources).unwrap();
        assert_eq!(ready.arguments, ["now {uuid}", "BEFORE", "{selection}", "chosen", "Regards, Ada {now {uuid}", "{date}"]);
        for (argument, wrong) in [(r#"{snippet name="Ask"}"#, "asks for Name"), (r#"{snippet name="None"}"#, "None")] {
            let Err(error) = Reads::new(&script(&[argument], None), 0, &commands) else { panic!("{argument}") };
            assert!(error.contains(wrong), "{error}");
        }
        for argument in ["{clipboard}", "{selection}", r#"{snippet name="Sign"}"#] {
            for caller in [crate::outside::Caller::Link, crate::outside::Caller::Mcp] {
                assert!(crate::outside::refused(&script(&[argument], None), caller).is_some());
            }
        }
        assert!(crate::outside::refused(&script(&["{date}", "{print $1}"], None), crate::outside::Caller::Link).is_none());
    }
}
