//! One recoverable change to an existing Work note, bound to an invocation
//! UUID. The receipt `edit-<sha256(id)>.json` records what the UUID asked
//! for and the text it left, so a retry reports the first result instead of
//! writing twice.
use crate::state::{Planned, Root, hash, mark_unapplied};
use crate::{Result, clock, request_id};
use bubble_vault_core::activity::{self, Bubble, Provenance, Speaker};
use serde_json::{Value, json};

pub const BUBBLE_SOURCE: &str = "Add Bubble";

fn receipt_name(id: &str) -> String {
    format!("edit-{}.json", hash(id.as_bytes()))
}

/// The earlier result of `id`, if it asked for the same change.
pub fn replay(
    root: &Root,
    rel: &str,
    action: &str,
    id: &str,
    input: &str,
) -> Result<Option<Value>> {
    let Some(saved) = root.receipt(&receipt_name(id))? else {
        return Ok(None);
    };
    if saved["request_hash"] != request_hash(action, input, rel) {
        return Err("Request-id is al gebruikt voor een andere actie".into());
    }
    let path = saved["path"].as_str().ok_or("Receipt mist pad")?;
    let current = root.read(path).map(|text| hash(text.as_bytes())).ok();
    if current.as_deref() != saved["post_hash"].as_str() {
        return Err(
            "Het eerdere resultaat is intussen gewijzigd; retry wordt niet als nieuw resultaat gemeld"
                .into(),
        );
    }
    Ok(Some(
        json!({"ok":true,"reused":true,"path":root.abs(path)?}),
    ))
}

fn request_hash(action: &str, input: &str, rel: &str) -> String {
    hash(format!("{action}\n{input}\n{rel}").as_bytes())
}

/// Change `rel` with `change` under invocation `id`. Errors before the
/// journal exists are marked as unapplied.
pub fn apply(
    root: &Root,
    rel: &str,
    action: &str,
    id: &str,
    input: &str,
    change: impl FnOnce(&str) -> Result<String>,
) -> Result<Value> {
    let prepared = (|| -> Result<std::result::Result<(String, String), Value>> {
        if let Some(saved) = replay(root, rel, action, id, input)? {
            return Ok(Err(saved));
        }
        let before = root.read(rel)?;
        let after = change(&before)?;
        Ok(Ok((before, after)))
    })()
    .inspect_err(|_: &String| mark_unapplied())?;
    let (before, after) = match prepared {
        Ok(pair) => pair,
        Err(saved) => return Ok(saved),
    };
    let body = json!({"request_hash":request_hash(action, input, rel),"path":rel,
        "post_hash":hash(after.as_bytes())});
    if before == after {
        root.save_receipt(&receipt_name(id), &body)?;
    } else {
        let planned = Planned::Replace {
            rel: rel.to_string(),
            before,
            after,
        };
        root.commit(&planned, &receipt_name(id), &body)?;
    }
    Ok(json!({"ok":true,"path":root.abs(rel)?,"action":action}))
}

/// `bubble ROOT UUID TEXT`: add one human bubble to the open note. The
/// invocation UUID is written in the bubble footer, so Bubble Vault itself
/// refuses a second copy.
pub fn bubble(root: &Root, rel: &str, id: &str, text: &str) -> Result<Value> {
    if !request_id(id) {
        return Err("Ongeldig bubbel-id".into());
    }
    if text.trim().is_empty() {
        return Err("Geef de tekst van de bubbel".into());
    }
    let at = clock::at(id, &root.profile)?;
    apply(root, rel, "bubble", id, text, |before| {
        let bubble = Bubble {
            at,
            speaker: Speaker::Human,
            author: &root.profile.author,
            source: BUBBLE_SOURCE,
            text,
        };
        let provenance = Provenance {
            time_unknown: false,
            invocation: Some(id),
        };
        activity::add_bubble_with(&root.profile, before, &bubble, &provenance)
            .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;

    const ID: &str = "0123abcd-0000-4000-8000-00000000000a";

    #[test]
    fn a_bubble_lands_once_and_a_retry_reports_it() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file("inbox/a/a.md", "# A\n");
        let root = Root::open(&vault.path).unwrap();
        let first = bubble(&root, "inbox/a/a.md", ID, "Called the supplier").unwrap();
        assert_eq!(first["action"], "bubble");
        let text = vault.read("inbox/a/a.md");
        assert!(text.contains("## Activity"));
        assert!(text.contains("Called the supplier"));
        let again = bubble(&root, "inbox/a/a.md", ID, "Called the supplier").unwrap();
        assert_eq!(again["reused"], true);
        assert_eq!(vault.read("inbox/a/a.md"), text);
        assert_eq!(
            bubble(&root, "inbox/a/a.md", ID, "Other text").unwrap_err(),
            "Request-id is al gebruikt voor een andere actie"
        );
        vault.file("inbox/a/a.md", "# Changed\n");
        assert!(
            bubble(&root, "inbox/a/a.md", ID, "Called the supplier")
                .unwrap_err()
                .contains("intussen gewijzigd")
        );
    }
}
