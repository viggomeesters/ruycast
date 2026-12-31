//! Read-only policy for Rust executable source and retired Swift inputs. It
//! also refuses documentation that points to a local file that is not there,
//! and files with something shaped like a key, token or password.
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const RETIRED: [&str; 4] = [
    "Sources",
    "Package.swift",
    "rust-native/swift-reference-lock.json",
    "Tests/LauncherCoreTests",
];
const RUNTIME: [&str; 2] = ["rust/src", "rust-native/src"];
const TOOLING: [&str; 6] = [
    "Tests",
    "scripts",
    "rust/tests",
    "rust/scripts",
    "rust-native/tests",
    "rust-native/scripts",
];
const OUTPUT_DIRS: [&str; 7] = [
    ".build",
    // Other branches checked out for work; each is checked in its own right.
    ".claude/worktrees",
    ".dist",
    "rust/.build",
    "rust-native/.build",
    // Left by an older version until clean-build-caches removes it.
    "rust/target",
    "rust-native/target",
];
const METADATA: [&str; 7] = [
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    "LICENSE",
    "LICENSE.md",
    "AGENTS.md",
    ".gitignore",
];

struct Scan {
    runtime_files: [usize; RUNTIME.len()],
    errors: Vec<String>,
    /// Every file and folder of the repository, in its exact spelling: a Mac
    /// also opens a name in other capitals, a website does not.
    names: BTreeSet<String>,
    documents: Vec<String>,
}

impl Scan {
    fn walk(&mut self, root: &Path, folder: &Path) -> io::Result<()> {
        let mut paths = fs::read_dir(folder)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            let relative = path.strip_prefix(root).unwrap();
            let name = relative
                .to_str()
                .ok_or_else(|| io::Error::other("filesystem path is not UTF-8"))?;
            if RETIRED.contains(&name) {
                self.errors.push(format!("retired Swift input: {name}"));
                continue;
            }
            let metadata = fs::symlink_metadata(&path)?;
            if name == ".git" && (metadata.is_dir() || metadata.is_file()) {
                continue;
            }
            if OUTPUT_DIRS.contains(&name) && metadata.is_dir() {
                continue;
            }
            self.names.insert(name.to_owned());
            if metadata.is_file() {
                for (line, kind) in secrets(&fs::read(&path)?) {
                    self.errors.push(format!("possible {kind}: {name}:{line}"));
                }
            }
            if metadata.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                self.documents.push(name.to_owned());
            }
            let runtime = RUNTIME
                .iter()
                .position(|prefix| relative.starts_with(prefix));
            let scope = if runtime.is_some() {
                "runtime"
            } else if TOOLING.iter().any(|prefix| relative.starts_with(prefix)) {
                "tooling"
            } else if relative.starts_with("rust") || relative.starts_with("rust-native") {
                "product"
            } else {
                "repository"
            };
            if metadata.is_symlink() {
                self.errors.push(format!("{scope} source symlink: {name}"));
            } else if metadata.is_dir() {
                self.walk(root, &path)?;
            } else if !metadata.is_file() {
                self.errors
                    .push(format!("nonregular {scope} input: {name}"));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                if runtime.is_some() || scope == "tooling" || scope == "product" {
                    let source = fs::read_to_string(&path)?;
                    let syntax = syn::parse_file(&source).map_err(|error| {
                        io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {error}"))
                    })?;
                    let mut check = InlineInterpreter::default();
                    syn::visit::Visit::visit_file(&mut check, &syntax);
                    if runtime.is_some() && !name.ends_with("tests.rs") {
                        let mut check = EmbeddedProgram::default();
                        syn::visit::Visit::visit_file(&mut check, &syntax);
                        if check.found {
                            self.errors
                                .push(format!("program in a Rust string: {name}"));
                        }
                    }
                    if check.found {
                        self.errors.push(format!(
                            "repository-owned inline interpreter program: {name}"
                        ));
                    }
                }
                if let Some(index) = runtime {
                    self.runtime_files[index] += 1;
                }
            } else if metadata.permissions().mode() & 0o111 != 0
                || !data_file(relative, name, scope)
                || has_shebang(&path)?
            {
                self.errors
                    .push(format!("non-Rust/unknown {scope} input: {name}"));
            }
        }
        Ok(())
    }
}

/// Strings of product code that hold a script or a shell function. It knows a
/// program by its shape only: single command lines and code in pieces need a
/// reader. Test modules may hold scripts, which stand for those of a user.
#[derive(Default)]
struct EmbeddedProgram {
    found: bool,
}

impl EmbeddedProgram {
    fn tokens(&mut self, mut cursor: syn::buffer::Cursor<'_>) {
        while !cursor.eof() {
            if let Some((inside, _, _, _)) = cursor.any_group() {
                self.tokens(inside);
            } else if let Some((literal, _)) = cursor.literal() {
                if let Ok(text) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                    self.found |= program(&text.value());
                }
            }
            let Some((_, next)) = cursor.token_tree() else {
                return;
            };
            cursor = next;
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for EmbeddedProgram {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let test = node.attrs.iter().any(|attribute| {
            attribute.path().is_ident("cfg")
                && attribute
                    .parse_args::<syn::Ident>()
                    .is_ok_and(|name| name == "test")
        });
        if !test {
            syn::visit::visit_item_mod(self, node);
        }
    }
    fn visit_lit_str(&mut self, node: &'ast syn::LitStr) {
        self.found |= program(&node.value());
    }
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let read = |input: syn::parse::ParseStream<'_>| {
            input.step(|cursor| {
                self.tokens(*cursor);
                Ok(((), syn::buffer::Cursor::empty()))
            })
        };
        let _ = syn::parse::Parser::parse2(read, node.tokens.clone());
    }
}

/// A shebang with a line of code below it, or the head of a shell function.
fn program(text: &str) -> bool {
    let code = |line: &str| {
        let line = line.trim();
        !line.is_empty() && !["#", "//", "--"].iter().any(|mark| line.starts_with(mark))
    };
    let function = |line: &str| {
        let line = line.trim();
        let Some((name, rest)) = line.split_once("()") else {
            return false;
        };
        let name = name.strip_prefix("function ").unwrap_or(name).trim();
        rest.trim_start().starts_with('{')
            && !name.is_empty()
            && name
                .chars()
                .all(|letter| letter.is_ascii_alphanumeric() || "_-".contains(letter))
    };
    (text.starts_with("#!/") && text.lines().skip(1).any(code)) || text.lines().any(function)
}

#[derive(Default)]
struct InlineInterpreter {
    found: bool,
}

impl<'ast> syn::visit::Visit<'ast> for InlineInterpreter {
    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if !self.found {
            self.found = inline_interpreter_call(node);
            if !self.found {
                syn::visit::visit_expr_method_call(self, node);
            }
        }
    }
}

// This checks direct Command::new builder chains, not aliases, variable data flow,
// arbitrary macro expansion, or the behavior of user-configured commands.
fn inline_interpreter_call(mut node: &syn::ExprMethodCall) -> bool {
    let mut groups = Vec::new();
    let call = loop {
        groups.push(node);
        match node.receiver.as_ref() {
            syn::Expr::MethodCall(parent) => node = parent,
            syn::Expr::Call(call) => break call,
            _ => return false,
        }
    };
    let syn::Expr::Path(constructor) = call.func.as_ref() else {
        return false;
    };
    let mut names = constructor.path.segments.iter().rev().map(|s| &s.ident);
    if names.next().is_none_or(|name| name != "new")
        || names.next().is_none_or(|name| name != "Command")
        || call.args.len() != 1
    {
        return false;
    }
    let Some(program) = literal_string(&call.args[0]) else {
        return false;
    };
    let executable = program.rsplit('/').next().unwrap_or_default();
    let flags: &[&str] = match executable {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "python" | "python2" | "python3" => {
            &["-c"]
        }
        name if name
            .strip_prefix("python3.")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())) =>
        {
            &["-c"]
        }
        "osascript" | "perl" | "ruby" | "swift" => &["-e"],
        "node" | "nodejs" => &["-e", "--eval", "-p", "--print"],
        _ => return false,
    };
    let mut awaiting_program = false;
    let mut awaiting_language = false;
    let mut allow_language_option = executable == "osascript";
    for method in groups.into_iter().rev() {
        if method.args.len() != 1 {
            continue;
        }
        let expression = &method.args[0];
        let args: Box<dyn Iterator<Item = &syn::Expr>> = if method.method == "arg" {
            Box::new(std::iter::once(expression))
        } else if method.method == "args" {
            match expression {
                syn::Expr::Array(array) => Box::new(array.elems.iter()),
                syn::Expr::Reference(reference)
                    if matches!(&*reference.expr, syn::Expr::Array(_)) =>
                {
                    let syn::Expr::Array(array) = &*reference.expr else {
                        unreachable!()
                    };
                    Box::new(array.elems.iter())
                }
                _ => return false,
            }
        } else {
            continue;
        };
        for arg in args {
            if awaiting_program {
                return literal_string(arg).is_some() || format_has_program_text(arg);
            }
            let Some(value) = literal_string(arg) else {
                return false;
            };
            if awaiting_language {
                awaiting_language = false;
                continue;
            }
            if allow_language_option && value == "-l" {
                awaiting_language = true;
                allow_language_option = false;
                continue;
            }
            // The first positional or unrecognized option ends this bounded check.
            if !flags.contains(&value.as_str()) {
                return false;
            }
            awaiting_program = true;
        }
    }
    false
}

fn format_has_program_text(expr: &syn::Expr) -> bool {
    if let syn::Expr::Paren(paren) = expr {
        return format_has_program_text(&paren.expr);
    }
    let syn::Expr::Macro(format) = expr else {
        return false;
    };
    if !format.mac.path.is_ident("format") {
        return false;
    }
    let Ok(arguments) = format.mac.parse_body_with(
        syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
    ) else {
        return false;
    };
    let Some(template) = arguments.first().and_then(literal_string) else {
        return false;
    };
    let mut in_field = false;
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' | '}' if !in_field && chars.next_if_eq(&ch).is_some() => return true,
            '{' => in_field = true,
            '}' => in_field = false,
            ch if !in_field && !ch.is_whitespace() => return true,
            _ => {}
        }
    }
    false
}

fn literal_string(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Lit(lit) => match &lit.lit {
            syn::Lit::Str(value) => Some(value.value()),
            _ => None,
        },
        syn::Expr::Paren(paren) => literal_string(&paren.expr),
        syn::Expr::Macro(mac) if mac.mac.path.is_ident("concat") => {
            let parts = mac
                .mac
                .parse_body_with(
                    syn::punctuated::Punctuated::<syn::LitStr, syn::Token![,]>::parse_terminated,
                )
                .ok()?;
            Some(parts.iter().map(syn::LitStr::value).collect())
        }
        _ => None,
    }
}

fn data_file(path: &Path, name: &str, scope: &str) -> bool {
    let filename = path.file_name().unwrap().to_str().unwrap();
    if filename == ".DS_Store" {
        return true;
    }
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match scope {
        "runtime" => false,
        "tooling" => METADATA.contains(&filename) || ["json", "md"].contains(&extension),
        "product" => {
            let resource = path.components().nth(1).is_some_and(|part| {
                ["assets", "resources", "docs", ".cargo"]
                    .iter()
                    .any(|dir| part.as_os_str() == *dir)
            });
            METADATA.contains(&filename)
                || (resource
                    && ["json", "toml", "plist", "png", "svg", "icns", "md", "txt"]
                        .contains(&extension))
        }
        _ => {
            METADATA.contains(&name)
                || ["PUBLIC-SOURCE.json", "rust-toolchain.toml", ".cargo/config.toml"].contains(&name)
                || (path.parent() == Some(Path::new("")) && extension == "md")
                || (path.starts_with(".github") && extension == "md")
                || (path.starts_with("assets") && ["png", "svg", "icns"].contains(&extension))
                || (path.starts_with("config") && extension == "json")
                || (path.starts_with("docs") && ["json", "md", "png", "svg"].contains(&extension))
        }
    }
}

/// Where the links and pictures of a Markdown text point to: Markdown links,
/// link definitions and the HTML that a README uses. It is not a full parser;
/// in doubt it leaves something out, because a false alarm blocks good text.
fn links(text: &str) -> Vec<String> {
    let mut found = vec![];
    for paragraph in without_code(text).split("\n\n") {
        let mut rest = paragraph.trim_start_matches('\n');
        while let Some((target, after)) = definition(rest) {
            found.push(target);
            rest = after;
        }
        let mut open = vec![];
        let mut at = 0;
        while let Some(c) = rest[at..].chars().next() {
            let next = at + c.len_utf8();
            at = match c {
                '\\' => next + rest[next..].chars().next().map_or(0, char::len_utf8),
                '[' => {
                    // `list[0](x)` is code that someone wrote as text.
                    open.push(!rest[..at].ends_with(|c: char| c.is_alphanumeric() || ['_', ']', ')'].contains(&c)));
                    next
                }
                ']' if open.pop() == Some(true) && rest[next..].starts_with('(') => match destination(&rest[next + 1..]) {
                    Some((target, after)) if after.trim_start().starts_with(')') => {
                        found.push(target);
                        rest.len() - after.trim_start().len() + 1
                    }
                    _ => next,
                },
                '<' => tag(&rest[next..], &mut found).map_or(next, |after| rest.len() - after.len()),
                _ => next,
            };
        }
    }
    found
}

/// The text without fenced, indented and inline code and without comments.
fn without_code(text: &str) -> String {
    let mut lines = String::new();
    let mut fence: Option<(char, usize, bool)> = None;
    let (mut blank, mut indented) = (true, false);
    for raw in text.lines() {
        let mut line = raw;
        while let Some(rest) = line.trim_start().strip_prefix('>') {
            line = rest.strip_prefix(' ').unwrap_or(rest);
        }
        let quoted = line.len() != raw.len();
        // A fence in a quote ends with the quote.
        fence = fence.filter(|open| quoted || !open.2);
        let marks = |line: &str| {
            let mark = line.chars().next().filter(|c| ['`', '~'].contains(c))?;
            let count = line.chars().take_while(|c| *c == mark).count();
            (count >= 3).then(|| (mark, count, line[count..].to_owned()))
        };
        if let Some((mark, count, in_quote)) = fence {
            if marks(if in_quote { line } else { raw }.trim_start()).is_some_and(|(m, n, rest)| m == mark && n >= count && rest.trim().is_empty()) {
                fence = None;
            }
            line = "";
        } else {
            let mut item = line.trim_start();
            while let Some(rest) = item.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix(['-', '*', '+', '.', ')']).filter(|rest| rest.starts_with(' ')) {
                item = rest.trim_start();
            }
            // Three backticks with another one on the line are inline code.
            if let Some((mark, count, _)) = marks(item).filter(|(mark, _, rest)| *mark == '~' || !rest.contains('`')) {
                fence = Some((mark, count, quoted));
                line = "";
            }
        }
        indented = !line.trim().is_empty() && (blank || indented) && (line.starts_with("    ") || line.starts_with('\t'));
        blank = line.trim().is_empty() || indented;
        lines.push_str(if blank { "" } else { line });
        lines.push('\n');
    }
    let (mut out, mut rest) = (String::new(), lines.as_str());
    while let Some(at) = rest.find(['`', '<', '\\']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        let (kept, skipped) = if ticks > 0 {
            let paragraph = &rest[..rest.find("\n\n").unwrap_or(rest.len())];
            let mut end = ticks;
            loop {
                let Some(start) = paragraph[end..].find('`') else { break (&rest[..ticks], ticks) };
                let run = &paragraph[end + start..];
                let length = run.len() - run.trim_start_matches('`').len();
                end += start + length;
                if length == ticks {
                    break (" ", end);
                }
            }
        } else if let Some(end) = rest.strip_prefix("<!--").and_then(|comment| comment.find("-->")) {
            ("", end + "<!---->".len())
        } else {
            let length = 1 + rest.strip_prefix('\\').and_then(|after| after.chars().next()).map_or(0, char::len_utf8);
            (&rest[..length], length)
        };
        out.push_str(kept);
        rest = &rest[skipped..];
    }
    out + rest
}

/// The target at the start of `text` and what follows it and its title.
fn destination(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let pointed = text.strip_prefix('<');
    let text = pointed.unwrap_or(text);
    let (mut target, mut depth, mut escaped, mut end) = (String::new(), 0, false, text.len());
    for (at, c) in text.char_indices() {
        if escaped {
            if !c.is_ascii_punctuation() {
                target.push('\\');
            }
        } else if c == '\\' {
            escaped = true;
            continue;
        } else if if pointed.is_some() { c == '>' } else { c.is_whitespace() || (c == ')' && depth == 0) } {
            end = at;
            break;
        } else {
            depth += i32::from(c == '(') - i32::from(c == ')');
        }
        escaped = false;
        target.push(c);
    }
    let rest = if pointed.is_some() { text[end..].strip_prefix('>')? } else { &text[end..] };
    let title = rest.trim_start();
    let Some(mark) = title.chars().next().filter(|c| title.len() < rest.len() && ['"', '\'', '('].contains(c)) else {
        // A definition ends with its line.
        return Some((target, if rest.trim_start_matches([' ', '\t']).starts_with('\n') { rest } else { title }));
    };
    let close = title[1..].find(if mark == '(' { ')' } else { mark })?;
    Some((target, title[close + 2..].trim_start_matches([' ', '\t'])))
}

/// A line such as `[guide]: docs/GUIDE.md`, and the text after it. A footnote
/// and a sentence after a word in brackets are no definitions.
fn definition(text: &str) -> Option<(String, &str)> {
    let (label, rest) = text.trim_start().strip_prefix('[')?.split_once("]:")?;
    let (target, after) = destination(rest)?;
    let path = target.contains('/') || target.trim_end_matches('.').contains('.');
    let ends = after.is_empty() || after.starts_with('\n');
    (path && ends && !label.starts_with('^') && !label.contains(['[', ']'])).then(|| (target, after.trim_start_matches('\n')))
}

/// Adds the files that an HTML tag names; returns the text after the tag.
fn tag<'a>(text: &'a str, found: &mut Vec<String>) -> Option<&'a str> {
    let name = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').filter(|end| *end > 0)?;
    let (mut rest, mut named) = (&text[name..], vec![]);
    if !rest.starts_with(|c: char| c.is_whitespace() || ['/', '>'].contains(&c)) {
        return None;
    }
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            found.append(&mut named);
            return Some(after);
        }
        let end = rest.find(|c: char| c.is_whitespace() || ['=', '>', '/', '<', '"', '\''].contains(&c)).filter(|end| *end > 0)?;
        let attribute = rest[..end].to_ascii_lowercase();
        rest = &rest[end..];
        let Some(value) = rest.trim_start().strip_prefix('=').map(str::trim_start) else { continue };
        let quote = value.chars().next().filter(|c| ['"', '\''].contains(c));
        let start = usize::from(quote.is_some());
        let length = value[start..].find(|c: char| quote.map_or(c.is_whitespace() || c == '>', |quote| c == quote))?;
        rest = &value[start + length + start..];
        let value = value[start..start + length].replace("&amp;", "&");
        if ["src", "href"].contains(&attribute.as_str()) {
            named.push(value.trim().to_owned());
        } else if attribute == "srcset" {
            let mut sources = value.as_str();
            loop {
                sources = sources.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
                if sources.is_empty() {
                    break;
                }
                let end = sources.find(char::is_whitespace).unwrap_or(sources.len());
                let source = &sources[..end];
                named.push(source.trim_end_matches(',').to_owned());
                sources = &sources[end..];
                if !source.ends_with(',') {
                    sources = sources.split_once(',').map_or("", |(_, more)| more);
                }
            }
        }
    }
}

/// The repository path a link of `document` means, or nothing for a website
/// and a place in the same text. A path above the repository keeps its dots,
/// so that no file matches it.
fn local_target(document: &str, link: &str) -> Option<String> {
    let scheme = link
        .split_once(':')
        .is_some_and(|(name, _)| name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || ['+', '-', '.'].contains(&c)));
    let path = link.split(['#', '?']).next().unwrap_or("");
    if scheme || link.starts_with("//") || path.is_empty() {
        return None;
    }
    let mut bytes = vec![];
    let mut rest = path.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = rest.get(1..3).filter(|code| *first == b'%' && code.iter().all(u8::is_ascii_hexdigit));
        let code = code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &rest[3..] } else { after };
    }
    let path = String::from_utf8_lossy(&bytes);
    let mut parts: Vec<&str> = if path.starts_with('/') { vec![] } else { document.split('/').collect() };
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Tokens with a start of their own, how many characters follow at least, and
/// which besides letters and digits.
const TOKENS: [(&[u8], usize, &[u8], &str); 17] = [
    (b"ghp_", 36, b"", "GitHub token"),
    (b"gho_", 36, b"", "GitHub token"),
    (b"ghu_", 36, b"", "GitHub token"),
    (b"ghs_", 36, b"", "GitHub token"),
    (b"ghr_", 36, b"", "GitHub token"),
    (b"github_pat_", 60, b"_", "GitHub token"),
    (b"glpat-", 20, b"_-", "GitLab token"),
    (b"npm_", 36, b"", "npm token"),
    (b"AKIA", 16, b"", "AWS key"),
    (b"ASIA", 16, b"", "AWS key"),
    (b"AIza", 35, b"_-", "Google key"),
    (b"sk-ant-", 40, b"_-", "API key"),
    (b"sk-proj-", 40, b"_-", "API key"),
    (b"sk_live_", 24, b"", "Stripe key"),
    (b"rk_live_", 24, b"", "Stripe key"),
    (b"xoxb-", 24, b"-", "Slack token"),
    (b"xoxp-", 24, b"-", "Slack token"),
];

/// Lines that hold something shaped like a secret, without the secret. It knows
/// tokens of known services, private keys and a password in an address; other
/// secrets need a reader. Test addresses use the password `secret`.
fn secrets(bytes: &[u8]) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let mut line = 1;
    // One pass that stops only at a byte that can start one: it reads every
    // file of the repository, also in a build without optimization.
    for (at, byte) in bytes.iter().enumerate() {
        let kind = match byte {
            b'\n' => {
                line += 1;
                None
            }
            b'g' | b'n' | b'A' | b's' | b'r' | b'x' => token(bytes, at),
            b'-' => private_key(&bytes[at..]).then_some("private key"),
            b':' => password(&bytes[at..]).then_some("password in an address"),
            _ => None,
        };
        found.extend(kind.map(|kind| (line, kind)));
    }
    found
}

fn token(bytes: &[u8], at: usize) -> Option<&'static str> {
    if at.checked_sub(1).is_some_and(|before| bytes[before].is_ascii_alphanumeric()) {
        return None;
    }
    TOKENS.iter().find_map(|(start, length, besides, kind)| {
        let rest = bytes[at..].strip_prefix(*start)?;
        let part = |byte: &&u8| match *kind {
            "AWS key" => byte.is_ascii_uppercase() || byte.is_ascii_digit(),
            _ => byte.is_ascii_alphanumeric() || besides.contains(byte),
        };
        (rest.iter().take_while(part).count() >= *length).then_some(*kind)
    })
}

fn private_key(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"-----BEGIN ") else { return false };
    let label = rest.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let end = label.windows(5).position(|part| part == b"-----");
    end.is_some_and(|end| label[..end].windows(11).any(|part| part == b"PRIVATE KEY"))
}

fn password(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"://") else { return false };
    let end = rest.iter().position(|byte| byte.is_ascii_whitespace() || b"/?#,\"'`<>\\".contains(byte)).unwrap_or(rest.len());
    let Some(host) = rest[..end].iter().rposition(|byte| *byte == b'@') else { return false };
    let Some(colon) = rest[..host].iter().position(|byte| *byte == b':') else { return false };
    let password = &rest[colon + 1..host];
    // One or two characters, or a placeholder, protect nothing.
    password.len() > 2 && password != b"secret" && !matches!(password[0], b'{' | b'$')
}

fn has_shebang(path: &Path) -> io::Result<bool> {
    let mut header = [0; 2];
    match fs::File::open(path)?.read_exact(&mut header) {
        Ok(()) => Ok(header == *b"#!"),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

fn result(runtime_files: usize, errors: Vec<String>) -> Value {
    json!({
        "schema": "ruycast.rust-only-source-policy.v1",
        "ok": errors.is_empty(),
        "policy": "Rust-only executable source",
        "rustRuntimeFiles": runtime_files,
        "errors": errors,
        "productionReady": false,
    })
}

fn checked(root: &Path) -> io::Result<Value> {
    root.to_str()
        .ok_or_else(|| io::Error::other("filesystem path is not UTF-8"))?;
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::other("repository root must be a real directory"));
    }
    let mut scan = Scan {
        runtime_files: [0; RUNTIME.len()],
        errors: Vec::new(),
        names: BTreeSet::new(),
        documents: Vec::new(),
    };
    scan.walk(root, root)?;
    for document in &scan.documents {
        let Ok(text) = String::from_utf8(fs::read(root.join(document))?) else {
            scan.errors.push(format!("Markdown is not UTF-8: {document}"));
            continue;
        };
        for link in links(&text) {
            if local_target(document, &link).is_some_and(|target| !target.is_empty() && !scan.names.contains(&target)) {
                scan.errors.push(format!("missing file in {document}: {link}"));
            }
        }
    }
    for (name, count) in RUNTIME.into_iter().zip(scan.runtime_files) {
        if count == 0 {
            scan.errors.push(format!(
                "runtime source root must contain Rust source: {name}"
            ));
        }
    }
    Ok(result(scan.runtime_files.iter().sum(), scan.errors))
}

pub fn verify(root: &Path) -> Value {
    checked(root).unwrap_or_else(|error| result(0, vec![format!("Rust-only policy: {error}")]))
}

fn main() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!(
                "rust-only-policy [--root ROOT]\nCheck repository source for non-Rust executable and retired Swift inputs, its Markdown for links to missing files, and every file for keys, tokens and passwords."
            );
            return;
        }
        if arg == "--root" {
            root = args.next().map(PathBuf::from).unwrap_or_else(|| {
                eprintln!("--root requires a path");
                std::process::exit(2)
            });
        } else if let Some(path) = arg.as_os_str().as_bytes().strip_prefix(b"--root=") {
            root = std::ffi::OsString::from_vec(path.to_vec()).into();
        } else {
            eprintln!("unrecognized argument");
            std::process::exit(2);
        }
    }
    let result = verify(&root);
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    if result["ok"] != true {
        std::process::exit(1);
    }
}
