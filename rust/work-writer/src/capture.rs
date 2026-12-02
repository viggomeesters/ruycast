//! `capture ROOT note|task UUID TEXT`: a Quick Note or Quick Task as a new
//! Bubble Vault package in the inbox. The receipt `<sha256(id)>.json` makes
//! a retry with the same UUID report the first note.
use crate::state::{Planned, Root, hash};
use crate::{Result, clock, request_id};
use bubble_vault_core::Change;
use bubble_vault_core::capture::{self, Capture, Kind};
use serde_json::{Value, json};

const ATTEMPTS: usize = 5;

pub fn run(root: &Root, kind: &str, id: &str, text: &str) -> Result<Value> {
    let capture_kind = match kind {
        "note" => Kind::Note,
        "task" => Kind::Task,
        _ => return Err(invalid()),
    };
    if text.trim().is_empty() || !request_id(id) {
        return Err(invalid());
    }
    let receipt = format!("{}.json", hash(id.as_bytes()));
    let input_hash = hash(text.as_bytes());
    if let Some(old) = root.receipt(&receipt)? {
        if old["input_hash"] != input_hash.as_str() || old["kind"] != kind {
            return Err("Request-id is al gebruikt voor andere input".into());
        }
        let rel = old["path"].as_str().ok_or("Ongeldig receipt")?;
        let current = root.read(rel).map(|t| hash(t.as_bytes())).ok();
        if current.as_deref() != old["post_hash"].as_str() {
            return Err("Eerdere capture is gewijzigd of verplaatst; bronidentiteit moet eerst worden gecontroleerd".into());
        }
        let path = root.abs(rel)?;
        return Ok(json!({"ok":true,"path":path,"note_path":path,"kind":kind,"reused":true}));
    }
    let at = clock::at(id, &root.profile)?;
    let base = root.path.to_string_lossy().into_owned();
    let request = Capture {
        kind: capture_kind,
        text,
        at,
        author: &root.profile.author,
        base: Some(&base),
        title: None,
        owner: None,
    };
    for _ in 0..ATTEMPTS {
        let change = capture::plan(&root.profile, &request, |folder| {
            root.abs(folder).map(|p| p.exists()).unwrap_or(true)
        })
        .map_err(|e| e.to_string())?;
        let Change::Create { path, content } = change else {
            return Err("Bubble Vault plande geen nieuwe note".into());
        };
        let body = json!({"kind":kind,"path":path,"input":text,"input_hash":input_hash,
            "post_hash":hash(content.as_bytes())});
        let planned = Planned::Create {
            rel: path.clone(),
            content,
        };
        if root.commit(&planned, &receipt, &body)? {
            let path = root.abs(&path)?;
            return Ok(json!({"ok":true,"path":path,"note_path":path,"kind":kind,"reused":false}));
        }
    }
    Err("Geen vrije notenaam gevonden; probeer opnieuw".into())
}

fn invalid() -> String {
    "Geef note/task, volledige tekst en een geldige request-id".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;
    use bubble_vault_core::task;

    const ID: &str = "0123abcd-0000-4000-8000-00000000000b";
    const OTHER: &str = "0123abcd-0000-4000-8000-00000000000c";

    #[test]
    fn note_and_task_become_packages_and_a_retry_is_reused() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        let root = Root::open(&vault.path).unwrap();
        let note = run(&root, "note", ID, "Idea for the example\nmore").unwrap();
        assert_eq!(note["reused"], false);
        let path = note["path"].as_str().unwrap();
        assert!(path.starts_with(vault.path.join("inbox").to_str().unwrap()));
        let text = std::fs::read_to_string(path).unwrap();
        assert!(!task::is_task(&text));
        let again = run(&root, "note", ID, "Idea for the example\nmore").unwrap();
        assert_eq!(again["reused"], true);
        assert_eq!(again["path"], note["path"]);
        assert_eq!(
            run(&root, "note", ID, "Different").unwrap_err(),
            "Request-id is al gebruikt voor andere input"
        );
        // Same title, another UUID: Bubble Vault picks a free name.
        let twin = run(&root, "task", OTHER, "Idea for the example\nmore").unwrap();
        assert_ne!(twin["path"], note["path"]);
        let text = std::fs::read_to_string(twin["path"].as_str().unwrap()).unwrap();
        assert!(task::is_task(&text));
        assert_eq!(run(&root, "memo", OTHER, "x").unwrap_err(), invalid());
        assert_eq!(run(&root, "note", "short", "x").unwrap_err(), invalid());
    }
}
