//! `ruycast scripts`: the script folder from the terminal. It reads the files
//! itself, so it also works while the app is not running.
use super::{arguments::Parsed, Failure};
use crate::{config_directory, home, parse, private_dir, private_storage, read, root, rpc, Result};
use rustcast_core::{
    closest, placeholder,
    placeholder_check::{check_arguments, Check},
    script_folder::{self, Entry, Listing},
    trust::{self, Caller, Trust},
    Command,
};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
};

pub fn listing() -> Result<Listing> {
    let file = config_directory()?.join("config.json");
    let config = if file.exists() { parse(&read(&file)?)? } else { Value::Null };
    let home = home()?;
    let folder = script_folder::location(config["scriptFolder"].as_str(), &file, &home);
    Ok(script_folder::scan(&folder, &home.canonicalize().unwrap_or(home), None))
}
pub fn find<'a>(listing: &'a Listing, name: &str) -> Result<&'a Entry> {
    let wanted = name.strip_prefix(script_folder::ID_PREFIX).unwrap_or(name);
    listing
        .entries
        .iter()
        .find(|entry| entry.file == wanted)
        .ok_or_else(|| format!("No script {wanted} in {}.", listing.signature.paths()[0].display()))
}
pub fn run(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    Ok(match parsed.spec.path {
        "scripts list" => list(&listing()?, &[])?,
        "scripts check" => {
            let listing = listing()?;
            let only = parsed.optional(0).map(|name| find(&listing, name)).transpose()?;
            let mut reply = list(&listing, only.map(std::slice::from_ref).unwrap_or_default())?;
            let wrong = reply["result"].as_array().into_iter().flatten().filter(|row| row["problem"].is_string()).count();
            if let Some(problem) = &listing.problem {
                reply = json!({"ok":false,"error":problem});
            } else if wrong > 0 {
                let reasons: Vec<_> = reply["result"].as_array().into_iter().flatten()
                    .filter_map(|row| Some(format!("{}: {}", row["id"].as_str()?, row["problem"].as_str()?))).collect();
                reply = json!({"ok":false,"error":reasons.join("\n"),"result":reply["result"]});
            }
            reply
        }
        "scripts approve" => {
            let listing = listing()?;
            // Also a file without a header, when a command of yours runs it.
            let name = parsed.argument(0);
            let name = name.strip_prefix(script_folder::ID_PREFIX).unwrap_or(name);
            let file = script_folder::bind(&listing.signature.paths()[0], name).map_err(|error| format!("{name}: {error}"))?;
            if parsed.option("--digest").is_some_and(|expected| expected != file.digest) {
                return Err("The script changed since it was listed. Look at it again.".into());
            }
            let warning = trust::approve(&trust_file()?, std::slice::from_ref(&file), |path, bytes| private_storage::write(path, bytes, true))?;
            json!({"ok":true,"result":{"id":format!("{}{name}", script_folder::ID_PREFIX),"digest":file.digest},"trustWarning":warning})
        }
        _ => create(parsed)?,
    })
}
/// `links` and `mcp`, `allow` and `deny`. The permission is kept on this Mac
/// for the command as it is now, not in the configuration that may be synced.
pub fn permit(parsed: &Parsed) -> Result<Value> {
    let caller = if parsed.spec.group() == "mcp" { Caller::Mcp } else { Caller::Link };
    let wanted = parsed.argument(0);
    let read_tools = caller == Caller::Mcp && wanted == trust::READ_TOOLS;
    let (id, identity) = if parsed.spec.action() != Some("allow") {
        // A permission can be older than its command, so look for that first.
        if !read_tools && !Trust::load(&trust::file(&home()?, &root()?)).knows(caller, wanted) {
            known(&commands()?, wanted)?;
        }
        (wanted.to_owned(), None)
    } else if read_tools {
        (wanted.to_owned(), Some(wanted.to_owned()))
    } else {
        let commands = commands()?;
        let command = known(&commands, wanted)?;
        if let Some(why) = trust::refused(&placeholder::nested(command, &commands)?, caller) {
            return Err(format!("{} cannot be allowed. {why}", command.id));
        }
        if command.kind == "script" && command.folder_script.is_none() {
            if let Check::Problem(problem) = check_arguments(command.arguments.iter().map(String::as_str)) {
                return Err(format!("{} cannot be allowed until it can run. {problem}", command.id));
            }
        }
        (command.id.clone(), Some(trust::identity(command, &commands)?))
    };
    let warning = trust::permit(&trust_file()?, caller, &id, identity, |path, bytes| private_storage::write(path, bytes, true))?;
    Ok(json!({"ok":true,"id":id,"trustWarning":warning}))
}
fn known<'a>(commands: &'a [Command], wanted: &str) -> Result<&'a Command> {
    commands.iter().find(|command| command.id.to_lowercase() == wanted.to_lowercase()).ok_or_else(|| {
        let hint = closest(wanted, commands.iter().map(|command| command.id.as_str())).map_or_else(String::new, |id| format!(" Did you mean {id}?"));
        format!("Unknown command: {wanted}.{hint} Give the ID that ruycast commands --all shows.")
    })
}
/// Where this profile keeps its permissions, in a folder only you can open.
fn trust_file() -> Result<PathBuf> {
    let file = trust::file(&home()?, &root()?);
    private_dir(file.parent().ok_or("Missing folder for permissions.")?)?;
    Ok(file)
}
/// Every command the app knows, or the configured ones when it is not running.
fn commands() -> Result<Vec<Command>> {
    if let Ok(mut reply) = rpc(json!({"op":"commands","all":true})) {
        return serde_json::from_value(reply["result"].take()).map_err(|error| error.to_string());
    }
    let mut config = rustcast_core::validate(&parse(&read(&config_directory()?.join("config.json"))?)?)?;
    let home = home()?;
    script_folder::merge(&mut config, &mut listing()?, &home.canonicalize().unwrap_or(home));
    Ok(config.commands)
}
fn list(listing: &Listing, only: &[Entry]) -> Result<Value> {
    let trust = Trust::load(&trust::file(&home()?, &root()?));
    let rows: Vec<_> = if only.is_empty() { &listing.entries } else { only }
        .iter()
        .map(|entry| match &entry.command {
            Ok(command) => {
                let file = &command.bound_files[0];
                json!({"id":command.id,"title":command.title,"approved":trust.approved(file),"digest":file.digest,"path":entry.path})
            }
            Err(problem) => json!({"id":format!("{}{}", script_folder::ID_PREFIX, entry.file),"approved":false,"problem":problem,"path":entry.path}),
        })
        .collect();
    Ok(json!({"ok":true,"result":rows,"folderWarning":listing.problem}))
}
fn create(parsed: &Parsed) -> Result<Value> {
    let name = parsed.argument(0);
    let interpreter = parsed.option("--interpreter").unwrap_or("sh");
    let text = script_folder::template(name, interpreter)?;
    let stem: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    let stem = stem.trim_matches('-');
    if stem.is_empty() {
        return Err("Use letters or digits in the name.".into());
    }
    let ending = match interpreter.rsplit('/').next().unwrap_or_default() {
        "sh" | "bash" | "zsh" => ".sh",
        "python3" | "python" => ".py",
        "ruby" => ".rb",
        "node" | "deno" | "bun" => ".js",
        _ => "",
    };
    let folder = listing()?.signature.paths()[0].clone();
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let file = format!("{stem}{ending}");
    let path = folder.join(&file);
    let mut script = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    script.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
    Ok(json!({"ok":true,"result":{"id":format!("{}{file}", script_folder::ID_PREFIX),"path":path}}))
}
