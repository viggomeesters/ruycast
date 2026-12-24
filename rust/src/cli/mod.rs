//! The `ruycast` command line. `table` declares every command once; parsing,
//! help and shell completion are all derived from it.
pub mod arguments;
pub mod clipboard_import;
pub mod completion;
pub mod config;
pub mod dispatch;
pub mod help;
pub mod host;
pub mod library;
pub mod mcp;
pub mod render;
pub mod script_runner;
pub mod scripts;
mod secrets;
pub mod table;

/// Exit codes are part of the CLI contract, see docs/CONFIG.md.
pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub code: i32,
}
impl Failure {
    /// The command line itself is wrong; nothing was attempted.
    pub fn usage(message: impl Into<String>) -> Self {
        Self { message: message.into(), code: EXIT_USAGE }
    }
}
impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { message, code: EXIT_FAILURE }
    }
}
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}
/// What a command prints: the JSON envelope, or lines for a shell.
#[derive(Debug)]
pub enum Reply {
    Envelope(serde_json::Value),
    Script(String),
}

/// The built command line on a profile of its own, without a running app.
#[cfg(test)]
mod offline_tests {
    use serde_json::{json, Value};
    use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, process::{Command, Stdio}};
    struct Profile(PathBuf);
    impl Profile {
        fn new(name: &str) -> Self {
            let parent = PathBuf::from(std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Owned fixture parent required"));
            assert!(parent.is_absolute());
            let path = parent.join(format!("cli-{name}-{}", std::process::id()));
            for folder in [path.clone(), path.join("p")] {
                fs::DirBuilder::new().mode(0o700).create(folder).unwrap();
            }
            Self(path)
        }
        fn config(&self, value: &Value) {
            fs::write(self.0.join("p/config.json"), value.to_string()).unwrap();
        }
        fn run(&self, arguments: &[&str]) -> (Option<i32>, Value) {
            let cli = std::env::var_os("RUYCAST_TEST_CLI").expect("Fresh validation CLI required");
            let output = Command::new(cli).args(arguments).env_clear().env("HOME", &self.0).env("RUYCAST_HOME", self.0.join("p")).env("PATH", "/usr/bin:/bin").stdin(Stdio::null()).output().unwrap();
            (output.status.code(), serde_json::from_slice(&output.stdout).unwrap())
        }
        fn refused(&self, arguments: &[&str]) -> String {
            let (code, reply) = self.run(arguments);
            assert!(code != Some(0) && reply["ok"] == false, "{arguments:?}: {reply}");
            reply["error"].as_str().unwrap().to_owned()
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn every_setting_can_be_set_on_a_fresh_configuration() {
        let profile = Profile::new("settings");
        let fresh = rustcast_core::default_config();
        for key in rustcast_core::SETTINGS {
            profile.config(&fresh);
            let place = format!("/{}", key.replace('.', "/"));
            let value = fresh.pointer(&place).cloned().unwrap_or_else(|| match *key {
                "theme" => json!("dark"),
                "scriptFolder" => json!("~/Scripts"),
                "fallbacks" | "favorites" => json!(["clipboard"]),
                "autoQuit" => json!({"own.app":{"minutes":30}}),
                "clipboard.maxAssetBytes" | "clipboard.maxTotalAssetBytes" => json!(1000),
                _ => json!(false),
            });
            let (code, reply) = profile.run(&["config", "set", key, &value.to_string()]);
            assert_eq!(code, Some(0), "{key}: {reply}");
            assert_eq!(profile.run(&["config", "get"]).1["result"].pointer(&place), Some(&value), "{key}");
        }
        assert!(profile.refused(&["config", "set", "calculater", "false"]).contains("Did you mean calculator?"));
        assert!(profile.refused(&["config", "set", "calculator", "\"yes\""]).contains("boolean"));
        // Text that is no JSON is wrong usage; a file that is not there is not.
        for (arguments, code) in [(["config", "set", "theme", "dark"], 2), (["config", "set", "theme", "@/none"], 1), (["config", "set", "theme", "\"blue\""], 1)] {
            let (found, reply) = profile.run(&arguments);
            assert_eq!(found, Some(code), "{arguments:?}: {reply}");
        }
        assert_eq!(profile.run(&["config", "add", "{no"]).0, Some(2));
    }
    #[test]
    fn a_permission_that_would_never_work_is_refused() {
        let profile = Profile::new("permissions");
        let mut config = rustcast_core::default_config();
        config["commands"].as_array_mut().unwrap().extend([
            json!({"id":"own.text","title":"Text","kind":"snippet","target":"Hello"}),
            json!({"id":"own.copied","title":"Copied","kind":"snippet","target":"{clipboard | trim}"}),
            json!({"id":"own.outer","title":"Outer","kind":"snippet","target":"{snippet name=\"Copied\"}"}),
            json!({"id":"own.page","title":"Page","kind":"url","target":"https://a.test/?q={query}"}),
            json!({"id":"own.key","title":"Key","kind":"url","target":"https://a.test/?k={argument name=\"Key\" type=\"password\"}"}),
            json!({"id":"own.broken","title":"Broken","kind":"script","target":"/bin/x","arguments":["{argument name=\"Who\""]}),
            json!({"id":"own.inside","title":"Inside","kind":"script","target":"/bin/x","arguments":["--key={argument name=\"Key\" type=\"password\"}"]}),
        ]);
        profile.config(&config);
        for (arguments, reason) in [
            (["links", "allow", "own.broken"], "until it can run"),
            (["links", "allow", "own.inside"], "Key is a password"),
            (["links", "allow", "own.text"], "Links cannot type snippets"),
            (["links", "allow", "clipboard"], "built-in command"),
            (["mcp", "allow", "own.copied"], "reads the clipboard"),
            (["mcp", "allow", "own.outer"], "reads the clipboard"),
            (["mcp", "allow", "own.key"], "password"),
            (["mcp", "allow", "own.pagee"], "Did you mean own.page?"),
            (["mcp", "deny", "own.pagee"], "Unknown command: own.pagee. Did you mean own.page?"),
            (["links", "deny", "read-tools"], "Unknown command"),
        ] {
            assert!(profile.refused(&arguments).contains(reason), "{arguments:?}");
        }
        for arguments in [["mcp", "allow", "own.text"], ["links", "allow", "OWN.page"], ["links", "allow", "own.key"], ["mcp", "allow", "read-tools"], ["mcp", "deny", "own.page"], ["mcp", "deny", "read-tools"]] {
            assert_eq!(profile.run(&arguments).0, Some(0), "{arguments:?}");
        }
        // A permission can still be withdrawn when its command is gone.
        profile.config(&rustcast_core::default_config());
        assert_eq!(profile.run(&["mcp", "deny", "own.text"]).0, Some(0));
        assert!(profile.refused(&["mcp", "deny", "own.text"]).contains("Unknown command"));
    }
}
