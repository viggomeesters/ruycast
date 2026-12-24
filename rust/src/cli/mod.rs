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
/// What a command prints: the JSON envelope, or a generated shell script.
#[derive(Debug)]
pub enum Reply {
    Envelope(serde_json::Value),
    Script(String),
}
