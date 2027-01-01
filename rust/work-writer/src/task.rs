//! Task actions on the note open in Obsidian: status, plan and deadline
//! dates, Convert to Task, Note to Bubbles and Task from Selection. Notes
//! change through `bubble-vault-core`, in every vault with a profile.
use crate::active;
use crate::edit;
use crate::state::{Root, mark_unapplied, write_begun};
use crate::{Result, admission, clock, project, request_id};
use bubble_vault_core::date::Date;
use bubble_vault_core::frontmatter;
use bubble_vault_core::profile::Profile;
use bubble_vault_core::rules::layout::{NoteKind, note_kind};
use bubble_vault_core::task::{self, DateField};
use bubble_vault_core::to_bubbles::{self, Request, ToBubblesError};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::env;

pub const FORMAT_SOURCE: &str = "Note to Bubbles";
const FROM_SELECTION: &str = "bubble-vault:task.from-selection";
const DIAGNOSTIC_ID: &str = "VIGGOBSIDIAN_DIAGNOSTIC_ID";
const MAX_REASON: usize = 65_536;

thread_local! { static FAILURE_CONTEXT: RefCell<Option<Value>> = const { RefCell::new(None) }; }

pub fn take_failure_context() -> Option<Value> {
    FAILURE_CONTEXT.with(|context| context.borrow_mut().take())
}

/// The open note, which must lie in `root`.
pub fn work_note(root: &Root) -> Result<String> {
    let open = active::note()?;
    if open.root != root.path {
        return Err("Open een eigen notitie of taak in de Work-vault.".into());
    }
    Ok(open.rel)
}

fn reason_ok(reason: &str) -> Result<()> {
    if reason.len() > MAX_REASON || reason.contains('\0') {
        return Err("De reden is te lang of bevat een ongeldig teken".into());
    }
    Ok(())
}

/// A status edit value: a bare state (`done`) or the Ruycast intent
/// `{"reason":…,"status":…}`.
pub fn status_input(value: &str) -> Result<(String, String)> {
    if !value.starts_with('{') {
        if !crate::is_status(value) {
            return Err("Onbekende taakstatus".into());
        }
        return Ok((value.to_string(), String::new()));
    }
    let parsed: Value = serde_json::from_str(value).map_err(|_| "Ongeldige statusinvoer")?;
    let (Some(2), Some(state), Some(reason)) = (
        parsed.as_object().map(|fields| fields.len()),
        parsed["status"].as_str(),
        parsed["reason"].as_str(),
    ) else {
        return Err("Statusinvoer vereist uitsluitend status en reden".into());
    };
    if !crate::is_status(state) {
        return Err("Onbekende taakstatus".into());
    }
    reason_ok(reason)?;
    Ok((state.to_string(), reason.to_string()))
}

/// The intent string `edit` binds for a status action with a reason.
fn status_intent(state: &str, reason: &str) -> String {
    format!(
        r#"{{"reason":{},"status":{}}}"#,
        json!(reason),
        json!(state)
    )
}

fn date_input(root: &Root, action: &str, id: &str, input: &str) -> Result<Option<Date>> {
    let input = input.trim();
    if input.is_empty() || input == "clear" {
        return Ok(None);
    }
    if action == "plan" {
        let today = clock::at(id, &root.profile)?.date;
        match input {
            "today" => return Ok(Some(today)),
            "tomorrow" => return Ok(Some(clock::next_day(today))),
            _ => {}
        }
        return Date::parse(input)
            .map(Some)
            .map_err(|_| "Ongeldige lokale datum".into());
    }
    Date::parse(input)
        .map(Some)
        .map_err(|_| "Gebruik YYYY-MM-DD of clear".into())
}

fn as_task(profile: &Profile, rel: &str, note: &str) -> Result<String> {
    if task::is_task(note) {
        return Ok(note.to_string());
    }
    // A loose inbox note may sit in a folder without a date, like a wiki does.
    let inbox = format!("{}/", profile.folders.inbox.trim_matches('/'));
    let refused = match note_kind(profile, rel) {
        Some(NoteKind::Wiki) => !rel.starts_with(&inbox),
        Some(NoteKind::Navigation | NoteKind::Daily) => true,
        _ => false,
    };
    if refused {
        return Err(
            "Een wiki, navigatienote of daily wordt geen taak. Open een taak of een losse note."
                .into(),
        );
    }
    let note = frontmatter::set(note, "type", Some("task")).map_err(|e| e.to_string())?;
    // A captured note keeps its own category; give it the task one.
    let templates = &profile.templates;
    if frontmatter::get(&note, "category").as_deref() == Some(templates.note_category.as_str())
        && !templates.task_category.is_empty()
    {
        return frontmatter::set(&note, "category", Some(&templates.task_category))
            .map_err(|e| e.to_string());
    }
    Ok(note)
}

/// One task edit of `rel`: `status` (value per [`status_input`]), `plan`,
/// `deadline`, `convert-note` or `format-bubbles`.
pub fn edit(root: &Root, rel: &str, action: &str, id: &str, input: &str) -> Result<Value> {
    if !request_id(id) {
        mark_unapplied();
        return Err("Ongeldig request-id".into());
    }
    let at = clock::at(id, &root.profile).inspect_err(|_| mark_unapplied())?;
    let profile = &root.profile;
    let author = profile.author.as_str();
    match action {
        "status" => {
            let (state, reason) = status_input(input).inspect_err(|_| mark_unapplied())?;
            edit::apply(root, rel, action, id, input, |before| {
                let note = as_task(profile, rel, before)?;
                let reason = Some(reason.as_str()).filter(|r| !r.trim().is_empty());
                task::set_status(profile, &note, &state, reason, at, author)
                    .map_err(|e| e.to_string())
            })
        }
        "plan" | "deadline" => {
            let date = date_input(root, action, id, input).inspect_err(|_| mark_unapplied())?;
            let field = if action == "plan" {
                DateField::Plan
            } else {
                DateField::Deadline
            };
            edit::apply(root, rel, action, id, input, |before| {
                if !task::is_task(before) {
                    return Err("Deze note is geen taak; gebruik eerst Convert to Task.".into());
                }
                task::set_or_confirm_date(profile, before, field, date, None, at, author)
                    .map_err(|e| e.to_string())
            })
        }
        "convert-note" => {
            let before = root.read(rel).inspect_err(|_| mark_unapplied())?;
            if task::is_task(&before) && edit::replay(root, rel, action, id, "")?.is_none() {
                let mut done = edit::apply(root, rel, action, id, "", |b| Ok(b.to_string()))?;
                done["already_task"] = json!(true);
                return Ok(done);
            }
            let state = profile.capture.task_state.clone();
            edit::apply(root, rel, action, id, "", |before| {
                let note = as_task(profile, rel, before)?;
                task::set_status(profile, &note, &state, None, at, author)
                    .map_err(|e| e.to_string())
            })
        }
        "format-bubbles" => {
            let mut nothing = false;
            let mut done = edit::apply(root, rel, action, id, "", |before| {
                let request = Request {
                    at,
                    author,
                    source: FORMAT_SOURCE,
                    lines: None,
                    daily: None,
                };
                match to_bubbles::note_to_bubbles(profile, before, &request) {
                    Ok(moved) => Ok(moved.note),
                    Err(ToBubblesError::NothingToMove) => {
                        nothing = true;
                        Ok(before.to_string())
                    }
                    Err(e) => Err(e.to_string()),
                }
            })?;
            if nothing {
                done = json!({"ok":true,"path":done["path"],"bubbles":0,"unchanged":true,
                    "detail":"Geen losse tekst"});
            }
            Ok(done)
        }
        _ => {
            mark_unapplied();
            Err("Onbekende Work-taakactie".into())
        }
    }
}

fn known_action(action: &str) -> bool {
    crate::is_status(action)
        || matches!(
            action,
            "plan"
                | "deadline"
                | "task-project"
                | "convert-note"
                | "from-selection"
                | "format-bubbles"
        )
}

/// `task-active ACTION UUID INPUT`, for the vault open in Obsidian.
pub fn active(action: &str, id: &str, input: &str) -> Result<Value> {
    FAILURE_CONTEXT.with(|context| *context.borrow_mut() = None);
    let result = dispatch(action, id, input);
    if result.is_err() && !write_begun() {
        mark_unapplied();
    }
    result
}

fn dispatch(action: &str, id: &str, input: &str) -> Result<Value> {
    if !request_id(id) || !known_action(action) {
        return Err("Onbekende taakactie of ongeldig invocation-UUID.".into());
    }
    if action == "format-bubbles" && !input.is_empty() {
        return Err("Note to Bubbles vereist geen invoertekst".into());
    }
    let open = active::note()?;
    active::require_profile(&open.root)?;
    if crate::is_status(action) {
        reason_ok(input)?;
    }
    if crate::is_status(action) {
        admission::request()?;
    } else {
        admission::decline()?;
    }
    remember_diagnostic(&open.rel, id);
    let root = Root::open(&open.root)?;
    match action {
        "from-selection" => {
            if !input.is_empty() {
                return Err("Taak uit selectie vereist geen invoertekst".into());
            }
            from_selection(&root, &open.rel)
        }
        "task-project" => project::task_project(&root, &open.rel, id, input),
        "plan" | "deadline" => edit(&root, &open.rel, action, id, input),
        "convert-note" | "format-bubbles" => edit(&root, &open.rel, action, id, ""),
        state => {
            let value = if input.is_empty() {
                state.to_string()
            } else {
                status_intent(state, input)
            };
            edit(&root, &open.rel, "status", id, &value)
        }
    }
}

/// Task from Selection runs in Obsidian, where the selection lives: the
/// Bubble Vault plugin's own command makes the task and links it.
fn from_selection(root: &Root, rel: &str) -> Result<Value> {
    if !active::plugin_enabled("bubble-vault")? {
        return Err("Zet de Bubble Vault-plugin aan om een taak uit een selectie te maken.".into());
    }
    active::run_command(FROM_SELECTION)?;
    let source = root.abs(rel)?;
    Ok(
        json!({"ok":true,"kind":"task-from-selection","source":source,
        "detail":"Taak uit selectie gemaakt in Obsidian"}),
    )
}

fn remember_diagnostic(rel: &str, id: &str) {
    if env::var(DIAGNOSTIC_ID).ok().as_deref() != Some(id) {
        return;
    }
    let path = (rel.len() <= 1024 && !rel.chars().any(char::is_control)).then_some(rel);
    let value = json!({"schema":"ruycast.work-failure-context.v1","invocationID":id,
        "scope":"work","relativePath":path});
    FAILURE_CONTEXT.with(|context| *context.borrow_mut() = Some(value));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::active::ACTIVE_ENV;
    use crate::test_env::Vault;

    const ID: &str = "0123abcd-0000-4000-8000-000000000010";
    const ID2: &str = "0123abcd-0000-4000-8000-000000000011";
    const ID3: &str = "0123abcd-0000-4000-8000-000000000012";
    const ID4: &str = "0123abcd-0000-4000-8000-000000000013";

    fn open(vault: &Vault, rel: &str) {
        unsafe { env::set_var(ACTIVE_ENV, format!("{}\n{rel}", vault.path.display())) };
    }

    #[test]
    fn a_vault_with_its_own_controller_and_a_create_block_takes_the_same_route() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        let profile = vault.read(crate::state::PROFILE);
        vault.file(
            crate::state::PROFILE,
            &format!("{profile}\n[tasks.create]\nid_pattern = 'T-{{n}}'\nkind_field = 'kind'\n"),
        );
        vault.file("notes/t/t.md", "---\ntype: task\n---\n# T\n");
        vault.file(
            ".agents/bin/vault-task",
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/ran\"\nexit 1\n",
        );
        let controller = vault.path.join(".agents/bin/vault-task");
        std::fs::set_permissions(&controller, std::fs::Permissions::from_mode(0o755)).unwrap();
        open(&vault, "notes/t/t.md");
        active("waiting", ID, "On the supplier").unwrap();
        active("plan", ID2, "2026-12-05").unwrap();
        active("deadline", ID3, "2026-12-09").unwrap();
        let text = vault.read("notes/t/t.md");
        for part in [
            "On the supplier",
            "work_date: 2026-12-05",
            "due: 2026-12-09",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!vault.path.join(".agents/bin/ran").exists());
        let root = Root::open(&vault.path).unwrap();
        crate::capture::run(&root, "task", ID4, "Call the supplier").unwrap();
        unsafe { env::remove_var(ACTIVE_ENV) };
    }

    #[test]
    fn status_values_keep_the_ruycast_intent() {
        assert_eq!(
            status_input("done").unwrap(),
            ("done".into(), String::new())
        );
        let intent = status_intent("waiting", "On the supplier");
        assert_eq!(
            status_input(&intent).unwrap(),
            ("waiting".into(), "On the supplier".into())
        );
        assert!(status_input("finished").is_err());
        assert!(status_input(r#"{"status":"done"}"#).is_err());
        assert!(status_input(&status_intent("done", &"x".repeat(MAX_REASON + 1))).is_err());
    }

    #[test]
    fn convert_status_and_dates_change_the_open_note_once() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file(
            "inbox/a/a.md",
            "---\ntitle: A\ncategory: \"source\"\n---\n# A\n\nLoose line\n",
        );
        open(&vault, "inbox/a/a.md");
        let converted = active("convert-note", ID, "").unwrap();
        assert_eq!(converted["action"], "convert-note");
        let text = vault.read("inbox/a/a.md");
        assert!(task::is_task(&text));
        assert!(text.contains("status:"));
        assert_eq!(frontmatter::get(&text, "category").as_deref(), Some("task"));
        let again = active("convert-note", ID2, "").unwrap();
        assert_eq!(again["already_task"], true);

        active("waiting", ID3, "On the supplier").unwrap();
        let text = vault.read("inbox/a/a.md");
        assert!(text.contains("On the supplier"));
        let replay = active("waiting", ID3, "On the supplier").unwrap();
        assert_eq!(replay["reused"], true);

        active("plan", ID4, "2026-12-05").unwrap();
        assert!(vault.read("inbox/a/a.md").contains("work_date: 2026-12-05"));
        assert_eq!(
            active("deadline", "0123abcd-0000-4000-8000-000000000014", "soon").unwrap_err(),
            "Gebruik YYYY-MM-DD of clear"
        );
        assert_eq!(
            active("nope", ID, "").unwrap_err(),
            "Onbekende taakactie of ongeldig invocation-UUID."
        );
        unsafe { env::remove_var(ACTIVE_ENV) };
    }

    #[test]
    fn a_wiki_or_daily_never_becomes_a_task() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file("daily/2026-12-05.md", "# Saturday\n");
        vault.file("inbox/inbox.md", "# Inbox\n");
        for rel in [
            "dossiers/example/example.md",
            "daily/2026-12-05.md",
            "inbox/inbox.md",
        ] {
            let before = vault.read(rel);
            open(&vault, rel);
            for action in ["done", "convert-note"] {
                let error = active(action, ID, "").unwrap_err();
                assert!(error.contains("wordt geen taak"), "{action} {rel}: {error}");
            }
            assert_eq!(vault.read(rel), before);
        }
        unsafe { env::remove_var(ACTIVE_ENV) };
    }

    #[test]
    fn note_to_bubbles_moves_loose_text_or_reports_nothing() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file("inbox/b/b.md", "# B\n\nCalled the supplier.\n");
        open(&vault, "inbox/b/b.md");
        let moved = active("format-bubbles", ID, "").unwrap();
        assert_eq!(moved["action"], "format-bubbles");
        assert!(vault.read("inbox/b/b.md").contains("## Activity"));
        let none = active("format-bubbles", ID2, "").unwrap();
        assert_eq!(none["unchanged"], true);
        assert_eq!(
            active("format-bubbles", ID3, "text").unwrap_err(),
            "Note to Bubbles vereist geen invoertekst"
        );
        unsafe { env::remove_var(ACTIVE_ENV) };
    }

    #[test]
    fn failure_context_needs_the_matching_diagnostic_id() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        vault.file("inbox/c/c.md", "# C\n");
        open(&vault, "inbox/c/c.md");
        unsafe { env::set_var(DIAGNOSTIC_ID, ID) };
        assert!(active("plan", ID, "2026-12-05").is_err());
        let context = take_failure_context().unwrap();
        assert_eq!(context["relativePath"], "inbox/c/c.md");
        unsafe { env::set_var(DIAGNOSTIC_ID, ID2) };
        assert!(active("plan", ID, "2026-12-05").is_err());
        assert!(take_failure_context().is_none());
        unsafe {
            env::remove_var(DIAGNOSTIC_ID);
            env::remove_var(ACTIVE_ENV);
        }
    }
}
