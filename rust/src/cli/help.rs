//! Help text and its JSON form, both read from the command table.
use super::{
    arguments::signature,
    render::{columns, Style},
    table::{self, Spec, COMMANDS},
};
use serde_json::{json, Value};

pub const EXIT_CODES: &str = "0 done, 1 failed, 2 wrong usage";

pub fn usage(spec: &Spec) -> String {
    let mut line = spec.path.to_owned();
    for argument in spec.arguments {
        line += &if argument.required { format!(" {}", argument.name) } else { format!(" [{}]", argument.name) };
    }
    for option in spec.options {
        let form = signature(option.name, option.value);
        line += &if option.required { format!(" {form}") } else { format!(" [{form}]") };
    }
    line
}
/// Only what must be given, for lists of commands.
fn short(spec: &Spec) -> String {
    let words = spec.arguments.iter().map(|argument| if argument.required { argument.name.to_owned() } else { format!("[{}]", argument.name) });
    let needed = spec.options.iter().filter(|option| option.required).map(|option| signature(option.name, option.value));
    std::iter::once(spec.path.to_owned()).chain(words).chain(needed).collect::<Vec<_>>().join(" ")
}
/// The commands a topic covers: one command, plus its actions when it has any.
fn covered(topic: &str) -> Vec<&'static Spec> {
    COMMANDS.iter().filter(|spec| spec.path == topic || (spec.group() == topic && spec.action().is_some())).collect()
}
pub fn envelope(topic: Option<&str>) -> Value {
    let Some(topic) = topic else {
        return json!({"ok":true,"commands":COMMANDS.iter().map(usage).collect::<Vec<_>>(),
            "configFormat":"Readable JSON, version 1","exitCodes":{"0":"done","1":"failed","2":"wrong usage"}});
    };
    let commands = covered(topic).into_iter().map(|spec| {
        json!({"command":spec.path,"help":spec.help,"usage":format!("ruycast {}", usage(spec)),
            "arguments":spec.arguments.iter().map(|argument| json!({"name":argument.name,"help":argument.help,
                "required":argument.required,"values":argument.values.listed()})).collect::<Vec<_>>(),
            "options":spec.options.iter().map(|option| json!({"name":option.name,"value":option.value,"help":option.help,
                "required":option.required,"values":option.values.listed()})).collect::<Vec<_>>(),
            "examples":spec.examples})
    });
    json!({"ok":true,"result":commands.collect::<Vec<_>>()})
}
pub fn text(topic: Option<&str>, style: &Style) -> String {
    match topic {
        None => overview(style),
        Some(topic) => match covered(topic).as_slice() {
            [spec] => single(spec, style),
            several => {
                let help = table::GROUPS.iter().find(|(name, _)| *name == topic).map_or(several[0].help, |(_, help)| *help);
                let rows = several.iter().map(|spec| vec![short(spec), spec.help.to_owned()]).collect();
                let mut out = format!("{help}\n");
                if let Some(spec) = table::find(topic).filter(|spec| !spec.options.is_empty()) {
                    out += &options(spec, style);
                }
                out + &section("Commands", rows, style) + &format!("\nMore: ruycast help {topic} ACTION\n")
            }
        },
    }
}
fn overview(style: &Style) -> String {
    let rows = table::top_level().into_iter().map(|(name, help)| vec![name.to_owned(), help.to_owned()]).collect();
    format!("Control Ruycast from the terminal.\n\n{} ruycast COMMAND [--json]\n", style.strong("Usage:"))
        + &section("Commands", rows, style)
        + &section("Everywhere", vec![
            vec!["--json".into(), "Print JSON; this is also what a pipe or script gets".into()],
            vec!["--help".into(), "Explain a command".into()],
            vec!["--".into(), "Take the rest as text: ruycast search -- --json".into()],
        ], style)
        + &format!("\n{} {EXIT_CODES}\nMore: ruycast help COMMAND\n", style.strong("Exit codes:"))
}
fn single(spec: &Spec, style: &Style) -> String {
    let mut out = format!("{}\n\n{} ruycast {}\n", spec.help, style.strong("Usage:"), usage(spec));
    let arguments = spec.arguments.iter().map(|argument| vec![argument.name.to_owned(), with_values(argument.help, argument.values.listed())]).collect();
    out += &section("Arguments", arguments, style);
    out += &options(spec, style);
    if !spec.examples.is_empty() {
        out += &format!("\n{}\n", style.strong("Examples"));
        for example in spec.examples {
            out += &format!("  {example}\n");
        }
    }
    out
}
fn options(spec: &Spec, style: &Style) -> String {
    let rows = spec.options.iter().map(|option| vec![signature(option.name, option.value), with_values(option.help, option.values.listed())]).collect();
    section("Options", rows, style)
}
fn with_values(help: &str, values: &[&str]) -> String {
    if values.is_empty() { help.to_owned() } else { format!("{help} ({})", values.join(", ")) }
}
fn section(title: &str, rows: Vec<Vec<String>>, style: &Style) -> String {
    if rows.is_empty() {
        return String::new();
    }
    // Help wraps in the terminal; cutting it would hide what it says.
    let lines = columns(&rows, usize::MAX, &[]).into_iter().map(|line| format!("  {line}\n"));
    format!("\n{}\n", style.strong(title)) + &lines.collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_command_explains_its_arguments_options_and_examples() {
        let style = Style::plain(80);
        let overview = text(None, &style);
        for (name, _) in table::top_level() {
            assert!(overview.contains(&format!("\n  {name}")), "{name}");
        }
        for spec in COMMANDS {
            let page = text(Some(spec.path), &style);
            for part in spec.arguments.iter().map(|a| a.name).chain(spec.options.iter().map(|o| o.name)) {
                assert!(page.contains(part), "{}: {part}", spec.path);
            }
            for example in spec.examples {
                assert!(example.contains("ruycast "), "{example}");
            }
            assert_eq!(envelope(Some(spec.path))["result"][0]["command"], spec.path);
        }
    }
    #[test]
    fn the_json_overview_keeps_its_original_shape() {
        let value = envelope(None);
        assert_eq!(value["ok"], true);
        assert!(value["commands"].as_array().unwrap().iter().all(Value::is_string));
        assert_eq!(value["configFormat"], "Readable JSON, version 1");
    }
}
