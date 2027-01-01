//! `viggo-work-writer`: the Ruycast script target for Work captures and task
//! actions, built on Bubble Vault. Every command prints one JSON object.
//! Formats (packages, bubbles, task fields) come from `bubble-vault-core`;
//! moves and owner assignments go through `bvault`, which updates links.
mod active;
mod admission;
mod bookmark;
mod bvault;
mod capture;
mod clock;
mod edit;
mod project;
mod state;
mod task;

use serde_json::{Value, json};
use state::Root;
use std::env;
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

pub const PENDING_WRITE: &str = "Een eerdere schrijfactie in deze vault is onderbroken. Herstel met: ~/.local/libexec/viggo-work-writer recover";
const USAGE: &str = "Gebruik: viggo-work-writer capture ROOT note|task REQUEST-ID TEKST";
const STATUSES: [&str; 6] = [
    "backlog",
    "todo",
    "in-progress",
    "waiting",
    "done",
    "cancelled",
];

pub fn is_status(value: &str) -> bool {
    STATUSES.contains(&value)
}

/// A Ruycast invocation UUID: 36 characters, hex with four dashes.
pub fn request_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn run(args: &[String]) -> Result<Value> {
    let arg = |i: usize| args[i].as_str();
    let open = |i: usize| Root::open(Path::new(arg(i)));
    match (args.len(), args.first().map(String::as_str)) {
        (1, Some("--ruycast-writer-capability-v1")) => {
            Ok(json!({"ok":true,"workStatusAdmission":1}))
        }
        (4, Some("task-active")) => task::active(arg(1), arg(2), arg(3)),
        (4, Some("bubble")) => {
            let root = open(1)?;
            edit::bubble(&root, &task::work_note(&root)?, arg(2), arg(3))
        }
        (4, Some("move")) => {
            let root = open(1)?;
            project::move_note(&root, &task::work_note(&root)?, arg(2), arg(3))
        }
        (4, Some("task-project")) => {
            let root = open(1)?;
            project::task_project(&root, &task::work_note(&root)?, arg(2), arg(3))
        }
        (3, Some("convert-note")) => {
            let root = open(1)?;
            task::edit(&root, &task::work_note(&root)?, "convert-note", arg(2), "")
        }
        (3, Some("bookmark")) => bookmark::run(&open(1)?, arg(2)),
        (2, Some("health")) => Root::open_mode(Path::new(arg(1)), true)?.health(),
        (2, Some("recover")) => Root::open_mode(Path::new(arg(1)), true)?.recover(),
        (5, Some("edit")) if matches!(arg(2), "status" | "plan" | "deadline") => {
            let root = open(1)?;
            let note = task::work_note(&root)?;
            task::edit(&root, &note, arg(2), arg(3), arg(4))
        }
        (5, Some("capture")) => capture::run(&open(1)?, arg(2), arg(3), arg(4)),
        _ => Err(USAGE.into()),
    }
}

/// Ruycast's script transport shows a `detail` envelope even on exit 1; the
/// task commands rely on it. Other transports keep the plain error.
fn failure_response(args: &[String], error: &str) -> Value {
    let mut response = json!({"ok":false,"error":error});
    if (args.len() == 5
        && args[0] == "capture"
        && matches!(args[2].as_str(), "note" | "task")
        && error.starts_with(PENDING_WRITE))
        || (args.len() == 4 && matches!(args[0].as_str(), "task-project" | "task-active"))
        || (args.len() == 5
            && args[0] == "edit"
            && (matches!(args[2].as_str(), "plan" | "deadline")
                || (args[2] == "status" && task::status_input(&args[4]).is_ok())))
    {
        response["detail"] = json!(error);
    }
    response
}

/// After admission a failure may have left a change behind; say so.
fn annotate_admitted_failure(args: &[String], error: &str, response: &mut Value) {
    if admission::was_granted()
        && state::may_have_written()
        && args.first().is_some_and(|arg| arg == "task-active")
    {
        let message = format!(
            "{error}\n\nDe wijziging kan al begonnen zijn. Controleer eerst de note voordat je opnieuw probeert."
        );
        response["error"] = json!(message);
        response["detail"] = response["error"].clone();
    }
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let configured = admission::configure(&mut args);
    match configured.and_then(|()| run(&args)) {
        Ok(value) => println!("{value}"),
        Err(error) => {
            let mut response = failure_response(&args, &error);
            annotate_admitted_failure(&args, &error, &mut response);
            if args.first().map(String::as_str) == Some("task-active")
                && let Some(context) = task::take_failure_context()
            {
                response["failureContext"] = context;
            }
            println!("{response}");
            // Ruycast capture.* reads application errors only from a
            // successful process; keep these envelopes actionable.
            let capture = matches!(
                args.first().map(String::as_str),
                Some("bubble" | "convert-note")
            ) || (args.first().map(String::as_str) == Some("task-active")
                && args.get(1).map(String::as_str) == Some("convert-note"));
            if !capture {
                std::process::exit(1)
            }
        }
    }
}

#[cfg(test)]
mod test_env {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, MutexGuard};

    static ENV: Mutex<()> = Mutex::new(());
    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// Serializes tests that touch process-wide environment variables.
    pub fn lock() -> MutexGuard<'static, ()> {
        ENV.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub const PROFILE: &str =
        "version = 1\nauthor = \"Example\"\n\n[activity]\ntimezone = \"+01:00\"\n";

    /// A throwaway Work-like vault with a Bubble Vault profile.
    pub struct Vault {
        pub path: PathBuf,
    }

    impl Vault {
        pub fn new() -> Self {
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            let path =
                std::env::temp_dir().join(format!("work-writer-test-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("inbox")).unwrap();
            let vault = Self {
                path: path.canonicalize().unwrap(),
            };
            vault.file(super::state::PROFILE, PROFILE);
            vault.file(
                "dossiers/example/example.md",
                "---\ntitle: Example\n---\n# Example\n",
            );
            vault
        }

        pub fn file(&self, rel: &str, content: &str) {
            let path = self.path.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        pub fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.path.join(rel)).unwrap()
        }
    }

    impl Drop for Vault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn request_ids_are_uuid_shaped() {
        assert!(request_id("0123abcd-0000-4000-8000-00000000000a"));
        assert!(!request_id("0123abcd-0000-4000-8000-00000000000"));
        assert!(!request_id("0123abcd_0000-4000-8000-00000000000a"));
        assert!(!request_id("0123abcg-0000-4000-8000-00000000000a"));
    }

    #[test]
    fn usage_and_failure_envelopes_keep_their_shape() {
        assert_eq!(run(&strings(&["nope"])).unwrap_err(), USAGE);
        assert_eq!(
            run(&strings(&["edit", "/x", "other", "id", ""])).unwrap_err(),
            USAGE
        );
        let capture = strings(&["capture", "/x", "note", "id", "t"]);
        assert!(failure_response(&capture, "x").get("detail").is_none());
        assert_eq!(
            failure_response(&capture, PENDING_WRITE)["detail"],
            PENDING_WRITE
        );
        let active = strings(&["task-active", "plan", "id", ""]);
        assert_eq!(failure_response(&active, "x")["detail"], "x");
        assert_eq!(
            run(&strings(&["--ruycast-writer-capability-v1"])).unwrap(),
            json!({"ok":true,"workStatusAdmission":1})
        );
    }
}
