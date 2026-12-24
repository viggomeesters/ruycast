//! A new quicklink, filled in from the browser or the clipboard.
use super::*;

pub(super) struct CreationRequest {
    pub(super) token: u64,
    pub(super) file: std::path::PathBuf,
    pub(super) revision: u64,
    pub(super) epoch: u64,
    pub(super) intent: u64,
    pub(super) dismissal: u64,
    pub(super) menu: Option<u64>,
    pub(super) deadline: Instant,
    pub(super) _permit: crate::main_services::Permit,
    pub(super) reply: Option<crate::main_services::Prefill>,
    /// The browser tab in front, asked before the clipboard.
    pub(super) tab: Option<crate::system_search::service::Pending<Option<crate::system_search::active_tab::Page>>>,
    pub(super) fixture_at: Option<Instant>,
    pub(super) requested: bool,
}
pub(super) fn creation_live(
    r: &CreationRequest,
    state: &SharedState,
    window: &WindowRuntime,
    ui: &Connection,
) -> bool {
    window.editing.token() == Some(r.token)
        && !state.config_busy()
        && !state.config_dirty
        && window.epoch == r.epoch
        && window.session.visible
        && state.configuration.file == r.file
        && state.configuration.revision == r.revision
        && state.configuration.last_error.is_none()
        && ui.latest_epoch() == r.epoch
        && ui.latest_intent() == r.intent
        && ui.latest_dismissal() == r.dismissal
        && !ui.stopped()
        && !ui.stop_requested()
        && !ui.editor_cancelled(r.token)
        && !window.editing.cancelled(ui)
        && !r.menu.is_some_and(|m| ui.menu_cancelled(m))
        && Instant::now() < r.deadline
}
pub(super) fn finish_creation(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>) {
    let Some(r) = window.creation_request.as_ref() else {
        return;
    };
    if !creation_live(r, state, window, ui) {
        let token = r.token;
        window.creation_request = None;
        window.editing.cancel(token);
        window.stamp = None;
        return;
    }
    if let Some(page) = r.tab.as_ref().map(|tab| tab.poll()) {
        let Some(page) = page else { return };
        let request = window.creation_request.as_mut().expect("creation request");
        request.tab = None;
        // The time a slow browser took is not taken from the form.
        request.deadline = request.deadline.max(Instant::now() + Duration::from_secs(2));
        if let Ok(Some(page)) = page {
            let fresh = state.reload_watched().is_ok();
            let r = window.creation_request.take().expect("creation request");
            window.stamp = None;
            if fresh && creation_live(&r, state, window, ui) {
                window.editing.prefill_created(r.token, &page.address, Some(&page.title));
            } else {
                window.editing.cancel(r.token);
            }
            return;
        }
    }
    let r = window.creation_request.as_ref().expect("creation request");
    if !r.requested && r.fixture_at.is_none() {
        // Bind after InlineGlobal has attached its actual originating editor.
        let parent = window.editing.view().and_then(|v| v.origin_inline);
        let (epoch, intent, dismissal, token, menu, deadline) =
            (r.epoch, r.intent, r.dismissal, r.token, r.menu, r.deadline);
        let weak = Arc::downgrade(ui);
        let live: crate::execution::Live = Arc::new(move || {
            weak.upgrade().is_some_and(|ui| {
                !ui.stopped()
                    && !ui.stop_requested()
                    && ui.latest_epoch() == epoch
                    && ui.latest_intent() == intent
                    && ui.latest_dismissal() == dismissal
                    && !ui.editor_cancelled(token)
                    && !parent.is_some_and(|p| ui.editor_cancelled(p))
                    && !menu.is_some_and(|m| ui.menu_cancelled(m))
            })
        });
        let reply = state.services.as_ref().and_then(|services| {
            let events = state.events.clone();
            services
                .begin_prefill(
                    deadline,
                    live,
                    r._permit.live(),
                    Arc::new(move || {
                        let _ = events.try_send(HostEvent::UiWake);
                    }),
                )
                .ok()
        });
        let r = window.creation_request.as_mut().unwrap();
        r.requested = true;
        r.reply = reply;
        if r.reply.is_some() {
            return;
        }
    }
    let r = window.creation_request.as_ref().unwrap();
    let text = if let Some(at) = r.fixture_at {
        if Instant::now() < at {
            return;
        };
        Some("https://example.com/delayed-prefill".to_string())
    } else if let Some(reply) = &r.reply {
        let Some(result) = reply.take() else { return };
        result.ok().flatten()
    } else {
        None
    };
    // A ready reply has no authority until the actual current file is reloaded.
    let fresh = state.reload_watched().is_ok();
    let r = window.creation_request.take().expect("creation request");
    window.stamp = None;
    if !fresh || !creation_live(&r, state, window, ui) {
        window.editing.cancel(r.token);
        return;
    }
    if let Some(link) = text.as_deref().and_then(crate::clipboard_items::link_template) {
        window.editing.prefill_created(r.token, &link, None);
    }
}
pub(super) fn start_creation(
    state: &SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    menu: Option<u64>,
    dismissal: u64,
    deadline: Instant,
) {
    let token = window.editing.token().expect("reserved new draft");
    let permit = crate::main_services::Permit::default();
    let epoch = window.epoch;
    let intent = ui.latest_intent();
    let fixture_at = ui
        .take_test_prefill()
        .then(|| Instant::now() + Duration::from_millis(500));
    // A named app that is not a browser needs no look at its tab.
    let previous = state.system.previous();
    let may_browse = previous.as_ref().map_or(!state.fixture, |app| crate::system_search::active_tab::browser(app).is_some());
    let tab = state.services.as_ref().filter(|_| may_browse && fixture_at.is_none()).and_then(|services| {
        let (weak, events) = (Arc::downgrade(ui), state.events.clone());
        let live = Arc::new(move || weak.upgrade().is_some_and(|ui| !ui.stop_requested() && ui.latest_dismissal() == dismissal));
        let ticket = crate::system_search::Ticket { deadline: deadline.min(Instant::now() + Duration::from_millis(1200)), live };
        state.system.service.active_tab(services.system.clone(), previous, ticket, Arc::new(move || drop(events.try_send(HostEvent::UiWake)))).ok()
    });
    window.creation_request = Some(CreationRequest {
        token,
        file: state.configuration.file.clone(),
        revision: state.configuration.revision,
        epoch,
        intent,
        dismissal,
        menu,
        deadline,
        _permit: permit,
        reply: None,
        tab,
        fixture_at,
        requested: false,
    });
    window.stamp = None;
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    fn pending_creation() -> (
        Temp,
        SharedState,
        WindowRuntime,
        Arc<Connection>,
        crate::main_services::Server,
    ) {
        let (temp, mut state, mut window, ui, _) = setup();
        window.editing.cancel_all();
        let (client, server) = crate::main_services::channel();
        state.services = Some(client);
        perform_named(
            &mut state,
            &mut window,
            "new-quicklink",
            &ui,
            None,
            ui.latest_dismissal(),
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        finish_creation(&mut state, &mut window, &ui);
        assert!(window.creation_request.as_ref().unwrap().reply.is_some());
        (temp, state, window, ui, server)
    }
    #[test]
    fn creation_stop_revokes_queued_read_while_draft_permit_still_lives() {
        let (_temp, state, window, ui, server) = pending_creation();
        ui.request_stop();
        assert!(!ui.stopped());
        let r = window.creation_request.as_ref().unwrap();
        assert!(!r._permit.live().load(std::sync::atomic::Ordering::Acquire));
        assert!(!creation_live(r, &state, &window, &ui));
        server.drain_with_prefill(
            || panic!("wrong operation"),
            |_| panic!("not an execution"),
            || panic!("stopped creation must not read"),
        );
    }
    #[test]
    fn creation_retirement_revokes_queued_service_before_shutdown_waits() {
        let (_temp, _state, mut window, _ui, server) = pending_creation();
        window.retire_creation();
        assert!(window.editing.token().is_none());
        server.drain_with_prefill(
            || panic!("wrong operation"),
            |_| panic!("not execution"),
            || panic!("retired shutdown request must not read"),
        );
    }
    #[test]
    fn creation_unavailable_service_is_optional_within_live_admission() {
        let (_temp, mut state, mut window, ui, server) = pending_creation();
        let token = window.editing.token();
        drop(server);
        finish_creation(&mut state, &mut window, &ui);
        window.publish(&state, &ui);
        assert_eq!(window.editing.token(), token);
        assert!(window.creation_request.is_none());
        assert_eq!(ui.view().editor.unwrap().command["target"], "https://");
    }
    #[test]
    fn creation_reply_reloads_actual_config_before_draft_publication() {
        let (_temp, mut state, mut window, ui, server) = pending_creation();
        let mut value: Value = serde_json::from_slice(state.configuration.snapshot()).unwrap();
        value["theme"] = json!("light");
        std::fs::write(
            &state.configuration.file,
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        server.drain_with_prefill(
            || panic!("wrong operation"),
            |_| panic!("not an execution"),
            || Ok(Some("https://example.invalid/old".into())),
        );
        finish_creation(&mut state, &mut window, &ui);
        assert!(window.creation_request.is_none());
        assert!(window.editing.token().is_none());
        assert_eq!(
            state.configuration.current().theme.as_deref(),
            Some("light")
        );
    }
    #[test]
    fn creation_prefill_cannot_save_or_execute_until_explicit_user_save() {
        let (_temp, mut state, mut window, ui, server) = pending_creation();
        let before = std::fs::read(&state.configuration.file).unwrap();
        let token = window.editing.token().unwrap();
        window.publish(&state, &ui);
        assert!(ui.view().editor.is_none());
        server.drain_with_prefill(
            || panic!("wrong operation"),
            |_| panic!("not an execution"),
            || Ok(Some("https://example.invalid/own".into())),
        );
        finish_creation(&mut state, &mut window, &ui);
        window.publish(&state, &ui);
        assert_eq!(window.editing.token(), Some(token));
        assert_eq!(
            ui.view().editor.unwrap().command["target"],
            "https://example.invalid/own"
        );
        assert_eq!(std::fs::read(&state.configuration.file).unwrap(), before);
        assert_eq!(state.execution.count(), 0);
    }
    #[test]
    fn creation_deadline_retires_authority_instead_of_opening_expired_form() {
        let (_temp, mut state, mut window, ui, server) = pending_creation();
        window.creation_request.as_mut().unwrap().deadline = Instant::now();
        finish_creation(&mut state, &mut window, &ui);
        assert!(window.editing.token().is_none());
        server.drain_with_prefill(
            || panic!("wrong operation"),
            |_| panic!("not an execution"),
            || panic!("retired deadline must not read"),
        );
    }
}
