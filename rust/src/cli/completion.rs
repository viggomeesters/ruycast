//! Completion scripts generated from the command table. They are static: no
//! script asks the running app for names, so completing never leaks or blocks.
use super::{
    arguments::signature,
    table::{self, Spec, Values, COMMANDS},
};

pub fn script(shell: &str) -> String {
    match shell {
        "zsh" => zsh(),
        "fish" => fish(),
        _ => bash(),
    }
}
/// `(name, help)` offered after a complete command path.
fn offers(spec: &Spec) -> Vec<(String, &'static str)> {
    let mut offers = Vec::new();
    if let Some(argument) = spec.arguments.first() {
        offers.extend(argument.values.listed().iter().map(|value| ((*value).to_owned(), "")));
        if matches!(argument.values, Values::Command) {
            offers.extend(table::top_level().into_iter().map(|(name, help)| (name.to_owned(), help)));
        }
    }
    offers.extend(spec.options.iter().map(|option| (option.name.to_owned(), option.help)));
    offers.push(("--json".into(), "Print JSON"));
    offers.push(("--help".into(), "Explain this command"));
    offers
}
/// What follows a bare group name: its actions, and its own options if any.
fn after_group(group: &str) -> Vec<(String, &'static str)> {
    let actions = table::actions(group).filter_map(|spec| Some((spec.action()?.to_owned(), spec.help)));
    let own = table::find(group).map(offers).unwrap_or_else(|| vec![("--help".into(), "Explain this command")]);
    actions.chain(own).collect()
}
/// Options that take a value, as `path option` with the kind of that value.
fn valued() -> impl Iterator<Item = (String, Values)> {
    COMMANDS.iter().flat_map(|spec| {
        spec.options.iter().filter(|option| option.value.is_some()).map(|option| (format!("{} {}", spec.path, option.name), option.values))
    })
}
/// Commands whose argument is a file, as case patterns; `at` picks the @FILE form.
fn file_arguments(at: bool) -> String {
    COMMANDS.iter().filter(|spec| spec.arguments.first().is_some_and(|argument| {
        if at { matches!(argument.values, Values::AtFile) } else { matches!(argument.values, Values::File) }
    })).map(|spec| quote(spec.path)).collect::<Vec<_>>().join("|")
}
fn groups_with_actions() -> impl Iterator<Item = &'static str> {
    table::top_level().into_iter().map(|(name, _)| name).filter(|name| table::actions(name).next().is_some())
}
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
fn names(offers: &[(String, &'static str)]) -> String {
    offers.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(" ")
}
/// Case patterns for every two-word command, shared by zsh and bash.
fn paths() -> String {
    COMMANDS.iter().filter(|spec| spec.action().is_some()).map(|spec| quote(spec.path)).collect::<Vec<_>>().join("|")
}
/// Runs in the bash 3.2 that macOS ships, which has no `compopt`.
const BASH_FILES: &str = r#"_ruycast_files() {
  local file cur="${1//\\/}" prefix="$2" IFS=$'\n'
  for file in $(compgen -f -- "$cur"); do
    [ -d "${file/#\~/$HOME}" ] && file="$file/"
    file="$(printf %q "$file")"
    COMPREPLY+=( "$prefix${file/#\\~/~}" )
  done
  case "${COMPREPLY[0]}" in
    */) [ "${#COMPREPLY[@]}" -eq 1 ] && compopt -o nospace 2>/dev/null ;;
  esac
}
"#;
fn bash() -> String {
    let mut out = format!("# bash completion for ruycast. Load it with: eval \"$(ruycast completion bash)\"\n{BASH_FILES}_ruycast() {{\n");
    out += "  local cur=\"${COMP_WORDS[COMP_CWORD]}\" prev=\"${COMP_WORDS[COMP_CWORD-1]}\" path=\"\" second=\"\" words=\"\" before=0 i\n  COMPREPLY=()\n";
    out += "  for (( i = 1; i < COMP_CWORD; i++ )); do\n    [ \"${COMP_WORDS[i]}\" = --json ] && continue\n    before=$((before + 1))\n    case $before in\n      1) path=\"${COMP_WORDS[i]}\" ;;\n      2) second=\"${COMP_WORDS[i]}\" ;;\n    esac\n  done\n";
    out += &format!("  if [ $before -eq 0 ]; then\n    COMPREPLY=( $(compgen -W {} -- \"$cur\") )\n    return\n  fi\n",
        quote(&table::top_level().iter().map(|(name, _)| *name).chain(["--help", "--version", "--json"]).collect::<Vec<_>>().join(" ")));
    out += &format!("  case \"$path $second\" in\n    {}) path=\"$path $second\" ;;\n  esac\n", paths());
    out += "  case \"$path $prev\" in\n";
    for (option, values) in valued() {
        let then = match values {
            Values::File => "_ruycast_files \"$cur\"; return".into(),
            _ if values.listed().is_empty() => "return".into(),
            _ => format!("COMPREPLY=( $(compgen -W {} -- \"$cur\") ); return", quote(&values.listed().join(" "))),
        };
        out += &format!("    {}) {then} ;;\n", quote(&option));
    }
    out += "  esac\n  case \"$cur\" in\n    -*) ;;\n    *)\n      case \"$path\" in\n";
    out += &format!("        {}) _ruycast_files \"$cur\"; return ;;\n", file_arguments(false));
    // Where @ breaks words, readline replaces only what follows it; bash 4 and
    // later then also pass the @ as a word of its own.
    out += &format!("        {})\n{}", file_arguments(true), r#"          [ "$prev" = @ ] && { _ruycast_files "$cur"; return; }
          case "$cur" in
            @*)
              case "$COMP_WORDBREAKS" in
                *@*) _ruycast_files "${cur#@}" ;;
                *) _ruycast_files "${cur#@}" @ ;;
              esac
              return ;;
          esac ;;
      esac ;;
  esac
"#);
    out += "  if [ $before -eq 1 ]; then\n    case \"$path\" in\n";
    for group in groups_with_actions() {
        out += &format!("      {}) words={} ;;\n", quote(group), quote(&names(&after_group(group))));
    }
    out += "    esac\n  fi\n  [ -n \"$words\" ] || case \"$path\" in\n";
    for spec in COMMANDS {
        out += &format!("    {}) words={} ;;\n", quote(spec.path), quote(&names(&offers(spec))));
    }
    out + "  esac\n  COMPREPLY=( $(compgen -W \"$words\" -- \"$cur\") )\n}\ncomplete -F _ruycast ruycast\n"
}
fn zsh() -> String {
    let items = |offers: &[(String, &'static str)]| {
        offers.iter().map(|(name, help)| quote(&if help.is_empty() { name.clone() } else { format!("{name}:{help}") })).collect::<Vec<_>>().join(" ")
    };
    let mut out = String::from("#compdef ruycast\n# zsh completion for ruycast. Load it with: source <(ruycast completion zsh)\n_ruycast() {\n");
    // `path` is tied to PATH in zsh and must not be shadowed.
    out += "  local -a offers before\n  before=(${words[2,CURRENT-1]:#--json})\n  local target=\"${before[1]}\" previous=\"${words[CURRENT-1]}\"\n";
    let top = table::top_level().into_iter().map(|(name, help)| (name.to_owned(), help)).collect::<Vec<_>>();
    out += &format!("  if (( ${{#before}} == 0 )); then\n    offers=({})\n    _describe -t commands 'ruycast command' offers\n    return\n  fi\n", items(&top));
    out += &format!("  case \"$target ${{before[2]}}\" in\n    {}) target=\"$target ${{before[2]}}\" ;;\n  esac\n", paths());
    out += "  case \"$target $previous\" in\n";
    for (option, values) in valued() {
        let then = match values {
            Values::File => "_files; return".into(),
            _ if values.listed().is_empty() => "return 1".into(),
            _ => format!("offers=({}); _describe value offers; return", items(&values.listed().iter().map(|v| ((*v).to_owned(), "")).collect::<Vec<_>>())),
        };
        out += &format!("    {}) {then} ;;\n", quote(&option));
    }
    out += "  esac\n  if [[ \"$PREFIX\" != -* ]]; then\n    case \"$target\" in\n";
    out += &format!("      {}) _files; return ;;\n", file_arguments(false));
    out += &format!("      {}) compset -P '@' && {{ _files; return }} ;;\n    esac\n  fi\n", file_arguments(true));
    out += "  if (( ${#before} == 1 )); then\n    case \"$target\" in\n";
    for group in groups_with_actions() {
        out += &format!("      {}) offers=({}); _describe action offers; return ;;\n", quote(group), items(&after_group(group)));
    }
    out += "    esac\n  fi\n  case \"$target\" in\n";
    for spec in COMMANDS {
        out += &format!("    {}) offers=({}) ;;\n", quote(spec.path), items(&offers(spec)));
    }
    out + "  esac\n  _describe argument offers\n}\nif [[ \"${funcstack[1]}\" == _ruycast ]]; then\n  _ruycast \"$@\"\nelse\n  compdef _ruycast ruycast\nfi\n"
}
fn fish() -> String {
    let quote = |text: &str| format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"));
    let mut out = String::from("# fish completion for ruycast. Save it as ~/.config/fish/completions/ruycast.fish\n");
    // True when the words so far start with the given path; `exact` when nothing follows it.
    out += "function __ruycast_at\n  set -l words (commandline -opc)\n  set -e words[1]\n  set words (string match -v -- --json $words)\n  set -l exact $argv[1]\n  set -e argv[1]\n  set -l count (count $argv)\n";
    out += "  test (count $words) -ge $count; or return 1\n  if test $exact = exact\n    test (count $words) -eq $count; or return 1\n  end\n";
    out += "  test $count -eq 0; or test \"$words[1..$count]\" = \"$argv\"\nend\n";
    out += "function __ruycast_at_files\n  set -l token (commandline -ct)\n  string match -q -- '@*' $token; or return\n  for file in (__fish_complete_path (string sub -s 2 -- $token))\n    echo -- \"@$file\"\n  end\nend\n";
    // Files are offered only where a value is one.
    out += "complete -c ruycast -f\n";
    let line = |at: &str, rest: String| format!("complete -c ruycast -n {} {rest}\n", quote(&format!("__ruycast_at {at}")));
    out += "complete -c ruycast -l json -d 'Print JSON'\ncomplete -c ruycast -l help -s h -d 'Explain a command'\n";
    for (name, help) in table::top_level() {
        out += &line("exact", format!("-f -a {name} -d {}", quote(help)));
    }
    for spec in COMMANDS {
        if let Some(action) = spec.action() {
            out += &line(&format!("exact {}", spec.group()), format!("-f -a {action} -d {}", quote(spec.help)));
        }
        for option in spec.options {
            let form = signature(option.name.trim_start_matches('-'), None);
            let value = match (option.value, option.values) {
                (None, _) => String::new(),
                (Some(_), Values::File) => " -r -F".into(),
                (Some(_), values) if values.listed().is_empty() => " -x".into(),
                (Some(_), values) => format!(" -x -a {}", quote(&values.listed().join(" "))),
            };
            out += &line(&format!("within {}", spec.path), format!("-l {form}{value} -d {}", quote(option.help)));
        }
        if let Some(argument) = spec.arguments.first() {
            match argument.values {
                Values::File => out += &line(&format!("exact {}", spec.path), "-F".into()),
                Values::AtFile => out += &line(&format!("exact {}", spec.path), "-f -a '(__ruycast_at_files)'".into()),
                _ => (),
            }
            let mut values = argument.values.listed().to_vec();
            if matches!(argument.values, Values::Command) {
                values.extend(table::top_level().into_iter().map(|(name, _)| name));
            }
            if !values.is_empty() {
                out += &line(&format!("exact {}", spec.path), format!("-f -a {}", quote(&values.join(" "))));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn every_script_offers_every_command_and_option() {
        for shell in ["zsh", "bash", "fish"] {
            let script = script(shell);
            for spec in COMMANDS {
                assert!(spec.path.split(' ').all(|word| script.contains(word)), "{shell}: {}", spec.path);
                for option in spec.options {
                    assert!(script.contains(option.name.trim_start_matches('-')), "{shell}: {}", option.name);
                }
            }
        }
    }
    #[test]
    fn bash_completes_commands_actions_options_and_values() {
        let folder = Files::new("bash");
        let complete = |line: &[&str]| {
            let words = line.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ");
            // The documented way to load it; macOS runs this in bash 3.2.
            let program = format!("eval {}\ncomplete -p ruycast >/dev/null || exit\nCOMP_WORDS=({words}); COMP_CWORD={}; _ruycast; [ ${{#COMPREPLY[@]}} -eq 0 ] || printf '%s\\n' \"${{COMPREPLY[@]}}\"", quote(&bash()), line.len() - 1);
            let output = Command::new("/bin/bash").args(["--noprofile", "--norc", "-c", &program]).current_dir(&folder.0).output().unwrap();
            assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().lines().map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(complete(&["ruycast", "snip"]), ["snippets"]);
        assert_eq!(complete(&["ruycast", "snippets", "a"]), ["add"]);
        assert_eq!(complete(&["ruycast", "snippets", "add", "--k"]), ["--keyword"]);
        assert_eq!(complete(&["ruycast", "snippets", "add", "--output", "t"]), ["teams"]);
        assert_eq!(complete(&["ruycast", "window", "max"]), ["maximize"]);
        assert_eq!(complete(&["ruycast", "logs", "s"]), ["summary"]);
        assert_eq!(complete(&["ruycast", "logs", "--e"]), ["--errors"]);
        assert_eq!(complete(&["ruycast", "logs", "--errors", "--l"]), ["--limit"]);
        assert_eq!(complete(&["ruycast", "search", "--mode", "win"]), ["windows"]);
        assert_eq!(complete(&["ruycast", "help", "quick"]), ["quicklinks"]);
        assert_eq!(complete(&["ruycast", "--json", "snip"]), ["snippets"]);
        assert_eq!(complete(&["ruycast", "--json", "snippets", "a"]), ["add"]);
        assert_eq!(complete(&["ruycast", "snippets", "--json", "add", "--k"]), ["--keyword"]);
        // Files only where the value is one.
        assert_eq!(complete(&["ruycast", "config", "validate", "own"]), [r"owned\ file.json", "ownfolder/"]);
        assert_eq!(complete(&["ruycast", "quicklinks", "add", "--path", "ownf"]), ["ownfolder/"]);
        for free in [&["ruycast", "snippets", "add", "--name", "own"][..], &["ruycast", "search", "own"], &["ruycast", "run", "own"], &["ruycast", "config", "add", "own"]] {
            assert!(complete(free).is_empty(), "{free:?}");
        }
        // Without @ as a word break the whole word is replaced; with it, bash 4
        // passes "@" apart and only the rest is.
        assert_eq!(complete(&["ruycast", "config", "replace", "@", "ownf"]), ["ownfolder/"]);
        assert!(["@ownfolder/", "ownfolder/"].contains(&complete(&["ruycast", "config", "replace", "@ownf"])[0].as_str()));
    }
    /// Completion helpers replaced by recorders, so the choice itself is tested.
    #[cfg(target_os = "macos")]
    #[test]
    fn zsh_offers_actions_after_json_and_files_only_for_file_values() {
        let complete = |line: &[&str]| {
            let words = line.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ");
            let program = format!("compdef() {{ }}\n_files() {{ print FILES }}\n_describe() {{ print -l -- ${{offers%%:*}} }}\ncompset() {{ [[ $PREFIX == @* ]] }}\n{}\nwords=({words}); CURRENT={}; PREFIX=\"$words[CURRENT]\"; _ruycast; true", zsh(), line.len());
            let output = Command::new("/bin/zsh").args(["-fc", &program]).output().unwrap();
            assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().lines().map(str::to_owned).collect::<Vec<_>>()
        };
        assert!(complete(&["ruycast", "--json", "sni"]).contains(&"snippets".into()));
        assert!(complete(&["ruycast", "--json", "snippets", ""]).contains(&"add".into()));
        assert!(complete(&["ruycast", "snippets", "add", "--"]).contains(&"--keyword".into()));
        assert_eq!(complete(&["ruycast", "snippets", "add", "--output", ""]), ["plain", "teams", "html"]);
        for file in [&["ruycast", "config", "validate", ""][..], &["ruycast", "quicklinks", "add", "--path", ""], &["ruycast", "config", "replace", "@a"]] {
            assert_eq!(complete(file), ["FILES"], "{file:?}");
        }
        for free in [&["ruycast", "snippets", "add", "--name", ""][..], &["ruycast", "run", ""], &["ruycast", "config", "add", ""]] {
            assert!(!complete(free).contains(&"FILES".into()), "{free:?}");
        }
    }
    struct Files(std::path::PathBuf);
    impl Files {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("ruycast-complete-{name}-{}", std::process::id()));
            std::fs::create_dir_all(folder.join("ownfolder")).unwrap();
            std::fs::write(folder.join("owned file.json"), "{}").unwrap();
            Self(folder)
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
