//! The single declaration of every command, argument and option.
use rustcast_core::LAYOUTS;

/// What a value may be. `OneOf` is enforced; `Known` only feeds completion,
/// because the running app owns the full list.
#[derive(Clone, Copy, Debug)]
pub enum Values {
    Any,
    File,
    /// JSON, or a file written as @FILE.
    AtFile,
    Command,
    OneOf(&'static [&'static str]),
    Known(&'static [&'static str]),
}
impl Values {
    pub fn listed(self) -> &'static [&'static str] {
        match self {
            Self::OneOf(values) | Self::Known(values) => values,
            _ => &[],
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Argument {
    pub name: &'static str,
    pub help: &'static str,
    pub required: bool,
    /// Takes all remaining words as one value.
    pub words: bool,
    pub values: Values,
}
#[derive(Clone, Copy, Debug)]
pub struct Opt {
    pub name: &'static str,
    /// Name of the value it takes; a switch has none.
    pub value: Option<&'static str>,
    pub help: &'static str,
    pub required: bool,
    pub repeat: bool,
    pub values: Values,
}
/// How a successful reply reads in a terminal.
#[derive(Clone, Copy, Debug)]
pub enum View {
    /// Aligned names and values.
    Fields,
    /// Columns as (heading, dotted path in each row).
    Table(&'static [(&'static str, &'static str)]),
    /// Fields, with what needs attention said first in sentences.
    Status,
    /// Indented JSON, for documents people save or edit.
    Document,
    /// One sentence; the reply itself holds nothing more to say.
    Done(&'static str),
    /// Output of the command that ran.
    Run,
}
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub path: &'static str,
    pub help: &'static str,
    pub arguments: &'static [Argument],
    pub options: &'static [Opt],
    pub examples: &'static [&'static str],
    pub view: View,
}
impl Spec {
    pub fn group(&self) -> &'static str {
        self.path.split(' ').next().unwrap_or(self.path)
    }
    pub fn action(&self) -> Option<&'static str> {
        self.path.split_once(' ').map(|(_, action)| action)
    }
    pub fn option(&self, name: &str) -> Option<&'static Opt> {
        self.options.iter().find(|option| option.name == name)
    }
}
const fn required(name: &'static str, help: &'static str) -> Argument {
    Argument { name, help, required: true, words: false, values: Values::Any }
}
const fn optional(name: &'static str, help: &'static str) -> Argument {
    Argument { required: false, ..required(name, help) }
}
const fn query(help: &'static str) -> Argument {
    Argument { words: true, ..optional("QUERY", help) }
}
const fn of(argument: Argument, values: Values) -> Argument {
    Argument { values, ..argument }
}
const fn switch(name: &'static str, help: &'static str) -> Opt {
    Opt { name, value: None, help, required: false, repeat: false, values: Values::Any }
}
const fn value(name: &'static str, value: &'static str, help: &'static str) -> Opt {
    Opt { value: Some(value), ..switch(name, help) }
}
const fn option_of(option: Opt, values: Values) -> Opt {
    Opt { values, ..option }
}
const fn must(option: Opt) -> Opt {
    Opt { required: true, ..option }
}
const fn repeated(option: Opt) -> Opt {
    Opt { repeat: true, ..option }
}
const fn spec(path: &'static str, help: &'static str, view: View) -> Spec {
    Spec { path, help, arguments: &[], options: &[], examples: &[], view }
}

const EXPECT: Opt = value("--expect-sha256", "SHA", "Only apply when the configuration still has this hash (see config get)");
const CONFIRM: Opt = must(switch("--confirm", "Confirm; there is no undo"));
const DRY_RUN: Opt = switch("--dry-run", "Show what would happen without doing it");
const HEADLESS: Opt = switch("--headless", "Run without the interface, hotkeys or clipboard capture");
const NAME: Opt = value("--name", "NAME", "Title shown in the launcher");
const ALIAS: Opt = repeated(value("--alias", "ALIAS", "Extra name to find it by; repeat for more"));
const HOTKEY: Opt = value("--hotkey", "KEYS", "Global hotkey, such as ctrl+alt+m");
const ID: Opt = value("--id", "ID", "Command ID; made from the name when omitted");
const JSON_COMMAND: Argument = of(optional("JSON_OR_@FILE", "A complete command object instead of options"), Values::AtFile);
const COMMAND_ROWS: View = View::Table(&[("ID", "id"), ("TITLE", "title"), ("KIND", "kind"), ("TARGET", "target")]);
const SCRIPT_ROWS: View = View::Table(&[("ID", "id"), ("TITLE", "title"), ("APPROVED", "approved"), ("PROBLEM", "problem")]);
const LIBRARY_SAVED: View = View::Done("Removed.");

/// Names that only group other commands, with their one-line help.
pub const GROUPS: &[(&str, &str)] = &[
    ("snippets", "List, show, add and remove snippets"),
    ("quicklinks", "List, show, add and remove quicklinks"),
    ("clipboard", "Search and manage clipboard history"),
    ("config", "Read and change the configuration"),
    ("favorites", "Pin commands and change their order"),
    ("arguments", "See and forget the last values of arguments"),
    ("utilities", "Import data for the built-in utilities"),
    ("services", "Restart background services that stopped"),
    ("recovery", "Handle files that were set aside because they were damaged"),
    ("scripts", "Add and approve scripts in the script folder"),
    ("links", "Choose which commands ruycast:// links run without asking"),
];

pub const COMMANDS: &[Spec] = &[
    Spec {
        arguments: &[of(optional("COMMAND", "Command to explain; add its action for more detail"), Values::Command), optional("ACTION", "Action of that command")],
        examples: &["ruycast help snippets add"],
        ..spec("help", "Explain a command", View::Fields)
    },
    spec("version", "Show the version of this command-line tool", View::Fields),
    spec("status", "Show whether Ruycast runs and what needs attention", View::Status),
    Spec {
        arguments: &[query("Words to find")],
        options: &[
            option_of(value("--mode", "MODE", "What to search; commands when omitted"), Values::Known(&[
                "commands", "snippets", "quicklinks", "clipboard", "files", "windows", "menus", "tabs", "shortcuts", "processes",
            ])),
            value("--limit", "N", "At most N results; 0 for all, 100 when omitted"),
        ],
        examples: &["ruycast search safari", "ruycast search --mode windows notes --limit 5"],
        ..spec("search", "Search commands, apps and other sources", COMMAND_ROWS)
    },
    Spec {
        options: &[switch("--all", "Also list standard commands, discovered apps and System Settings panes")],
        examples: &["ruycast commands --all"],
        ..spec("commands", "List the configured commands", COMMAND_ROWS)
    },
    Spec {
        arguments: &[required("ID", "Command ID or alias")],
        options: &[
            value("--input", "JSON_OR_TEXT", "Text for the input field, or a JSON object with named fields"),
            switch("--secrets", "Ask for the password arguments, or read them from standard input, one line each"),
            value("--app", "BUNDLE_ID", "Open a link, file or folder once with this app"),
            DRY_RUN,
            switch("--force-quit", "End a listed process at once, without saving; needs --confirm"),
            switch("--confirm", "Confirm --force-quit, or answer yes for a script that asks before it runs"),
            value("--foreground", "JSON", "Original app identity from a menu search"),
        ],
        examples: &["ruycast run window.left-half", "ruycast run my.script --input 'coffee & tea'", "ruycast run my.link --app com.apple.Safari", "ruycast run scripts/publish.sh --secrets < token.txt", "ruycast run system.kill:ID --force-quit --confirm"],
        ..spec("run", "Run a command", View::Run)
    },
    Spec {
        arguments: &[of(required("LAYOUT", "Where to put the window"), Values::OneOf(LAYOUTS))],
        examples: &["ruycast window left-half"],
        ..spec("window", "Move the window of the frontmost app", View::Done("Window moved."))
    },
    Spec {
        arguments: &[of(optional("MODE", "What to open; the launcher when omitted"), Values::Known(&[
            "commands", "clipboard", "snippets", "quicklinks", "files", "menus", "windows", "tabs", "shortcuts", "processes", "settings", "analytics",
        ]))],
        examples: &["ruycast show clipboard"],
        ..spec("show", "Open the launcher or one of its views", View::Done("Opened."))
    },
    spec("welcome", "Open the guide with the first steps: hotkey, permissions and clipboard history", View::Done("Opened.")),
    Spec {
        arguments: &[query("Words to find")],
        ..spec("snippets list", "List all enabled snippets", View::Table(&[("ID", "id"), ("TITLE", "title"), ("KEYWORD", "keyword"), ("TEXT", "target")]))
    },
    Spec {
        arguments: &[required("ID", "Snippet ID or alias")],
        ..spec("snippets show", "Show one snippet", View::Fields)
    },
    Spec {
        arguments: &[JSON_COMMAND],
        options: &[
            NAME,
            value("--text", "TEXT", "Snippet text; read from standard input when omitted or -"),
            value("--keyword", "KEYWORD", "Typing this inserts the snippet"),
            option_of(value("--output", "FORMAT", "How the text is pasted; plain when omitted"), Values::OneOf(&["plain", "teams", "html"])),
            ALIAS, HOTKEY, ID, EXPECT,
        ],
        examples: &[
            "ruycast snippets add --name 'Best regards' --keyword ';br' --text 'Best regards,'",
            "pbpaste | ruycast snippets add --name 'Meeting notes'",
        ],
        ..spec("snippets add", "Add a snippet", View::Done("Snippet added."))
    },
    Spec {
        arguments: &[required("ID", "Snippet ID")],
        options: &[EXPECT],
        ..spec("snippets remove", "Remove a snippet", LIBRARY_SAVED)
    },
    Spec {
        arguments: &[query("Words to find")],
        ..spec("quicklinks list", "List all enabled quicklinks", View::Table(&[("ID", "id"), ("TITLE", "title"), ("TARGET", "target")]))
    },
    Spec {
        arguments: &[required("ID", "Quicklink ID or alias")],
        ..spec("quicklinks show", "Show one quicklink", View::Fields)
    },
    Spec {
        arguments: &[JSON_COMMAND],
        options: &[
            NAME,
            value("--url", "URL", "Link to open; {query} asks for text"),
            option_of(value("--path", "PATH", "File or folder to open instead of a URL"), Values::File),
            value("--app", "BUNDLE_ID", "App to open it with, such as com.apple.Safari"),
            ALIAS, HOTKEY, ID, EXPECT,
        ],
        examples: &["ruycast quicklinks add --name 'Search maps' --url 'https://example.com/maps?q={query}' --alias maps"],
        ..spec("quicklinks add", "Add a quicklink", View::Done("Quicklink added."))
    },
    Spec {
        arguments: &[required("ID", "Quicklink ID")],
        options: &[EXPECT],
        ..spec("quicklinks remove", "Remove a quicklink", LIBRARY_SAVED)
    },
    Spec {
        arguments: &[query("Words to find")],
        ..spec("clipboard list", "List clipboard history", View::Table(&[("ID", "id"), ("DATE", "date"), ("TEXT", "text")]))
    },
    Spec {
        arguments: &[query("Words to find")],
        ..spec("clipboard export", "Print clipboard history as JSON", View::Document)
    },
    Spec {
        arguments: &[of(required("JSON_OR_@FILE", "Text and file items with IDs that start with raycast-"), Values::AtFile)],
        examples: &["ruycast clipboard import @raycast-items.json"],
        ..spec("clipboard import", "Add items of a Raycast import to clipboard history", View::Fields)
    },
    Spec { arguments: &[required("ID", "Item ID")], ..spec("clipboard copy", "Copy an item again", View::Done("Copied.")) },
    Spec { arguments: &[required("ID", "Item ID")], ..spec("clipboard paste", "Paste an item in the frontmost app", View::Done("Pasted.")) },
    Spec { arguments: &[required("ID", "Item ID")], ..spec("clipboard delete", "Delete one item", View::Done("Deleted.")) },
    Spec {
        options: &[
            switch("--pinned", "Delete the pinned items too"),
            switch("--with-damaged-copies", "Also delete unreadable older histories that were set aside"),
        ],
        ..spec("clipboard clear", "Delete the clipboard history except pinned items", View::Fields)
    },
    spec("clipboard restore", "Merge a repaired set-aside history back, with its images", View::Fields),
    spec("clipboard pause", "Stop recording the clipboard", View::Done("Clipboard history is paused.")),
    spec("clipboard resume", "Record the clipboard again", View::Done("Clipboard history is recording.")),
    spec("config path", "Show where the configuration file is", View::Fields),
    Spec {
        arguments: &[of(optional("ABSOLUTE_PATH", "Folder to use from now on"), Values::File)],
        ..spec("config directory", "Show or change the configuration folder", View::Fields)
    },
    spec("config get", "Print the configuration and its hash", View::Document),
    spec("config init", "Create a configuration when there is none", View::Fields),
    Spec {
        arguments: &[of(optional("PATH", "File to check; the active one when omitted"), Values::File)],
        ..spec("config validate", "Check a configuration file", View::Done("The configuration is valid."))
    },
    Spec {
        arguments: &[of(required("KEY", "Setting, with dots for nested ones"), Values::OneOf(rustcast_core::SETTINGS)), required("JSON", "New value as JSON or @FILE")],
        options: &[EXPECT],
        examples: &["ruycast config set theme '\"dark\"'", "ruycast config set clipboard.limit 500"],
        ..spec("config set", "Change one setting", View::Done("Saved."))
    },
    Spec {
        arguments: &[of(required("JSON_OR_@FILE", "Complete command object"), Values::AtFile)],
        options: &[EXPECT],
        ..spec("config add", "Add a command", View::Done("Command added."))
    },
    Spec {
        arguments: &[required("ID", "Command ID")],
        options: &[EXPECT],
        ..spec("config remove", "Remove a command", View::Done("Removed."))
    },
    Spec {
        arguments: &[of(required("@FILE", "Complete configuration"), Values::AtFile)],
        options: &[must(EXPECT)],
        ..spec("config replace", "Replace the whole configuration", View::Done("Saved."))
    },
    spec("config reload", "Read the configuration again", View::Done("Configuration reloaded.")),
    Spec {
        arguments: &[of(required("SOURCE", "Another Ruycast config.json"), Values::File)],
        options: &[DRY_RUN, switch("--without-hotkeys", "Import hotkeys as inactive"), EXPECT],
        ..spec("config import-commands", "Import quicklinks and scripts from another configuration", View::Fields)
    },
    Spec {
        options: &[DRY_RUN, EXPECT],
        ..spec("config activate-imported-hotkeys", "Turn on hotkeys imported as inactive", View::Fields)
    },
    Spec {
        arguments: &[of(required("SOURCE", "Another Ruycast config.json"), Values::File)],
        options: &[DRY_RUN, EXPECT],
        ..spec("config import-window-hotkeys", "Import window hotkeys from another configuration", View::Fields)
    },
    Spec {
        arguments: &[of(required("JSON_OR_@FILE", "Utilities profile object"), Values::AtFile)],
        ..spec("utilities import", "Import text and username history", View::Fields)
    },
    Spec {
        examples: &["ruycast scripts list"],
        ..spec("scripts list", "List the scripts in the script folder", SCRIPT_ROWS)
    },
    Spec {
        arguments: &[required("NAME", "Title of the new script")],
        options: &[value("--interpreter", "NAME", "sh when omitted; a name such as python3, or an absolute path")],
        examples: &["ruycast scripts new 'Say hello'", "ruycast scripts new Resize --interpreter python3"],
        ..spec("scripts new", "Write a script with its settings, ready for your code", View::Fields)
    },
    Spec {
        arguments: &[required("SCRIPT", "File name or ID of the script")],
        options: &[value("--digest", "DIGEST", "Only approve the version with this digest (see scripts list --json)")],
        ..spec("scripts approve", "Allow a new or changed script to run", View::Done("Approved."))
    },
    Spec {
        arguments: &[optional("SCRIPT", "File name or ID; every script when omitted")],
        ..spec("scripts check", "Find mistakes in script headers and permissions", SCRIPT_ROWS)
    },
    Spec {
        examples: &["claude mcp add ruycast -- ruycast mcp"],
        ..spec("mcp", "Offer allowed commands to an assistant (Model Context Protocol)", View::Fields)
    },
    Spec {
        arguments: &[required("ID", "Command ID, or read-tools for searching names and status")],
        ..spec("mcp allow", "Let assistants run a command", View::Done("Allowed."))
    },
    Spec {
        arguments: &[required("ID", "Command ID, or read-tools for searching names and status")],
        ..spec("mcp deny", "Stop letting assistants run a command", View::Done("Denied."))
    },
    Spec {
        arguments: &[required("ID", "Command ID")],
        ..spec("links allow", "Let links run a command without asking", View::Done("Allowed."))
    },
    Spec {
        arguments: &[required("ID", "Command ID")],
        ..spec("links deny", "Ask before a link runs a command", View::Done("Links ask first."))
    },
    Spec {
        options: &[
            value("--command", "ID", "Only this command"),
            switch("--errors", "Only failures; reaches further back"),
            value("--limit", "N", "At most N entries, 1-500; 50 when omitted"),
        ],
        examples: &["ruycast logs --errors --limit 20"],
        ..spec("logs", "Show recent command runs", View::Table(&[
            ("DATE", "date"), ("COMMAND", "commandID"), ("SOURCE", "source"), ("OK", "success"), ("MS", "durationMS"), ("MESSAGE", "message"),
        ]))
    },
    Spec {
        options: &[value("--since", "PERIOD", "1d-90d, such as 7d or 2w; 7d when omitted")],
        ..spec("logs summary", "Count runs and failures per command", View::Fields)
    },
    Spec {
        arguments: &[optional("DAYS", "Keep failures this long, 30-90")],
        ..spec("logs retention", "Show or change how long failures are kept", View::Fields)
    },
    spec("logs path", "Show where the log file is", View::Fields),
    Spec { options: &[CONFIRM], ..spec("logs clear", "Delete the command log", View::Done("Command log cleared.")) },
    spec("usage", "Show how often each command ran", View::Fields),
    spec("analytics", "Show usage analytics", View::Fields),
    spec("analytics summary", "Show usage analytics", View::Fields),
    spec("analytics export", "Print analytics as JSON", View::Document),
    spec("analytics pause", "Stop recording analytics", View::Done("Analytics are paused.")),
    spec("analytics resume", "Record analytics again", View::Done("Analytics are recording.")),
    Spec {
        arguments: &[required("DAYS", "1-90")],
        ..spec("analytics retention", "Change how long analytics are kept", View::Done("Saved."))
    },
    Spec { options: &[CONFIRM], ..spec("analytics reset", "Delete analytics", View::Done("Analytics cleared.")) },
    spec("performance", "Show response times of the interface", View::Fields),
    spec("performance summary", "Show response times of the interface", View::Fields),
    spec("performance check", "Compare speed, memory and idle processor use with the budgets", View::Table(&[
        ("CHECK", "title"), ("MEASURED", "measured"), ("BUDGET", "budget"), ("UNIT", "unit"), ("SAMPLES", "samples"), ("NOT FINISHED", "unfinished"), ("RESULT", "result"),
    ])),
    Spec { options: &[CONFIRM], ..spec("performance reset", "Clear the response times", View::Done("Response times cleared.")) },
    spec("favorites list", "List the pinned commands in their order", View::Table(&[("PLACE", "place"), ("ID", "id"), ("TITLE", "title")])),
    Spec {
        arguments: &[required("ID", "Command ID or alias")],
        examples: &["ruycast favorites add clipboard"],
        ..spec("favorites add", "Show a command before you type", View::Done("Added."))
    },
    Spec { arguments: &[required("ID", "Command ID or alias")], ..spec("favorites remove", "Take a command from the favorites", View::Done("Removed.")) },
    Spec {
        arguments: &[required("ID", "Command ID or alias"), required("PLACE", "Its new place, from 1")],
        examples: &["ruycast favorites move clipboard 1"],
        ..spec("favorites move", "Change the order of the favorites", View::Done("Moved."))
    },
    spec("arguments list", "List the commands whose last values are kept, without the values", View::Table(&[("COMMAND", "id"), ("ARGUMENTS", "arguments")])),
    Spec {
        arguments: &[optional("ID", "Command ID or alias; every command when omitted")],
        ..spec("arguments clear", "Forget the last values of arguments", View::Done("Forgotten."))
    },
    spec("search-ranking", "Show how many recent choices rank search results", View::Fields),
    spec("search-ranking summary", "Show how many recent choices rank search results", View::Fields),
    Spec { options: &[CONFIRM], ..spec("search-ranking reset", "Forget recent choices", View::Done("Search ranking cleared.")) },
    spec("monitor", "Show processor, memory and disk use", View::Fields),
    Spec {
        arguments: &[query("Words to find")],
        ..spec("processes", "List running processes", View::Table(&[
            ("PROCESS", "command.title"), ("CPU %", "metrics.cpuPercent"), ("MEMORY", "metrics.memoryBytes"), ("ID", "command.id"),
        ]))
    },
    Spec { options: &[HEADLESS], ..spec("start", "Start Ruycast", View::Done("Ruycast is running.")) },
    Spec { options: &[HEADLESS], ..spec("restart", "Stop Ruycast and start it again", View::Done("Ruycast restarted.")) },
    spec("reload", "Read the configuration again without restarting", View::Done("Configuration reloaded.")),
    spec("services restart", "Start background services that stopped after an error", View::Fields),
    spec("recovery dismiss", "Stop reporting files that were set aside; the files stay", View::Fields),
    spec("quit", "Stop Ruycast", View::Done("Ruycast is stopping.")),
    Spec {
        arguments: &[of(required("SHELL", "Your shell"), Values::OneOf(&["zsh", "bash", "fish"]))],
        examples: &["ruycast completion zsh", "ruycast completion fish > ~/.config/fish/completions/ruycast.fish"],
        ..spec("completion", "Print the lines that turn on completion in your shell", View::Fields)
    },
];

/// Top-level names in table order, each with its one-line help.
pub fn top_level() -> Vec<(&'static str, &'static str)> {
    let mut names: Vec<(&str, &str)> = Vec::new();
    for spec in COMMANDS {
        let name = spec.group();
        if names.iter().any(|(known, _)| *known == name) {
            continue;
        }
        let help = GROUPS.iter().find(|(group, _)| *group == name).map_or(spec.help, |(_, help)| help);
        names.push((name, help));
    }
    names
}
pub fn actions(group: &str) -> impl Iterator<Item = &'static Spec> + '_ {
    COMMANDS.iter().filter(move |spec| spec.group() == group && spec.action().is_some())
}
pub fn find(path: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|spec| spec.path == path)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every command and option stands in the documentation, an option in the
    /// same line as its command. Nobody finds what is only in the help.
    #[test]
    fn the_documentation_names_every_command_and_option() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let text: String = ["CONFIG", "OUTSIDE", "ANALYTICS", "DIAGNOSTICS", "PERFORMANCE"].iter().map(|name| std::fs::read_to_string(root.join(format!("docs/{name}.md"))).unwrap()).collect();
        // The name is whole: `clipboard` does not count for `clip`.
        let names = |line: &str, name: &str| line.match_indices(name).any(|(at, _)| {
            let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-');
            !letter(line[..at].chars().next_back()) && !letter(line[at + name.len()..].chars().next())
        });
        let mut missing = vec![];
        for spec in COMMANDS {
            let command = format!("ruycast {}", spec.path);
            if !text.lines().any(|line| names(line, &command)) {
                missing.push(command.clone());
            }
            for option in spec.options {
                // `--confirm` stands with each command that needs it.
                if !text.lines().any(|line| names(line, spec.path) && names(line, option.name)) {
                    missing.push(format!("{command} {}", option.name));
                }
            }
        }
        assert!(missing.is_empty(), "say what these do in docs/: {missing:#?}");
    }
    #[test]
    fn every_group_is_described_and_every_name_is_unique() {
        for (index, spec) in COMMANDS.iter().enumerate() {
            assert!(COMMANDS[..index].iter().all(|other| other.path != spec.path), "{}", spec.path);
            assert!(!spec.help.is_empty());
            // One optional or word-taking argument at most, and only at the end.
            for argument in spec.arguments.iter().rev().skip(1) {
                assert!((argument.required || spec.path == "help") && !argument.words, "{}", spec.path);
            }
            if find(spec.group()).is_none() {
                assert!(GROUPS.iter().any(|(name, _)| *name == spec.group()), "{}", spec.path);
            }
        }
    }
}
