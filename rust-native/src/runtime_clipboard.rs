//! Clipboard history: search, copy, paste and the rest, actions on files, and undo.
use super::*;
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
/// The state of the clipboard view that decides what its menu offers.
pub(super) fn menu_state(state: &SharedState, window: &WindowRuntime) -> crate::action_menu::Clipboard {
    let chosen = &window.clipboard_view.chosen;
    crate::action_menu::Clipboard {
        item: selected(state, window).map(|clip| crate::action_menu::Clip {
            chosen: chosen.contains(&clip.id),
            text: items::is_text(clip),
            recognized: clip.recognized_text.as_deref().is_some_and(|text| !text.is_empty()),
            file: file(clip).is_some(),
            pinned: pinned(state, &targets(state, window)),
        }),
        chosen: chosen.len(),
        next_filter: window.clipboard_view.filter.next().title(),
        paused: state.clipboard.as_ref().filter(|_| state.configuration.current().clipboard.enabled).map(|store| store.paused),
        removable: state.clipboard.as_ref().is_some_and(|store| store.items.iter().any(|clip| !clip.pinned)),
    }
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

/// Shows, copies or removes one file. `name` is one of the `file.` actions.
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
        let fixture = state.fixture;
        let original = path.clone();
        let pending = state.system.service.effect(ticket, wake(state), move |ticket| {
            ticket.check()?;
            #[cfg(any(test, feature = "test-tools"))]
            if fixture {
                return crate::file_actions::fixture_trash(&path);
            }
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
        Removed::Joined { removed, id, text, piece } => {
            let store = state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
            store.take_apart(&removed, &id, &state.configuration.current().clipboard, || !ui.stop_requested())?;
            claim.done();
            if let Some(services) = &state.services {
                services.clipboard_capture.put_back(text, piece);
            }
            window.notify("The copies are separate again.".into(), true);
            window.sync(state);
            Ok(())
        }
        Removed::Command { file, index, value } => start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
            let title = value["title"].as_str().unwrap_or("The command").to_owned();
            let receipt = crate::actions::restore(store, &file, index, value)?;
            claim.done();
            Ok((saved_warning(receipt), ConfigAfter::Notify(format!("“{title}” is back."), None)))
        }),
        Removed::Text(removed) => utilities::bring_back(state, window, ui, removed, claim),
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
/// ⌘C was pressed twice and the clipboard already has the joined text.
pub(super) fn joined(state: &mut SharedState, window: &mut WindowRuntime, ui: Option<&Arc<Connection>>, joined: &crate::clipboard_join::Joined) {
    let Some(store) = &mut state.clipboard else { return };
    let (text, undo) = match store.join(joined, &state.configuration.current().clipboard, || true) {
        Ok(Some(id)) => ("Copy added to the one before it.".into(), Some(crate::connected::NoticeAction::Undo(id))),
        Ok(None) => return,
        Err(error) => (format!("Copies joined, but not in the history: {error}"), None),
    };
    if let Some(ui) = ui {
        let joined = undo.is_some();
        window.offer(text, undo, ui);
        if let Some(notice) = &mut window.passive_notice {
            notice.success = joined;
        }
    }
    window.stamp = None;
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
pub(super) struct ClipboardScan {
    pub(super) matcher: crate::clipboard_history::Matcher,
    pub(super) cursor: usize,
    pub(super) rows: Vec<usize>,
    pub(super) epoch: u64,
    pub(super) dismissal: u64,
    pub(super) revision: u64,
    pub(super) preserve: Option<Option<String>>,
}
impl WindowRuntime {
    #[cfg(test)]
    pub(super) fn filtered_clips<'a>(&self,state:&'a SharedState)->Vec<&'a rustcast_core::Clip> {
        let Some(store)=&state.clipboard else {return Vec::new()};
        let current=store.items.iter().map(|clip|(clip.id.as_str(),clip)).collect::<std::collections::HashMap<_,_>>();
        self.filtered_clip_ids.iter().filter_map(|id|current.get(id.as_str()).copied()).collect()
    }
    pub(super) fn begin_clipboard_scan(&mut self, query: &str, preserve: Option<Option<String>>) {
        self.clipboard_scan = None;
        self.clipboard_deferred.clear();
        self.clipboard_unpublished = !query.is_empty();
        if query.is_empty() {
            self.session.set_query(query);
        } else {
            self.session.begin_clipboard_query(query);
            self.clipboard_scan = Some(ClipboardScan { matcher: crate::clipboard_history::Matcher::new(query), cursor: 0, rows: Vec::new(), epoch: self.epoch, dismissal: self.dismissal, revision: self.clipboard_revision, preserve });
        }
        self.stamp = None;
    }
    pub(super) fn advance_clipboard_scan(&mut self, ui: &Connection) {
        let Some(scan) = self.clipboard_scan.as_mut() else { return; };
        let _timing = crate::performance_trace::shared().scope(crate::performance_trace::Stage::ClipboardSearchSlice);
        if !self.session.visible || !self.session.clipboard_mode || scan.epoch != ui.latest_epoch() || scan.dismissal != ui.latest_dismissal() || scan.revision != self.clipboard_revision {
            self.clipboard_scan = None;
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(1);
        while scan.cursor < self.session.catalog.len() {
            let i = scan.cursor;
            if scan.matcher.matches(&self.session.catalog.command(i).target) { scan.rows.push(i); }
            scan.cursor += 1;
            if scan.epoch != ui.latest_epoch() || scan.dismissal != ui.latest_dismissal() {
                self.clipboard_scan = None;
                return;
            }
            if Instant::now() >= deadline { break; }
        }
        if scan.cursor == self.session.catalog.len() {
            let scan = self.clipboard_scan.take().expect("active clipboard scan");
            let preserving = scan.preserve.is_some();
            self.session.finish_clipboard_query(scan.rows, scan.preserve);
            self.clipboard_unpublished = false;
            self.capture_clipboard_results();
            self.clipboard_selection = self.session.selection.map_or(if preserving {-1} else {0}, |index| index as isize);
            if self.message == "Searching…" { self.message.clear(); }
            let mut deferred = std::mem::take(&mut self.clipboard_deferred);
            for input in &mut deferred {
                input.action = Action::ClipboardDeferred { action: Box::new(input.action.clone()), show_serial: self.show_serial, store_revision: scan.revision, results_revision: self.session.results_revision() };
            }
            ui.requeue_clipboard_actions(deferred);
            self.stamp = None;
        }
    }
    pub(super) fn capture_clipboard_results(&mut self) {
        if !self.session.clipboard_mode {return;}
        if self.clipboard_unpublished {return;}
        let revision=self.session.results_revision();
        if self.clipboard_results_revision!=Some(revision)||self.clipboard_data_revision!=self.clipboard_revision {
            self.filtered_clip_ids=self.session.rows().filter_map(|row|row.id.strip_prefix("clipboard:").map(str::to_owned)).collect();
            self.clipboard_results_revision=Some(revision);
            self.clipboard_data_revision=self.clipboard_revision;
        }
        if self.clipboard_query!=self.session.query {
            self.clipboard_query.clone_from(&self.session.query);
            self.clipboard_selection=0;
        }
        if let Some(index)=self.session.selection {self.clipboard_selection=index as isize;}
        // An action never touches an item that a search or filter hides.
        self.clipboard_view.chosen.retain(|id|self.filtered_clip_ids.contains(id));
    }
    pub(super) fn prune_hidden_clipboard_results(&mut self,state:&SharedState) {
        let Some(store)=&state.clipboard else {self.filtered_clip_ids.clear();return;};
        if self.clipboard_data_revision==store.revision {return;}
        let current=store.items.iter().map(|clip|clip.id.as_str()).collect::<std::collections::HashSet<_>>();
        // Match the original hidden publication: keep its order and resolve
        // current payloads by identity; do not search or add new matches here.
        self.filtered_clip_ids.retain(|id|current.contains(id.as_str()));
        self.clipboard_data_revision=store.revision;
    }
}
pub(super) fn clipboard_lookup(items: &[rustcast_core::Clip], row_count: usize) -> Option<std::collections::HashMap<&str, &rustcast_core::Clip>> {
    (row_count.saturating_mul(items.len()) >= 32_768).then(|| {
        let mut index = std::collections::HashMap::with_capacity(items.len());
        for clip in items { index.entry(clip.id.as_str()).or_insert(clip); }
        index
    })
}
pub(super) fn lookup_clip<'a>(items: &'a [rustcast_core::Clip], index: Option<&std::collections::HashMap<&str, &'a rustcast_core::Clip>>, id: &str) -> Option<&'a rustcast_core::Clip> {
    match index { Some(index) => index.get(id).copied(), None => items.iter().find(|clip| clip.id == id) }
}
pub(super) fn clipboard_command(c:&rustcast_core::Clip)->rustcast_core::Command {
    let title=if c.content_type.as_deref()==Some("image"){c.recognized_text.as_deref().filter(|text|!text.is_empty()).map_or_else(||String::from("Image"),crate::clipboard_items::name)}
    else if let Some(files)=c.file_urls.as_ref().filter(|_|c.content_type.as_deref()==Some("files")){
        let name=files.first().and_then(|raw|objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(raw))).and_then(|url|url.lastPathComponent()).map(|s|s.to_string()).unwrap_or_else(||c.text.clone());
        format!("{name}{}",if files.len()>1{format!(" +{}",files.len()-1)}else{String::new()})
    }else{c.text.chars().take(240).map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch }).collect::<String>()};
    rustcast_core::Command { id: format!("clipboard:{}",c.id), title, kind: "snippet".into(), target: crate::clipboard_items::searchable(c).into_owned(), aliases: vec![], arguments: vec![], hotkey: None, imported_hotkey: None, timeout: None, input_prompt: None, keyword: None, application_id: None, enabled: None, snippet_output: None, windows: vec![], ..Default::default() }
}
pub(super) fn show_clipboard(state:&SharedState,window:&mut WindowRuntime,ui:&Connection,received:Instant)->Result<(),String>{
    let return_query=if window.session.clipboard_mode{window.clipboard_return_query.clone()}else{Some(window.session.query.clone())};
    window.show(Some(""),received,ui)?;window.clipboard_return_query=return_query;
    window.kept_catalog=Some(window.session.change_catalog(crate::catalog::Catalog::new(vec![])));
    window.session.clipboard_mode=true;window.clipboard_view=Default::default();window.clipboard_selection=0;window.clipboard_query.clear();window.clipboard_results_revision=None;window.clipboard_revision=u64::MAX;window.sync(state);window.session.set_query("");window.capture_clipboard_results();window.message.clear();window.stamp=None;Ok(())
}
pub(super) fn clipboard_request(state:&mut SharedState,window:&mut WindowRuntime,ui:Option<&Arc<Connection>>,request:crate::control::Envelope){
    let op=request.value["op"].as_str().unwrap_or("");
    if matches!(op, "clipboard.list" | "clipboard.export") {
        let Some(items) = state.clipboard.as_ref().map(|store| store.items.clone()) else {
            let _ = request.respond(json!({"ok":false,"error":"Clipboard history unavailable."})); return;
        };
        let query = request.value["query"].as_str().unwrap_or("").to_owned();
        if state.clipboard_queries.is_none() {
            let fixture_root = state.fixture.then(|| state.configuration.paths.root.clone());
            match crate::clipboard_queries::Worker::new(fixture_root) {
                Ok(worker) => state.clipboard_queries = Some(worker),
                Err(_) => { let _ = request.respond(json!({"ok":false,"error":"Clipboard search is unavailable."})); return; }
            }
        }
        state.clipboard_queries.as_ref().unwrap().submit(request, items, query);
        return;
    }
    if matches!(op,"clipboard.copy"|"clipboard.paste") {
        let result=(||->Result<_,String>{let store=state.clipboard.as_ref().ok_or("Clipboard history unavailable.")?;let id=request.value["id"].as_str().ok_or("Missing clipboard id.")?;let clip=store.items.iter().find(|c|c.id==id).ok_or("Clipboard item not found.")?;let mut command=clipboard_command(clip);if op=="clipboard.copy"{command.target="copy-only".into();}Ok((command,store.revision))})();
        match result {Ok((command,revision))=>{let ctx=request.context.clone();let deadline=Some(ctx.deadline());let hide=if op=="clipboard.paste"{ui.map(|ui|SnippetHideOrigin::capture(ui,None))}else{None};let check=hide.clone();let live=Arc::new(move||ctx.is_live()&&check.as_ref().is_none_or(SnippetHideOrigin::live));let copy=op=="clipboard.copy";let _=start_snippet(state,command,json!({"_copyOnly":copy}),ExecutionDestination::Cli(request),ExecutionOrigin::Clipboard(revision),None,live,deadline,hide);},Err(error)=>{let _=request.respond(json!({"ok":false,"error":error}));}}return;
    }
    if let Some(store)=&mut state.clipboard{store.bind_publication(Some(request.context.clipboard_publication()));}
    let response=(||->Result<Value,String>{
        let settings=&state.configuration.current().clipboard;let store=state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;
        let live=||request.context.is_live();
        match op {
            "clipboard.import"=>store.import(&request.value["items"],settings,live),
            "clipboard.restore"=>store.restore(settings,live),
            "clipboard.clear"|"clipboard.delete"=>{let ids:Vec<_>=if op=="clipboard.delete"{vec![request.value["id"].as_str().ok_or("Missing clipboard id.")?.to_owned()]}else{vec![]};
                let deleted=store.remove(if op=="clipboard.delete"{crate::clipboard_history::Which::Ids(&ids)}else{crate::clipboard_history::Which::All{pinned:request.value["pinned"]==true}},settings,live)?;
                let mut response=json!({"ok":true,"result":{"count":store.items.len(),"deleted":deleted.items,"pinnedKept":deleted.pins_kept},"durabilityWarning":deleted.warning,"cleanupError":store.cleanup_error});
                if op=="clipboard.clear" {
                    let copies=store.damaged_copies();
                    if request.value["withDamagedCopies"]==true {response["result"]["deletedCopies"]=json!(store.delete_damaged_copies()?);}
                    else if !copies.is_empty() {response["result"]["damagedCopiesLeft"]=json!(copies);response["damagedCopiesWarning"]=json!("Older unreadable histories are still on disk. Run ruycast clipboard clear --with-damaged-copies to delete them too.");}
                }
                Ok(response)
            },
            "clipboard.pause"=>{let receipt=store.pause(request.value["paused"].as_bool().unwrap_or(true),live)?;Ok(json!({"ok":true,"result":{"paused":store.paused},"durabilityWarning":receipt.warning}))},
            _=>Err("Unknown clipboard operation.".into())
        }
    })().unwrap_or_else(|error|json!({"ok":false,"error":error}));
    if let Some(store)=&mut state.clipboard{store.bind_publication(None);}
    window.stamp=None;let _=request.respond(response);
}
pub(super) fn clipboard_input(state:&mut SharedState,window:&mut WindowRuntime,ui:&Arc<Connection>,input:&crate::connected::Input)->bool{
    if window.editing.token().is_some() {return false}
    let mut operation=None;
    let chosen;
    match &input.action {
        // Clipboard rows project private payloads as transient commands. They
        // must never enter the saved-command editor or configuration writer.
        Action::Named{name,..} if matches!(name.as_str(),"set-alias"|"set-hotkey"|"edit"|"rename"|"auto-quit"|"set-text"|"text-history"|"type-text"|"remove"|"enable"|"disable")=>return true,
        Action::Clipboard{operation:op,id,revision,epoch,dismissal}=>{
            let current=state.clipboard.as_ref().map(|s|s.revision);
            if current!=Some(*revision)||*epoch!=window.epoch||*dismissal!=window.dismissal||*dismissal!=ui.latest_dismissal()||window.session.selected().and_then(|c|c.id.strip_prefix("clipboard:")).map(str::to_owned)!=*id{return true}
            operation=Some(op.as_str());
        },
        Action::Key(key) if key=="insertNewline:"=>operation=Some("paste"),
        Action::Key(key) if key=="deleteBackward:" && window.session.query.is_empty()=>operation=Some("delete"),
        Action::Activate{id,catalog_revision,epoch}=>{if *catalog_revision==window.session.results_revision()&&*epoch==window.epoch{let index=window.session.rows().position(|c|&c.id==id);window.session.select_row(index);operation=Some("paste");}},
        Action::Named{name,target,menu_token} if name.starts_with("clipboard.")||name.starts_with("file.")=>{
            if menu_token.is_some_and(|t|t!=window.editing.menu_token||!window.session.actions_open||ui.menu_cancelled(t)){return true}
            if target.as_ref().is_some_and(|t|t.epoch!=window.epoch||t.catalog_revision!=window.session.results_revision()||window.session.selected().is_none_or(|c|c.id!=t.id)){return true}
            operation=Some(name.trim_start_matches("clipboard."));
        },
        Action::MenuKey{key,target,menu_token,page}=>{
            if *menu_token!=window.editing.menu_token||!window.session.actions_open||ui.menu_cancelled(*menu_token)||target.as_ref().is_some_and(|t|t.epoch!=window.epoch||t.catalog_revision!=window.session.results_revision()||window.session.selected().is_none_or(|c|c.id!=t.id)){return true}
            chosen=menu::key(state,window,*page,key);
            operation=chosen.as_ref().map(|item|item.id.trim_start_matches("clipboard."));
        },
        Action::ToggleActions=>{window.session.actions_open = !window.session.actions_open;if window.session.actions_open{window.editing.begin_menu();}return true},
        _=>return false
    }
    if let Some(operation)=operation {
        window.session.actions_open=false;
        let result=(||->Result<(),String>{
            if operation=="back" {let query=window.clipboard_return_query.take().unwrap_or_default();window.show(Some(&query),input.received,ui)?;window.sync(state);window.stamp=None;return Ok(())}
            if operation=="settings" {system::builtins::show_settings(ui,Some("clipboard"))?;window.session.visible=false;window.stamp=None;return Ok(())}
            if operation=="guide" {system::builtins::show_settings(ui,Some("welcome"))?;window.session.visible=false;window.stamp=None;return Ok(())}
            if operation=="pause" {let s=state.clipboard.as_mut().ok_or("Clipboard history unavailable.")?;s.pause(!s.paused,||!ui.stop_requested())?;window.stamp=None;return Ok(())}
            if operation=="undo" {return clipboard::undo(state,window,ui,None,input.deadline)}
            if !["copy","paste"].contains(&operation) {return clipboard::perform(state,window,ui,input.dismissal,operation)}
            // Return in an empty list is no mistake; the list explains itself.
            if window.session.row_count()==0 {return Ok(())}
            let mut command=window.session.selected().cloned().ok_or("Select a clipboard item.")?;
            let copy=operation=="copy";if copy{command.target="copy-only".into();}
            let values=clipboard::paste_values(state,window,copy);
            start_native_snippet(state,window,ui,input.dismissal,command,values,None)?;
            window.clipboard_view.chosen.clear();window.last_view=None;Ok(())
        })();if let Err(error)=result{window.message=error;window.stamp=None;}
    }true
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    #[test]
    fn clipboard_rows_cannot_open_saved_command_editors_or_mutate_configuration() {
        let (_temp, mut state, _, _, _) = setup();
        let settings = state.configuration.current().clipboard.clone();
        let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
        store.capture(crate::clipboard_history::Payload::Text("Synthetic private clipboard text".into()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
        state.clipboard = Some(store);
        let (tx, _rx) = mpsc::sync_channel(32);
        let ui = Connection::new(tx, true);
        let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
        show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
        window.publish(&state, &ui);
        let selected = window.session.selected().unwrap().id.clone();
        assert!(selected.starts_with("clipboard:"));
        let config_file = state.configuration.paths.config_file().unwrap();
        let before = std::fs::read(&config_file).unwrap();
        let revision = state.configuration.revision;
        let clip_revision = state.clipboard.as_ref().unwrap().revision;
        for name in ["set-alias", "set-hotkey", "edit", "rename", "auto-quit", "set-text", "remove", "enable", "disable"] {
            ui.action(Action::Named { name: name.into(), target: None, menu_token: None });
            process_inputs(&mut state, &mut window, &ui);
            assert!(window.editing.token().is_none(), "clipboard action opened editor: {name}");
            assert_eq!(window.session.selected().unwrap().id, selected);
            assert_eq!(state.configuration.revision, revision);
            assert_eq!(state.clipboard.as_ref().unwrap().revision, clip_revision);
            assert_eq!(std::fs::read(&config_file).unwrap(), before);
        }
    }
    #[test]
    fn clipboard_menu_delete_is_selection_bound_and_rejects_stale_menu() {
        let (_temp, mut state, _, _, _) = setup();
        let settings=state.configuration.current().clipboard.clone();
        let mut store=crate::clipboard_history::Store::open(&state.configuration.paths.root,&settings).unwrap();
        store.capture(crate::clipboard_history::Payload::Text("Synthetic menu item".into()),"fixture".into(),crate::clipboard_history::now(),&settings,||true).unwrap();
        state.clipboard=Some(store);
        let (tx,_rx)=mpsc::sync_channel(32);
        let ui=Connection::new(tx,true);
        let mut window=WindowRuntime::new(crate::session::Session::new(vec![]),Default::default(),&state);
        show_clipboard(&state,&mut window,&ui,Instant::now()).unwrap();
        window.publish(&state,&ui);
        ui.action(Action::ToggleActions);
        process_inputs(&mut state,&mut window,&ui);
        window.publish(&state,&ui);
        let view=ui.view();
        assert_eq!(view.action_items.iter().map(|i|i.title.as_str()).collect::<Vec<_>>(),["Paste","Choose for Paste","Copy","Edit…","Save as Snippet…","Pin","Show Pinned","Pause Recording","Settings","Delete","Delete Last Hour","Delete Last 24 Hours","Clear History, Keep Pinned"]);
        assert!(view.actions_open);
        let stale=Action::Named{name:"clipboard.delete".into(),target:view.action_target.clone(),menu_token:Some(view.menu_token+1)};
        ui.action(stale);
        process_inputs(&mut state,&mut window,&ui);
        assert_eq!(state.clipboard.as_ref().unwrap().items.len(),1);
        ui.action(Action::Named{name:"clipboard.delete".into(),target:view.action_target.clone(),menu_token:Some(view.menu_token)});
        process_inputs(&mut state,&mut window,&ui);
        assert!(state.clipboard.as_ref().unwrap().items.is_empty());
        assert!(!window.session.actions_open);
    }
}
