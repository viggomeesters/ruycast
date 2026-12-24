//! Shell completion. The shell only gets a registration; it then calls the
//! hidden `ruycast __complete SHELL`, which reads the words typed so far and
//! prints what may follow. It answers from the command table and the names of
//! files, never asks the running app, runs nothing and records nothing.
use super::table::{self, Spec, Values};
use std::path::{Path, PathBuf};

/// The hidden command, handled before the table is read.
pub const COMMAND: &str = "__complete";

/// What `ruycast completion SHELL` prints: comments and the registration.
pub fn registration(shell: &str) -> String {
    match shell {
        // zsh reads the same registration through its own bridge for bash.
        "zsh" => "# Put these lines in ~/.zshrc, after compinit.\nautoload -U bashcompinit\nbashcompinit\ncomplete -o nospace -o default -C 'ruycast __complete zsh' ruycast\n",
        "fish" => "# Put this line in ~/.config/fish/completions/ruycast.fish.\ncomplete -c ruycast -f -a '(ruycast __complete fish (commandline -cp))'\n",
        _ => "# Put this line in ~/.bashrc.\ncomplete -o nospace -C 'ruycast __complete bash' ruycast\n",
    }
    .into()
}

/// The words before the cursor, and the one it is in.
#[derive(Debug, Default, PartialEq)]
struct Line {
    before: Vec<String>,
    current: String,
    /// The quote around the current word that is still open.
    quote: Option<char>,
}
/// Splits like a shell, for quotes and backslashes only. Nothing is expanded.
fn split(text: &str) -> Line {
    let mut line = Line::default();
    let mut started = false;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match (line.quote, letter) {
            (Some(quote), _) if letter == quote => line.quote = None,
            (Some('\''), _) => line.current.push(letter),
            (Some(_), '\\') => match letters.next() {
                Some(next) if "\"\\$`".contains(next) => line.current.push(next),
                next => line.current.extend(std::iter::once('\\').chain(next)),
            },
            (None, '\\') => line.current.extend(letters.next()),
            (None, '\'' | '"') => line.quote = Some(letter),
            (None, ' ' | '\t' | '\n') => {
                if std::mem::take(&mut started) {
                    line.before.push(std::mem::take(&mut line.current));
                }
                continue;
            }
            _ => line.current.push(letter),
        }
        started = true;
    }
    // The command itself; variables may stand before it.
    let own = |word: &String| Path::new(word).file_name().is_some_and(|name| name == "ruycast");
    let start = line.before.iter().position(own).unwrap_or(0) + 1;
    line.before.drain(..start.min(line.before.len()));
    line
}

/// One word that may follow.
#[derive(Clone, Debug, PartialEq)]
struct Offer {
    text: String,
    help: &'static str,
    /// The word is complete; after a folder one goes on typing.
    done: bool,
}
fn offer(text: &str, help: &'static str) -> Offer {
    Offer { text: text.into(), help, done: true }
}
#[derive(Debug, PartialEq)]
enum Answer {
    Words(Vec<Offer>),
    /// The name of a file, after this many leading characters.
    File(usize),
}
fn listed(values: Values) -> Answer {
    match values {
        Values::File => Answer::File(0),
        _ => Answer::Words(values.listed().iter().map(|value| offer(value, "")).collect()),
    }
}
/// What may stand after a complete command path.
fn arguments(spec: &Spec) -> Vec<Offer> {
    let mut offers = Vec::new();
    if let Some(argument) = spec.arguments.first() {
        offers.extend(argument.values.listed().iter().map(|value| offer(value, "")));
        if matches!(argument.values, Values::Command) {
            offers.extend(table::top_level().into_iter().map(|(name, help)| offer(name, help)));
        }
    }
    offers.extend(options(spec));
    offers
}
fn options(spec: &Spec) -> impl Iterator<Item = Offer> {
    spec.options.iter().map(|option| offer(option.name, option.help)).chain([offer("--json", "Print JSON"), offer("--help", "Explain this command")])
}
fn answer(line: &Line) -> Answer {
    let mut words = line.before.iter().map(String::as_str).filter(|word| *word != "--json").peekable();
    let Some(first) = words.next() else {
        let names = table::top_level().into_iter().map(|(name, help)| offer(name, help));
        let options = [("--help", "Explain a command"), ("--version", "Show the version"), ("--json", "Print JSON")];
        return Answer::Words(names.chain(options.map(|(name, help)| offer(name, help))).collect());
    };
    let action = words.peek().and_then(|action| table::find(&format!("{first} {action}")));
    if action.is_some() {
        words.next();
    }
    let Some(spec) = action.or_else(|| table::find(first)) else {
        // A group that only works with an action.
        let actions = if words.peek().is_none() { table::actions(first).collect() } else { vec![] };
        let help = (!actions.is_empty()).then(|| offer("--help", "Explain this command"));
        return Answer::Words(actions.into_iter().filter_map(|spec| Some(offer(spec.action()?, spec.help))).chain(help).collect());
    };
    let alone = action.is_none() && words.peek().is_none();
    let mut given = 0;
    while let Some(word) = words.next() {
        let Some(option) = spec.option(word).filter(|option| option.value.is_some()) else {
            if word == "--" {
                return Answer::Words(vec![]);
            }
            given += usize::from(!word.starts_with("--"));
            continue;
        };
        if words.next().is_none() {
            return listed(option.values);
        }
    }
    if !line.current.starts_with('-') {
        match spec.arguments.get(given).map(|argument| argument.values) {
            Some(Values::File) => return Answer::File(0),
            Some(Values::AtFile) if line.current.starts_with('@') => return Answer::File(1),
            _ => {}
        }
    }
    if given > 0 {
        return Answer::Words(options(spec).collect());
    }
    let actions = alone.then(|| table::actions(first)).into_iter().flatten().filter_map(|spec| Some(offer(spec.action()?, spec.help)));
    Answer::Words(actions.chain(arguments(spec)).collect())
}
/// Files and folders that continue `typed`, with `~/` as it was typed. Without
/// `home` that means nothing special, as after @, where no shell fills it in.
fn files(typed: &str, home: Option<&Path>) -> Vec<Offer> {
    let (folder, start) = typed.rsplit_once('/').map_or(("", typed), |(folder, _)| (&typed[..=folder.len()], &typed[folder.len() + 1..]));
    let place = match (folder.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if folder.is_empty() => PathBuf::from("."),
        _ => PathBuf::from(folder),
    };
    let mut found: Vec<_> = std::fs::read_dir(place).into_iter().flatten().flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let shown = name.starts_with(start) && (start.starts_with('.') || !name.starts_with('.')) && !name.chars().any(char::is_control);
            let done = !entry.path().is_dir();
            shown.then(|| Offer { text: format!("{folder}{name}{}", if done { "" } else { "/" }), help: "", done })
        })
        .collect();
    found.sort_by(|a, b| a.text.cmp(&b.text));
    found
}
fn offers(line: &Line, files: impl Fn(&str, bool) -> Vec<Offer>) -> Vec<Offer> {
    match answer(line) {
        Answer::Words(words) => words.into_iter().filter(|word| word.text.starts_with(&line.current)).collect(),
        Answer::File(skip) => {
            let (mark, typed) = line.current.split_at(skip);
            files(typed, skip == 0).into_iter().map(|file| Offer { text: format!("{mark}{}", file.text), ..file }).collect()
        }
    }
}
fn plain(letter: char) -> bool {
    letter.is_alphanumeric() || "/._-+,%@:".contains(letter) || !letter.is_ascii()
}
/// The text as bash puts it on the line. Everything that means something to a
/// shell gets a backslash, so a file name can never run anything.
fn for_bash(offer: &Offer, line: &Line, replaced: Option<&String>) -> Option<String> {
    // Bash replaces only what follows the last mark that splits words for it,
    // such as @ and =, and passes that part along.
    let kept = replaced.and_then(|part| line.current.strip_suffix(split(&format!("ruycast {part}")).current.as_str())).unwrap_or_default();
    let text = offer.text.strip_prefix(kept)?;
    if let Some(quote) = line.quote {
        // Within quotes only what is literal there; bash closes them.
        return (!text.contains(['\'', '"', '\\', '$', '`', '!'])).then(|| format!("{text}{}", if offer.done { quote.to_string() + " " } else { String::new() }));
    }
    let home = usize::from(kept.is_empty() && text.starts_with("~/"));
    let mut out = "~"[..home].to_owned();
    for letter in text[home..].chars() {
        if !plain(letter) {
            out.push('\\');
        }
        out.push(letter);
    }
    out.extend(offer.done.then_some(' '));
    Some(out)
}
/// The bridge of zsh splits its answer at spaces, expands patterns and then
/// takes one level of quotes away, so everything special is written as a code.
fn for_zsh(offer: &Offer) -> String {
    let space = offer.done.then_some(' ');
    offer.text.chars().chain(space).map(|letter| if plain(letter) { letter.to_string() } else { format!("$'\\x{:02x}'", letter as u32) }).collect()
}
/// `words` are what the registration passes, `variable` reads the environment.
pub fn complete(words: &[String], variable: impl Fn(&str) -> Option<String>) -> String {
    let word = |index: usize| words.get(index).map_or("", String::as_str);
    let shell = word(0);
    let text = if shell == "fish" { word(1).to_owned() } else {
        let text = variable("COMP_LINE").unwrap_or_default();
        let point = variable("COMP_POINT").and_then(|point| point.parse().ok()).unwrap_or(usize::MAX);
        text.chars().take(point).collect()
    };
    let line = split(&text);
    // zsh completes files itself, which also knows its own ways to name them.
    if shell == "zsh" && answer(&line) == Answer::File(0) {
        return String::new();
    }
    let home = variable("HOME").map(PathBuf::from);
    offers(&line, |typed, first| files(typed, home.as_deref().filter(|_| first))).iter()
        .filter_map(|offer| match shell {
            "fish" => Some(format!("{}\t{}", offer.text, offer.help)),
            "zsh" => Some(for_zsh(offer)),
            _ => for_bash(offer, &line, words.get(2)),
        })
        .map(|line| line + "\n")
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::table::COMMANDS;
    /// What stands in the list when Tab is pressed at the end of this line.
    fn after(text: &str) -> Vec<String> {
        offers(&split(text), |typed, _| vec![Offer { text: format!("{typed}FILE"), help: "", done: true }]).into_iter().map(|offer| offer.text).collect()
    }
    #[test]
    fn every_command_action_and_option_is_offered() {
        for spec in COMMANDS {
            match spec.action() {
                Some(action) => assert!(after(&format!("ruycast {} ", spec.group())).contains(&action.to_owned()), "{}", spec.path),
                None => assert!(after("ruycast ").contains(&spec.path.to_owned()), "{}", spec.path),
            }
            for option in spec.options {
                assert!(after(&format!("ruycast {} --", spec.path)).contains(&option.name.to_owned()), "{} {}", spec.path, option.name);
                let values = after(&format!("ruycast {} {} ", spec.path, option.name));
                match (option.value, option.values) {
                    (None, _) => {}
                    (Some(_), Values::File) => assert_eq!(values, ["FILE"]),
                    (Some(_), listed) => assert_eq!(values, listed.listed(), "{} {}", spec.path, option.name),
                }
            }
            for value in spec.arguments.first().map_or(&[][..], |argument| argument.values.listed()) {
                assert!(after(&format!("ruycast {} {value}", spec.path)).contains(&(*value).to_owned()), "{} {value}", spec.path);
            }
        }
        for hidden in after("ruycast ") {
            assert!(!hidden.starts_with("__"));
        }
    }
    #[test]
    fn only_what_fits_the_place_is_offered() {
        for (line, expected) in [
            ("ruycast snip", &["snippets"][..]),
            ("FOO=1 /opt/bin/ruycast snip", &["snippets"]),
            ("ruycast snippets a", &["add"]),
            ("ruycast snippets add --k", &["--keyword"]),
            ("ruycast snippets add --name --text --k", &["--keyword"]),
            ("ruycast snippets add --output t", &["teams"]),
            ("ruycast window max", &["maximize"]),
            ("ruycast logs s", &["summary"]),
            ("ruycast logs --e", &["--errors"]),
            ("ruycast logs --errors --l", &["--limit"]),
            ("ruycast search --mode win", &["windows"]),
            ("ruycast help quick", &["quicklinks"]),
            ("ruycast --json snip", &["snippets"]),
            ("ruycast --json snippets a", &["add"]),
            ("ruycast snippets --json add --k", &["--keyword"]),
            ("ruycast config set clipboard.rec", &["clipboard.recognizeText"]),
            // Files only where the value is one.
            ("ruycast config validate own", &["ownFILE"]),
            ("ruycast quicklinks add --path own", &["ownFILE"]),
            ("ruycast config replace @own", &["@ownFILE"]),
            ("ruycast config replace own", &[]),
            ("ruycast snippets add --name own", &[]),
            ("ruycast search own", &[]),
            ("ruycast run own", &[]),
            ("ruycast run x --input -- --d", &["--dry-run"]),
            ("ruycast search -- --m", &[]),
            ("ruycast nothing ", &[]),
        ] {
            assert_eq!(after(line), expected, "{line}");
        }
    }
    #[test]
    fn a_line_is_read_like_a_shell_reads_it() {
        let line = split(r#"ruycast run 'a "b' c\ d "e \"f" g\"#);
        assert_eq!(line.before, ["run", "a \"b", "c d", "e \"f"]);
        assert_eq!((line.current.as_str(), line.quote), ("g", None));
        assert_eq!(split("ruycast run 'a b").quote, Some('\''));
        assert_eq!(split("ruycast run \"\" ").before, ["run", ""]);
        assert_eq!(split("ruy"), Line { current: "ruy".into(), ..Line::default() });
    }
    struct Files(PathBuf);
    impl Files {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("ruycast-complete-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join("ownfolder")).unwrap();
            for name in ["owned file.json", ".ownhidden", "bad$(touch run)`x`;'q'.json", "line\nbreak"] {
                std::fs::write(folder.join(name), "{}").unwrap();
            }
            Self(folder.canonicalize().unwrap())
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn typed(shell: &str, line: &str, replaced: &str, home: &Path) -> String {
        let words = if shell == "fish" { vec!["fish".into(), line.to_owned()] } else { vec![shell.into(), "ruycast".into(), replaced.into()] };
        complete(&words, |name| match name {
            "COMP_LINE" => Some(line.into()),
            "COMP_POINT" => Some(line.chars().count().to_string()),
            "HOME" => home.to_str().map(str::to_owned),
            _ => None,
        })
    }
    #[test]
    fn names_of_files_are_quoted_so_that_nothing_in_them_runs() {
        let folder = Files::new("quoting");
        let home = &folder.0;
        let bash = |line: &str, replaced: &str| typed("bash", line, replaced, home);
        assert_eq!(bash("ruycast config validate ~/own", "~/own"), "~/owned\\ file.json \n~/ownfolder/\n");
        assert_eq!(bash("ruycast config validate ~/owned\\ f", "~/owned\\ f"), "~/owned\\ file.json \n");
        assert_eq!(bash("ruycast config validate ~/bad", "~/bad"), "~/bad\\$\\(touch\\ run\\)\\`x\\`\\;\\'q\\'.json \n");
        assert_eq!(bash("ruycast config validate ~/li", "~/li"), "", "a line break cannot be offered");
        assert_eq!(bash("ruycast config validate ~/.own", "~/.own"), "~/.ownhidden \n");
        // Inside quotes the text is literal and the quote is closed.
        let quoted = home.join("own").display().to_string();
        assert_eq!(bash(&format!("ruycast config validate \"{quoted}ed"), &format!("{quoted}ed")), format!("{quoted}ed file.json\" \n"));
        // Bash splits at @ and wants only the rest.
        assert_eq!(bash("ruycast config replace @~/ownf", "~/ownf"), "");
        let full = home.display();
        assert_eq!(bash(&format!("ruycast config replace @{full}/ownf"), &format!("{full}/ownf")), format!("{full}/ownfolder/\n"));
        assert_eq!(bash(&format!("ruycast config replace @{full}/ownf"), &format!("@{full}/ownf")), format!("@{full}/ownfolder/\n"));
        // The cursor may stand before the end.
        let early = complete(&["bash".into()], |name| match name { "COMP_LINE" => Some("ruycast snip more".into()), "COMP_POINT" => Some("12".into()), _ => None });
        assert_eq!(early, "snippets \n");
        assert_eq!(typed("zsh", "ruycast config validate own", "", home), "", "zsh completes files itself");
        assert_eq!(typed("zsh", &format!("ruycast config replace @{full}/owned"), "", home), format!("@{full}/owned$'\\x20'file.json$'\\x20'\n"));
        assert_eq!(typed("fish", "ruycast snip", "", home), "snippets\tList, show, add and remove snippets\n");
        assert_eq!(typed("fish", "ruycast config validate ~/owned", "", home), "~/owned file.json\t\n");
    }
    #[test]
    fn the_shell_gets_a_registration_and_no_program() {
        for shell in ["zsh", "bash", "fish"] {
            let text = registration(shell);
            assert!(text.lines().count() <= 4 && text.contains(&format!("ruycast {COMMAND} {shell}")), "{shell}");
            for word in ["function", "if ", "for ", "case ", "()", "{", ";", "&&"] {
                assert!(!text.contains(word), "{shell}: {word}");
            }
        }
    }
    /// The real shell on a terminal of its own: the registration, a few keys
    /// and Tab. Returns what it then echoes of the words.
    fn press_tab(shell: &str, arguments: &[&str], setup: &str, typed: &str, folder: &Path) -> String {
        use std::{io::{Read, Write}, os::{fd::{FromRawFd, OwnedFd}, unix::process::CommandExt}, process::{Command, Stdio}, time::{Duration, Instant}};
        let cli = PathBuf::from(std::env::var_os("RUYCAST_TEST_CLI").expect("Fresh validation CLI required"));
        let bin = folder.join("bin");
        let _ = std::fs::create_dir(&bin);
        let _ = std::os::unix::fs::symlink(&cli, bin.join("ruycast"));
        let (mut ours, mut theirs) = (0, 0);
        // SAFETY: openpty fills the two descriptors, which are then owned.
        let (ours, theirs) = unsafe {
            assert_eq!(libc::openpty(&mut ours, &mut theirs, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
            libc::fcntl(ours, libc::F_SETFL, libc::O_NONBLOCK);
            libc::fcntl(ours, libc::F_SETFD, libc::FD_CLOEXEC);
            (std::fs::File::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs))
        };
        let mut command = Command::new(shell);
        command.args(arguments).env_clear().current_dir(folder)
            .envs([("PATH", format!("{}:/usr/bin:/bin", bin.display())), ("HOME", folder.display().to_string()), ("TERM", "dumb".into()), ("PS1", "READY>".into()), ("HISTFILE", "/dev/null".into()), ("LC_ALL", "C".into())])
            .stdin(Stdio::from(theirs.try_clone().unwrap())).stdout(Stdio::from(theirs.try_clone().unwrap())).stderr(Stdio::from(theirs));
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe { command.pre_exec(|| if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let mut child = command.spawn().unwrap();
        drop(command);
        let (mut ours, mut seen) = (ours, String::new());
        let end = Instant::now() + Duration::from_secs(20);
        let mut wait = |ours: &mut std::fs::File, done: &dyn Fn(&str) -> bool| {
            seen.clear();
            while !done(&seen) {
                assert!(Instant::now() < end, "{shell} did not answer: {seen:?}");
                let mut bytes = [0; 4096];
                match ours.read(&mut bytes) {
                    Ok(count) => seen.push_str(&String::from_utf8_lossy(&bytes[..count])),
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            seen.clone()
        };
        let own = registration(Path::new(shell).file_name().unwrap().to_str().unwrap());
        std::fs::write(folder.join("own-rc"), format!("{setup}\n{own}")).unwrap();
        wait(&mut ours, &|seen| seen.contains("READY>"));
        ours.write_all(b". ./own-rc; printf '%s-%s\\n' LOADED rc\n").unwrap();
        wait(&mut ours, &|seen| seen.contains("LOADED-rc"));
        ours.write_all(format!("{typed}\t").as_bytes()).unwrap();
        // The answer comes from a process: give it time before the next keys.
        std::thread::sleep(Duration::from_millis(1500));
        // Turns the line into one that only prints its words.
        ours.write_all(b"\x01printf '<%s>' \x05; printf '%s-%s\\n' ALL shown\n").unwrap();
        let shown = wait(&mut ours, &|seen| seen.contains("ALL-shown"));
        let _ = child.kill();
        // On macOS a shell only ends once nobody can read its last output.
        drop(ours);
        let end = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < end, "{shell} did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
        let last = shown.rsplit_once("ALL-shown").unwrap().0;
        last[last.rfind("<ruycast>").unwrap_or_else(|| panic!("{shown:?}"))..].replace("><", "|").replace(['<', '>'], "")
    }
    #[test]
    fn bash_itself_completes_words_and_files() {
        let folder = Files::new("bash");
        let press = |typed: &str| press_tab("/bin/bash", &["--noprofile", "--norc", "-i"], "", typed, &folder.0);
        assert_eq!(press("ruycast snip"), "ruycast|snippets");
        assert_eq!(press("ruycast search --mode win"), "ruycast|search|--mode|windows");
        assert_eq!(press("ruycast config validate owne"), "ruycast|config|validate|owned file.json");
        assert_eq!(press("ruycast config replace @ownf"), "ruycast|config|replace|@ownfolder/");
        assert_eq!(press("ruycast config validate bad"), "ruycast|config|validate|bad$(touch run)`x`;'q'.json");
        assert_eq!(press("ruycast config validate ~/ownf"), format!("ruycast|config|validate|{}/ownfolder/", folder.0.display()));
        assert_eq!(press("ruycast run own"), "ruycast|run|own", "no files where text is meant");
        assert!(!folder.0.join("run").exists());
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn zsh_itself_completes_words_and_files() {
        let folder = Files::new("zsh");
        let press = |typed: &str| press_tab("/bin/zsh", &["-f", "-i"], "autoload -U compinit\ncompinit -D -u", typed, &folder.0);
        assert_eq!(press("ruycast snip"), "ruycast|snippets");
        assert_eq!(press("ruycast search --mode win"), "ruycast|search|--mode|windows");
        assert_eq!(press("ruycast config validate owne"), "ruycast|config|validate|owned file.json");
        assert_eq!(press("ruycast config replace @owne"), "ruycast|config|replace|@owned file.json");
        assert_eq!(press("ruycast config validate bad"), "ruycast|config|validate|bad$(touch run)`x`;'q'.json");
        assert!(!folder.0.join("run").exists());
    }
}
