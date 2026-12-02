//! Link a task to a project (`task-project`) and move a note (`move`).
//! Without input both print the choices Ruycast shows; with a chosen
//! folder they run `bvault assign` or `bvault move`, which update every
//! link. A receipt per invocation UUID reports a retry instead of moving
//! twice.
use crate::state::{Root, hash, mark_unapplied};
use crate::{Result, bvault, clock, request_id};
use bubble_vault_core::frontmatter;
use bubble_vault_core::move_note;
use bubble_vault_core::rules::layout::{NoteKind, note_kind};
use serde_json::{Value, json};

struct Choice {
    folder: String,
    title: String,
    subtitle: String,
}

/// Every dossier and contact wiki `rel` can move to, as Bubble Vault sees them.
fn owners(root: &Root, id: &str, rel: &str) -> Result<Vec<Choice>> {
    let today = clock::at(id, &root.profile)
        .map(|at| at.date)
        .map_err(|_| "Geen geldige datum")?;
    let snapshot =
        bubble_vault_fs::snapshot(&root.path, &root.profile, today).map_err(|e| e.to_string())?;
    let folders = move_note::owners(&root.profile, &snapshot.entries, rel);
    Ok(folders
        .into_iter()
        .map(|folder| {
            let name = folder.rsplit('/').next().unwrap_or(&folder).to_string();
            let note = format!("{folder}/{name}.md");
            let title = snapshot
                .notes
                .get(&note)
                .and_then(|text| frontmatter::get(text, "title"))
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(name);
            let subtitle = folder
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_string();
            Choice {
                folder,
                title,
                subtitle,
            }
        })
        .collect())
}

fn envelope(title: &str, placeholder: &str, choices: &[Choice]) -> Value {
    let items: Vec<Value> = choices
        .iter()
        .map(|c| json!({"id":c.folder,"title":c.title,"subtitle":c.subtitle,"value":c.folder}))
        .collect();
    json!({"ok":true,"choices":{"title":title,"placeholder":placeholder,"items":items}})
}

/// The earlier result of `id`, if it asked for the same move. After a move
/// Obsidian follows the rename, so a retry may name the note at its new
/// path: that counts as the same request when the input matches too.
fn replay(root: &Root, name: &str, request: &str, input: &str, rel: &str) -> Result<Option<Value>> {
    let Some(saved) = root.receipt(name)? else {
        return Ok(None);
    };
    let followed = saved["input"] == input && saved["path"] == rel;
    if saved["request_hash"] != request && !followed {
        return Err(crate::state::OTHER_REQUEST.into());
    }
    let path = saved["path"].as_str().ok_or("Receipt mist pad")?;
    if !root.abs(path)?.is_file() {
        return Err("Het eerder verplaatste pakket is gewijzigd; geen nieuwe mutatie".into());
    }
    Ok(Some(
        json!({"ok":true,"path":root.abs(path)?,"reused":true}),
    ))
}

/// `task-project ROOT UUID [FOLDER]`: assign the open task to a project.
pub fn task_project(root: &Root, rel: &str, id: &str, input: &str) -> Result<Value> {
    if !request_id(id) {
        mark_unapplied();
        return Err("Ongeldig request-id".into());
    }
    let receipt = format!("project-{}.json", hash(id.as_bytes()));
    let request = hash(format!("task-project\n{input}\n{rel}").as_bytes());
    let prepared = (|| {
        if !input.is_empty()
            && let Some(saved) = replay(root, &receipt, &request, input, rel)?
        {
            return Ok(Err(saved));
        }
        let choices = owners(root, id, rel)?;
        if input.is_empty() {
            if choices.is_empty() {
                return Err("Geen projecten gevonden".to_string());
            }
            return Ok(Err(envelope("Project Koppelen", "Zoek project…", &choices)));
        }
        if !choices.iter().any(|c| c.folder == input) {
            return Err("Kies een project of onderdeel uit de lijst".to_string());
        }
        if note_kind(&root.profile, rel) != Some(NoteKind::Event) {
            return Err("Open een taak of eigen note in Work".to_string());
        }
        Ok(Ok(()))
    })()
    .inspect_err(|_| mark_unapplied())?;
    if let Err(done) = prepared {
        return Ok(done);
    }
    let at = clock::wall(clock::at(id, &root.profile)?);
    let result = bvault::run(&root.path, &["assign", rel, input, "--at", &at])?;
    let path = bvault::moved_path(&result, rel);
    root.save_receipt(
        &receipt,
        &json!({"request_hash":request,"input":input,"from":rel,"path":path}),
    )?;
    Ok(json!({"ok":true,"path":root.abs(&path)?,"action":"task-project","project":input}))
}

/// `move ROOT UUID [FOLDER]`: move the open note's package to a project or
/// back to the inbox.
pub fn move_note(root: &Root, rel: &str, id: &str, input: &str) -> Result<Value> {
    if !request_id(id) {
        return Err("Ongeldig verplaats-id".into());
    }
    let inbox = root.profile.folders.inbox.trim_matches('/').to_string();
    let receipt = format!("move-{}.json", hash(id.as_bytes()));
    let request = hash(format!("move\n{input}\n{rel}").as_bytes());
    if !input.is_empty()
        && let Some(saved) = replay(root, &receipt, &request, input, rel)?
    {
        return Ok(saved);
    }
    let mut choices = owners(root, id, rel)?;
    let current = rel.rsplitn(3, '/').nth(2).unwrap_or("");
    if current != inbox {
        choices.push(Choice {
            folder: inbox.clone(),
            title: "Inbox".into(),
            subtitle: String::new(),
        });
    }
    if input.is_empty() {
        return Ok(envelope(
            "Notitie verplaatsen",
            "Zoek bestemming…",
            &choices,
        ));
    }
    if !choices.iter().any(|c| c.folder == input) {
        return Err("Kies een bestemming uit de lijst".into());
    }
    let at = clock::wall(clock::at(id, &root.profile)?);
    let mut args = vec!["move", "--note", rel, "--to", input, "--at", &at];
    if input == inbox || note_kind(&root.profile, rel) != Some(NoteKind::Event) {
        args.push("--plain");
    }
    let result = bvault::run(&root.path, &args)?;
    let path = bvault::moved_path(&result, rel);
    root.save_receipt(
        &receipt,
        &json!({"request_hash":request,"input":input,"from":rel,"path":path}),
    )?;
    if path == rel {
        return Ok(json!({"ok":true,"changed":false,"path":root.abs(rel)?}));
    }
    Ok(json!({"ok":true,"changed":true,"path":root.abs(&path)?,"message":"Notitie verplaatst"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;
    use std::os::unix::fs::PermissionsExt;

    const ID: &str = "0123abcd-0000-4000-8000-000000000030";
    const ID2: &str = "0123abcd-0000-4000-8000-000000000031";
    const NOTE: &str = "inbox/20261202-a/20261202-a.md";
    const MOVED: &str = "dossiers/example/20261202-a/20261202-a.md";

    /// A `bvault` that moves the package the way the real one reports it.
    fn stub_bvault(vault: &Vault) {
        let script = vault.path.join("bvault-stub");
        let root = vault.path.display();
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nmv '{root}/inbox/20261202-a' '{root}/dossiers/example/20261202-a'\n\
                 echo '{{\"applied\":true,\"changes\":[{{\"op\":\"rename\",\
                 \"from\":\"inbox/20261202-a\",\"to\":\"dossiers/example/20261202-a\"}}]}}'\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        unsafe { std::env::set_var("BVAULT", &script) };
    }

    #[test]
    fn a_retry_from_the_followed_path_reports_the_first_move() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file(NOTE, "---\ntype: note\n---\n# A\n");
        stub_bvault(&vault);
        let root = Root::open(&vault.path).unwrap();
        let moved = move_note(&root, NOTE, ID, "dossiers/example").unwrap();
        assert_eq!(moved["changed"], true);
        assert!(vault.path.join(MOVED).is_file());
        // Obsidian follows the rename: the retry names the new path.
        let again = move_note(&root, MOVED, ID, "dossiers/example").unwrap();
        assert_eq!(again["reused"], true);
        assert_eq!(again["path"], json!(vault.path.join(MOVED)));
        assert_eq!(
            move_note(&root, MOVED, ID, "inbox").unwrap_err(),
            crate::state::OTHER_REQUEST
        );
        unsafe { std::env::remove_var("BVAULT") };
    }

    #[test]
    fn a_task_project_retry_from_the_followed_path_is_reused() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file(NOTE, "---\ntype: task\nstatus: todo\n---\n# A\n");
        stub_bvault(&vault);
        let root = Root::open(&vault.path).unwrap();
        let linked = task_project(&root, NOTE, ID2, "dossiers/example").unwrap();
        assert_eq!(linked["project"], "dossiers/example");
        let again = task_project(&root, MOVED, ID2, "dossiers/example").unwrap();
        assert_eq!(again["reused"], true);
        unsafe { std::env::remove_var("BVAULT") };
    }
}
