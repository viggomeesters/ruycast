//! Clipboard history beyond copy and paste, actions on files, and undo.
use super::*;
use crate::actions::Item;
use crate::clipboard_history::Which;
use crate::clipboard_items::{self as items, count, Filter};
use crate::system_search::Ticket;
use crate::undo::{Claim, Removed};
use std::path::PathBuf;

/// What the clipboard view remembers while it is open.
#[derive(Default)]
pub(super) struct View {
    pub filter: Filter,
    /// Chosen items in the order in which they were chosen.
    pub chosen: Vec<String>,
}
enum FileWork {
    Show { hides: bool, pending: crate::system_search::service::Pending<()> },
    Trash { name: String, original: PathBuf, pending: crate::system_search::service::Pending<PathBuf> },
    PutBack { claim: Claim, pending: crate::system_search::service::Pending<()> },
}
pub(super) struct FileJob {
    work: FileWork,
    dismissal: u64,
}
fn own_id(command: &rustcast_core::Command) -> Option<&str> {
    command.id.strip_prefix("clipboard:")
}
fn selected<'a>(state: &'a SharedState, window: &WindowRuntime) -> Option<&'a rustcast_core::Clip> {
    let id = own_id(window.session.selected()?)?;
    state.clipboard.as_ref()?.items.iter().find(|clip| clip.id == id)
}
/// What paste, copy, pin and delete act on: the chosen items as soon as there
/// are any, else the selected one. Their titles say which.
fn targets(state: &SharedState, window: &WindowRuntime) -> Vec<String> {
    if window.clipboard_view.chosen.is_empty() {
        selected(state, window).map(|clip| clip.id.clone()).into_iter().collect()
    } else {
        window.clipboard_view.chosen.clone()
    }
}
/// Whether all of these are pinned.
fn pinned(state: &SharedState, ids: &[String]) -> bool {
    state.clipboard.as_ref().is_some_and(|store| ids.iter().all(|id| store.items.iter().any(|clip| &clip.id == id && clip.pinned)))
}
fn file(clip: &rustcast_core::Clip) -> Option<PathBuf> {
    clip.file_urls.as_ref()?.first().and_then(|url| crate::file_actions::from_url(url))
}
pub(super) fn undo_item(state: &SharedState) -> Option<Item> {
    state.undo.latest().map(|(_, label)| Item { id: "undo", title: format!("Undo {label}"), shortcut: Some("cmd+z") })
}
/// Everything the clipboard view can do now, in menu order.
pub(super) fn actions(state: &SharedState, window: &WindowRuntime) -> Vec<Item> {
    let mut list: Vec<(&'static str, String, Option<&'static str>)> = vec![];
    let chosen = window.clipboard_view.chosen.len();
    if let Some(clip) = selected(state, window) {
        let several = |verb: &str| match chosen {
            0 => verb.to_owned(),
            1 => format!("{verb} 1 Chosen Item"),
            _ => format!("{verb} {chosen} Chosen Items"),
        };
        list.push(("clipboard.paste", several("Paste"), Some("return")));
        list.push(("clipboard.copy", several("Copy"), Some("cmd+return")));
        let in_choice = window.clipboard_view.chosen.contains(&clip.id);
        list.push(("clipboard.choose", if in_choice { "Leave Out" } else { "Choose for Paste" }.into(), Some("cmd+s")));
        if clip.recognized_text.as_deref().is_some_and(|text| !text.is_empty()) {
            list.push(("clipboard.copy-text", "Copy Text from Image".into(), Some("cmd+shift+c")));
        }
        if items::is_text(clip) {
            list.push(("clipboard.edit", "Edit…".into(), Some("cmd+e")));
            list.push(("clipboard.snippet", "Save as Snippet…".into(), Some("cmd+n")));
        }
        if file(clip).is_some() {
            list.push(("file.reveal", "Show in Finder".into(), Some("cmd+shift+f")));
            list.push(("file.quick-look", "Quick Look".into(), Some("cmd+y")));
        }
        list.push(("clipboard.pin", several(if pinned(state, &targets(state, window)) { "Unpin" } else { "Pin" }), Some("cmd+p")));
        list.push(("clipboard.delete", several("Delete"), Some("ctrl+x")));
    }
    if let Some(undo) = undo_item(state) {
        list.push((undo.id, undo.title, undo.shortcut));
    }
    list.push(("clipboard.filter", format!("Show {}", window.clipboard_view.filter.next().title()), Some("cmd+f")));
    if state.clipboard.as_ref().is_some_and(|store| store.items.iter().any(|clip| !clip.pinned)) {
        list.push(("clipboard.delete-hour", "Delete Last Hour".into(), None));
        list.push(("clipboard.delete-day", "Delete Last 24 Hours".into(), None));
        list.push(("clipboard.clear", "Clear History, Keep Pinned".into(), None));
    }
    list.push(("clipboard.settings", "Settings".into(), Some("cmd+,")));
    list.into_iter().map(|(id, title, shortcut)| Item { id, title, shortcut }).collect()
}
/// The rows of the view, pinned items first.
pub(super) fn rows(store: &crate::clipboard_history::Store, window: &mut WindowRuntime) -> Vec<rustcast_core::Command> {
    items::visible(&store.items, window.clipboard_view.filter).map(clipboard_command).collect()
}
/// What a row says about its item.
pub(super) fn describe(row: &mut crate::connected::Row, clip: &rustcast_core::Clip, view: &View) {
    let place = view.chosen.iter().position(|id| id == &clip.id);
    row.icon = crate::presentation::Icon::Symbol(match clip.content_type.as_deref() {
        _ if place.is_some() => "checkmark.circle.fill",
        _ if clip.pinned => "pin.fill",
        Some("image") => "photo",
        Some("files") => "doc",
        _ if items::link(&clip.text).is_some() => "link",
        _ => "doc.text",
    });
    let mut parts: Vec<String> = vec![];
    if let Some(place) = place {
        parts.push(format!("Chosen {}", place + 1));
    }
    if clip.pinned && place.is_none() {
        parts.push("Pinned".into());
    }
    row.detail = Some(if parts.is_empty() {
        clip.date.clone()
    } else {
        parts.push(items::when(&clip.date));
        parts.join(" · ")
    });
}
pub(super) fn paste_values(state: &SharedState, window: &WindowRuntime, copy: bool) -> Value {
    let mut values = json!({"_copyOnly":copy});
    values["_ids"] = json!(targets(state, window).join("\n"));
    values
}
fn redraw(window: &mut WindowRuntime) {
    window.clipboard_revision = u64::MAX;
    window.stamp = None;
}
/// Runs the operations that are more than one paste, copy or pause.
pub(super) fn perform(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, dismissal: u64, operation: &str) -> Result<(), String> {
    if operation.starts_with("file.") {
        let path = selected(state, window).and_then(file).ok_or("Select a file.")?;
        return file_action(state, window, ui, dismissal, operation, path);
    }
    if let Some(title) = operation.strip_prefix("filter") {
        window.clipboard_view.filter = Filter::ALL
            .into_iter()
            .find(|filter| title.strip_prefix(':').is_some_and(|title| filter.title() == title))
            .unwrap_or_else(|| window.clipboard_view.filter.next());
        window.clipboard_selection = 0;
        window.clipboard_results_revision = None;
        redraw(window);
        window.sync(state);
        return Ok(());
    }
    let since = match operation {
        "delete-hour" => Some(Which::Since(3600)),
        "delete-day" => Some(Which::Since(86400)),
        "clear" => Some(Which::All { pinned: false }),
        _ => None,
    };
    if let Some(which) = since {
        return delete(state, window, ui, which);
    }
    let clip = selected(state, window).cloned().ok_or("Select a clipboard item.")?;
    let ids = targets(state, window);
    match operation {
        "delete" => return delete(state, window, ui, Which::Ids(&ids)),
        "choose" => {
            let chosen = &mut window.clipboard_view.chosen;
            match chosen.iter().position(|id| id == &clip.id) {
                Some(place) => drop(chosen.remove(place)),
                None => chosen.push(clip.id),
            }
            window.last_view = None;
        }
        "pin" => {
            let was = pinned(state, &ids);
            let settings = &state.configuration.current().clipboard;
            let store = state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
            store.pin(&ids, !was, settings, || !ui.stop_requested())?;
            window.clipboard_view.chosen.clear();
            window.notify(format!("{} {}.", count(ids.len()), if was { "unpinned" } else { "pinned" }), true);
            window.sync(state);
        }
        "copy-text" => {
            let mut command = clipboard_command(&clip);
            command.target = "copy-only".into();
            return start_native_snippet(state, window, ui, dismissal, command, json!({"_copyOnly":true,"_text":true}), None);
        }
        "edit" if items::is_text(&clip) => window.editing.open_text(&state.configuration, &format!("clipboard:{}", clip.id), "Edit Clipboard Text", &clip.text),
        "snippet" if items::is_text(&clip) => window.editing.create_snippet(&state.configuration, &items::name(&clip.text), &crate::templates::literal(&clip.text))?,
        _ => return Err("This action is not available for this item.".into()),
    }
    window.stamp = None;
    Ok(())
}
fn delete(state: &mut SharedState, window: &mut WindowRuntime, ui: &Connection, which: Which<'_>) -> Result<(), String> {
    let store = state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
    let deleted = store.remove(which, &state.configuration.current().clipboard, || !ui.stop_requested())?;
    window.clipboard_view.chosen.clear();
    // The item that takes the place of a deleted one is selected next.
    let left = items::visible(&store.items, window.clipboard_view.filter).count();
    window.clipboard_selection = window.clipboard_selection.min(left as isize - 1).max(0);
    window.clipboard_results_revision = None;
    window.notify(deleted.message(), deleted.items > 0);
    window.offer_undo(deleted.undo);
    window.sync(state);
    Ok(())
}
/// Saves the open form when it edits a clipboard text. `None` for any other form.
pub(super) fn save_text(state: &mut SharedState, window: &mut WindowRuntime, ui: &Connection, token: u64) -> Option<Result<(), String>> {
    let (id, text) = window.editing.text_form(token)?;
    let result = (|| {
        let store = state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
        store.edit(id.strip_prefix("clipboard:").unwrap_or(&id), &text, &state.configuration.current().clipboard, || !ui.stop_requested())
    })();
    Some(result.map(|_| {
        window.editing.cancel(token);
        window.clipboard_selection = 0;
        window.clipboard_results_revision = None;
        redraw(window);
        window.notify("Saved as a new item. The original stays.".into(), true);
        window.sync(state);
    }))
}

/// Shows, copies or removes one file. `name` is one of `file_actions::items`.
pub(super) fn file_action(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, dismissal: u64, name: &str, path: PathBuf) -> Result<(), String> {
    use crate::system_actions::Effect;
    if name == "file.copy" {
        let original = window.session.selected().cloned().ok_or("Select a file.")?;
        let copy = rustcast_core::Command { kind: "snippet".into(), target: crate::file_actions::url(&path)?, ..original.clone() };
        return start_native_snippet_from(state, window, ui, dismissal, copy, json!({"_file":true}), None, Some(original));
    }
    if window.file_job.is_some() {
        return Err("Another file action is still running.".into());
    }
    let weak = Arc::downgrade(ui);
    let trash = name == "file.trash";
    // Closing the launcher does not stop a file on its way to the Trash, or
    // it could not be brought back.
    let live = Arc::new(move || weak.upgrade().is_some_and(|ui| !ui.stop_requested() && (trash || ui.latest_dismissal() == dismissal)));
    let ticket = Ticket { deadline: Instant::now() + Duration::from_secs(if trash { 60 } else { 5 }), live };
    let work = if trash {
        let label = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        #[cfg(any(test, feature = "test-tools"))]
        if state.fixture {
            return Err("Fixtures do not use the Trash.".into());
        }
        let original = path.clone();
        let pending = state.system.service.effect(ticket, wake(state), move |ticket| {
            ticket.check()?;
            crate::file_actions::trash(&path)
        })?;
        FileWork::Trash { name: label, original, pending }
    } else {
        let hides = name == "file.reveal";
        let effect = if hides { Effect::Reveal(path) } else { Effect::QuickLook(path) };
        let services = state.services.as_ref().ok_or("Native system service unavailable.")?.system.clone();
        FileWork::Show { hides, pending: state.system.service.effect(ticket, wake(state), move |ticket| services.effect(effect, &ticket))? }
    };
    window.file_job = Some(FileJob { work, dismissal });
    window.session.actions_open = false;
    window.message.clear();
    window.stamp = None;
    Ok(())
}
fn wake(state: &SharedState) -> Arc<dyn Fn() + Send + Sync> {
    let events = state.events.clone();
    Arc::new(move || drop(events.try_send(HostEvent::UiWake)))
}
fn finish_file(state: &mut SharedState, window: &mut WindowRuntime, ui: &Connection) {
    let Some(job) = window.file_job.take() else { return };
    let result = match job.work {
        FileWork::Show { hides, pending } => match pending.poll() {
            None => return window.file_job = Some(FileJob { work: FileWork::Show { hides, pending }, ..job }),
            Some(result) => result.map(|()| {
                if hides && ui.latest_dismissal() == job.dismissal {
                    window.session.visible = false;
                }
            }),
        },
        FileWork::Trash { name, original, pending } => match pending.poll() {
            None => return window.file_job = Some(FileJob { work: FileWork::Trash { name, original, pending }, ..job }),
            Some(result) => result.map(|trashed| {
                let undo = state.undo.offer(format!("Move “{name}” to Trash"), Removed::File { original, trashed });
                window.notify(format!("“{name}” moved to the Trash."), true);
                window.offer_undo(undo);
                window.system.refresh();
            }),
        },
        FileWork::PutBack { claim, pending } => match pending.poll() {
            None => return window.file_job = Some(FileJob { work: FileWork::PutBack { claim, pending }, ..job }),
            Some(result) => result.map(|()| {
                claim.done();
                window.notify("The file is back in its place.".into(), true);
                window.system.refresh();
            }),
        },
    };
    if let Err(error) = result {
        window.message = error;
    }
    window.stamp = None;
}
/// Brings back one removal, or the latest one, whichever window or view it
/// came from. Until it is really back it stays available.
pub(super) fn undo(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, id: Option<u64>, deadline: Instant) -> Result<(), String> {
    window.session.actions_open = false;
    window.stamp = None;
    let claim = state.undo.claim(id).ok_or("There is nothing to undo any more.")?;
    match claim.removed.clone() {
        Removed::Clips(clips) => {
            let store = state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
            let back = store.bring_back(&clips, &state.configuration.current().clipboard, || !ui.stop_requested())?;
            claim.done();
            let (text, success) = match (back, clips.len()) {
                (0, 1) => ("Not brought back: it was copied again, or its image is gone.".into(), false),
                (0, _) => ("Nothing came back: the items were copied again, or their images are gone.".into(), false),
                (back, all) if back == all => (format!("{} back in the history.", count(back)), true),
                (back, all) => (format!("{back} of {all} items back in the history. The others were copied again, or their images are gone."), true),
            };
            window.notify(text, success);
            window.sync(state);
            Ok(())
        }
        Removed::Command { file, index, value } => start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
            let title = value["title"].as_str().unwrap_or("The command").to_owned();
            let receipt = crate::actions::restore(store, &file, index, value)?;
            claim.done();
            Ok((saved_warning(receipt), ConfigAfter::Notify(format!("“{title}” is back."), None)))
        }),
        Removed::File { original, trashed } => {
            if window.file_job.is_some() {
                return Err("Another file action is still running.".into());
            }
            let ticket = Ticket { deadline: Instant::now() + Duration::from_secs(10), live: Arc::new(|| true) };
            let pending = state.system.service.effect(ticket, wake(state), move |_| crate::file_actions::put_back(&original, &trashed))?;
            window.file_job = Some(FileJob { work: FileWork::PutBack { claim, pending }, dismissal: ui.latest_dismissal() });
            Ok(())
        }
    }
}
/// The removal in the name of an action: `undo` for the latest, or `undo:7`.
pub(super) fn undo_id(name: &str) -> Option<Option<u64>> {
    match name.strip_prefix("undo")? {
        "" => Some(None),
        id => id.strip_prefix(':')?.parse().ok().map(Some),
    }
}

/// Work between two events: file actions, undo that ran out, and the next
/// image to read.
pub(super) fn tick(state: &mut SharedState, windows: [(&mut WindowRuntime, Option<&Arc<Connection>>); 2]) {
    let mut idle = true;
    let expired = state.undo.expire();
    for (window, ui) in windows {
        if let Some(ui) = ui {
            finish_file(state, window, ui);
        }
        // Found text changes the history, and with that a key or click on its
        // way to a visible item would no longer count.
        idle &= !window.session.actions_open && window.editing.token().is_none() && !(window.session.clipboard_mode && window.session.visible);
        if expired {
            window.stamp = None;
        }
    }
    let settings = &state.configuration.current().clipboard;
    let Some(store) = &mut state.clipboard else { return };
    if expired {
        if let Err(error) = store.reconcile_settings(settings, false, || true) {
            store.cleanup_error = Some(error);
        }
    }
    #[cfg(any(test, feature = "test-tools"))]
    if state.fixture && std::env::var("RUYCAST_NATIVE_TEST_RECOGNIZE").as_deref() != Ok("1") {
        return;
    }
    state.reader.keep_only(&store.items, settings);
    state.reader.poll();
    if idle && !state.execution.any(|context| matches!(context.origin, ExecutionOrigin::Clipboard(_))) {
        if let Some((id, text)) = state.reader.unsaved() {
            let saved = store.recognized(&id, text, settings, || true);
            state.reader.saved(saved.is_ok());
            if let Err(error) = saved {
                store.cleanup_error = Some(error);
            }
        }
    }
    if let Some(clip) = state.reader.next(&store.items, settings).cloned() {
        let events = state.events.clone();
        state.reader.start(&clip, Arc::new(move || drop(events.try_send(HostEvent::UiWake))));
    }
}
/// Quitting ends undo, so the images of removed items go now.
pub(super) fn finish(state: &mut SharedState) {
    state.reader = Default::default();
    state.undo.clear();
    let settings = &state.configuration.current().clipboard;
    if let Some(store) = &mut state.clipboard {
        if let Err(error) = store.reconcile_settings(settings, false, || true) {
            store.cleanup_error = Some(error);
        }
    }
}
