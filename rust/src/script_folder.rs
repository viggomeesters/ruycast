//! Scripts that become commands by being in a folder. Reading, checking and
//! approving them lives here, so the app, its script runner and the CLI agree.
//!
//! A file describes itself in the comments at its top, one setting per line,
//! `# ruycast: title = Say hello`. That form is a comment in every script
//! language, stays readable and is covered by the same hash as the code. A
//! binary has no comments and uses `<file>.ruycast.json` next to it instead.
use crate::{Command, Config};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;

pub const ID_PREFIX: &str = "scripts/";
pub const SIDECAR: &str = ".ruycast.json";
const SCRIPTS: usize = 100;
/// Files looked at to find them, so other files do not take their place.
const FILES: usize = 2000;
const FILE_BYTES: u64 = 64 * 1024 * 1024;
/// A program that a command of the user's own runs may be larger.
const OWN_BYTES: u64 = 256 * 1024 * 1024;
const MODULES: usize = 500;
const MODULE_DEPTH: usize = 8;
const HEADER_BYTES: usize = 16 * 1024;
const HEADER_LINES: usize = 64;
const ARGUMENTS: usize = 10;
pub const VALUE_BYTES: usize = 65_536;

/// Languages that load code from beside the script without being told where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modules {
    Python,
    Node,
}
impl Modules {
    fn named(program: &str) -> Option<Self> {
        match program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
            "python" | "pypy" | "pythonw" => Some(Self::Python),
            "node" | "deno" | "bun" => Some(Self::Node),
            _ => None,
        }
    }
    fn of(path: &Path, start: &[u8]) -> Option<Self> {
        let first = start.strip_prefix(b"#!").map(|rest| String::from_utf8_lossy(rest.split(|b| *b == b'\n').next().unwrap_or_default()).into_owned());
        let shebang = first.iter().flat_map(|line| line.split_whitespace()).find_map(|word| Self::named(word.rsplit('/').next().unwrap_or(word)));
        shebang.or_else(|| match path.extension()?.to_str()? {
            "py" | "pyw" => Some(Self::Python),
            "js" | "mjs" | "cjs" | "ts" | "mts" => Some(Self::Node),
            _ => None,
        })
    }
    fn loads(self, name: &str) -> bool {
        let endings: &[&str] = match self {
            Self::Python => &["py", "so", "pyc"],
            Self::Node => &["js", "mjs", "cjs", "ts", "mts", "node"],
        };
        name.rsplit_once('.').is_some_and(|(_, ending)| endings.contains(&ending))
    }
}
/// Files a script could load from its folder and the folders below it, by
/// relative path. Links are followed, as the interpreter does.
fn modules(base: &Path, wanted: impl Fn(&str) -> bool + Copy, limit: usize) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![(PathBuf::new(), 0)];
    let mut looked = 0;
    while let Some((inside, depth)) = open.pop() {
        for item in fs::read_dir(base.join(&inside)).into_iter().flatten().flatten() {
            looked += 1;
            if looked > FILES * 5 || found.len() > limit {
                return Err(format!("There are more than {limit} modules beside this script, too many to check."));
            }
            let name = item.file_name().to_string_lossy().into_owned();
            let place = inside.join(&name);
            // Neither name can be imported; Ruycast turns the first one off.
            if name.starts_with('.') || ["__pycache__", "node_modules"].contains(&name.as_str()) {
                continue;
            }
            match fs::metadata(base.join(&place)) {
                Ok(info) if info.is_dir() => {
                    if depth == MODULE_DEPTH {
                        return Err("The folders beside this script are nested too deeply to check.".into());
                    }
                    open.push((place, depth + 1));
                }
                Ok(info) if info.is_file() && wanted(&name) => found.push(place),
                _ => {}
            }
        }
    }
    found.sort();
    Ok(found)
}
fn module_digest(base: &Path, kind: Modules) -> Result<[u8; 32]> {
    let mut whole = Sha256::new();
    let mut left = FILE_BYTES;
    for place in modules(base, |name| kind.loads(name), MODULES)? {
        let mut hash = Sha256::new();
        let file = File::open(base.join(&place)).map_err(|error| format!("{}: {error}", place.display()))?;
        let size = std::io::copy(&mut file.take(left + 1), &mut hash).map_err(|error| error.to_string())?;
        left = left.checked_sub(size).ok_or("The modules beside this script are too large to check.")?;
        whole.update((place.as_os_str().len() as u64).to_le_bytes());
        whole.update(place.to_string_lossy().as_bytes());
        whole.update(hash.finalize());
    }
    Ok(whole.finalize().into())
}

/// The approved bytes of one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bound {
    /// Absolute and resolved.
    pub path: String,
    /// Covers the file, its sidecar and the modules it can load from its
    /// folder. Empty when there is a problem.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modules: Option<Modules>,
    /// How a command of the user's own names this file. Such a file may be a
    /// link, shared or writable by a group: its hash is what counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    via: Option<String>,
    /// Why this file cannot be approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}
impl Bound {
    /// Code this file may load that is not part of the digest.
    pub fn unchecked(&self) -> Option<&'static str> {
        match self.modules {
            Some(Modules::Node) => Some("Packages in node_modules are not checked."),
            None if Modules::of(Path::new(&self.path), &[]).is_some() => Some("Modules beside this file are not checked."),
            _ => None,
        }
    }
    /// Last check before a process starts: these are still the approved bytes.
    pub fn verify(&self) -> Result<()> {
        let path = Path::new(&self.path);
        if let Some(via) = &self.via {
            if fs::canonicalize(via).ok().as_deref() != Some(path) {
                return Err("The script was replaced after it was approved. Run it again to review it.".into());
            }
        }
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        let modules = self.modules.map(|kind| module_digest(path.parent().unwrap_or(path), kind)).transpose()?;
        let contents = contents(path, self.via.is_some(), modules).map_err(|error| format!("{}: {error}", self.path))?;
        if !self.digest.is_empty() && contents.digest == self.digest {
            return Ok(());
        }
        Err("The script or a module beside it changed after it was approved. Run it again to review it.".into())
    }
}

/// What a script's own description adds to its command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderScript {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Input>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Output>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    None,
    Notice,
    Detail,
    Choices,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    /// The allowed values; free text when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Text from a link or an assistant may start with `-`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dash: bool,
    /// Never shown, remembered or logged, and only typed in Ruycast itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// The launcher fills in the last value again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
}
impl Input {
    pub fn required(&self) -> bool {
        !self.optional && self.default.is_none()
    }
    /// The default is for a value that was not given. One that was given empty
    /// stays empty.
    fn value(&self, given: Option<&str>) -> Result<String> {
        let value = given.or(self.default.as_deref()).unwrap_or_default();
        if blank(value) {
            return if self.optional { Ok(String::new()) } else { Err(format!("Enter {}.", self.name)) };
        }
        // The script reads one line for each password.
        if self.secret && value.contains(['\n', '\r']) {
            return Err(format!("{} may not hold a line break.", self.name));
        }
        if value.contains('\0') || value.len() > VALUE_BYTES {
            return Err(format!("{} is too long or holds a NUL character.", self.name));
        }
        if !self.options.is_empty() && !self.options.iter().any(|option| option == value) {
            return Err(format!("{} must be one of: {}.", self.name, self.options.join(", ")));
        }
        Ok(value.to_owned())
    }
}
/// Only spaces are the same as nothing, also the one without a width.
pub fn blank(value: &str) -> bool {
    value.chars().all(|c| c.is_whitespace() || c == '\u{200b}')
}
/// What a script gets: its arguments, and its passwords one by one. A password
/// is no argument, because every process on the Mac can read those.
pub fn split(inputs: &[Input], values: Vec<String>) -> (Vec<String>, crate::Secrets) {
    let (secret, plain): (Vec<_>, Vec<_>) = inputs.iter().zip(values).partition(|(input, _)| input.secret);
    let list = |part: Vec<(&Input, String)>| part.into_iter().map(|(_, value)| value).collect();
    (list(plain), crate::Secrets(list(secret)))
}
/// One value per input, in order. Unknown names are refused; `input` names the
/// only argument of a script that has one.
pub fn fill(inputs: &[Input], values: &Value) -> Result<Vec<String>> {
    let empty = serde_json::Map::new();
    let given = if values.is_null() { &empty } else { values.as_object().ok_or("Input values must be strings.")? };
    if given.values().any(|value| !value.is_string()) {
        return Err("Input values must be strings.".into());
    }
    let single = inputs.len() == 1;
    if let Some(name) = given.keys().find(|name| !(single && *name == "input" || inputs.iter().any(|input| input.name == **name))) {
        return Err(format!("Unknown argument: {name}."));
    }
    inputs
        .iter()
        .map(|input| input.value(given.get(&input.name).or_else(|| given.get("input").filter(|_| single)).and_then(Value::as_str)))
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Description {
    title: Option<String>,
    #[serde(default)]
    subtitle: String,
    icon: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    keyword: Option<String>,
    #[serde(default)]
    arguments: Vec<Argument>,
    output: Option<Output>,
    confirm: Option<bool>,
    timeout: Option<f64>,
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Argument {
    name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    optional: bool,
    default: Option<String>,
    #[serde(default)]
    dash: bool,
    #[serde(default)]
    remember: bool,
}
fn list(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned).collect()
}
/// `Name; type=choice; options=a, b; default=a; optional`
fn argument(value: &str) -> Result<Argument> {
    let mut parts = value.split(';').map(str::trim);
    let mut argument = Argument { name: parts.next().unwrap_or_default().to_owned(), ..Default::default() };
    for part in parts {
        match part.split_once('=').map(|(key, value)| (key.trim(), value.trim())) {
            None if part == "optional" => argument.optional = true,
            None if part == "dash" => argument.dash = true,
            None if part == "remember" => argument.remember = true,
            Some(("type", kind)) => argument.kind = Some(kind.into()),
            Some(("options", options)) => argument.options = list(options),
            Some(("default", value)) => argument.default = Some(value.into()),
            _ => return Err(format!("Unknown argument setting: {part}. Use type, options, default, optional, remember or dash.")),
        }
    }
    Ok(argument)
}
/// The settings in the comment block at the top, or `None` when there are none.
fn header(text: &str) -> Result<Option<Description>> {
    let mut found = Description::default();
    let mut seen = HashSet::new();
    for line in text.lines().take(HEADER_LINES).map(str::trim).filter(|line| !line.is_empty()) {
        let Some(comment) = ["#", "//", "--", ";", "%", "/*", "*"].iter().find_map(|mark| line.strip_prefix(mark)) else { break };
        let comment = comment.trim_start_matches(['#', '/', '-', ';', '%', '*', '!']).trim();
        let Some(setting) = comment.strip_prefix("ruycast:") else { continue };
        let (key, value) = setting.split_once('=').map(|(key, value)| (key.trim(), value.trim())).ok_or("Write each setting as: ruycast: key = value")?;
        if key != "argument" && !seen.insert(key.to_owned()) {
            return Err(format!("{key} is given twice."));
        }
        match key {
            "title" => found.title = Some(value.into()),
            "subtitle" => found.subtitle = value.into(),
            "icon" => found.icon = Some(value.into()),
            "aliases" => found.aliases = list(value),
            "keyword" => found.keyword = Some(value.into()),
            "argument" => {
                seen.insert(key.into());
                found.arguments.push(argument(value)?);
            }
            "output" => found.output = Some(serde_json::from_value(json!(value)).map_err(|_| "output must be none, notice, detail or choices.")?),
            "confirm" => found.confirm = Some(value.parse().map_err(|_| "confirm must be true or false.")?),
            "timeout" => found.timeout = Some(value.parse().map_err(|_| "timeout must be a number of seconds.")?),
            _ => return Err(format!("Unknown setting: {key}.")),
        }
    }
    Ok((!seen.is_empty()).then_some(found))
}
/// Draws nothing, or something other than what it is: control and format
/// characters, blank letters, and every space but the ordinary one.
fn hidden(c: char) -> bool {
    c.is_control()
        || c.is_whitespace() && c != ' '
        || c as u32 & 0xfffe == 0xfffe
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}'
            | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}
fn emoji(c: char) -> bool {
    matches!(c, '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2190}'..='\u{27ff}' | '\u{2900}'..='\u{2bff}'
        | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}' | '\u{1f000}'..='\u{1faff}')
}
/// Each character, and whether it can be shown as it is. The two joiners that
/// emoji are made of count as visible in exactly that place.
fn seen(text: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut before = None;
    let mut letters = text.chars().peekable();
    std::iter::from_fn(move || {
        let c = letters.next()?;
        let part = match c {
            '\u{fe0f}' => before.is_some_and(emoji),
            '\u{200d}' => before.is_some_and(|b| emoji(b) || b == '\u{fe0f}') && letters.peek().is_some_and(|next| emoji(*next)),
            _ => false,
        };
        let shown = part || !hidden(c);
        before = Some(c).filter(|_| shown);
        Some((c, shown))
    })
}
/// Nothing in this text is invisible or pretends to be something else.
pub fn plain(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit && seen(text).all(|(_, shown)| shown)
}
/// The text on one line without anything invisible.
pub fn without_hidden(text: &str) -> String {
    seen(text).filter_map(|(c, shown)| if shown { Some(c) } else { c.is_whitespace().then_some(' ') }).collect()
}
/// The text with everything invisible written out, on one line. Spaces that
/// could move text out of sight become marks.
pub fn visible(text: &str) -> String {
    let letters: Vec<_> = seen(text).collect();
    let space = |at: Option<usize>| at.and_then(|at| letters.get(at)).is_none_or(|(c, _)| *c == ' ');
    letters
        .iter()
        .enumerate()
        .map(|(at, (c, shown))| match c {
            ' ' if space(at.checked_sub(1)) || space(Some(at + 1)) => "␣".into(),
            '␣' | '\\' | '"' => format!("\\{c}"),
            c if *shown => c.to_string(),
            c => c.escape_default().to_string(),
        })
        .collect()
}
impl Description {
    fn command(self, file: &str, target: String, bound: Bound) -> Result<Command> {
        let title = self.title.unwrap_or_else(|| {
            let stem = Path::new(file).file_stem().and_then(|stem| stem.to_str()).unwrap_or(file);
            stem.replace(['-', '_'], " ")
        });
        if title.trim().is_empty() || !plain(&title, 100) {
            return Err("title must be 1–100 visible characters.".into());
        }
        if !plain(&self.subtitle, 200) {
            return Err("subtitle must be at most 200 visible characters.".into());
        }
        if self.icon.as_ref().is_some_and(|icon| icon.is_empty() || icon.len() > 64 || !icon.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')) {
            return Err("icon must be the name of an SF Symbol, such as globe.europe.africa.".into());
        }
        if self.timeout.is_some_and(|timeout| !(0.1..=300.).contains(&timeout)) {
            return Err("timeout must be 0.1–300 seconds.".into());
        }
        // The keyword is the alias that is typed before an argument.
        let mut aliases: Vec<String> = self.keyword.into_iter().collect();
        if aliases.iter().any(|keyword| keyword.is_empty() || keyword.contains(char::is_whitespace)) {
            return Err("keyword must be one word.".into());
        }
        for alias in self.aliases {
            if !aliases.iter().any(|known| known.to_lowercase() == alias.to_lowercase()) {
                aliases.push(alias);
            }
        }
        if aliases.len() > 10 || aliases.iter().any(|alias| alias.trim() != alias || alias.is_empty() || !plain(alias, 64)) {
            return Err("aliases must be at most 10 names of 1–64 visible characters.".into());
        }
        let inputs = self.arguments.into_iter().map(Argument::input).collect::<Result<Vec<_>>>()?;
        let mut names = HashSet::new();
        if inputs.len() > ARGUMENTS || !inputs.iter().all(|input| names.insert(input.name.to_lowercase())) {
            return Err("Use at most 10 arguments with different names.".into());
        }
        if self.output == Some(Output::Choices) && !inputs.is_empty() {
            return Err("A script with output = choices takes no arguments: it runs again with the chosen value.".into());
        }
        // One required text uses the launcher's inline input, like other scripts.
        let inline = matches!(inputs.as_slice(), [input] if input.required() && input.options.is_empty() && !input.secret && !input.remember);
        Ok(Command {
            id: format!("{ID_PREFIX}{file}"),
            title,
            kind: "script".into(),
            target,
            aliases,
            arguments: if inline { vec!["{input}".into()] } else { vec![] },
            input_prompt: inline.then(|| inputs[0].name.clone()),
            timeout: self.timeout,
            confirm: self.confirm,
            bound_files: vec![bound],
            folder_script: Some(Box::new(FolderScript { subtitle: self.subtitle, icon: self.icon, inputs, output: self.output })),
            ..Default::default()
        })
    }
}
impl Argument {
    fn input(self) -> Result<Input> {
        let name = self.name;
        if name.is_empty() || name.trim() != name || !plain(&name, 40) || name.contains(['=', ';']) {
            return Err("Each argument needs a name of 1–40 visible characters.".into());
        }
        match (self.kind.as_deref(), self.options.is_empty()) {
            (None | Some("text" | "password"), true) | (None | Some("choice"), false) => {}
            (Some("password"), false) => return Err(format!("{name} is a password and takes no options.")),
            (Some("choice"), true) => return Err(format!("{name} is a choice and needs options.")),
            (Some("text"), false) => return Err(format!("{name} is text and takes no options.")),
            (Some(kind), _) => return Err(format!("Unknown type for {name}: {kind}. Use text, choice or password.")),
        }
        if self.options.len() > 50 || !self.options.iter().all(|option| !option.is_empty() && plain(option, 200)) {
            return Err(format!("{name} must have at most 50 options of 1–200 visible characters."));
        }
        if let Some(default) = &self.default {
            if !plain(default, 200) || !self.options.is_empty() && !self.options.contains(default) {
                return Err(format!("The default of {name} must be one of its options and at most 200 characters."));
            }
        }
        let secret = self.kind.as_deref() == Some("password");
        if secret && (self.default.is_some() || self.remember) {
            return Err(format!("{name} is a password: it takes no default and is never remembered."));
        }
        Ok(Input { name, options: self.options, optional: self.optional, default: self.default, dash: self.dash, secret, remember: self.remember })
    }
}

/// `~/` and absolute paths without `..`.
pub fn expand(path: &str, home: &Path) -> Option<PathBuf> {
    let full = match path.strip_prefix("~/") {
        Some(tail) => home.join(tail),
        None => PathBuf::from(path),
    };
    (full.is_absolute() && !path.contains(['\0', '\n', '\r']) && !full.components().any(|part| part == Component::ParentDir)).then_some(full)
}
/// The folder a configuration names, without a look at the disk.
pub fn named(setting: Option<&str>, config_file: &Path, home: &Path) -> PathBuf {
    setting.and_then(|folder| expand(folder, home)).unwrap_or_else(|| config_file.with_file_name("scripts"))
}
/// The folder a configuration uses, resolved so its scripts have one path.
pub fn location(setting: Option<&str>, config_file: &Path, home: &Path) -> PathBuf {
    let folder = named(setting, config_file, home);
    fs::canonicalize(&folder).unwrap_or(folder)
}
fn sidecar(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(SIDECAR);
    name.into()
}
/// Opens a file that only this account can change. Symlinks are refused, so
/// the approved bytes and the bytes that run have the same name.
fn owned(path: &Path, limit: u64) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| if error.raw_os_error() == Some(libc::ELOOP) { "Symbolic links are not allowed.".into() } else { error.to_string() })?;
    let info = file.metadata().map_err(|error| error.to_string())?;
    if !info.is_file() || info.nlink() != 1 {
        return Err("It must be a regular file without hard links.".into());
    }
    if info.uid() != unsafe { libc::getuid() } || info.mode() & 0o6022 != 0 {
        return Err("It must be yours and not writable by others. Try: chmod 700".into());
    }
    if info.len() > limit {
        return Err("The file is too large.".into());
    }
    Ok(file)
}
struct Contents {
    digest: String,
    sidecar: Option<Vec<u8>>,
}
fn beside(path: &Path) -> Result<Option<Vec<u8>>> {
    let beside = sidecar(path);
    match fs::symlink_metadata(&beside) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => {
            let mut bytes = Vec::new();
            let limit = HEADER_BYTES as u64;
            owned(&beside, limit)
                .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes).map_err(|error| error.to_string()))
                .map_err(|error| format!("{SIDECAR}: {error}"))?;
            Ok(Some(bytes))
        }
    }
}
/// Any readable file, for a command the user wrote.
fn readable(path: &Path) -> Result<File> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).map_err(|error| error.to_string())?;
    let info = file.metadata().map_err(|error| error.to_string())?;
    if !info.is_file() {
        return Err("It is not a regular file.".into());
    }
    if info.len() > OWN_BYTES {
        return Err("It is larger than 256 MiB, too large to check.".into());
    }
    Ok(file)
}
fn contents(path: &Path, own: bool, modules: Option<[u8; 32]>) -> Result<Contents> {
    let (file, limit) = if own { (readable(path)?, OWN_BYTES) } else { (owned(path, FILE_BYTES)?, FILE_BYTES) };
    let mut hash = Sha256::new();
    if std::io::copy(&mut file.take(limit + 1), &mut hash).map_err(|error| error.to_string())? > limit {
        return Err("The file is too large.".into());
    }
    let sidecar = if own { beside(path).ok().flatten() } else { beside(path)? };
    let mut whole = Sha256::new();
    whole.update(b"ruycast-script-2\0");
    whole.update(hash.finalize());
    for part in [sidecar.as_ref().map(|bytes| Sha256::digest(bytes).into()), modules] {
        let part: Option<[u8; 32]> = part;
        whole.update([u8::from(part.is_some())]);
        whole.update(part.unwrap_or_default());
    }
    Ok(Contents { digest: format!("{:x}", whole.finalize()), sidecar })
}
/// Binds a file for a command of the user's own, as it is now. Modules are
/// only checked in the script folder: elsewhere, such as in a repository, the
/// files beside it are the user's business.
fn bind_file(folder: &Path, via: &Path, interpreter: Option<Modules>) -> Bound {
    let bound = Bound { via: Some(via.to_string_lossy().into_owned()), path: via.to_string_lossy().into_owned(), ..Default::default() };
    let path = match fs::canonicalize(via) {
        Ok(path) => path,
        Err(error) => return Bound { problem: Some(format!("{}: {error}", via.display())), ..bound },
    };
    let mut start = Vec::new();
    let _ = readable(&path).map(|file| file.take(256).read_to_end(&mut start));
    let kind = interpreter.or_else(|| Modules::of(&path, &start)).filter(|_| path.parent() == Some(folder));
    let digest = kind.map(|kind| module_digest(folder, kind)).transpose().and_then(|modules| contents(&path, true, modules));
    let bound = Bound { path: path.to_string_lossy().into_owned(), modules: kind, ..bound };
    match digest {
        Ok(contents) => Bound { digest: contents.digest, ..bound },
        Err(error) => Bound { problem: Some(format!("{}: {error}", path.display())), ..bound },
    }
}
/// A file of the folder as it is now, to approve it.
pub fn bind(folder: &Path, file: &str) -> Result<Bound> {
    let path = folder.join(file);
    if path.parent() != Some(folder) {
        return Err("Name a file in the script folder.".into());
    }
    let bound = bind_file(folder, &path, None);
    bound.problem.clone().map_or(Ok(bound), Err)
}

type Stamp = Option<(u64, u64, u64, u32, i64, i64, i64, i64)>;
fn stamp(path: &Path) -> Stamp {
    let m = fs::symlink_metadata(path).ok()?;
    Some((m.dev(), m.ino(), m.len(), m.mode(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()))
}
/// The file behind a link.
fn followed(path: &Path) -> Stamp {
    fs::canonicalize(path).ok().and_then(|path| stamp(&path))
}
/// Cheap identity of everything the folder shows; equal means nothing to read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signature {
    folder: PathBuf,
    entry: Option<(u64, u64, u32, u32)>,
    files: Vec<(String, Stamp, Stamp)>,
    /// Code in folders below, which a script can load.
    modules: Vec<(PathBuf, Stamp)>,
    more: bool,
}
impl Signature {
    pub fn of(folder: &Path) -> Self {
        let entry = fs::metadata(folder).ok().filter(|m| m.is_dir()).map(|m| (m.dev(), m.ino(), m.mode(), m.uid()));
        let mut names: Vec<String> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|item| item.file_type().is_ok_and(|kind| !kind.is_dir()))
            .map(|item| item.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && !name.ends_with(SIDECAR))
            .take(FILES + 1)
            .collect();
        let more = names.len() > FILES;
        names.sort();
        let files = names
            .into_iter()
            .map(|name| {
                let path = folder.join(&name);
                let (own, beside) = (stamp(&path), stamp(&sidecar(&path)));
                (name, own, beside)
            })
            .collect();
        let code = |name: &str| Modules::Python.loads(name) || Modules::Node.loads(name);
        let modules = modules(folder, code, FILES).unwrap_or_default().into_iter()
            .map(|place| { let stamp = followed(&folder.join(&place)); (place, stamp) })
            .collect();
        Self { folder: folder.into(), entry, files, modules, more }
    }
    /// The folder and its files, to watch for changes; scripts come first.
    pub fn paths(&self) -> Vec<PathBuf> {
        let runs = |own: &Stamp| own.is_some_and(|own| own.3 & 0o100 != 0);
        let (scripts, others): (Vec<_>, Vec<_>) = self.files.iter().partition(|(_, own, _)| runs(own));
        let files = scripts.into_iter().chain(others).flat_map(|(name, _, beside)| {
            let path = self.folder.join(name);
            let beside = beside.map(|_| sidecar(&path));
            std::iter::once(path).chain(beside)
        });
        let modules = self.modules.iter().map(|(place, _)| self.folder.join(place)).filter(|path| path.parent() != Some(&self.folder));
        std::iter::once(self.folder.clone()).chain(files).chain(modules).collect()
    }
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub file: String,
    pub path: PathBuf,
    /// The command, or why this file is not offered.
    pub command: Result<Command>,
}
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub signature: Signature,
    pub entries: Vec<Entry>,
    /// Why the folder is not used, or not as a whole.
    pub problem: Option<String>,
    /// Every file that was read, also those that are no scripts.
    read: HashMap<String, Option<Entry>>,
    /// Files of commands of the user's own, which may lie elsewhere.
    own: HashMap<(PathBuf, Option<Modules>), (Stamp, Bound)>,
}
impl Listing {
    /// Nothing changed since this was read.
    pub fn is_current(&self, folder: &Path) -> bool {
        Signature::of(folder) == self.signature && self.own.iter().all(|((via, _), (stamp, _))| followed(via) == *stamp)
    }
    /// The files a command of the user's own runs from the folder, as they are
    /// now. Only changed files are read.
    pub fn bind(&self, command: &Command, home: &Path) -> Vec<Bound> {
        let folder = &self.signature.folder;
        let used = used(command, folder, home);
        if used.is_empty() {
            return vec![];
        }
        let same = std::cell::OnceCell::new();
        used.into_iter()
            .map(|(via, kind)| match self.own.get(&(via.clone(), kind)) {
                Some((stamp, bound)) if followed(&via) == *stamp && (bound.modules.is_none() || *same.get_or_init(|| Signature::of(folder) == self.signature)) => bound.clone(),
                _ => bind_file(folder, &via, kind),
            })
            .collect()
    }
}
/// `None` for a file that does not say it is a script and cannot run either.
fn entry(folder: &Path, file: &str, home: &Path, modules: &mut HashMap<Modules, Result<[u8; 32]>>) -> Option<Result<Command>> {
    let path = folder.join(file);
    let mut read = || -> Result<Option<Command>> {
        let opened = owned(&path, FILE_BYTES)?;
        let runs = opened.metadata().map_err(|error| error.to_string())?.mode() & 0o100 != 0;
        let mut start = Vec::new();
        opened.take(HEADER_BYTES as u64).read_to_end(&mut start).map_err(|error| error.to_string())?;
        let described = if start.contains(&0) { None } else { header(&String::from_utf8_lossy(&start))? };
        let sidecar = beside(&path)?;
        match (&described, &sidecar) {
            (Some(_), Some(_)) => return Err(format!("Describe the script in its header or in {SIDECAR}, not in both.")),
            (None, None) if !runs => return Ok(None),
            (None, None) => return Err("It has no ruycast header. Add for example: # ruycast: title = My script".into()),
            _ if !runs => return Err("It is not executable. Try: chmod 700".into()),
            _ => {}
        }
        if !plain(file, 100) || !file.chars().all(|c| c.is_alphanumeric() || "._- ".contains(c)) {
            return Err("Use letters, digits, spaces, dots, dashes and underscores in the file name.".into());
        }
        let kind = Modules::of(&path, &start);
        let loaded = kind.map(|kind| modules.entry(kind).or_insert_with(|| module_digest(folder, kind)).clone()).transpose()?;
        let contents = contents(&path, false, loaded)?;
        if contents.sidecar != sidecar {
            return Err("The file is being changed.".into());
        }
        let description = match (described, sidecar) {
            (Some(description), _) => description,
            (None, bytes) => serde_json::from_slice(&bytes.unwrap_or_default()).map_err(|error| format!("{SIDECAR}: {error}"))?,
        };
        // Written with ~/ so a hotkey saved for it also fits another Mac.
        let target = match path.strip_prefix(home) {
            Ok(tail) => format!("~/{}", tail.to_str().ok_or("The path is not UTF-8.")?),
            Err(_) => path.to_str().ok_or("The path is not UTF-8.")?.to_owned(),
        };
        let bound = Bound { path: path.to_string_lossy().into_owned(), digest: contents.digest, modules: kind, ..Default::default() };
        description.command(file, target, bound).map(Some)
    };
    read().transpose()
}
/// Reads the folder; files unchanged since `previous` are not read again.
pub fn scan(folder: &Path, home: &Path, previous: Option<&Listing>) -> Listing {
    let signature = Signature::of(folder);
    if signature.entry.is_some_and(|(_, _, mode, uid)| uid != unsafe { libc::getuid() } || mode & 0o022 != 0) {
        let problem = Some("The script folder must be yours and not writable by others.".to_owned());
        return Listing { signature, problem, ..Default::default() };
    }
    let known: HashMap<_, _> = previous
        .filter(|previous| previous.signature.folder == signature.folder)
        .into_iter()
        .flat_map(|previous| previous.signature.files.iter().filter_map(|(name, own, beside)| Some((name, (own, beside, previous.read.get(name)?)))))
        .collect();
    // A script that can load modules changes with every one of them.
    let same = previous.is_some_and(|previous| previous.signature.files == signature.files && previous.signature.modules == signature.modules);
    let alone = |entry: &Option<Entry>| entry.as_ref().is_none_or(|entry| entry.command.as_ref().is_ok_and(|command| command.bound_files[0].modules.is_none()));
    let mut modules = HashMap::new();
    let (mut read, mut entries, mut usable) = (HashMap::new(), Vec::new(), 0);
    let mut full = signature.more;
    for (name, own, beside) in &signature.files {
        if usable == SCRIPTS {
            full = true;
            break;
        }
        let found = match known.get(name) {
            Some((was, by, found)) if *was == own && *by == beside && (same || alone(found)) => (*found).clone(),
            _ => entry(folder, name, home, &mut modules).map(|command| Entry { file: name.clone(), path: folder.join(name), command }),
        };
        usable += usize::from(found.as_ref().is_some_and(|entry| entry.command.is_ok()));
        entries.extend(found.clone());
        read.insert(name.clone(), found);
    }
    let problem = full.then(|| format!("The script folder holds more than {SCRIPTS} scripts or {FILES} files; the rest is not used."));
    let own = previous.map(|previous| previous.own.clone()).filter(|_| same).unwrap_or_default();
    Listing { signature, entries, problem, read, own }
}
pub(crate) const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];
const INTERPRETERS: &[&str] = &["python", "pypy", "pythonw", "node", "deno", "bun", "uv", "ruby", "perl", "php", "lua", "osascript", "swift", "tclsh", "wish", "Rscript", "julia"];
const ENDINGS: &[&str] = &["sh", "bash", "zsh", "fish", "command", "py", "pyw", "js", "mjs", "cjs", "ts", "mts", "rb", "pl", "php", "lua", "scpt", "applescript", "swift", "tcl", "r", "R", "jl"];
pub(crate) fn program(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path).trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
}
/// The argument an interpreter runs: the first that is no option. `None` when
/// it runs a text, a module or its input instead.
fn script_argument<'a>(interpreter: &str, arguments: &'a [String]) -> Option<&'a String> {
    let shell = SHELLS.contains(&interpreter);
    let takes_value: &[&str] = match interpreter {
        _ if shell => &["-o", "+o", "-O", "+O"],
        "python" | "pypy" | "pythonw" => &["-W", "-X"],
        "osascript" => &["-l"],
        "node" | "deno" | "bun" => &["-r", "--require", "--import", "--loader"],
        "ruby" | "perl" => &["-I", "-r"],
        _ => &[],
    };
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            return words.next();
        }
        if ["deno", "bun", "uv"].contains(&interpreter) && word == "run" {
            continue;
        }
        if !word.starts_with(['-', '+']) || word.len() < 2 {
            return Some(word);
        }
        let text = !word.starts_with("--") && (word.ends_with('c') && (shell || interpreter == "python") || word.ends_with('e') && !shell);
        if text || interpreter == "python" && word == "-m" {
            return None;
        }
        if takes_value.contains(&word.as_str()) {
            words.next();
        }
    }
    None
}
/// Files of the folder this command runs, as it names them. A file it only
/// reads or writes is not one of them.
fn used(command: &Command, folder: &Path, home: &Path) -> Vec<(PathBuf, Option<Modules>)> {
    let inside = |text: &str| {
        let path = expand(text, home)?;
        // Not there means there is nothing to run, and nothing to approve.
        let resolved = fs::canonicalize(&path).ok()?;
        let placed = path.parent().and_then(|parent| fs::canonicalize(parent).ok());
        (resolved.is_file() && (resolved.parent() == Some(folder) || placed.as_deref() == Some(folder))).then_some(path)
    };
    let runs = |path: &Path| {
        let mut start = [0; 2];
        fs::metadata(path).is_ok_and(|info| info.mode() & 0o111 != 0) || File::open(path).and_then(|mut file| file.read_exact(&mut start)).is_ok() && start == *b"#!"
    };
    let mut files: Vec<(PathBuf, Option<Modules>)> = inside(&command.target).map(|path| (path, None)).into_iter().collect();
    if command.kind != "script" {
        return files;
    }
    // `env X=1 python3 file` runs python3 as well.
    let (mut name, mut arguments) = (command.target.as_str(), command.arguments.as_slice());
    while program(name) == "env" {
        let Some(next) = arguments.iter().position(|word| !word.starts_with('-') && !word.contains('=')) else { break };
        (name, arguments) = (&arguments[next], &arguments[next + 1..]);
        files.extend(inside(name).map(|path| (path, None)));
    }
    let interpreter = program(name);
    let first = (SHELLS.contains(&interpreter) || INTERPRETERS.contains(&interpreter)).then(|| script_argument(interpreter, arguments)).flatten();
    files.extend(first.and_then(|word| inside(word)).map(|path| (path, Modules::named(interpreter))));
    for word in &command.arguments {
        if let Some(path) = inside(word) {
            files.extend(runs(&path).then_some((path, None)));
            continue;
        }
        // Inside a longer text: `sh -c "~/scripts/x.sh | sort"`, `--run=/x`.
        let code = |path: &PathBuf| runs(path) || path.extension().and_then(|ending| ending.to_str()).is_some_and(|ending| ENDINGS.contains(&ending));
        files.extend(mentioned(word, folder, home).into_iter().filter(code).map(|path| (path, None)));
    }
    // The same file twice, once with the language of its interpreter.
    files.sort_by_key(|(path, kind)| (path.clone(), kind.is_none()));
    files.dedup_by(|a, b| a.0 == b.0);
    files
}
/// Files of the folder that a text names by their full path.
fn mentioned(text: &str, folder: &Path, home: &Path) -> Vec<PathBuf> {
    let full = folder.to_string_lossy().into_owned();
    let mut starts = vec![format!("{full}/")];
    if let Ok(tail) = folder.strip_prefix(fs::canonicalize(home).as_deref().unwrap_or(home)) {
        starts.extend(["~", "$HOME", "${HOME}", &home.to_string_lossy()].map(|home| format!("{home}/{}/", tail.display())));
    }
    if !starts.iter().any(|start| text.contains(start.as_str())) {
        return vec![];
    }
    let names: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().take(FILES).map(|item| item.file_name().to_string_lossy().into_owned()).collect();
    let ends = |rest: &str| rest.chars().next().is_none_or(|c| !(c.is_alphanumeric() || "_-.".contains(c)));
    let mut found: Vec<_> = starts
        .iter()
        .flat_map(|start| text.match_indices(start.as_str()).map(|(at, start)| &text[at + start.len()..]))
        .flat_map(|rest| names.iter().filter(move |name| rest.strip_prefix(name.as_str()).is_some_and(ends)))
        .map(|name| folder.join(name))
        .filter(|path| path.is_file())
        .collect();
    found.sort();
    found.dedup();
    found
}
/// Adds the folder's scripts to a configuration. A configured command with the
/// ID of a script only sets its shortcut and aliases; without a usable file it
/// is no command. Other commands that use a file of the folder are bound to its
/// bytes, so nothing there runs around the approval.
/// Returns the IDs that are not in the configuration file.
pub fn merge(config: &mut Config, listing: &mut Listing, home: &Path) -> HashSet<String> {
    let reserved = |command: &Command| command.kind == "script" && command.id.to_lowercase().starts_with(ID_PREFIX);
    let (saved, mut commands): (Vec<_>, Vec<_>) = std::mem::take(&mut config.commands).into_iter().partition(reserved);
    let mut names: HashSet<String> = commands
        .iter()
        .chain(&saved)
        .flat_map(|command| std::iter::once(&command.id).filter(|_| !reserved(command)).chain(&command.aliases))
        .map(|name| name.to_lowercase())
        .collect();
    let (mut configured, mut own) = (HashSet::new(), HashMap::new());
    for command in commands.iter_mut().filter(|command| ["script", "path"].contains(&command.kind.as_str())) {
        command.bound_files = listing.bind(command, home);
        for (key, bound) in used(command, &listing.signature.folder, home).into_iter().zip(&command.bound_files) {
            // A script that already has a command keeps only that one.
            if command.kind == "script" {
                configured.insert(PathBuf::from(&bound.path));
            }
            own.insert(key.clone(), (followed(&key.0), bound.clone()));
        }
    }
    listing.own = own;
    config.commands = commands;
    let mut unsaved = HashSet::new();
    for entry in &listing.entries {
        let Ok(mut command) = entry.command.clone() else { continue };
        if configured.contains(&entry.path) || !names.insert(command.id.to_lowercase()) {
            continue;
        }
        let own = saved.iter().find(|saved| saved.id.eq_ignore_ascii_case(&command.id));
        if let Some(own) = own.filter(|own| !own.aliases.is_empty()) {
            command.aliases.clone_from(&own.aliases);
        } else {
            command.aliases.retain(|alias| names.insert(alias.to_lowercase()));
        }
        match own {
            None => {
                unsaved.insert(command.id.clone());
            }
            Some(own) => {
                command.id.clone_from(&own.id);
                command.hotkey.clone_from(&own.hotkey);
                command.imported_hotkey.clone_from(&own.imported_hotkey);
                command.enabled = own.enabled;
                // The configuration can add the question, not take it away.
                command.confirm = command.confirm.filter(|ask| *ask).or(own.confirm);
            }
        }
        config.commands.push(command);
    }
    unsaved
}

/// Where the settings in a script are explained.
const GUIDE: &str = "https://github.com/viggomeesters/ruycast/blob/main/docs/OUTSIDE.md#script-folder";
/// A new script for `scripts new`: its settings and no code. The interpreter is the user's choice.
pub fn template(title: &str, interpreter: &str) -> Result<String> {
    if !plain(title, 100) || title.trim().is_empty() {
        return Err("The name must be 1–100 visible characters.".into());
    }
    if interpreter.is_empty() || interpreter.len() > 200 || !interpreter.chars().all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c)) {
        return Err("Name an interpreter, such as sh, python3 or /usr/bin/ruby.".into());
    }
    let name = interpreter.rsplit('/').next().unwrap_or(interpreter);
    let shebang = match interpreter {
        "sh" | "bash" | "zsh" => format!("/bin/{interpreter}"),
        path if path.starts_with('/') => path.to_owned(),
        path if path.contains('/') => return Err("Give an interpreter's name or absolute path.".into()),
        name => format!("/usr/bin/env {name}"),
    };
    let mark = match name {
        "node" | "deno" | "bun" | "swift" | "php" => "//",
        "lua" | "osascript" | "runghc" => "--",
        _ => "#",
    };
    let lines = [
        &format!("ruycast: title = {title}"),
        "ruycast: argument = Name; default=World",
        "ruycast: output = notice",
        "",
        "Your own code goes below. It gets each argument of the list above in order;",
        "a password, `argument = Token; type=password`, comes as a line on standard input.",
        GUIDE,
    ];
    let text: Vec<_> = lines.iter().map(|line| format!("{mark} {line}").trim_end().to_owned()).collect();
    Ok(format!("#!{shebang}\n{}\n\n", text.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ruycast-scripts-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("scripts")).unwrap();
            let path = path.canonicalize().unwrap();
            for folder in [path.clone(), path.join("scripts")] {
                fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self(path)
        }
        fn folder(&self) -> PathBuf {
            self.0.join("scripts")
        }
        fn put(&self, name: &str, text: &str, mode: u32) -> PathBuf {
            let path = self.folder().join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        }
        fn one(&self, name: &str) -> Result<Command> {
            scan(&self.folder(), &self.0, None).entries.into_iter().find(|entry| entry.file == name).expect("listed").command
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    const HELLO: &str = "#!/bin/sh\n# ruycast: title = Say hello\necho hi\n";

    #[test]
    fn a_value_that_was_given_empty_stays_empty_and_a_password_is_no_argument() {
        let input = |text: &str| argument(text).and_then(Argument::input).unwrap();
        let inputs = [input("Tone; type=choice; options=warm, short; default=warm; optional"), input("Token; type=password"), input("Who; default=World"), input("Pin; type=password; optional")];
        let filled = |values: Value| fill(&inputs, &values);
        assert_eq!(filled(json!({"Token":"x"})).unwrap(), ["warm", "x", "World", ""]);
        assert_eq!(filled(json!({"Tone":"","Token":"x"})).unwrap()[0], "");
        assert_eq!(filled(json!({"Who":" ","Token":"x"})).unwrap_err(), "Enter Who.");
        assert!(filled(json!({"Token":"two\nlines"})).unwrap_err().contains("line break"));
        let (arguments, secrets) = split(&inputs, filled(json!({"Token":"own key"})).unwrap());
        assert_eq!((arguments, secrets.0.clone()), (vec!["warm".into(), "World".into()], vec!["own key".into(), String::new()]));
        assert!(!format!("{secrets:?}").contains("own key"));
    }
    #[test]
    fn a_password_takes_no_default_options_or_memory() {
        let input = argument("Token; type=password; optional").and_then(Argument::input).unwrap();
        assert!(input.secret && input.optional && !input.remember);
        assert!(argument("Project; remember").and_then(Argument::input).unwrap().remember);
        for wrong in ["Token; type=password; default=x", "Token; type=password; remember", "Token; type=password; options=a, b"] {
            assert!(argument(wrong).and_then(Argument::input).unwrap_err().contains("password"), "{wrong}");
        }
    }
    #[test]
    fn a_header_describes_the_command_and_code_below_it_does_not() {
        let temp = Temp::new("header");
        temp.put("greet.sh", "#!/bin/sh\n# A comment.\n# ruycast: title = Greet\n# ruycast: subtitle = Says hello\n# ruycast: icon = hand.wave\n# ruycast: aliases = hey, hi\n# ruycast: keyword = greet\n# ruycast: argument = Who\n# ruycast: argument = Tone; type=choice; options=warm, short; default=warm\n# ruycast: argument = Note; optional\n# ruycast: output = detail\n# ruycast: confirm = true\n# ruycast: timeout = 5\n\ncat <<X\n# ruycast: title = Not me\nX\n", 0o700);
        let command = temp.one("greet.sh").unwrap();
        assert_eq!((command.id.as_str(), command.title.as_str(), command.target.as_str()), ("scripts/greet.sh", "Greet", "~/scripts/greet.sh"));
        assert_eq!(command.aliases, ["greet", "hey", "hi"]);
        assert_eq!((command.confirm, command.timeout), (Some(true), Some(5.)));
        let details = command.folder_script.unwrap();
        assert_eq!((details.subtitle.as_str(), details.icon.as_deref(), details.output), ("Says hello", Some("hand.wave"), Some(Output::Detail)));
        assert_eq!(details.inputs[1].options, ["warm", "short"]);
        assert_eq!(fill(&details.inputs, &json!({"Who":"A; rm -rf"})).unwrap(), ["A; rm -rf", "warm", ""]);
        for wrong in [json!({}), json!({"Who":"a","Tone":"loud"}), json!({"Who":"a","Other":"b"}), json!({"Who":1}), json!({"Who":"a\0"}), json!([])] {
            assert!(fill(&details.inputs, &wrong).is_err(), "{wrong}");
        }
    }
    #[test]
    fn other_comment_styles_and_sidecars_work_but_mistakes_are_named() {
        let temp = Temp::new("styles");
        temp.put("a.js", "#!/usr/bin/env node\n// ruycast: title = A\n// ruycast: argument = Text\n", 0o700);
        let command = temp.one("a.js").unwrap();
        assert_eq!((command.input_prompt.as_deref(), command.arguments.as_slice()), (Some("Text"), &["{input}".to_owned()][..]));
        temp.put("tool", "\0binary", 0o700);
        assert!(temp.one("tool").unwrap_err().contains("no ruycast header"));
        temp.put("tool.ruycast.json", r#"{"title":"Tool","arguments":[{"name":"Mode","type":"choice","options":["x","y"]}]}"#, 0o600);
        assert_eq!(temp.one("tool").unwrap().title, "Tool");
        temp.put("tool.ruycast.json", r#"{"title":"Tool","hotkey":"cmd+a"}"#, 0o600);
        assert!(temp.one("tool").unwrap_err().contains("hotkey"));
        for (line, reason) in [
            ("colour = red", "Unknown setting"), ("output = page", "output must"), ("timeout = 999", "timeout"), ("icon = ../x", "SF Symbol"),
            ("argument = A; type=choice", "needs options"), ("argument = A; kind=b", "Unknown argument setting"), ("keyword = two words", "one word"),
            ("argument = A; options=x; default=z", "one of its options"), ("title = a\u{202e}b", "title"), ("title", "key = value"),
        ] {
            temp.put("bad.sh", &format!("#!/bin/sh\n# ruycast: {line}\n"), 0o700);
            let error = temp.one("bad.sh").unwrap_err();
            assert!(error.contains(reason), "{line}: {error}");
        }
    }
    #[test]
    fn links_shared_files_and_foreign_permissions_are_refused() {
        let temp = Temp::new("refused");
        let outside = temp.0.join("outside.sh");
        fs::write(&outside, HELLO).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&outside, temp.folder().join("link.sh")).unwrap();
        assert!(temp.one("link.sh").unwrap_err().contains("Symbolic links"));
        fs::hard_link(&outside, temp.folder().join("hard.sh")).unwrap();
        assert!(temp.one("hard.sh").unwrap_err().contains("hard links"));
        temp.put("group.sh", HELLO, 0o770);
        assert!(temp.one("group.sh").unwrap_err().contains("writable by others"));
        temp.put("setuid.sh", HELLO, 0o4700);
        assert!(temp.one("setuid.sh").is_err());
        temp.put("plain.sh", HELLO, 0o600);
        temp.put("notes.txt", "notes", 0o600);
        assert!(scan(&temp.folder(), &temp.0, None).entries.iter().all(|entry| entry.file != "notes.txt"));
        assert!(temp.one("plain.sh").unwrap_err().contains("not executable"));
        fs::set_permissions(temp.folder(), fs::Permissions::from_mode(0o777)).unwrap();
        let listing = scan(&temp.folder(), &temp.0, None);
        assert!(listing.entries.is_empty() && listing.problem.unwrap().contains("not writable by others"));
        assert!(scan(&temp.0.join("missing"), &temp.0, None).problem.is_none());
    }
    #[test]
    fn approval_binds_to_the_bytes_and_the_path_and_fails_closed() {
        use crate::trust::{approve, Trust};
        let temp = Temp::new("approval");
        let write = |path: &Path, bytes: &[u8]| -> Result<()> {
            fs::write(path, bytes).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
            Ok(())
        };
        temp.put("hello.sh", HELLO, 0o700);
        let trust = temp.0.join("trust.json");
        let bound = |temp: &Temp| temp.one("hello.sh").unwrap().bound_files.remove(0);
        let approved = |file: &Bound| Trust::load(&temp.0.join("trust.json")).approved(file);
        let first = bound(&temp);
        assert!(!approved(&first));
        approve(&trust, std::slice::from_ref(&first), write).unwrap();
        assert!(approved(&first));
        assert!(!approved(&Bound { path: temp.folder().join("other.sh").display().to_string(), ..first.clone() }));
        temp.put("hello.sh", &format!("{HELLO}echo more\n"), 0o700);
        assert!(first.verify().unwrap_err().contains("changed after"));
        assert!(approve(&trust, std::slice::from_ref(&first), write).is_err(), "stale bytes are never approved");
        assert!(!approved(&bound(&temp)));
        // A sidecar is part of what is approved.
        temp.put("hello.sh", "\0", 0o700);
        temp.put("hello.sh.ruycast.json", r#"{"title":"One"}"#, 0o600);
        let one = bound(&temp);
        temp.put("hello.sh.ruycast.json", r#"{"title":"Two"}"#, 0o600);
        assert_ne!(one, bound(&temp));
        approve(&trust, &[bound(&temp)], write).unwrap();
        fs::write(&trust, "{broken").unwrap();
        assert!(!approved(&bound(&temp)));
    }
    #[test]
    fn other_files_do_not_take_the_place_of_scripts() {
        let temp = Temp::new("junk");
        for n in 0..150 {
            temp.put(&format!("a{n:03}.txt"), "junk", if n % 2 == 0 { 0o600 } else { 0o700 });
        }
        temp.put("zz.sh", HELLO, 0o700);
        assert_eq!(temp.one("zz.sh").unwrap().title, "Say hello");
        let listing = scan(&temp.folder(), &temp.0, None);
        assert!(listing.problem.is_none());
        assert!(listing.signature.paths()[1..77].iter().any(|path| path.ends_with("zz.sh")), "scripts are watched first");
        for n in 0..=SCRIPTS {
            temp.put(&format!("s{n:03}.sh"), HELLO, 0o700);
        }
        let listing = scan(&temp.folder(), &temp.0, Some(&listing));
        assert_eq!(listing.entries.iter().filter(|entry| entry.command.is_ok()).count(), SCRIPTS);
        assert!(listing.problem.unwrap().contains("more than"));
    }
    #[test]
    fn invisible_text_is_refused_and_written_out() {
        for c in ['\u{2028}', '\u{2029}', '\u{ad}', '\u{34f}', '\u{115f}', '\u{180e}', '\u{200c}', '\u{200d}', '\u{2061}', '\u{206a}', '\u{2800}', '\u{3164}',
            '\u{fe0f}', '\u{fff9}', '\u{e0041}', '\u{2003}', '\u{a0}', '\u{202e}', '\u{85}', '\n', '\t', '\u{ffff}'] {
            let text = format!("a{c}b");
            assert!(!plain(&text, 10), "{c:?}");
            let shown = visible(&text);
            assert!(shown.is_ascii() && shown.contains('\\'), "{shown}");
        }
        for text in ["Café naïve Ångström", "Größe", "日本語", "مرحبا", "e\u{301}te\u{301}", "❤\u{fe0f} 👩\u{200d}💻 🏳\u{fe0f}\u{200d}🌈 👍🏽 🇳🇱"] {
            assert!(plain(text, 100), "{text}");
            assert_eq!(visible(text), text);
        }
        assert_eq!(visible(" a  b \"c\\ d "), "␣a␣␣b \\\"c\\\\ d␣");
    }
    #[test]
    fn unchanged_files_are_not_read_again_and_changes_show() {
        let temp = Temp::new("reuse");
        temp.put("hello.sh", HELLO, 0o700);
        let mut first = scan(&temp.folder(), &temp.0, None);
        first.read.get_mut("hello.sh").unwrap().as_mut().unwrap().command.as_mut().unwrap().title = "Kept".into();
        let again = scan(&temp.folder(), &temp.0, Some(&first));
        assert_eq!(again.entries[0].command.as_ref().unwrap().title, "Kept");
        assert_eq!(again.signature, first.signature);
        temp.put("hello.sh", "#!/bin/sh\n# ruycast: title = Changed title\n", 0o700);
        let changed = scan(&temp.folder(), &temp.0, Some(&again));
        assert_ne!(changed.signature, first.signature);
        assert_eq!(changed.entries[0].command.as_ref().unwrap().title, "Changed title");
        assert_eq!(changed.signature.paths().len(), 2);
    }
    #[test]
    fn the_configuration_sets_shortcuts_but_can_never_run_a_script_around_the_folder() {
        let temp = Temp::new("merge");
        temp.put("tool.py", "print()", 0o600);
        symlink(temp.folder().join("tool.py"), temp.0.join("way.py")).unwrap();
        temp.put("hello.sh", "#!/bin/sh\n# ruycast: title = Hello\n# ruycast: aliases = taken, free\n# ruycast: confirm = true\n", 0o700);
        temp.put("mine.sh", HELLO, 0o700);
        let mut value = crate::default_config();
        value["commands"] = json!([
            {"id":"my.script","title":"Mine","kind":"script","target":"~/scripts/mine.sh","aliases":["taken"]},
            {"id":"scripts/hello.sh","title":"Old","kind":"script","target":"/somewhere/else","hotkey":"ctrl+alt+h","confirm":false},
            {"id":"scripts/gone.sh","title":"Gone","kind":"script","target":"~/scripts/gone.sh"},
            {"id":"py","title":"Py","kind":"script","target":"/usr/bin/python3","arguments":["~/way.py","{input}"]},
            {"id":"lost","title":"Lost","kind":"script","target":"~/scripts/lost.sh"},
            {"id":"plain","title":"Plain","kind":"script","target":"/bin/ls","arguments":["~/scripts"]},
        ]);
        let mut config = crate::validate(&value).unwrap();
        let unsaved = merge(&mut config, &mut scan(&temp.folder(), &temp.0, None), &temp.0);
        let ids: Vec<_> = config.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["my.script", "py", "lost", "plain", "scripts/hello.sh"]);
        let bound = |at: usize| config.commands[at].bound_files.iter().map(|file| (file.path.rsplit('/').next().unwrap(), file.digest.len())).collect::<Vec<_>>();
        assert_eq!((bound(0), bound(1), bound(2), bound(3)), (vec![("mine.sh", 64)], vec![("tool.py", 64)], vec![], vec![]));
        let hello = &config.commands[4];
        assert_eq!((hello.title.as_str(), hello.target.as_str(), hello.hotkey.as_deref()), ("Hello", "~/scripts/hello.sh", Some("ctrl+alt+h")));
        assert_eq!((hello.aliases.as_slice(), hello.confirm), (&["free".to_owned()][..], Some(true)));
        assert!(unsaved.is_empty());
        value["commands"] = json!([{"id":"x","title":"X","kind":"script","target":"/bin/x","folderScript":{}}]);
        assert!(crate::validate(&value).unwrap_err().contains("cannot be configured"));
    }
    fn own(temp: &Temp, target: &str, arguments: &[&str]) -> Vec<Bound> {
        let command = Command { kind: "script".into(), target: target.into(), arguments: arguments.iter().map(|a| (*a).to_owned()).collect(), ..Default::default() };
        scan(&temp.folder(), &temp.0, None).bind(&command, &temp.0)
    }
    fn names(files: &[Bound]) -> Vec<&str> {
        files.iter().map(|file| file.path.rsplit('/').next().unwrap()).collect()
    }
    #[test]
    fn only_what_a_command_runs_is_bound_not_what_it_reads_or_writes() {
        let temp = Temp::new("runs");
        for (name, text, mode) in [("x.sh", HELLO, 0o700), ("run.py", "print()", 0o600), ("tool", "#!/bin/sh\n", 0o600), ("log.csv", "a", 0o600), ("a b.sh", HELLO, 0o600)] {
            temp.put(name, text, mode);
        }
        let full = temp.folder().display().to_string();
        let none: [&str; 0] = [];
        for (target, arguments, wanted) in [
            ("~/scripts/x.sh", vec!["~/scripts/log.csv"], vec!["x.sh"]),
            ("/bin/ls", vec!["~/scripts/log.csv", "~/scripts/new.csv"], none.to_vec()),
            ("/usr/bin/python3", vec!["-u", "-W", "ignore", "~/scripts/run.py", "~/scripts/log.csv"], vec!["run.py"]),
            ("/usr/bin/python3", vec!["~/other.py", "~/scripts/log.csv"], none.to_vec()),
            ("/opt/homebrew/bin/python3.12", vec!["~/scripts/run.py"], vec!["run.py"]),
            ("/usr/bin/env", vec!["-i", "X=1", "python3", "~/scripts/run.py"], vec!["run.py"]),
            ("/usr/bin/env", vec!["~/scripts/x.sh"], vec!["x.sh"]),
            ("/bin/sh", vec!["~/scripts/tool"], vec!["tool"]),
            ("/usr/bin/time", vec!["~/scripts/tool", "~/scripts/x.sh"], vec!["tool", "x.sh"]),
            ("/bin/zsh", vec!["-lc", "cd / && ~/scripts/x.sh > ~/scripts/log.csv; python3 $HOME/scripts/run.py"], vec!["run.py", "x.sh"]),
            ("/bin/sh", vec!["-c", "'~/scripts/a b.sh'"], vec!["a b.sh"]),
            ("/opt/tool", vec!["--script=~/scripts/run.py", "--out=~/scripts/log.csv"], vec!["run.py"]),
            ("/bin/sh", vec!["-c", "~/scripts/x.shell"], none.to_vec()),
        ] {
            assert_eq!(names(&own(&temp, target, &arguments)), wanted, "{target} {arguments:?}");
        }
        assert_eq!(names(&own(&temp, "/bin/sh", &["-c", &format!("{full}/x.sh")])), ["x.sh"]);
    }
    #[test]
    fn links_shared_and_group_files_of_an_own_command_are_bound_by_their_contents() {
        let temp = Temp::new("own");
        let real = temp.0.join("real.sh");
        fs::write(&real, HELLO).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&real, temp.folder().join("link.sh")).unwrap();
        fs::hard_link(&real, temp.folder().join("hard.sh")).unwrap();
        temp.put("group.sh", HELLO, 0o770);
        for name in ["link.sh", "hard.sh", "group.sh"] {
            let file = own(&temp, &format!("~/scripts/{name}"), &[]).remove(0);
            assert_eq!((file.problem.as_ref(), file.digest.len()), (None, 64), "{name}");
            file.verify().unwrap();
        }
        let link = own(&temp, "/bin/sh", &["~/scripts/link.sh"]).remove(0);
        assert_eq!(link.path, real.display().to_string());
        fs::remove_file(temp.folder().join("link.sh")).unwrap();
        symlink(temp.folder().join("group.sh"), temp.folder().join("link.sh")).unwrap();
        assert!(link.verify().unwrap_err().contains("replaced"));
        // Too large to check: the reason is known before anyone is asked.
        fs::File::create(temp.folder().join("huge.sh")).unwrap().set_len(OWN_BYTES + 1).unwrap();
        fs::set_permissions(temp.folder().join("huge.sh"), fs::Permissions::from_mode(0o700)).unwrap();
        let huge = own(&temp, "~/scripts/huge.sh", &[]).remove(0);
        assert!(huge.digest.is_empty() && huge.problem.as_ref().unwrap().contains("256 MiB") && huge.verify().is_err());
    }
    #[test]
    fn a_changed_file_elsewhere_is_seen_through_its_link() {
        let temp = Temp::new("elsewhere");
        let real = temp.0.join("real.sh");
        fs::write(&real, HELLO).unwrap();
        symlink(&real, temp.folder().join("link.sh")).unwrap();
        let mut value = crate::default_config();
        value["commands"] = json!([{"id":"own","title":"Own","kind":"script","target":"/bin/sh","arguments":["~/scripts/link.sh"]}]);
        let mut config = crate::validate(&value).unwrap();
        let mut listing = scan(&temp.folder(), &temp.0, None);
        merge(&mut config, &mut listing, &temp.0);
        assert!(listing.is_current(&temp.folder()));
        assert_eq!(listing.bind(&config.commands[0], &temp.0), config.commands[0].bound_files);
        fs::write(&real, format!("{HELLO}echo more\n")).unwrap();
        assert!(!listing.is_current(&temp.folder()));
        assert_ne!(listing.bind(&config.commands[0], &temp.0), config.commands[0].bound_files);
    }
    #[test]
    fn modules_beside_a_script_are_part_of_what_is_approved() {
        let temp = Temp::new("modules");
        let header = |name: &str| format!("#!/usr/bin/env {name}\nMARK ruycast: title = T\n");
        temp.put("main.py", &header("python3").replace("MARK", "#"), 0o700);
        temp.put("main.js", &header("node").replace("MARK", "//"), 0o700);
        temp.put("main.sh", HELLO, 0o700);
        let mut last = scan(&temp.folder(), &temp.0, None);
        let digests = |listing: &Listing| listing.entries.iter().map(|entry| entry.command.clone().unwrap().bound_files.remove(0)).collect::<Vec<_>>();
        let mut change = |name: &str, python: bool, node: bool| {
            let before = digests(&last);
            let path = temp.folder().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, name).unwrap();
            let next = scan(&temp.folder(), &temp.0, Some(&last));
            let after = digests(&next);
            assert_eq!([before[0] != after[0], before[1] != after[1], before[2] != after[2]], [node, python, false], "{name}");
            assert_eq!(before[1].verify().is_err(), python, "{name}");
            for file in &after {
                file.verify().unwrap();
            }
            last = next;
        };
        change("json.py", true, false);
        change("pack/__init__.py", true, false);
        change("pack/deep/fast.so", true, false);
        change("helper.mjs", false, true);
        change("lib/index.js", false, true);
        for ignored in ["state.json", "notes.txt", "__pycache__/json.cpython-39.pyc", ".git/x.py", "node_modules/x/index.js"] {
            change(ignored, false, false);
        }
        assert!(digests(&last)[0].unchecked().unwrap().contains("node_modules") && digests(&last)[1].unchecked().is_none());
        for n in 0..=MODULES {
            fs::write(temp.folder().join(format!("pack/m{n}.py")), "").unwrap();
        }
        assert!(temp.one("main.py").unwrap_err().contains("too many to check") && temp.one("main.js").is_ok());
        assert!(own(&temp, "/usr/bin/python3", &["~/scripts/main.py"])[0].problem.as_ref().unwrap().contains("too many"));
    }
    #[test]
    fn templates_are_valid_scripts_of_their_own() {
        let temp = Temp::new("template");
        for interpreter in ["sh", "python3", "node", "/usr/bin/ruby", "lua"] {
            let text = template("My script", interpreter).unwrap();
            assert!(text.lines().skip(1).all(|line| line.is_empty() || ["#", "//", "--"].iter().any(|mark| line.starts_with(mark))), "only comments: {text}");
            temp.put("new", &text, 0o700);
            let command = temp.one("new").unwrap();
            assert_eq!((command.title.as_str(), command.folder_script.unwrap().inputs[0].name.as_str()), ("My script", "Name"), "{interpreter}");
        }
        for wrong in ["", "sh -c", "../sh", "sh\nrm"] {
            assert!(template("x", wrong).is_err(), "{wrong:?}");
        }
    }
}
