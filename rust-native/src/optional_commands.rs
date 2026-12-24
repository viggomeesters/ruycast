//! Built-in commands that are not in a new configuration. Settings adds them
//! to the configuration and takes them out again.
use serde_json::{json, Value};

pub struct Optional {
    pub target: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    aliases: &'static [&'static str],
}
const fn optional(target: &'static str, title: &'static str, help: &'static str, aliases: &'static [&'static str]) -> Optional {
    Optional { target, title, help, aliases }
}
pub const ALL: [Optional; 11] = [
    optional("search-files", "Search Files", "Find a file by its name and open it.", &["files"]),
    optional("kill-process", "Quit Process", "See what is running, and quit or force quit it.", &["kill", "processes"]),
    optional("lock-screen", "Lock Screen", "Lock this Mac.", &["lock"]),
    optional("utility-set-text", "Set Text", "Keep a text to insert with Paste Text.", &["set-text"]),
    optional("utility-paste-text", "Paste Text", "Insert the text you kept with Set Text.", &["paste-text"]),
    optional("utility-text-history", "Text History", "Go back to a text you kept earlier.", &["text-history"]),
    optional("utility-generate-password", "Generate Password", "Four words and two digits, easy to read and type.", &["password"]),
    optional("utility-generate-username", "Generate Username", "Letters and digits only.", &["username"]),
    optional("utility-generate-credentials", "Generate Username and Password", "Both at once, on two lines.", &["credentials"]),
    optional("utility-password-history", "Password History", "Passwords you generated, from your Keychain.", &["password-history"]),
    optional("utility-username-history", "Username History", "Usernames you generated.", &["username-history"]),
];
impl Optional {
    fn command(&self) -> Value {
        let mut command = json!({"id":format!("builtin.{}", self.target),"title":self.title,"kind":"builtin","target":self.target,"aliases":self.aliases});
        if self.target == "utility-set-text" {
            command["inputPrompt"] = json!("Text");
        }
        command
    }
    fn matches(&self, command: &Value) -> bool {
        command["kind"] == "builtin" && command["target"] == self.target
    }
    pub fn enabled(&self, configuration: &Value) -> bool {
        configuration["commands"].as_array().into_iter().flatten().any(|c| self.matches(c) && c["enabled"] != false)
    }
}
/// Adds or removes one command. Only a command that is exactly what this adds
/// is removed; any other is turned off, so that turning it on brings it back.
pub fn set(configuration: &mut Value, target: &str, on: bool) -> Result<(), String> {
    let optional = ALL.iter().find(|item| item.target == target).ok_or("Unknown command.")?;
    let commands = configuration["commands"].as_array_mut().ok_or("Invalid command configuration.")?;
    if on {
        if commands.iter().any(|c| optional.matches(c)) {
            // One is enough: a second one that is off was turned off on purpose.
            let on = commands.iter().any(|c| optional.matches(c) && c["enabled"] != false);
            if let Some(first) = commands.iter_mut().find(|c| !on && optional.matches(c)) {
                first.as_object_mut().ok_or("Invalid command configuration.")?.remove("enabled");
            }
            return Ok(());
        }
        let taken: Vec<String> = commands
            .iter()
            .flat_map(|c| std::iter::once(&c["id"]).chain(c["aliases"].as_array().into_iter().flatten()))
            .filter_map(|name| name.as_str().map(str::to_lowercase))
            .collect();
        let mut command = optional.command();
        if taken.iter().any(|name| command["id"] == name.as_str()) {
            return Err(format!("Another command already uses the ID builtin.{target}. Change it in Commands first."));
        }
        command["aliases"].as_array_mut().expect("aliases").retain(|alias| !taken.iter().any(|name| alias == name.as_str()));
        commands.push(command);
        return Ok(());
    }
    let added = optional.command();
    commands.retain_mut(|command| {
        if !optional.matches(command) {
            return true;
        }
        let plain = *command == added;
        if !plain {
            command["enabled"] = json!(false);
        }
        !plain
    });
    Ok(())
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
        for item in &ALL {
            assert!(!item.enabled(&configuration), "{} is already a default", item.target);
            set(&mut configuration, item.target, true).unwrap();
            assert!(item.enabled(&configuration));
        }
        valid(&configuration);
        for item in &ALL {
            set(&mut configuration, item.target, false).unwrap();
        }
        assert_eq!(configuration, original);
        assert!(set(&mut configuration, "unknown", true).is_err());
    }
    #[test]
    fn a_changed_command_is_turned_off_and_comes_back_with_its_shortcut() {
        let mut configuration = rustcast_core::default_config();
        set(&mut configuration, "lock-screen", true).unwrap();
        let last = configuration["commands"].as_array().unwrap().len() - 1;
        configuration["commands"][last]["hotkey"] = json!("cmd+shift+l");
        let own = configuration.clone();
        set(&mut configuration, "lock-screen", false).unwrap();
        assert!(!ALL[2].enabled(&configuration));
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
        configuration["commands"].as_array_mut().unwrap().push(json!({"id":"builtin.search-files","title":"Own","kind":"url","target":"https://example.org"}));
        assert!(set(&mut configuration, "search-files", true).is_err());
    }
}
