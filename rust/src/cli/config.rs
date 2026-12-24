//! Guarded changes to config.json: one lock, one hash check, one rollback.
use super::{
    arguments::{wrong, Parsed},
    library, Failure,
};
use crate::{absolute_directory, atomically, config_directory, parse, private_dir, read, root, rpc, Result};
use rustcast_core::validate;
#[cfg(test)]
use rustcast_core::default_config;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

fn import_commands(config: &mut Value, source: &Value, without_hotkeys: bool) -> Result<Value> {
    validate(config)?;
    let source_commands = source["commands"].as_array().ok_or("Source commands must be an array.")?;
    let mut imported = 0;
    let mut duplicates = 0;
    let mut omitted_hotkeys = 0;
    let mut restored_hotkeys = 0;
    let mut conflicts = Vec::new();
    let mut unavailable_scripts = Vec::new();
    for command in source_commands {
        let kind = command["kind"].as_str().unwrap_or_default();
        if !matches!(kind, "url" | "path" | "script") {
            continue;
        }
        let mut candidate = command.clone();
        let omitted = without_hotkeys
            && candidate.as_object_mut().and_then(|fields| fields.remove("hotkey")).is_some_and(|key| {
                if key.is_null() { return false; }
                candidate["importedHotkey"] = key;
                true
            });
        if omitted && candidate["importedHotkey"].as_str().is_none_or(|key| rustcast_core::shortcut(key).is_err()) {
            conflicts.push(json!({"id":command["id"],"reason":"Invalid source hotkey."}));
            continue;
        }
        let existing = config["commands"].as_array_mut().ok_or("Commands must be an array.")?;
        if existing.contains(&candidate) {
            duplicates += 1;
            continue;
        }
        if omitted {
            let mut previous = candidate.clone();
            previous.as_object_mut().expect("imported command object").remove("importedHotkey");
            if let Some(entry) = existing.iter_mut().find(|entry| **entry == previous) {
                *entry = candidate;
                restored_hotkeys += 1;
                continue;
            }
        }
        existing.push(candidate);
        if let Err(reason) = validate(config) {
            config["commands"].as_array_mut().expect("validated command array").pop();
            conflicts.push(json!({"id":command["id"],"reason":reason}));
            continue;
        }
        imported += 1;
        omitted_hotkeys += usize::from(omitted);
        if kind == "script" {
            let target = command["target"].as_str().expect("validated script target");
            if !absolute_directory(target).is_ok_and(|path| path.is_file()) {
                unavailable_scripts.push(command["id"].clone());
            }
        }
    }
    Ok(json!({"imported":imported,"duplicates":duplicates,"conflicts":conflicts,
        "omittedHotkeys":omitted_hotkeys,"restoredHotkeys":restored_hotkeys,"unavailableScripts":unavailable_scripts}))
}

#[test]
fn imports_quicklinks_and_scripts_without_overwriting_existing_commands() {
    let mut config = default_config();
    let source = json!({"commands":[
        {"id":"fixture.link","title":"Link","kind":"url","target":"https://example.invalid"},
        {"id":"fixture.script","title":"Script","kind":"script","target":"/usr/bin/true",
            "arguments":["fixture"],"aliases":["fixture-test"],"hotkey":"alt+shift+f8","enabled":false},
        {"id":"fixture.link","title":"Collision","kind":"path","target":"/"},
        {"id":"fixture.app","title":"App","kind":"app","target":"example.app"}
    ]});
    let initial = config["commands"].as_array().unwrap().len();
    let report = import_commands(&mut config, &source, true).unwrap();
    assert_eq!(report["imported"], 2);
    assert_eq!(report["omittedHotkeys"], 1);
    assert_eq!(report["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(config["commands"][initial], source["commands"][0]);
    let mut script = source["commands"][1].clone();
    script.as_object_mut().unwrap().remove("hotkey");
    script["importedHotkey"] = source["commands"][1]["hotkey"].clone();
    assert_eq!(config["commands"][initial + 1], script);
    let repeat = import_commands(&mut config, &source, true).unwrap();
    assert_eq!(repeat["imported"], 0);
    assert_eq!(repeat["duplicates"], 2);
    config["commands"][initial + 1].as_object_mut().unwrap().remove("importedHotkey");
    let upgrade = import_commands(&mut config, &source, true).unwrap();
    assert_eq!(upgrade["restoredHotkeys"], 1);
    assert_eq!(config["commands"][initial + 1], script);
    config["commands"][initial + 1].as_object_mut().unwrap().remove("importedHotkey");
    let mut malformed = source.clone();
    malformed["commands"][1]["hotkey"] = json!("not a shortcut");
    let report = import_commands(&mut config, &malformed, true).unwrap();
    assert_eq!(report["restoredHotkeys"], 0);
    assert!(config["commands"][initial + 1].get("importedHotkey").is_none());
}

fn activate_imported_hotkeys(config: &mut Value) -> Result<usize> {
    let commands = config["commands"].as_array_mut().ok_or("Commands must be an array.")?;
    let mut activated = 0;
    for command in commands {
        let fields = command.as_object_mut().ok_or("Command must be an object.")?;
        let Some(imported) = fields.remove("importedHotkey").filter(|key| !key.is_null()) else {
            continue;
        };
        if fields.get("hotkey").is_some_and(|key| !key.is_null() && *key != imported) {
            return Err("An imported hotkey would replace a different configured hotkey.".into());
        }
        fields.insert("hotkey".into(), imported);
        activated += 1;
    }
    validate(config)?;
    Ok(activated)
}

#[test]
fn activation_validates_imported_shortcut_conflicts() {
    let mut config = default_config();
    let launcher = config["launcherHotkey"].clone();
    config["commands"].as_array_mut().unwrap().push(json!({
        "id":"fixture.activation","title":"Activation","kind":"script",
        "target":"/usr/bin/true","importedHotkey":launcher
    }));
    let index = config["commands"].as_array().unwrap().len() - 1;
    assert!(activate_imported_hotkeys(&mut config.clone()).is_err());
    config["commands"][index]["importedHotkey"] = json!("ctrl+shift+alt+cmd+f8");
    assert_eq!(activate_imported_hotkeys(&mut config).unwrap(), 1);
    assert_eq!(config["commands"][index]["hotkey"], "ctrl+shift+alt+cmd+f8");
    assert!(config["commands"][index].get("importedHotkey").is_none());
}

fn import_window_hotkeys(config: &mut Value, source: &Value) -> Result<usize> {
    let source_commands = source["commands"].as_array().ok_or("Source commands must be an array.")?;
    let commands = config["commands"].as_array_mut().ok_or("Commands must be an array.")?;
    let mut imported = 0;
    for previous in source_commands.iter().filter(|command| {
        command["kind"] == "window" && command["enabled"] != false && !command["hotkey"].is_null()
    }) {
        let id = previous["id"].as_str().ok_or("Source window command needs an ID.")?;
        let command = commands.iter_mut().find(|command| command["id"] == id)
            .ok_or_else(|| format!("Window command {id} is missing from the destination."))?;
        if command["kind"] != "window" || command["target"] != previous["target"] || command["enabled"] == false {
            return Err(format!("Window command {id} does not match an enabled destination layout."));
        }
        if command["hotkey"] == previous["hotkey"] {
            continue;
        }
        if !command["hotkey"].is_null() {
            return Err(format!("Window command {id} already has a different hotkey."));
        }
        command["hotkey"] = previous["hotkey"].clone();
        imported += 1;
    }
    validate(config)?;
    Ok(imported)
}

#[test]
fn window_shortcut_import_preserves_destination_and_checks_layout() {
    let mut config = default_config();
    let index = config["commands"].as_array().unwrap().iter().position(|command| command["id"] == "window.left-half").unwrap();
    config["commands"][index]["title"] = json!("Custom title");
    let mut source = json!({"commands":[
        {"id":"window.left-half","kind":"window","target":"left-half","hotkey":"ctrl+alt+cmd+shift+left"},
        {"id":"unrelated","kind":"script","hotkey":"ctrl+alt+x"}
    ]});
    let mut expected = config.clone();
    expected["commands"][index]["hotkey"] = source["commands"][0]["hotkey"].clone();
    assert_eq!(import_window_hotkeys(&mut config, &source).unwrap(), 1);
    assert_eq!(config, expected);
    assert_eq!(import_window_hotkeys(&mut config, &source).unwrap(), 0);
    source["commands"][0]["target"] = json!("right-half");
    assert!(import_window_hotkeys(&mut config, &source).is_err());
}

/// Applies one edit under the profile's configuration lock. Commands of the
/// snippet and quicklink groups only touch their own kind.
pub fn edit(parsed: &Parsed) -> std::result::Result<Value, Failure> {
    let path = parsed.spec.path;
    let dry_run = parsed.has("--dry-run");
    let guarded = parsed.has("--expect-sha256");
    let described = if matches!(path, "snippets add" | "quicklinks add") {
        // Read piped text before taking the lock, so a slow writer blocks nobody.
        library::from_options(parsed, library::text_from_stdin)?
    } else {
        None
    };
    if matches!(path, "config import-window-hotkeys" | "config activate-imported-hotkeys") && dry_run == guarded {
        return Err(wrong(parsed.spec, "Give one of --dry-run or --expect-sha256 SHA."));
    }
    let r = root()?;
    private_dir(&r)?;
    let lock = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(r.join("config.lock"))
        .map_err(|e| format!("Cannot open a safe configuration lock: {e}"))?;
    let lock_metadata = lock.metadata().map_err(|e|e.to_string())?;
    if !lock_metadata.is_file() || lock_metadata.uid() != unsafe {libc::getuid()} || lock_metadata.nlink() != 1 {
        return Err("Configuration lock must be an owned regular file without hard links.".into());
    }
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err("Cannot lock configuration.".into());
    }
    let file = config_directory()?.join("config.json");
    let original = read(&file)?;
    let mut value = parse(&original)?;
    if let Some(expected) = parsed.option("--expect-sha256") {
        if expected != format!("{:x}", Sha256::digest(&original)) {
            return Err(
                "Config changed since it was read. Read config get and retry with its sha256."
                    .into(),
            );
        }
    }
    let load = |s: &str| -> Result<Value> {
        if let Some(path) = s.strip_prefix('@') {
            parse(&read(Path::new(path))?)
        } else {
            parse(s.as_bytes())
        }
    };
    let mut import = None;
    let mut added = None;
    match path {
        "config import-window-hotkeys" => {
            let source = Path::new(parsed.argument(0));
            let count = import_window_hotkeys(&mut value, &parse(&read(source)?)?)?;
            if dry_run || count == 0 {
                return Ok(json!({"ok":true,"bindings":count,"written":false}));
            }
            let status = rpc(json!({"op":"status"}))?;
            let destination = &status["result"];
            if status["ok"] != true
                || destination["headless"] != false
                || destination["profile"] != json!(r)
                || destination["configPath"] != json!(file)
                || destination["accessibility"] != true
            {
                return Err("Enable Accessibility for the running destination app before moving window hotkeys.".into());
            }
        }
        "config activate-imported-hotkeys" => {
            let count = activate_imported_hotkeys(&mut value)?;
            if dry_run || count == 0 {
                return Ok(json!({"ok":true,"bindings":count,"written":false}));
            }
        }
        "config import-commands" => {
            let source = Path::new(parsed.argument(0));
            let report = import_commands(&mut value, &parse(&read(source)?)?, parsed.has("--without-hotkeys"))?;
            if dry_run || (report["imported"] == 0 && report["restoredHotkeys"] == 0) {
                return Ok(json!({"ok":true,"import":report,"written":false}));
            }
            import = Some(report);
        }
        "config replace" => value = load(parsed.argument(0))?,
        "config set" => {
            let key = parsed.argument(0);
            let keys = key.split('.').collect::<Vec<_>>();
            let mut target = &mut value;
            for part in &keys[..keys.len() - 1] {
                target = target
                    .get_mut(*part)
                    .ok_or_else(|| format!("Unknown config setting: {key}"))?
            }
            if ["snippetExpansionEnabled", "hyperKeyEnabled"].contains(&key)
                && target.get(key).is_none()
            {
                target[key] = json!(false);
            }
            if key == "scriptFolder" && target.get(key).is_none() {
                target[key] = json!("");
            }
            if key == "theme" && target.get(key).is_none() {
                target[key] = json!("system");
            }
            if key == "separateCommandKeys" && target.get(key).is_none() {
                target[key] = json!(true);
            }
            if key == "menuBarVisible" && target.get(key).is_none() {
                target[key] = json!(true);
            }
            let final_key = keys.last().unwrap();
            let slot = target
                .get_mut(*final_key)
                .ok_or_else(|| format!("Unknown config setting: {key}"))?;
            *slot = load(parsed.argument(1)).map_err(|error| {
                format!("{error}. Give the value as JSON; text needs quotes, such as '\"dark\"'.")
            })?;
        }
        "config add" | "snippets add" | "quicklinks add" => {
            let commands = value["commands"].as_array_mut().ok_or("commands must be an array")?;
            let command = match described {
                Some(mut command) => {
                    library::assign_id(&mut command, commands);
                    added = Some(command["id"].clone());
                    command
                }
                None => load(parsed.argument(0))?,
            };
            library::require_kind(path, &command)?;
            commands.push(command);
        }
        "config remove" | "snippets remove" | "quicklinks remove" => {
            let id = parsed.argument(0);
            let commands = value["commands"].as_array_mut().ok_or("commands must be an array")?;
            let at = commands.iter().position(|c| c["id"].as_str() == Some(id)).ok_or_else(|| format!("Unknown command: {id}"))?;
            library::require_kind(path, &commands[at])?;
            commands.remove(at);
        }
        "favorites add" | "favorites remove" | "favorites move" => {
            use rustcast_core::favorites::{change, Change};
            let step = match path {
                "favorites add" => Change::Add,
                "favorites remove" => Change::Remove,
                _ => {
                    let place = parsed.argument(1).parse().ok().filter(|place| *place > 0);
                    Change::Place(place.ok_or_else(|| wrong(parsed.spec, "Give the place as a number from 1."))?)
                }
            };
            let id = library::favorite(&value, parsed.argument(0), step == Change::Add)?;
            change(&mut value, &id, step)?;
        }
        _ => return Err("Unknown configuration change.".into()),
    }
    validate(&value)?;
    if read(&file)? != original {
        return Err("Config changed during validation; nothing overwritten.".into());
    }
    let mut bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    atomically(&file, &bytes)?;
    // Keep other CLI writers serialized until runtime activation succeeds.
    if r.join("control.sock").exists() {
        let activation = rpc(json!({"op":"reload","configPath":file}));
        if activation.as_ref().is_ok_and(|v| v["ok"] == true) {
            let mut result = activation?;
            result["configPath"] = json!(file);
            finish(&mut result, import, added);
            Ok(result)
        } else {
            // An external editor is outside this lock: never roll back its newer bytes.
            let restored = read(&file)? == bytes;
            if restored {
                atomically(&file, &original)?;
            }
            let recovery = if restored {
                rpc(json!({"op":"reload","configPath":file})).ok()
            } else {
                None
            };
            let message = match activation {
                Ok(v) => v["error"]
                    .as_str()
                    .unwrap_or("Runtime rejected configuration")
                    .to_owned(),
                Err(e) => e,
            };
            Ok(
                json!({"ok":false,"error":format!("{}. {}",message,if restored {"Previous configuration restored."} else {"Configuration changed externally; reload and try again."}),"rolledBack":restored,"runtimeRecovered":recovery.is_some_and(|v|v["ok"]==true)}),
            )
        }
    } else {
        let mut result = json!({"ok":true,"result":{"path":file,"reload":"on_next_start"}});
        finish(&mut result, import, added);
        Ok(result)
    }
}
fn finish(result: &mut Value, import: Option<Value>, added: Option<Value>) {
    if let Some(report) = import {
        result["import"] = report;
        result["written"] = json!(true);
    }
    if let Some(id) = added {
        result["id"] = id;
    }
}
