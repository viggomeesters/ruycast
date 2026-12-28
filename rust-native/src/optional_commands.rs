//! Built-in commands that are not in a new configuration. Settings adds them
//! to the configuration and takes them out again.
use rustcast_core::builtins::{self, Builtin};
use serde_json::{json, Value};

fn matches(builtin: &Builtin, command: &Value) -> bool {
    command["kind"] == builtin.kind && command["target"] == builtin.target
}
pub fn enabled(builtin: &Builtin, configuration: &Value) -> bool {
    configuration["commands"].as_array().into_iter().flatten().any(|c| matches(builtin, c) && c["enabled"] != false)
}
/// Adds or removes one command. Only a command that is exactly what this adds
/// is removed; any other is turned off, so that turning it on brings it back.
pub fn set(configuration: &mut Value, target: &str, on: bool) -> Result<Option<String>, String> {
    let optional = builtins::switches().find(|item| item.target == target).ok_or("Unknown command.")?;
    let commands = configuration["commands"].as_array_mut().ok_or("Invalid command configuration.")?;
    if on {
        if commands.iter().any(|c| matches(optional, c)) {
            // One is enough: a second one that is off was turned off on purpose.
            let on = commands.iter().any(|c| matches(optional, c) && c["enabled"] != false);
            if let Some(first) = commands.iter_mut().find(|c| !on && matches(optional, c)) {
                first.as_object_mut().ok_or("Invalid command configuration.")?.remove("enabled");
                return Ok(first["id"].as_str().map(str::to_owned));
            }
            return Ok(None);
        }
        let taken: Vec<String> = commands
            .iter()
            .flat_map(|c| std::iter::once(&c["id"]).chain(c["aliases"].as_array().into_iter().flatten()))
            .filter_map(|name| name.as_str().map(str::to_lowercase))
            .collect();
        let mut command = optional.saved();
        if taken.iter().any(|name| command["id"] == name.as_str()) {
            return Err(format!("Another command already uses the ID {}. Change it in Commands first.", optional.id));
        }
        command["aliases"].as_array_mut().expect("aliases").retain(|alias| !taken.iter().any(|name| alias == name.as_str()));
        let id = command["id"].as_str().map(str::to_owned);
        commands.push(command);
        return Ok(id);
    }
    let added = optional.saved();
    commands.retain_mut(|command| {
        if !matches(optional, command) {
            return true;
        }
        let plain = *command == added;
        if !plain {
            command["enabled"] = json!(false);
        }
        !plain
    });
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid(configuration: &Value) {
        rustcast_core::validate(configuration).unwrap();
    }
    #[test]
    fn every_optional_command_can_be_added_and_leaves_no_trace_when_removed() {
        let original = rustcast_core::default_config();
        let mut configuration = original.clone();
        for item in builtins::switches() {
            assert!(!enabled(item, &configuration), "{} is already a default", item.target);
            set(&mut configuration, item.target, true).unwrap();
            assert!(enabled(item, &configuration));
        }
        valid(&configuration);
        for item in builtins::switches() {
            set(&mut configuration, item.target, false).unwrap();
        }
        assert_eq!(configuration, original);
        assert!(set(&mut configuration, "unknown", true).is_err());
        // Without the command in the file it would still be in the launcher.
        for item in builtins::standard() {
            assert!(set(&mut configuration, item.target, false).is_err(), "{}", item.target);
        }
    }
    #[test]
    fn a_changed_command_is_turned_off_and_comes_back_with_its_shortcut() {
        let mut configuration = rustcast_core::default_config();
        set(&mut configuration, "lock-screen", true).unwrap();
        let last = configuration["commands"].as_array().unwrap().len() - 1;
        configuration["commands"][last]["hotkey"] = json!("cmd+shift+l");
        let own = configuration.clone();
        set(&mut configuration, "lock-screen", false).unwrap();
        assert!(!enabled(builtins::get("lock-screen").unwrap(), &configuration));
        valid(&configuration);
        set(&mut configuration, "lock-screen", true).unwrap();
        assert_eq!(configuration, own);
    }
    #[test]
    fn anything_but_the_exact_addition_is_kept_and_a_second_one_stays_off() {
        for change in [json!({"aliases":[]}), json!({"title":"Lock"}), json!({"id":"own.lock"})] {
            let mut configuration = rustcast_core::default_config();
            set(&mut configuration, "lock-screen", true).unwrap();
            let last = configuration["commands"].as_array().unwrap().len() - 1;
            for (key, value) in change.as_object().unwrap() {
                configuration["commands"][last][key] = value.clone();
            }
            set(&mut configuration, "lock-screen", false).unwrap();
            assert_eq!(configuration["commands"][last]["enabled"], false, "{change}");
        }
        let mut configuration = rustcast_core::default_config();
        configuration["commands"] = json!([
            {"id":"a","title":"A","kind":"builtin","target":"lock-screen","enabled":false},
            {"id":"b","title":"B","kind":"builtin","target":"lock-screen","enabled":false}
        ]);
        set(&mut configuration, "lock-screen", true).unwrap();
        set(&mut configuration, "lock-screen", true).unwrap();
        assert!(configuration["commands"][0]["enabled"].is_null() && configuration["commands"][1]["enabled"] == false);
    }
    #[test]
    fn names_that_are_taken_do_not_break_the_configuration() {
        let mut configuration = rustcast_core::default_config();
        configuration["commands"].as_array_mut().unwrap().push(json!({"id":"own","title":"Own","kind":"url","target":"https://example.org","aliases":["Lock"]}));
        set(&mut configuration, "lock-screen", true).unwrap();
        valid(&configuration);
        configuration["commands"].as_array_mut().unwrap().push(json!({"id":"builtin.kill-process","title":"Own","kind":"url","target":"https://example.org"}));
        assert!(set(&mut configuration, "kill-process", true).is_err());
    }
}
