//! Whether text from outside would decide what a script command runs, such as
//! `sh -c "say {argument name="Text"}"`. After the code or the script file a
//! value is an argument, which the program is given as text. For the programs
//! named here what is not known counts as code; others are not judged.
use crate::{placeholder, script_folder::{program, SHELLS}, Command};

/// Read and removed by Ruycast itself when it stands first.
const MARKER: &str = "{invocation-provenance}";
/// These read their arguments as commands, wherever they stand.
const ALWAYS: &[&str] = &["ssh", "sqlite"];
/// Modules of Python that run what they are given.
const RUNNERS: &[&str] = &["timeit", "pdb", "trace", "cProfile", "profile", "runpy", "pip", "code", "unittest", "doctest", "pydoc"];

/// The options of a program up to its script, its code or the program that it
/// starts. An option that is not here can have a value, so all that follows
/// it is uncertain.
struct Options {
    /// Letters whose value is the code itself.
    code: &'static str,
    /// Letters whose value also decides what runs, besides the script.
    loads: &'static str,
    /// Letters whose value is a number, a place or a name.
    text: &'static str,
    /// Letters that take the rest of their own word.
    attached: &'static str,
    /// Letters without a value.
    flags: &'static str,
    long_code: &'static [&'static str],
    long_loads: &'static [&'static str],
    long_text: &'static [&'static str],
    /// A `*` at the end stands for the rest of the name.
    long_flags: &'static [&'static str],
    /// Words before the script, such as `run`.
    verbs: &'static [&'static str],
    /// `-name` is one option, not a row of letters.
    whole: bool,
    /// The first word that is no option is code or a script, also when an
    /// option gave code.
    still: bool,
    /// Starts the program named behind its options and this many words.
    starts: Option<usize>,
}
const NONE: Options = Options { code: "", loads: "", text: "", attached: "", flags: "", long_code: &[], long_loads: &[], long_text: &[], long_flags: &[], verbs: &[], whole: false, still: false, starts: None };
const LETTERS: &str = "abcdefghijklmnpqrstuvwxyzABCDEFGHIJKLMNPQRSTUVWXYZ0123456789";
const DIGITS_AND: &str = "0123456789";
const UV: Options = Options {
    loads: "wpfiP", flags: "qvn", starts: Some(0),
    long_loads: &["--from", "--with", "--with-editable", "--with-requirements", "--python", "--project", "--directory", "--extra", "--group", "--only-group", "--no-group", "--env-file", "--index", "--default-index", "--index-url", "--extra-index-url", "--find-links", "--package", "--cache-dir", "--config-file", "--python-preference", "--exclude-newer", "--color"],
    long_flags: &["--no-project", "--no-sync", "--no-dev", "--no-cache", "--no-config", "--no-env-file", "--no-default-groups", "--no-editable", "--no-progress", "--no-index", "--no-python-downloads", "--no-build-isolation", "--no-sources", "--no-build", "--no-binary", "--isolated", "--quiet", "--verbose", "--offline", "--frozen", "--locked", "--exact", "--active", "--all-*", "--refresh", "--upgrade", "--reinstall", "--script"],
    ..NONE
};
fn options(name: &str) -> Option<Options> {
    Some(match name {
        "env" => Options { loads: "SP", text: "uC", flags: "iv0", long_loads: &["--split-string"], long_text: &["--unset", "--chdir"], long_flags: &["--ignore-environment", "--null", "--debug"], starts: Some(0), ..NONE },
        "nohup" => Options { starts: Some(0), ..NONE },
        "nice" => Options { text: "n", flags: DIGITS_AND, long_text: &["--adjustment"], starts: Some(0), ..NONE },
        "time" => Options { text: "of", flags: "aplhv", starts: Some(0), ..NONE },
        "timeout" | "gtimeout" => Options { text: "ks", flags: "fpv", long_text: &["--kill-after", "--signal"], long_flags: &["--foreground", "--preserve-status", "--verbose"], starts: Some(1), ..NONE },
        "caffeinate" => Options { text: "tw", flags: "dimsu", starts: Some(0), ..NONE },
        "arch" => Options { whole: true, long_text: &["-arch", "-d", "-e"], long_flags: &["-arm64", "-arm64e", "-x86_64", "-x86_64h", "-i386", "-32", "-64", "-c"], starts: Some(0), ..NONE },
        "stdbuf" => Options { text: "ioe", long_text: &["--input", "--output", "--error"], starts: Some(0), ..NONE },
        "sudo" => Options { text: "ughpCURDT", flags: "AbEHnPSk", long_text: &["--user", "--group", "--host", "--prompt"], long_flags: &["--non-interactive", "--preserve-env", "--set-home", "--stdin"], starts: Some(0), ..NONE },
        "xargs" => Options { text: "IJLnPRSsEad", flags: "0oprtx", starts: Some(0), ..NONE },
        "npx" => Options { code: "c", loads: "pw", flags: "yqn", long_code: &["--call"], long_loads: &["--package", "--workspace", "--prefix"], long_flags: &["--yes", "--no", "--no-*", "--quiet", "--silent", "--offline", "--prefer-*"], starts: Some(0), ..NONE },
        "bunx" => Options { loads: "p", long_loads: &["--package"], long_flags: &["--bun", "--silent", "--verbose"], starts: Some(0), ..NONE },
        "uvx" => UV,
        "fish" => Options { code: "c", loads: "Cp", text: "dfo", flags: "NilnPv", long_code: &["--command"], long_loads: &["--init-command", "--profile"], long_text: &["--features", "--debug", "--debug-output"], long_flags: &["--no-config", "--interactive", "--login", "--private", "--no-execute"], ..NONE },
        "csh" | "tcsh" => Options { code: "c", flags: "befilmnqstvVxX", ..NONE },
        // The text of `-c` is the first word that is no option.
        shell if SHELLS.contains(&shell) => Options { flags: LETTERS, loads: "oO", long_loads: &["--rcfile", "--init-file"], long_text: &["--emulate"], long_flags: &["--login", "--norc", "--noprofile", "--posix", "--restricted", "--verbose", "--no-*"], ..NONE },
        "python" | "pypy" | "pythonw" => Options { code: "cm", loads: "X", text: "W", flags: "bBdEhiIOPqRsSuvVx?", long_text: &["--check-hash-based-pycs"], ..NONE },
        "perl" => Options { code: "eE", loads: "I", attached: "iFMmxCDV", flags: "acfglnpsStTuUvwWX0123456789", ..NONE },
        "ruby" => Options { code: "e", loads: "IrC", text: "E", attached: "iFKTWx", flags: "aclnpsSUvwy0123456789", long_text: &["--encoding", "--external-encoding", "--internal-encoding", "--disable", "--enable"], long_flags: &["--disable-*", "--enable-*", "--yjit", "--jit", "--verbose"], ..NONE },
        "node" => Options {
            code: "ep", loads: "rC", flags: "ci", long_code: &["--eval", "--print"], long_loads: &["--require", "--import", "--loader", "--experimental-loader", "--conditions", "--env-file", "--env-file-if-exists"], long_text: &["--input-type", "--title", "--stack-trace-limit"],
            long_flags: &["--no-*", "--experimental-strip-types", "--experimental-transform-types", "--experimental-vm-modules", "--experimental-modules", "--experimental-sqlite", "--trace-warnings", "--trace-uncaught", "--trace-deprecation", "--trace-exit", "--enable-source-maps", "--harmony", "--watch", "--inspect", "--inspect-brk", "--inspect-wait", "--check", "--interactive"], verbs: &["inspect"], ..NONE
        },
        "bun" => Options { code: "ep", loads: "rc", flags: "bi", long_code: &["--eval", "--print"], long_loads: &["--preload", "--cwd", "--config"], long_flags: &["--no-*", "--bun", "--watch", "--hot", "--silent", "--smol"], verbs: &["run", "x", "exec", "test"], ..NONE },
        "deno" => Options {
            loads: "cL", flags: "ARWNESqp", long_loads: &["--config", "--import-map", "--ext", "--cert", "--location", "--preload"], long_text: &["--log-level", "--seed", "--port", "--host"],
            long_flags: &["--allow-*", "--deny-*", "--no-*", "--unstable*", "--quiet", "--watch", "--cached-only", "--check", "--print"], long_code: &["--eval"], verbs: &["run", "eval", "serve", "test", "bench", "repl"], ..NONE
        },
        "php" => Options { code: "rBREfF", loads: "cdzSt", flags: "aCeHhilmnqsvw", long_code: &["--run", "--file", "--process-begin", "--process-code", "--process-file", "--process-end"], long_loads: &["--define", "--php-ini", "--zend-extension", "--server", "--docroot"], long_flags: &["--no-*"], ..NONE },
        // Runs a script as well as the code before it.
        "lua" => Options { code: "e", loads: "l", flags: "iEvW", still: true, ..NONE },
        "osascript" => Options { code: "e", text: "ls", flags: "i", ..NONE },
        "Rscript" => Options { code: "e", long_flags: &["--vanilla", "--verbose", "--no-*", "--slave"], ..NONE },
        "julia" => Options { code: "eE", loads: "LJH", text: "tpC", attached: "O", flags: "iqvh", long_code: &["--eval", "--print"], long_loads: &["--load", "--sysimage", "--home"], long_text: &["--threads", "--procs", "--cpu-target"], ..NONE },
        "swift" => Options { whole: true, long_code: &["-e"], long_loads: &["-I", "-L", "-F", "-framework", "-Xcc", "-module-cache-path"], long_text: &["-target", "-sdk", "-D"], long_flags: &["-O", "-Onone", "-g"], verbs: &["run", "test", "repl"], ..NONE },
        "tclsh" | "wish" => Options { whole: true, long_text: &["-encoding", "-display", "-geometry", "-name", "-colormap", "-visual", "-use"], ..NONE },
        "awk" | "gawk" | "mawk" | "nawk" => Options { code: "feE", loads: "il", text: "vF", flags: "bcCgGhkMnNOPrsStV", long_code: &["--file", "--source", "--exec"], long_loads: &["--include", "--load"], long_text: &["--assign", "--field-separator"], long_flags: &["--posix", "--traditional", "--re-interval", "--sandbox", "--csv"], ..NONE },
        // The `-i` of macOS always has the ending of the copy behind it.
        "sed" => Options { code: "ef", loads: "iI", flags: "nEruasz", long_code: &["--expression", "--file"], ..NONE },
        "gsed" => Options { code: "ef", loads: "l", attached: "iI", flags: "nEruszb", long_code: &["--expression", "--file"], long_flags: &["--quiet", "--silent", "--in-place", "--regexp-extended", "--posix"], ..NONE },
        _ => return None,
    })
}
/// The words of a command, with the places that a caller fills in.
struct Words<'a> {
    /// Names for which only an option of the command itself is accepted.
    chosen: Vec<&'a str>,
}
impl<'a> Words<'a> {
    fn new(words: &'a [String]) -> Self {
        let tokens = || words.iter().flat_map(|word| placeholder::spans(word).map(move |span| placeholder::modifiers(&word[span.start + 1..span.end - 1]).0)).filter(|body| placeholder::is_argument(body));
        // The app reads only the quoted form; any other gives a free field.
        let limited = |body: &str| {
            let quoted = body.split_once("options=\"").and_then(|(_, rest)| rest.split_once('"')).map(|(options, _)| options);
            let options = placeholder::attribute("options", body).map(|(options, _)| options);
            quoted == options && options.is_some_and(|options| options.split(',').any(|option| !option.trim().is_empty()))
        };
        let free: Vec<_> = tokens().filter(|body| !limited(body)).filter_map(name).collect();
        Self { chosen: tokens().filter_map(name).filter(|name| !free.contains(name)).collect() }
    }
    /// Filled in by the caller. Dates and IDs are Ruycast's own.
    fn open(&self, word: &str) -> bool {
        placeholder::spans(word).any(|span| {
            let (body, _) = placeholder::modifiers(&word[span.start + 1..span.end - 1]);
            placeholder::is_argument(body) && name(body).is_none_or(|name| !self.chosen.contains(&name)) || body == "input" && span == (0..word.len())
        })
    }
    fn any(&self, words: &[String]) -> bool {
        words.iter().any(|word| self.open(word))
    }
}
fn name(body: &str) -> Option<&str> {
    placeholder::attribute("name", body).map(|(name, _)| name)
}
/// Whether what the caller fills in can be code for this script command.
pub fn is_open(command: &Command) -> bool {
    if command.kind != "script" || command.folder_script.is_some() {
        return false;
    }
    let arguments = match command.arguments.split_first() {
        Some((first, rest)) if first == MARKER => rest,
        _ => &command.arguments,
    };
    let words = Words::new(arguments);
    words.any(arguments) && decided(&words, &command.target, arguments)
}
fn decided(words: &Words, target: &str, rest: &[String]) -> bool {
    if words.open(target) {
        return true;
    }
    let name = program(target);
    if ALWAYS.contains(&name) {
        return words.any(rest);
    }
    if name == "uv" {
        // Its other commands install packages, which can run code too.
        let at = leading(name, &UV, rest);
        let (before, rest) = rest.split_at(at);
        return words.any(before) || match rest {
            [run, rest @ ..] if run == "run" => read(words, name, &UV, rest),
            [tool, run, rest @ ..] if tool == "tool" && run == "run" => read(words, name, &UV, rest),
            _ => words.any(rest),
        };
    }
    options(name).is_some_and(|options| read(words, name, &options, rest))
}
/// What one option means for the words behind it.
#[derive(Default)]
struct Meaning {
    values: usize,
    code: Option<char>,
    text: bool,
    unknown: bool,
    letters: String,
}
fn meaning(program: &str, options: &Options, word: &str) -> Meaning {
    let mut found = Meaning::default();
    if word.starts_with("--") || options.whole {
        let name = word.split('=').next().unwrap_or(word);
        let value = usize::from(name == word);
        let flag = |known: &&str| known.strip_suffix('*').map_or(name == *known, |start| name.starts_with(start));
        if options.long_code.contains(&name) {
            (found.code, found.values) = (Some('-'), value);
        } else if options.long_loads.contains(&name) {
            found.values = value;
        } else if options.long_text.contains(&name) {
            (found.text, found.values) = (true, value);
        } else {
            // With its value in the same word nothing else can belong to it.
            found.unknown = value == 1 && !options.long_flags.iter().any(flag);
        }
        return found;
    }
    // `node -pe`, `csh -cf` and the `-oc` of a shell go on after such a letter.
    let row = ["node", "bun", "csh", "tcsh"].contains(&program) || is_shell(program);
    for (at, letter) in word.char_indices().skip(1) {
        let value = usize::from(at + letter.len_utf8() == word.len() || row);
        found.letters.push(letter);
        if options.code.contains(letter) {
            (found.code, found.values) = (Some(letter), value);
        } else if options.loads.contains(letter) {
            found.values += value;
        } else if options.text.contains(letter) {
            found.text = true;
            found.values += value;
        } else if options.attached.contains(letter) {
            break;
        } else {
            found.unknown |= !options.flags.contains(letter);
            if !found.unknown {
                continue;
            }
        }
        if !row || found.unknown {
            break;
        }
    }
    found
}
/// How many words at the start are known options and their values.
fn leading(program: &str, options: &Options, rest: &[String]) -> usize {
    let mut at = 0;
    while let Some(word) = rest.get(at).filter(|word| word.starts_with('-')) {
        let found = meaning(program, options, word);
        if found.unknown {
            break;
        }
        at = (at + 1 + found.values).min(rest.len());
    }
    at
}
fn is_shell(program: &str) -> bool {
    SHELLS.contains(&program) && program != "fish"
}
/// Variables that change what a program loads or runs.
fn steers(variable: &str) -> bool {
    ["ENV", "BASH_ENV", "HOME", "ZDOTDIR", "IFS", "PS4", "SHELL", "EDITOR", "VISUAL", "PAGER", "BROWSER"].contains(&variable)
        || ["DYLD_", "LD_", "PYTHON", "PERL", "RUBY", "NODE_", "GIT_", "LUA_", "NPM_", "BUN_", "DENO_", "UV_", "XDG_", "BASH_FUNC"].iter().any(|start| variable.starts_with(start))
        || ["PATH", "OPT", "OPTS", "OPTIONS", "COMMAND", "_CMD"].iter().any(|end| variable.ends_with(end))
}
fn read(words: &Words, program: &str, options: &Options, rest: &[String]) -> bool {
    let (mut at, mut known, mut ended) = (0, false, false);
    let mut skip = options.starts.unwrap_or(0);
    while let Some(word) = rest.get(at) {
        at += 1;
        let plus = word.starts_with('+') && is_shell(program);
        if !ended && (word == "--" || word == "-" && (is_shell(program) || program == "env")) {
            ended = word == "--" || program != "env";
            continue;
        }
        if ended || word.len() < 2 || !(word.starts_with('-') || plus) {
            if options.starts.is_none() {
                if !ended && options.verbs.contains(&word.as_str()) {
                    continue;
                }
                return (!known || options.still) && words.open(word);
            }
            if let Some((variable, _)) = word.split_once('=').filter(|_| ["env", "sudo"].contains(&program)) {
                if words.open(word) && (words.open(variable) || variable.contains('{') || steers(variable)) {
                    return true;
                }
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            // `npx -c` has its own code instead of a program.
            return !known && decided(words, word, &rest[at..]);
        }
        let mut found = meaning(program, options, word);
        // Splits its value into more words of the command.
        if program == "env" && (found.letters.ends_with('S') || word.starts_with("--split-string")) {
            return words.any(&rest[at - 1..]);
        }
        // `node -p -e CODE`: the first of the two has no value.
        if ["node", "bun"].contains(&program) && found.code.is_some() && rest.get(at).is_some_and(|next| next.starts_with('-')) {
            (found.values, found.code) = (0, None);
        }
        let values = &rest[at.min(rest.len())..(at + found.values).min(rest.len())];
        if found.unknown || !found.text && (words.open(word) || words.any(values)) {
            return words.any(&rest[at - 1..]);
        }
        at += values.len();
        match (program, found.code) {
            // All that follows belongs to the code.
            ("python" | "pypy" | "pythonw", Some(letter)) => {
                let module = values.first().map_or(word.split_once(letter).map_or("", |(_, name)| name), String::as_str);
                return letter == 'm' && RUNNERS.contains(&module) && words.any(&rest[at..]);
            }
            // Perl opens its files itself then, and `ls |` is a program.
            ("perl", _) if found.letters.contains(['n', 'p', 'a', 'F']) => return words.any(&rest[at..]),
            (_, code) => known |= code.is_some(),
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    const X: &str = "{argument name=\"X\"}";
    fn judged(line: &[&str]) -> bool {
        let words: Vec<_> = line.iter().map(|word| word.replace("{x}", X)).collect();
        is_open(&Command { kind: "script".into(), target: words[0].clone(), arguments: words[1..].to_vec(), ..Default::default() })
    }
    #[test]
    fn a_value_that_becomes_code_is_found() {
        for line in [
            &["/bin/sh", "-c", "say {x}"][..], &["/bin/zsh", "-lc", "{x}"], &["bash", "-c", "-x", "{x}"], &["bash", "-o", "pipefail", "-c", "{x}"], &["bash", "{x}"], &["bash", "--", "{x}"], &["bash", "-c", "{input}"], &["sh", "+e", "{x}"],
            &["fish", "-C", "{x}", "own.fish"], &["fish", "-c", "{x}"],
            &["/usr/bin/python3", "-c", "print('{x}')"], &["python3.11", "-Ic", "{x}"], &["python3", "-m", "{x}"], &["python3", "-W", "ignore", "-c", "{x}"], &["python3", "-c{x}"],
            &["perl", "-ne", "{x}"], &["perl", "-0777ne", "{x}"], &["perl", "-e", "1", "-e", "{x}"], &["ruby", "-r", "json", "-e", "{x}"], &["ruby", "-C", "/tmp", "-e", "{x}"],
            &["node", "-p", "{x}"], &["node", "--eval={x}"], &["node", "--eval", "{x}"], &["node", "--require", "{x}", "own.js"], &["deno", "eval", "{x}"], &["deno", "run", "--allow-net", "{x}"], &["bun", "run", "{x}"],
            &["php", "-r", "{x}"], &["php", "-f", "{x}"], &["lua", "-e", "{x}"], &["osascript", "-l", "JavaScript", "-e", "{x}"], &["osascript", "-e", "tell app \"{x}\" to quit"], &["swift", "-e", "{x}"], &["Rscript", "-e", "{x}"],
            &["awk", "{print \"{x}\"}"], &["awk", "-F", ",", "-f", "{x}"], &["sed", "s/{x}/b/"], &["sed", "-i", "", "-e", "{x}", "file"],
            &["env", "{x}"], &["env", "A=1", "sh", "-c", "{x}"], &["env", "PATH={x}", "own"], &["env", "-u", "HOME", "sh", "-c", "{x}"], &["env", "-S", "sh -c {x}"], &["env", "-S", "sh -c", "{x}"],
            &["nice", "-n", "5", "sh", "-c", "{x}"], &["timeout", "5", "bash", "-c", "{x}"], &["nohup", "{x}"], &["sudo", "-u", "root", "{x}"], &["xargs", "-n", "1", "sh", "-c", "{x}"],
            &["uv", "run", "{x}"], &["uv", "run", "--with", "rich", "python", "-c", "{x}"], &["uv", "tool", "run", "{x}"], &["uvx", "{x}"], &["npx", "-p", "own", "{x}"],
            &["ssh", "host", "ls {x}"], &["sqlite3", "own.db", "{x}"],
            &["node", "-pe", "{x}"], &["node", "-p", "-e", "{x}"], &["bun", "-pe", "{x}"], &["node", "--input-type", "commonjs", "-e", "{x}"], &["node", "--env-file", ".env", "{x}"], &["node", "inspect", "{x}"], &["node", "--unknown", "a", "-e", "{x}"],
            &["lua", "-e", "a=1", "{x}"], &["bash", "{invocation-provenance}", "-c", "{x}"], &["bash", "-c", "-", "{x}"], &["bash", "-oc", "pipefail", "{x}"], &["bash", "-eo", "pipefail", "-c", "{x}"], &["zsh", "--emulate", "sh", "-c", "{x}"],
            &["fish", "-c", "a", "-c", "{x}"], &["fish", "-p", "file", "-c", "{x}"], &["/bin/csh", "-c", "{x}"], &["/bin/tcsh", "-fc", "{x}"], &["tcsh", "{x}"],
            &["osascript", "-s", "h", "-e", "{x}"], &["sed", "-i", "bak", "s/a/{x}/", "f"], &["arch", "-arch", "arm64", "sh", "-c", "{x}"], &["gawk", "-i", "inplace", "{x}", "f"], &["gawk", "-l", "filefuncs", "{x}"], &["perl", "-ne", "print", "{x}"], &["perl", "-lane", "print", "{x}"],
            &["sudo", "A=1", "sh", "-c", "{x}"], &["env", "-iu", "HOME", "sh", "-c", "{x}"], &["env", "-", "sh", "-c", "{x}"], &["env", "PYTHONPATH={x}", "own"], &["env", "{x}=1", "own"], &["sudo", "--unknown", "a", "sh", "-c", "{x}"],
            &["uv", "run", "--python-preference", "system", "{x}"], &["uvx", "--exclude-newer", "2024", "{x}"], &["npx", "--prefix", "/p", "{x}"], &["npx", "-c", "{x}"], &["uv", "add", "{x}"], &["uv", "pip", "install", "{x}"],
            &["ruby", "--disable", "gems", "-e", "{x}"], &["python3", "-m", "timeit", "{x}"], &["python3", "-mpdb", "{x}"], &["deno", "serve", "--port", "8000", "{x}"], &["deno", "repl", "--eval", "{x}"], &["swift", "run", "{x}"],
            &["bash", "-c", "echo {argument name=\"V\" options=\"a, b\"} {argument name=\"V\"}"], &["bash", "-c", "echo {argument name=\"V\" options=\" , \"}"],
            &["bash", "-c", "echo {argument name=\"V\" options=a,b}"], &["bash", "-c", "echo {argument name=\"options=\" options=a}"], &["zsh", "-oextendedglob", "-c", "{x}"], &["zsh", "-onoglob", "-c", "{x}"], &["csh", "-cf", "{x}"],
            &["node", "--inspect-port", "9229", "{x}"], &["node", "--trace-event-categories", "v8", "{x}"], &["node", "-p", "-r", "fs", "{x}"], &["uv", "run", "--no-extra", "foo", "{x}"], &["uv", "run", "--no-build-package", "foo", "python", "-c", "{x}"], &["uv", "--directory", "/p", "run", "{x}"], &["uv", "--unknown", "run", "own.py", "{x}"], &["python3", "-m", "unittest", "{x}"],
        ] {
            assert!(judged(line), "{line:?}");
        }
    }
    #[test]
    fn a_value_after_the_code_is_text() {
        for line in [
            &["/bin/sh", "-c", "say \"$1\"", "sh", "{x}"][..], &["bash", "own.sh", "{x}"], &["bash", "own.sh", "-c", "{x}"], &["bash", "-o", "pipefail", "own.sh", "{x}"], &["python3", "-c", "import sys", "{x}"], &["python3", "own.py", "--name={x}"],
            &["perl", "-e", "print @ARGV", "{x}"], &["node", "-e", "1", "{x}"], &["osascript", "-e", "on run argv", "-e", "end run", "{x}"], &["deno", "run", "own.ts", "{x}"], &["php", "-r", "1;", "--", "{x}"],
            &["awk", "-v", "name={x}", "{print name}"], &["awk", "-F{x}", "{print $1}", "file"], &["awk", "{print $1}", "{x}"], &["sed", "-n", "1p", "{x}"], &["sed", "-i", "", "-e", "s/a/b/", "{x}"], &["sed", "-i", "", "s/a/b/", "{x}"],
            &["env", "A=1", "own", "{x}"], &["env", "python3", "own.py", "{x}"], &["timeout", "5", "own", "{x}"], &["sudo", "-u", "root", "own", "{x}"], &["uv", "run", "own.py", "{x}"],
            &["/bin/echo", "{x}"], &["grep", "-e", "{x}", "file"], &["awk", "{input} x"], &["sh", "-c", "{date | trim}"], &["sh", "-c", "{uuid}"],
            &["caffeinate", "-t", "{x}"], &["caffeinate", "-di", "-t", "{x}"], &["timeout", "{x}", "own"], &["nice", "-n", "{x}", "own"], &["nice", "-5", "own", "{x}"], &["env", "-C", "{x}", "own"], &["env", "NAME={x}", "own.sh"], &["env", "-i", "NAME={x}", "sh", "-c", "echo \"$NAME\""],
            &["bash", "-c", "echo {argument name=\"V\" options=\"a, b\"}"], &["bash", "-eu", "own.sh", "{x}"], &["uv", "--quiet", "--directory", "/p", "run", "own.py", "{x}"], &["bash", "-euo", "pipefail", "own.sh", "{x}"], &["zsh", "-f", "own.zsh", "{x}"], &["bash", "{invocation-provenance}", "own.sh", "{x}"], &["bash", "--norc", "own.sh", "{x}"], &["python3", "-u", "-W", "ignore", "own.py", "{x}"], &["python3", "-m", "http.server", "{x}"],
            &["node", "--no-warnings", "own.js", "{x}"], &["node", "-pe", "1", "{x}"], &["deno", "run", "-A", "--allow-net", "own.ts", "{x}"], &["ruby", "-r", "json", "own.rb", "{x}"], &["perl", "-w", "own.pl", "{x}"], &["perl", "-Mstrict", "-e", "1", "{x}"], &["lua", "own.lua", "{x}"], &["sed", "-E", "s/a/b/", "{x}"], &["swift", "own.swift", "{x}"], &["npx", "-y", "own", "{x}"], &["uvx", "own", "{x}"], &["fish", "own.fish", "{x}"],
        ] {
            assert!(!judged(line), "{line:?}");
        }
    }
}
