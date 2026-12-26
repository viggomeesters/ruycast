//! Runtime side of the actions menu. What is shown, what a key does and what
//! may run all come from `action_menu::available_actions`.
use super::*;
use crate::action_menu::{self, Context, Item, Place, Step, Submenu};

fn place(state: &SharedState, window: &WindowRuntime) -> Place {
    if let Some(result) = window.results.surface() {
        let list = !result.detail_visible && !result.busy;
        return Place::Result {
            choice: list && result.query_valid && result.selection.is_some(),
            details: list && result.detail.is_some(),
            text: result.detail_visible,
            choices: result.has_choices,
            busy: result.busy,
        };
    }
    if window.session.clipboard_mode {
        return Place::Clipboard(clipboard::menu_state(state, window));
    }
    if window.editing.run_inline() {
        let command = window.editing.token().and_then(|token| window.editing.input(token)).map(|(command, _, _)| command);
        return Place::Input {
            enabled: command.is_none_or(|command| command.enabled != Some(false)),
            file: command.is_some_and(|command| command.folder_script.is_some()),
        };
    }
    if window.session.library.is_some() {
        return Place::Library;
    }
    if let Some(mode) = &window.utility.mode {
        let text = window
            .session
            .selected()
            .filter(|command| utilities::kind(mode) == Some("text") && crate::utilities::type_command(command).is_some())
            .map(|command| action_menu::Text { masked: window.utility.note(&command.id).is_some_and(|note| note.masked) });
        return Place::Utility { text };
    }
    let (refresh, safari) = system::menu_sources(window);
    Place::Launcher { refresh, safari }
}
pub(super) fn saved(state: &SharedState, command: &rustcast_core::Command) -> bool {
    state.configuration.current().commands.iter().any(|saved| saved.id == command.id)
}
/// Everything that can be done with what the window shows now.
pub(super) fn available(state: &SharedState, window: &WindowRuntime) -> Vec<Item> {
    let command = window.session.selected();
    let undo = state.undo.latest();
    action_menu::available_actions(&Context {
        place: place(state, window),
        command,
        saved: command.is_some_and(|command| saved(state, command)),
        favorite: command.and_then(|command| {
            let config = state.configuration.current();
            crate::home::place(&window.session.catalog, config.favorites.as_deref().unwrap_or_default(), command)
        }),
        undo: undo.as_ref().map(|(_, label)| label.as_str()),
    })
}
/// The items of the open menu, or of its submenu.
fn whole(state: &SharedState, window: &WindowRuntime) -> Vec<Item> {
    match window.editing.menu.submenu {
        None => available(state, window),
        Some(submenu) => {
            let command = window.session.selected().filter(|command| !window.open_with.pending() && window.open_with.is_for(command));
            command.map_or_else(Vec::new, |command| {
                let chosen = command.application_id.as_deref();
                let mut items = action_menu::app_items(submenu, &window.open_with.apps, window.open_with.current.as_deref(), chosen);
                // It can be on this Mac without being offered for this link.
                let is_chosen = |id: &str| chosen.is_some_and(|chosen| chosen.eq_ignore_ascii_case(id));
                if submenu == Submenu::AlwaysOpenWith && !window.open_with.apps.iter().any(|app| is_chosen(&app.id)) {
                    if let Some((app, item)) = state.app_choices.0.iter().find(|app| is_chosen(&app.id)).zip(items.first_mut()) {
                        item.title = app.label.clone();
                    }
                }
                items
            })
        }
    }
}
/// The same for the typed text.
pub(super) fn shown(state: &SharedState, window: &WindowRuntime) -> Vec<Item> {
    action_menu::matching(whole(state, window), &window.editing.menu.query)
}
pub(super) fn fill(view: &mut View, state: &SharedState, window: &WindowRuntime) {
    view.action_items = available(state, window);
    view.menu = Default::default();
    if !window.session.actions_open {
        return;
    }
    let menu = &window.editing.menu;
    view.menu.items = shown(state, window);
    view.menu.submenu = menu.submenu;
    view.menu.whole = (menu.submenu.is_some() && !window.open_with.pending()).then(|| whole(state, window));
    view.menu.page = menu.page;
    view.menu.selected = menu.position(&view.menu.items);
    view.menu.note = if !view.menu.items.is_empty() {
        ""
    } else if menu.submenu.is_some() && window.open_with.pending() {
        "Loading…"
    } else if menu.submenu.is_some() && window.open_with.apps.is_empty() {
        "No app found that can open this"
    } else {
        "No matching actions"
    };
}
/// Remembers which item is highlighted, before it is on screen.
pub(super) fn highlight(state: &SharedState, window: &mut WindowRuntime) {
    let menu = &window.editing.menu;
    if !window.session.actions_open || menu.selected.is_some() || menu.submenu.is_some() && window.open_with.pending() {
        return;
    }
    let items = shown(state, window);
    let saved = window.session.selected().and_then(|command| command.application_id.as_deref());
    window.editing.menu.selected = if menu.submenu == Some(Submenu::AlwaysOpenWith) && menu.query.is_empty() {
        // The Return that opened this list may be a double one. It only finds
        // what is saved already, or nothing: an empty name is no item.
        let own = items.iter().find(|item| saved.is_some_and(|id| item.value.as_deref().is_some_and(|app| app.eq_ignore_ascii_case(id))));
        Some(own.map(Item::name).unwrap_or_default())
    } else {
        items.first().map(Item::name)
    };
}
pub(super) fn type_text(window: &mut WindowRuntime, page: u64, text: &str) {
    if window.editing.menu.page == page && window.editing.menu.query != text {
        window.editing.menu.query = text.into();
        window.editing.menu.selected = None;
    }
}
/// Handles a key in the open menu; returns the action that Return chose. A key
/// for a list that is no longer there does nothing.
pub(super) fn key(state: &SharedState, window: &mut WindowRuntime, page: u64, key: &str) -> Option<Item> {
    if window.editing.menu.page != page && key != "cancelOperation:" {
        return None;
    }
    let items = shown(state, window);
    match action_menu::step(&items, &window.editing.menu, key) {
        Step::Stay => None,
        Step::Select(name) => {
            window.editing.menu.selected = Some(name);
            None
        }
        Step::Leave => {
            let from = window.editing.menu.submenu;
            let selected = available(state, window).iter().find(|item| item.submenu() == from).map(Item::name);
            window.editing.turn_menu(None, selected);
            None
        }
        Step::Enter(submenu) => {
            if let Err(error) = enter(state, window, submenu) {
                window.message = error;
            }
            None
        }
        Step::Run(item) => Some(item),
    }
}
/// Shows the apps for the selected item, also when the menu was closed.
pub(super) fn enter(state: &SharedState, window: &mut WindowRuntime, submenu: Submenu) -> Result<(), String> {
    let command = window.session.selected().ok_or("No item selected.")?;
    if !available(state, window).iter().any(|item| item.submenu() == Some(submenu)) {
        return Err("Action is unavailable.".into());
    }
    let events = state.events.clone();
    let wake = Arc::new(move || {
        let _ = events.try_send(HostEvent::UiWake);
    });
    // Tests never ask macOS about the apps on this Mac.
    let fixture = state.fixture.then(|| {
        state.app_choices.0.iter().map(|app| crate::open_with::App { id: app.id.clone(), name: app.label.clone() }).collect()
    });
    window.open_with.start(command, fixture, wake)?;
    if !window.session.actions_open {
        window.session.actions_open = true;
        window.editing.begin_menu();
    }
    window.editing.turn_menu(Some(submenu), None);
    Ok(())
}
/// Opens the selected item once with `app`. Placeholders are asked for first.
pub(super) fn open_with(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, dismissal: u64, app: &str) -> Result<(), String> {
    let command = window.session.selected().filter(|command| window.open_with.is_for(command)).ok_or("Selection changed. Try again.")?;
    if !window.open_with.offers(app) {
        return Err("This app is no longer available. Choose another app.".into());
    }
    window.open_in = Some((command.id.clone(), app.into()));
    let result = admit_chosen(state, window, ui, dismissal);
    // Fields that are asked for first have taken the choice with them.
    window.open_in = None;
    result
}
/// Pins, unpins or moves the selected command.
pub(super) fn favorite(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, deadline: Instant, name: &str) -> Result<(), String> {
    use rustcast_core::favorites::{change, Change};
    enum Step {
        Add,
        Remove,
        Past(String),
    }
    let id = window.session.selected().ok_or("No item selected.")?.id.clone();
    let step = match name {
        "add" => Step::Add,
        "remove" => Step::Remove,
        _ => {
            let favorites = state.configuration.current().favorites.as_deref().unwrap_or_default();
            // At the end there is nowhere to go.
            let Some(other) = crate::home::neighbour(&window.session.catalog, favorites, &id, name == "up") else { return Ok(()) };
            Step::Past(other)
        }
    };
    window.session.home_edit = Some(deadline);
    start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
        store.reload_limited(Some(32_000_000))?;
        let mut config: Value = serde_json::from_slice(store.snapshot()).map_err(|_| "Configuration could not be read.")?;
        let step = match &step {
            Step::Add => Change::Add,
            Step::Remove => Change::Remove,
            Step::Past(other) => Change::Past(other),
        };
        change(&mut config, &id, step)?;
        Ok((saved_warning(store.save(&config)?), ConfigAfter::None))
    })
}
/// Why a request to run a command with a chosen app cannot be done.
pub(super) fn refused_app(state: &SharedState, window: &WindowRuntime, request: &Value) -> Option<String> {
    if request["op"] != "execute" || request["applicationID"].is_null() {
        return None;
    }
    if request["applicationID"].as_str().is_none_or(|app| app.trim().is_empty()) {
        return Some("Give the bundle identifier of an app, such as com.apple.Safari.".into());
    }
    let (command, _) = resolve_command(state, window, request["id"].as_str()?).ok()?;
    (!action_menu::openable(&command)).then(|| "Only links, files and folders can be opened with another app.".into())
}
/// The app chosen for this one opening, instead of the saved one.
pub(super) fn chosen_app(window: &WindowRuntime, command: &rustcast_core::Command) -> Option<String> {
    window.open_in.as_ref().filter(|(id, _)| *id == command.id).map(|(_, app)| app.clone())
}
/// Saves the app on the quicklink; an empty name means the macOS default.
pub(super) fn always_open_with(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, deadline: Instant, app: &str) -> Result<(), String> {
    let command = window.session.selected().filter(|command| window.open_with.is_for(command)).cloned().ok_or("Selection changed. Try again.")?;
    if command.application_id.as_deref().unwrap_or_default().eq_ignore_ascii_case(app) {
        return Ok(());
    }
    if !app.is_empty() && !window.open_with.offers(app) {
        return Err("This app is no longer available. Choose another app.".into());
    }
    let app = (!app.is_empty()).then(|| app.to_owned());
    start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
        let receipt = crate::actions::set_application(store, &command, app.as_deref())?;
        Ok((saved_warning(receipt), ConfigAfter::None))
    })
}
