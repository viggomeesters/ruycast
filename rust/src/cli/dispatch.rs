//! Sends each parsed command to the app, or handles it here.
use super::{
    arguments::{self, wrong, Parsed, Request},
    clipboard_import::clipboard_import_request,
    completion, config, help, host, library, mcp, scripts, Failure, Reply,
};
use crate::{config_directory, config_override, parse, private_dir, private_storage, read, relocate_config, root, rpc, Result};
use rustcast_core::{default_config, product_version, validate};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::PathBuf};

pub fn execute(request: &Request) -> std::result::Result<Reply, Failure> {
    match request {
        Request::Help(topic) => {
            let mut value = help::envelope(*topic);
            if topic.is_none() {
                value["profile"] = json!(root()?);
            }
            Ok(Reply::Envelope(value))
        }
        Request::Run(parsed) if parsed.spec.path == "completion" => Ok(Reply::Script(completion::registration(parsed.argument(0)))),
        Request::Run(parsed) => run(parsed).map(Reply::Envelope),
    }
}
fn run(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    let op = |name: &str| Ok(rpc(json!({"op":name}))?);
    match parsed.spec.path {
        "version" => Ok(json!({"ok":true,"result":{"name":"Ruycast","version":product_version::CURRENT,"implementation":"rust","component":"cli"}})),
        "start" => Ok(host::start_host(parsed.has("--headless"))?),
        "restart" => Ok(host::restart_host(parsed.has("--headless"))?),
        "config path" => Ok(json!({"ok":true,"result":config_file()?})),
        "config directory" => match parsed.optional(0) {
            Some(path) => Ok(relocate_config(path)?),
            None => Ok(json!({"ok":true,"result":config_directory()?})),
        },
        "config get" => {
            let data = read(&config_file()?)?;
            Ok(json!({"ok":true,"result":parse(&data)?,"sha256":format!("{:x}",Sha256::digest(&data))}))
        }
        "config init" => Ok(create_config()?),
        "config validate" => {
            let path = parsed.optional(0).map(PathBuf::from).map_or_else(config_file, Ok)?;
            Ok(json!({"ok":true,"commands":validate(&parse(&read(&path)?)?)?.commands.len()}))
        }
        "config reload" => op("reload"),
        path if path.starts_with("config ") => config::edit(parsed),
        "mcp allow" | "mcp deny" | "links allow" | "links deny" => Ok(scripts::permit(parsed)?),
        path if path.starts_with("scripts ") => scripts::run(parsed),
        "snippets add" | "snippets remove" | "quicklinks add" | "quicklinks remove" => config::edit(parsed),
        path @ ("snippets show" | "quicklinks show") => Ok(library::show(path, &parse(&read(&config_file()?)?)?, parsed.argument(0))?),
        path @ ("snippets list" | "quicklinks list") => {
            Ok(rpc(library::list_request(path.split(' ').next().unwrap_or(path), &parsed.query()))?)
        }
        "run" => Ok(rpc(run_request(parsed)?)?),
        "window" => Ok(rpc(json!({"op":"execute","id":format!("window.{}",parsed.argument(0))}))?),
        "welcome" => Ok(rpc(json!({"op":"show","mode":"welcome"}))?),
        "show" => Ok(rpc(json!({"op":"show","mode":parsed.optional(0).unwrap_or("commands")}))?),
        "search" => search(parsed),
        "commands" => Ok(rpc(if parsed.has("--all") { json!({"op":"commands","all":true}) } else { json!({"op":"commands"}) })?),
        "utilities import" => Ok(rpc(utilities_request(parsed.argument(0))?)?),
        path @ ("clipboard list" | "clipboard export") => Ok(rpc(json!({"op":path.replace(' ', "."),"query":parsed.query()}))?),
        "clipboard import" => Ok(rpc(clipboard_import_request(parsed.argument(0))?)?),
        path @ ("clipboard copy" | "clipboard paste" | "clipboard delete") => {
            Ok(rpc(json!({"op":path.replace(' ', "."),"id":parsed.argument(0)}))?)
        }
        "clipboard clear" => Ok(rpc(json!({"op":"clipboard.clear","pinned":parsed.has("--pinned"),"withDamagedCopies":parsed.has("--with-damaged-copies")}))?),
        path @ ("clipboard restore" | "services restart" | "recovery dismiss") => op(&path.replace(' ', ".")),
        path @ ("clipboard pause" | "clipboard resume") => Ok(rpc(json!({"op":"clipboard.pause","paused":path.ends_with("pause")}))?),
        "logs" => Ok(rpc(logs_request(parsed)?)?),
        "logs path" => op("logs.path"),
        "logs summary" => {
            let days = parsed.option("--since").map_or(Ok(7), since_days).map_err(|error| wrong(parsed.spec, &error))?;
            Ok(rpc(json!({"op":"logs.summary","sinceDays":days}))?)
        }
        "logs retention" => match parsed.optional(0) {
            None => op("logs.retention"),
            Some(days) => Ok(rpc(json!({"op":"logs.retention","failureDays":number(parsed, days, 30, 90)?}))?),
        },
        "logs clear" => Ok(rpc(json!({"op":"logs.clear","confirmed":true}))?),
        "performance" | "performance summary" => op("performance"),
        "performance check" => op("performance.check"),
        "performance reset" => op("performance.reset"),
        "favorites list" => Ok(library::favorites(&parse(&read(&config_file()?)?)?)),
        path if path.starts_with("favorites ") => config::edit(parsed),
        "arguments list" => op("arguments"),
        "arguments clear" => Ok(rpc(json!({"op":"arguments.clear","id":parsed.optional(0)}))?),
        "search-ranking" | "search-ranking summary" => op("search-ranking"),
        "search-ranking reset" => Ok(rpc(json!({"op":"search-ranking.reset","confirmed":true}))?),
        "analytics" | "analytics summary" => op("analytics"),
        "analytics export" => op("analytics.export"),
        path @ ("analytics pause" | "analytics resume") => Ok(rpc(json!({"op":"analytics.settings","enabled":path.ends_with("resume")}))?),
        "analytics retention" => Ok(rpc(json!({"op":"analytics.settings","retentionDays":number(parsed, parsed.argument(0), 1, 90)?}))?),
        "analytics reset" => Ok(rpc(json!({"op":"analytics.reset","confirmed":true}))?),
        "processes" => Ok(rpc(json!({"op":"processes","query":parsed.query()}))?),
        name @ ("status" | "monitor" | "usage" | "reload" | "quit") => op(name),
        path => Err(format!("{path} is not available.").into()),
    }
}
fn config_file() -> Result<PathBuf> {
    Ok(config_directory()?.join("config.json"))
}
fn create_config() -> Result<Value> {
    let path = config_file()?;
    private_dir(&root()?)?;
    if !path.exists() {
        let new = rustcast_core::first_run::unused(&root()?, &path);
        if root()?.join("config-location.json").exists() && config_override()?.is_none_or(|v| v.is_empty()) {
            return Err("Selected configuration is unavailable. Restore the folder or fix config-location.json.".into());
        }
        if new {
            // Before the configuration, which would make the profile look used.
            private_storage::write(&root()?.join(rustcast_core::first_run::MARKER), rustcast_core::first_run::START.as_bytes(), true)?;
        }
        private_storage::write(&path, serde_json::to_string_pretty(&default_config()).unwrap().as_bytes(), false)?;
    }
    Ok(json!({"ok":true,"path":path}))
}
fn number(parsed: &Parsed, text: &str, low: i64, high: i64) -> std::result::Result<i64, Failure> {
    text.parse().ok().filter(|n| (low..=high).contains(n)).ok_or_else(|| wrong(parsed.spec, &format!("Expected a number from {low} to {high}, not {text}.")))
}
fn run_request(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    // A JSON object fills named fields; anything else is the text itself.
    let values = parsed.option("--input").map_or_else(|| json!({}), |input| {
        parse(input.as_bytes()).ok().filter(Value::is_object).unwrap_or_else(|| json!({"input":input}))
    });
    let mut request = json!({"op":"execute","id":parsed.argument(0),"confirmed":parsed.has("--confirm"),"dryRun":parsed.has("--dry-run"),"values":values});
    if parsed.has("--secrets") {
        let known = rpc(json!({"op":"arguments.asked","id":parsed.argument(0)}))?;
        if known["ok"] != true {
            return Err(known["error"].as_str().unwrap_or("Ruycast did not answer.").to_owned().into());
        }
        let names: Vec<_> = known["result"].as_array().into_iter().flatten().filter(|input| input["secret"] == true).filter_map(|input| input["name"].as_str()).collect();
        if names.is_empty() {
            return Err(wrong(parsed.spec, "This command has no password argument."));
        }
        request["secrets"] = super::secrets::read(&names)?;
    }
    if parsed.has("--force-quit") {
        if !parsed.has("--confirm") {
            return Err(wrong(parsed.spec, "--force-quit needs --confirm: unsaved changes are lost."));
        }
        request["forceQuit"] = json!(true);
    }
    if let Some(app) = parsed.option("--app") {
        request["applicationID"] = json!(app);
    }
    if let Some(foreground) = parsed.option("--foreground") {
        let foreground = parse(foreground.as_bytes())?;
        let valid = foreground.as_object().is_some_and(|fields| fields.len() == 4 && fields.keys().all(|k| ["pid", "uid", "seconds", "micros"].contains(&k.as_str())))
            && foreground["pid"].as_i64().is_some_and(|pid| (2..=i32::MAX as i64).contains(&pid))
            && foreground["uid"].as_u64().is_some_and(|uid| uid <= u32::MAX as u64)
            && foreground["seconds"].as_u64().is_some()
            && foreground["micros"].as_u64().is_some_and(|n| n < 1_000_000);
        if !valid {
            return Err("Expected original foreground {pid,uid,seconds,micros} from menu search.".into());
        }
        request["foreground"] = foreground;
    }
    Ok(request)
}
fn search(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    let limit = parsed.option("--limit").map(|limit| number(parsed, limit, 0, i64::from(u32::MAX))).transpose()?;
    let (query, mode) = (parsed.query(), parsed.option("--mode").unwrap_or("commands"));
    let mut request = if mode == "clipboard" {
        // Clipboard history has its own owned search.
        json!({"op":"clipboard.list","query":query})
    } else {
        json!({"op":"search","query":query,"mode":mode})
    };
    if let Some(limit) = limit {
        request["limit"] = json!(limit);
    }
    let mut reply = rpc(request)?;
    // Sources outside the command catalogue answer with their own full page.
    if let (Some(limit @ 1..), Some(rows)) = (limit, reply["result"].as_array_mut()) {
        rows.truncate(limit as usize);
    }
    Ok(reply)
}
fn utilities_request(source: &str) -> Result<Value> {
    const LIMIT: u64 = 1_048_576;
    let profile = if let Some(path) = source.strip_prefix('@') {
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).map_err(|e| e.to_string())?;
        let info = file.metadata().map_err(|e| e.to_string())?;
        if !info.is_file() || info.len() > LIMIT {
            return Err("Utilities import must be a regular JSON file no larger than 1 MiB.".into());
        }
        let mut bytes = vec![];
        file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Utilities import exceeds 1 MiB.".into());
        }
        parse(&bytes)?
    } else {
        parse(source.as_bytes())?
    };
    if !profile.is_object() {
        return Err("Expected a Utilities profile object.".into());
    }
    let request = json!({"op":"utilities.import","profile":profile});
    if request.to_string().len() as u64 + 1 > LIMIT {
        return Err("Utilities import exceeds the 1 MiB local request limit.".into());
    }
    Ok(request)
}
fn logs_request(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    let mut request = json!({"op":"logs"});
    if let Some(id) = parsed.option("--command") {
        request["commandID"] = json!(id);
    }
    if parsed.has("--errors") {
        request["errorsOnly"] = json!(true);
    }
    if let Some(limit) = parsed.option("--limit") {
        request["limit"] = json!(number(parsed, limit, 1, 500)?);
    }
    Ok(request)
}
/// Runs one command line and returns its exit code.
pub fn main(args: &[String]) -> i32 {
    use std::io::{IsTerminal, Write};
    if args.first().is_some_and(|word| word == completion::COMMAND) {
        let _ = write!(std::io::stdout(), "{}", completion::complete(&args[1..], |name| std::env::var(name).ok()));
        return 0;
    }
    let request = arguments::parse(args);
    if matches!(&request, Ok(Request::Run(parsed)) if parsed.spec.path == "mcp") {
        // Standard output belongs to the protocol from here on.
        mcp::serve(std::io::stdin().lock(), std::io::stdout(), &crate::RunningApp);
        return 0;
    }
    let json = !std::io::stdout().is_terminal() || asks_json(args);
    let reply = request.and_then(|request| Ok((execute(&request)?, request)));
    let style = super::render::Style::terminal();
    let (text, code) = match reply {
        Ok((Reply::Script(script), _)) if !asks_json(args) => (super::render::Text { out: script, err: String::new() }, 0),
        Ok((Reply::Script(script), _)) => (line(&json!({"ok":true,"result":script})), 0),
        Ok((Reply::Envelope(value), request)) => {
            let code = exit_code(&value);
            let text = match &request {
                _ if json => line(&value),
                Request::Help(topic) => super::render::Text { out: help::text(*topic, &style), err: String::new() },
                Request::Run(parsed) => super::render::reply(parsed.spec.view, &value, &style),
            };
            (text, code)
        }
        Err(failure) => {
            let value = json!({"ok":false,"error":failure.message});
            let text = if json { line(&value) } else { super::render::reply(super::table::View::Run, &value, &style) };
            (text, failure.code)
        }
    };
    let written = {
        let mut out = std::io::stdout().lock();
        out.write_all(text.out.as_bytes()).and_then(|()| out.flush())
    };
    let _ = std::io::stderr().write_all(text.err.as_bytes());
    match written {
        // A reader that stops early, such as head, is not a failure.
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            let _ = writeln!(std::io::stderr(), "ruycast: Cannot write the output: {error}");
            super::EXIT_FAILURE
        }
        _ => code,
    }
}
/// A check that ran and found something over budget also fails, for scripts.
fn exit_code(reply: &Value) -> i32 {
    if reply["ok"] == true && reply["withinBudget"] != false { 0 } else { super::EXIT_FAILURE }
}
fn line(value: &Value) -> super::render::Text {
    super::render::Text { out: format!("{value}\n"), err: String::new() }
}
/// Whether `--json` is there as an option, also when the rest is wrong.
fn asks_json(args: &[String]) -> bool {
    args.iter().take_while(|word| *word != "--").any(|word| word == "--json")
}
/// "7d", "7" or "2w" as a number of days within 1–90.
fn since_days(period: &str) -> Result<i64> {
    let (number, unit) = match period.strip_suffix('d') {
        Some(n) => (n, 1),
        None => match period.strip_suffix('w') {
            Some(n) => (n, 7),
            None => (period, 1),
        },
    };
    number
        .parse::<i64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .filter(|n| (1..=90).contains(n))
        .ok_or_else(|| "Use a period of 1d–90d, such as 7d or 2w.".into())
}
#[test]
fn log_summary_periods_are_days_or_weeks_within_ninety_days() {
    assert_eq!(since_days("7d").unwrap(), 7);
    assert_eq!(since_days("30").unwrap(), 30);
    assert_eq!(since_days("2w").unwrap(), 14);
    for bad in ["0d", "91d", "13w", "d", "-1d", "7h", "9223372036854775807w"] {
        assert!(since_days(bad).is_err(), "{bad}");
    }
}
#[test]
fn a_reply_over_budget_fails_without_being_an_error() {
    assert_eq!(exit_code(&json!({"ok":true,"result":[]})), 0);
    assert_eq!(exit_code(&json!({"ok":true,"withinBudget":true})), 0);
    assert_eq!(exit_code(&json!({"ok":true,"withinBudget":false})), 1);
    assert_eq!(exit_code(&json!({"ok":false,"error":"Not running."})), 1);
}
