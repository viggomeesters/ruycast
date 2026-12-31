//! Whether text from outside would decide what a script command runs, such as
//! `sh -c "say {argument name="Text"}"`. After the code or the script file a
//! value is only an argument, and then the program reads it as text.
use crate::{placeholder, script_folder::{program, SHELLS}, Command};

/// Programs that start the program named behind their own options, with the
/// options that take a value of their own.
const STARTERS: &[(&str, &[&str])] = &[
    ("env", &["-u", "--unset", "-C", "--chdir", "-P"]),
    ("nohup", &[]),
    ("nice", &["-n", "--adjustment"]),
    ("time", &["-o", "-f"]),
    ("timeout", &["-k", "-s", "--kill-after", "--signal"]),
    ("gtimeout", &["-k", "-s", "--kill-after", "--signal"]),
    ("caffeinate", &["-t", "-w"]),
    ("arch", &["-d", "-e"]),
    ("stdbuf", &["-i", "-o", "-e"]),
    ("sudo", &["-u", "-g", "-h", "-p", "-C", "-U", "-R", "-D", "-T"]),
    ("xargs", &["-I", "-J", "-L", "-n", "-P", "-R", "-S", "-s", "-E", "-a", "-d"]),
    ("npx", &["-p", "--package", "-w", "--workspace"]),
    ("bunx", &["-p", "--package"]),
    ("uvx", UV),
];
const UV: &[&str] = &[
    "--from", "--with", "-w", "--with-editable", "--with-requirements", "-p", "--python", "--project", "--directory", "--extra", "--group", "--only-group", "--no-group", "--env-file", "--index", "--default-index", "-i", "--index-url",
    "--extra-index-url", "-f", "--find-links", "-P", "--package", "--cache-dir", "--config-file", "--color",
];
/// These read their arguments as commands, wherever they stand.
const ALWAYS: &[&str] = &["ssh", "sqlite"];

/// How a language reads its options up to the script or the code.
#[derive(Default)]
struct Options {
    /// Letters whose value is code or a file with code.
    code: &'static str,
    /// Letters with another value.
    value: &'static str,
    /// Letters that take the rest of their own word.
    attached: &'static str,
    /// Whole options with a value: of code, and another one.
    long_code: &'static [&'static str],
    long: &'static [&'static str],
    /// Words before the script, such as `run`.
    verbs: &'static [&'static str],
    /// Options with a value that is only ever text.
    text: &'static [&'static str],
    /// All that follows the code belongs to it.
    ends: bool,
    /// `-name` is one option, not a row of letters.
    whole: bool,
}
fn options(program: &str) -> Option<Options> {
    let none = Options::default;
    Some(match program {
        "fish" => Options { value: "Cdof", long: &["--init-command", "--features", "--debug", "--debug-output"], ..none() },
        // The text of `-c` is the first word that is no option.
        shell if SHELLS.contains(&shell) => Options { value: "oO", long: &["--rcfile", "--init-file"], ..none() },
        "python" | "pypy" | "pythonw" => Options { code: "cm", value: "WX", long: &["--check-hash-based-pycs"], ends: true, ..none() },
        "perl" => Options { code: "eE", value: "I", attached: "iFMmxCD", ..none() },
        "ruby" => Options { code: "e", value: "IrCE", attached: "iFKTWx", long: &["--encoding", "--external-encoding", "--internal-encoding"], ..none() },
        "node" => Options { code: "ep", value: "rC", long_code: &["--eval", "--print"], long: &["--require", "--import", "--loader", "--experimental-loader", "--conditions", "--title"], ..none() },
        "bun" => Options { code: "ep", value: "rc", long_code: &["--eval", "--print"], long: &["--preload", "--cwd", "--config"], verbs: &["run", "x", "exec", "test"], ..none() },
        "deno" => Options { value: "cL", long: &["--config", "--import-map", "--ext", "--log-level", "--cert", "--location", "--seed"], verbs: &["run", "eval", "serve", "test"], ..none() },
        "php" => Options { code: "rBREfF", value: "cdzSt", long_code: &["--run", "--file", "--process-begin", "--process-code", "--process-file", "--process-end"], long: &["--define", "--php-ini", "--zend-extension", "--server", "--docroot"], ..none() },
        "lua" => Options { code: "e", value: "l", ..none() },
        "osascript" => Options { code: "e", value: "l", attached: "s", ..none() },
        "Rscript" => Options { code: "e", ..none() },
        "julia" => Options { code: "eE", value: "LJtpHC", long_code: &["--eval", "--print"], long: &["--load", "--sysimage", "--threads", "--procs", "--home", "--cpu-target"], ..none() },
        "swift" => Options { long_code: &["-e"], long: &["-I", "-L", "-F", "-framework", "-target", "-sdk", "-D", "-Xcc", "-module-cache-path"], whole: true, ..none() },
        "tclsh" | "wish" => Options { long: &["-encoding", "-display", "-geometry", "-name", "-colormap", "-visual", "-use"], whole: true, ..none() },
        "awk" | "gawk" | "mawk" | "nawk" => Options { code: "feEi", value: "vF", long_code: &["--file", "--source", "--exec", "--include"], long: &["--assign", "--field-separator"], text: &["-v", "-F", "--assign", "--field-separator"], ..none() },
        "sed" | "gsed" => Options { code: "ef", attached: "iI", long_code: &["--expression", "--file"], long: &["--line-length"], ..none() },
        _ => return None,
    })
}
/// Filled in by the caller. Dates and IDs are Ruycast's own.
fn open(word: &str) -> bool {
    placeholder::spans(word).any(|span| {
        let (body, _) = placeholder::modifiers(&word[span.start + 1..span.end - 1]);
        placeholder::is_argument(body) || body == "input" && span == (0..word.len())
    })
}
/// Whether what the caller fills in can be code for this script command.
pub fn is_open(command: &Command) -> bool {
    command.kind == "script" && command.folder_script.is_none() && command.arguments.iter().any(|word| open(word)) && decided(&command.target, &command.arguments)
}
fn decided(name: &str, words: &[String]) -> bool {
    if open(name) {
        return true;
    }
    let name = program(name);
    if ALWAYS.contains(&name) {
        return words.iter().any(|word| open(word));
    }
    if name == "uv" {
        // `uv tool run` and `uv run`; its other commands start nothing.
        let Some(at) = words.iter().position(|word| word == "run") else { return false };
        return words[..at].iter().any(|word| open(word)) || started(name, UV, &words[at + 1..]);
    }
    if let Some((_, values)) = STARTERS.iter().find(|(starter, _)| *starter == name) {
        return started(name, values, words);
    }
    options(name).is_some_and(|options| code(name, &options, words))
}
/// The program behind the options of another one, such as `env`.
fn started(starter: &str, values: &[&str], words: &[String]) -> bool {
    let mut at = 0;
    // The time comes before the program.
    let mut skip = usize::from(starter.ends_with("timeout"));
    while let Some(word) = words.get(at) {
        at += 1;
        if starter == "env" && (word.starts_with("-S") || word.starts_with("--split-string")) {
            // One text that is split into a program and its arguments.
            return words[at - 1..].iter().any(|word| open(word));
        }
        if !open(word) {
            if values.contains(&word.as_str()) {
                if words.get(at).is_some_and(|word| open(word)) {
                    return true;
                }
                at += 1;
                continue;
            }
            if word.starts_with('-') || starter == "env" && word.contains('=') {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
        }
        // A file that `uv run` starts is one of Python.
        return decided(word, &words[at..]);
    }
    false
}
fn code(program: &str, options: &Options, words: &[String]) -> bool {
    let mut words = words.iter().peekable();
    // The code came from an option, so what is no option is text for it.
    let mut known = false;
    while let Some(word) = words.next() {
        if options.verbs.contains(&word.as_str()) {
            continue;
        }
        let option = word.len() > 1 && (word.starts_with('-') || word.starts_with('+') && SHELLS.contains(&program));
        if !option || word == "--" {
            let script = if option { words.next() } else { Some(word) };
            return !known && script.is_some_and(|script| open(script));
        }
        let text = |known: &&str| word == *known || word.starts_with(*known) && (!known.starts_with("--") || word[known.len()..].starts_with('='));
        let harmless = options.text.iter().any(|known| text(&known));
        if open(word) && !harmless {
            return true;
        }
        let (mut is_code, mut takes) = (false, false);
        if word.starts_with("--") || options.whole {
            let name = word.split('=').next().unwrap_or(word);
            is_code = options.long_code.contains(&name);
            takes = (is_code || options.long.contains(&name)) && name == word;
        } else {
            for (at, letter) in word.char_indices().skip(1) {
                is_code = options.code.contains(letter);
                if is_code || options.value.contains(letter) {
                    takes = at + letter.len_utf8() == word.len();
                    break;
                }
                if options.attached.contains(letter) {
                    break;
                }
            }
        }
        if takes && words.next().is_some_and(|value| open(value) && !harmless) {
            return true;
        }
        if is_code && options.ends {
            return false;
        }
        known |= is_code;
        // The `-i` of macOS has the ending of the copy as a word of its own.
        if program == "sed" && (word.ends_with('i') || word.ends_with('I')) {
            words.next_if(|ending| ending.is_empty() || ending.starts_with('.'));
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
            &["env", "A=1", "own", "{x}"], &["env", "python3", "own.py", "{x}"], &["timeout", "5", "own", "{x}"], &["sudo", "-u", "root", "own", "{x}"], &["uv", "run", "own.py", "{x}"], &["uv", "add", "{x}"],
            &["/bin/echo", "{x}"], &["grep", "-e", "{x}", "file"], &["awk", "{input} x"], &["sh", "-c", "{date | trim}"], &["sh", "-c", "{uuid}"],
        ] {
            assert!(!judged(line), "{line:?}");
        }
    }
}
