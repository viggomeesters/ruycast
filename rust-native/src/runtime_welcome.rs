//! The guide for a first start, for the page that `native_welcome` draws.
use super::*;
use crate::first_run::{Guide, Progress, STEPS};

pub(super) struct Welcome {
    progress: Option<Progress>,
    step: usize,
    /// Test hosts never read the hotkeys of the Mac they run on.
    fixture: bool,
    hotkeys: crate::system_hotkeys::Table,
}
impl Welcome {
    /// Before the first start creates its files. A test host only has a guide
    /// when it asks for one.
    pub fn new(paths: &ProfilePaths, shown: bool, fixture: bool) -> Self {
        let asked = cfg!(feature = "test-tools") && std::env::var_os("RUYCAST_NATIVE_TEST_WELCOME").is_some();
        Self { progress: (shown && (!fixture || asked)).then(|| Progress::begin(paths)), step: 0, fixture, hotkeys: Default::default() }
    }
    pub fn guide(&self, config: &rustcast_core::Config) -> Guide {
        Guide { step: self.step, holds: self.holds(), taken_by: self.hotkeys.used_by(&config.launcher_hotkey).map(Into::into) }
    }
    /// Nothing asks for a permission by itself while the guide explains them.
    pub fn unfinished(&self) -> bool {
        self.progress.as_ref().is_some_and(Progress::unfinished)
    }
    /// Nothing that is copied is kept before the guide came to that.
    pub fn holds(&self) -> bool {
        self.progress.as_ref().is_some_and(Progress::holds)
    }
    /// True when macOS gave a hotkey away or took one since the last look.
    pub fn refresh(&mut self) -> bool {
        if self.fixture {
            return false;
        }
        let now = crate::system_hotkeys::Table::read();
        std::mem::replace(&mut self.hotkeys, now) != self.hotkeys
    }
    pub fn reach(&mut self, step: usize) {
        self.step = step.min(STEPS - 1);
        if let Some(progress) = &self.progress {
            progress.reach(self.step);
        }
    }
    /// Closed, skipped or left for another page: it does not come back by itself.
    pub fn finish(&self) {
        if let Some(progress) = &self.progress {
            progress.finish();
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn set_fixture(&mut self, hotkeys: Value, sources: usize) -> bool {
        if self.fixture {
            self.hotkeys = crate::system_hotkeys::Table { entries: hotkeys, sources };
        }
        self.fixture
    }
}
fn on_screen(window: &WindowRuntime) -> bool {
    window.session.library.as_ref().is_some_and(|nav| nav.tab == "welcome")
}
/// Before Settings shows another page.
pub(super) fn turning(state: &mut SharedState, window: &mut WindowRuntime, tab: &str) {
    closed(state, window);
    if tab == "welcome" {
        state.welcome.refresh();
    }
}
const OPEN_FORM: &str = "Settings has an open form. Save or cancel it first, then try again.";
/// Opens Settings on a page. A form that is open there stays, with its text.
pub(super) fn open_page(state: &mut SharedState, management: &mut WindowRuntime, page: &str, received: Instant, ui: &Connection) -> Result<(), String> {
    management.show(None, received, ui)?;
    management.stamp = None;
    if management.editing.token().is_some() || management.creation_request.is_some() {
        management.notify(OPEN_FORM.into(), false);
        return Err(OPEN_FORM.into());
    }
    let page = if page == crate::analytics_dashboard::ERRORS {
        management.dashboard.reveal_errors();
        "dashboard"
    } else {
        page
    };
    if management.session.library.as_ref().is_some_and(|nav| nav.tab == page) {
        return Ok(());
    }
    management.dashboard.retire();
    turning(state, management, page);
    management.navigate_library(state, "tab", page)?;
    ui.adopt_query(&management.session.query, management.epoch);
    Ok(())
}
/// The guide of a first start, or the rest of one that was interrupted.
pub(super) fn begin(state: &mut SharedState, management: &mut WindowRuntime, ui: &Connection) {
    let Some(step) = state.welcome.progress.as_ref().and_then(Progress::step) else { return };
    match open_page(state, management, "welcome", Instant::now(), ui) {
        Ok(()) => state.welcome.reach(step),
        Err(error) => {
            state.welcome.finish();
            management.message = error;
        }
    }
}
/// The window closes: next time Settings opens with its own pages.
pub(super) fn closed(state: &mut SharedState, window: &mut WindowRuntime) {
    if on_screen(window) {
        state.welcome.finish();
        state.welcome.step = 0;
        state.publish_capture();
        let _ = window.navigate_library(state, "tab", "general");
    }
}
pub(super) fn step(state: &mut SharedState, window: &mut WindowRuntime, step: Option<usize>) -> Result<(), String> {
    if !on_screen(window) {
        return Err("The guide is closed.".into());
    }
    if let Some(step) = step {
        window.message.clear();
        state.welcome.reach(step);
        state.publish_capture();
        window.stamp = None;
    }
    if state.welcome.refresh() {
        window.stamp = None;
    }
    Ok(())
}
/// Names the command that already has a refused hotkey.
pub(super) fn explain(message: &str, config: &rustcast_core::Config) -> Option<String> {
    let hotkey = message.strip_prefix("Duplicate hotkey: ")?;
    let shown = crate::presentation::shortcut(hotkey).0;
    let same = |other: &str| rustcast_core::shortcut(other).ok() == rustcast_core::shortcut(hotkey).ok();
    let owner = config.commands.iter().find(|command| command.hotkey.as_deref().is_some_and(same)).map(|command| format!("“{}”", command.title))
        .or_else(|| same(&config.launcher_hotkey).then(|| "the launcher".into()))
        .or_else(|| same(&config.clipboard_hotkey).then(|| "clipboard history".into()))?;
    Some(format!("{shown} is already the hotkey of {owner}. Record another one."))
}
