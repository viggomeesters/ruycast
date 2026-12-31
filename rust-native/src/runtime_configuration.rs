//! Changes of the configuration: who asked, the write on the worker, and taking
//! over the result.
use super::*;

pub(super) enum ConfigAfter {
    None,
    Navigate { kind: String, value: String },
    Named { name: String, origin: Option<u64> },
    Select(String),
    /// A hotkey was refused, and can be taken over.
    Offer(crate::settings_surface::Offer),
    /// Says that it worked, and which removal can be undone.
    Notify(String, Option<u64>),
}
pub(super) struct ConfigPayload {
    pub(super) editing: Option<crate::actions::Editing>,
    pub(super) warning: Option<String>,
    pub(super) error: Option<String>,
    pub(super) after: ConfigAfter,
    pub(super) response: Option<Value>,
}
impl ConfigPayload {
    pub(super) fn reload(store: &mut crate::profile::ConfigStore) -> Result<Self, String> {
        store.reload()?;
        if let Some(recovery) = store.recovery() {
            // Adopted, so the app keeps working, but not what was asked for.
            return Ok(Self::response(json!({"ok":false,"error":recovery.message()})));
        }
        Ok(Self::response(json!({"ok":true,"result":{
            "commands":store.current().commands.len(),
            "hotkeyWarnings":if store.needs_effects() { store.last_error.iter().collect::<Vec<_>>() } else { vec![] }
        }})))
    }
    pub(super) fn response(value: Value) -> Self {
        Self {
            editing: None,
            warning: None,
            error: None,
            after: ConfigAfter::None,
            response: Some(value),
        }
    }
}
pub(super) struct ConfigOrigin {
    pub(super) draft_live: Option<crate::execution::Live>,
    pub(super) ui: std::sync::Weak<Connection>,
    pub(super) epoch: u64,
    pub(super) intent: u64,
    pub(super) dismissal: u64,
    pub(super) deadline: Instant,
    pub(super) before: Option<crate::actions::EditorView>,
}
impl ConfigOrigin {
    fn ownership(&self) -> bool {
        self.ui.upgrade().is_some_and(|ui| {
            !ui.stop_requested()
                && ui.latest_dismissal() == self.dismissal
                && self.before.as_ref().is_none_or(|e| {
                    !ui.editor_cancelled(e.token)
                        && e.origin_inline.is_none_or(|t| !ui.editor_cancelled(t))
                        && e.origin_menu.is_none_or(|t| !ui.menu_cancelled(t))
                        && e.suspended_input_token
                            .is_none_or(|t| !ui.editor_cancelled(t))
                })
        })
    }
    pub(super) fn clocks(&self) -> bool {
        self.ownership()
            && self.ui.upgrade().is_some_and(|ui| {
                ui.latest_epoch() == self.epoch && ui.latest_intent() == self.intent
            })
    }
    fn storage_live(&self) -> bool {
        // An admitted autosave belongs to this immutable item/draft, not to
        // the following query. Cancel/hide/parent retirement still revoke it.
        Instant::now() < self.deadline
            && self.ownership()
            && self.draft_live.as_ref().is_none_or(|live| live())
    }
    pub(super) fn live(&self) -> bool {
        Instant::now() < self.deadline && self.clocks()
    }
}
pub(super) enum ConfigContext {
    Watch,
    WatchThenCli(crate::control::Envelope),
    Cli(crate::control::Envelope),
    Native(std::sync::Arc<ConfigOrigin>),
}
impl SharedState {
    pub(super) fn config_busy(&self) -> bool {
        self.writer.as_ref().is_some_and(|w| w.busy())
    }
    pub(super) fn queue_reload(
        &mut self,
        context: ConfigContext,
        live: crate::execution::Live,
        force: bool,
    ) -> Result<(), String> {
        let writer = self
            .writer
            .as_mut()
            .ok_or("Configuration writer unavailable.")?;
        writer.start(&self.configuration, live, force, ConfigPayload::reload)?;
        self.config_context = Some(context);
        Ok(())
    }
    pub(super) fn admit_cli_reload(&mut self, request: crate::control::Envelope) {
        if !request.context.is_live() {
            let response=request.context.cancel_response();
            let _=request.respond(response); return;
        }
        if request.value["configPath"].as_str().is_some_and(|p|std::path::Path::new(p)!=self.configuration.file) {
            let _=request.respond(json!({"ok":false,"error":"Configuration folder differs from the running app. Restart Ruycast to use the selected folder."}));return;
        }
        if self.config_busy() {
            if matches!(self.config_context,Some(ConfigContext::Watch)) {
                self.config_context=Some(ConfigContext::WatchThenCli(request));
            } else {
                let _=request.respond(json!({"ok":false,"error":"Configuration is being updated. Try again."}));
            }
            return;
        }
        let check=request.context.clone();
        let publication=request.context.configuration_publication();
        let result=self.writer.as_mut().expect("runtime writer").start(&self.configuration,Arc::new(move||check.is_live()),false,move|store|{store.bind_publication(publication);ConfigPayload::reload(store)});
        if let Err(error)=result {let _=request.respond(json!({"ok":false,"error":error}));} else {self.config_context=Some(ConfigContext::Cli(request));}
    }
    pub(super) fn cancel_configuration_reply(&mut self, deliveries: &mut Vec<mpsc::Receiver<bool>>) {
        if let Some(ConfigContext::Cli(request)|ConfigContext::WatchThenCli(request))=self.config_context.take() {
            let response=request.context.cancel_response();
            deliveries.push(request.respond(response));
        }
    }
    pub(super) fn configuration_changed(&mut self) {
        // A delayed observer notice may describe bytes already adopted by an
        // explicit reload. Do not start a redundant writer over fresh requests.
        if !self.config_busy() && !self.config_dirty && self.configuration.last_error.is_none() && !self.configuration.needs_effects()
            && self.configuration.snapshot_is_current(Some(32_000_000)) == Ok(true)
        {
            return;
        }
        self.config_dirty = true;
        if !self.config_busy()
            && self.queue_reload(ConfigContext::Watch, Arc::new(|| true), false).is_ok()
        {
            self.config_dirty = false;
        }
    }
    pub(super) fn reload_watched(&mut self) -> Result<bool, String> {
        if self.config_busy() || self.config_dirty {
            return Err("Configuration is being updated. Try again.".into());
        }
        if self.writer.as_ref().is_some_and(|w| w.has_keyboard()) {
            if self.configuration.snapshot_is_current(Some(32_000_000))?
                && !self.configuration.needs_effects()
            {
                return Ok(false);
            }
            self.queue_reload(
                ConfigContext::Watch,
                Arc::new(|| true),
                self.configuration.needs_effects(),
            )?;
            return Err("Configuration is being updated. Try again.".into());
        }
        self.configuration.reload_limited(Some(32_000_000))
    }
}
pub(super) fn saved_warning(receipt: crate::profile::SaveReceipt) -> Option<String> {
    receipt.warning.map(|warning| {
        if receipt.durable {
            warning
        } else {
            format!("Saved, but disk confirmation failed: {warning}")
        }
    })
}
pub(super) fn start_configuration_edit(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    deadline: Instant,
    work: impl FnOnce(
            &mut crate::profile::ConfigStore,
            &mut crate::actions::Editing,
            &crate::app_choice::Choices,
            crate::execution::Live,
        ) -> Result<(Option<String>, ConfigAfter), String>
        + Send
        + 'static,
) -> Result<(), String> {
    let origin = Arc::new(ConfigOrigin {
        draft_live: window.editing.liveness_guard(),
        ui: Arc::downgrade(ui),
        epoch: ui.latest_epoch(),
        intent: ui.latest_intent(),
        dismissal: ui.latest_dismissal(),
        deadline,
        before: window.editing.view(),
    });
    let check = origin.clone();
    let live: crate::execution::Live = Arc::new(move || check.storage_live());
    let work_guard = origin.clone();
    let work_live: crate::execution::Live =
        Arc::new(move || work_guard.storage_live() && work_guard.clocks());
    let mut editing = window.editing.clone();
    let apps = state.app_choices.clone();
    state
        .writer
        .as_mut()
        .ok_or("Configuration writer unavailable.")?
        .start(&state.configuration, live, false, move |store| {
            let (warning, after, error) = match work(store, &mut editing, &apps, work_live) {
                Ok((warning, after)) => (warning, after, None),
                Err(error) => {
                    editing.fail(error.clone());
                    (None, ConfigAfter::None, Some(error))
                }
            };
            editing.set_saving(false);
            Ok(ConfigPayload {
                editing: Some(editing),
                warning,
                error,
                after,
                response: None,
            })
        })?;
    window.editing.set_saving(true);
    state.config_context = Some(ConfigContext::Native(origin));
    Ok(())
}
pub(super) fn finish_configuration(
    state: &mut SharedState,
    palette: &mut WindowRuntime,
    management: &mut WindowRuntime,
) {
    let completed = state.writer.as_mut().and_then(|w| w.take());
    if let Some(completed) = completed {
        let context = state.config_context.take();
        let uncertain = completed.uncertain
            || (completed.published || completed.retention.is_some())
                && match &completed.result {
                    Err(_) => true,
                    Ok(p) => p.error.is_some(),
                };
        state.configuration = completed.store;
        if uncertain {
            state.config_dirty = true;
            state.configuration.require_reconciliation();
            state.configuration.last_error =
                Some("Configuration may have been saved. Reload it before trying again.".into());
        }
        let accepted = !uncertain && completed.result.as_ref().is_ok_and(|p| p.error.is_none());
        if accepted {
            state.publish_capture();
            if let Some(writer) = &state.writer { writer.retention_phase().store(false, std::sync::atomic::Ordering::SeqCst); }
        }
        if let Some(store) = &mut state.clipboard {
            if let Some(receipt) = completed.retention {
                if !receipt.durable {
                    store.warning = receipt.warning;
                    store.cleanup_error = Some("Clipboard publication durability is unconfirmed; assets retained.".into());
                }
            }
            if accepted {
                // Includes explicit unchanged reload: retry cleanup once here,
                // rather than waiting for the periodic minute or each UI tick.
                // Re-read under the existing lock; never adopt a worker's stale
                // in-memory history over captures accepted in the meantime.
                let confirm = store.warning.is_some();
                if let Err(error) = store.reconcile_settings(&state.configuration.current().clipboard, confirm, || true) {
                    store.cleanup_error = Some(error);
                }
            }
        }
        if let Some(keyboard) = &state.keyboard {
            keyboard.accept_refused(state.configuration.recovery().is_some());
            keyboard.confirm_keywords(if uncertain {
                0
            } else {
                state.configuration.keyboard_generation()
            });
        }
        palette.sync(state);
        management.sync(state);
        match context {
            Some(ConfigContext::Cli(request)) => {
                let mut response = match completed.result {
                    Ok(payload) => payload.response.unwrap_or_else(|| json!({"ok":true})),
                    Err(error) => json!({"ok":false,"error":error}),
                };
                if let Some(lost) = state.lost_hotkeys() {
                    if let Some(warnings) = response.pointer_mut("/result/hotkeyWarnings").and_then(Value::as_array_mut) {
                        warnings.push(json!(lost));
                    }
                }
                response["configurationWrite"] =
                    json!({"published":completed.published,"outcomeUncertain":completed.uncertain});
                response["keyboardActivationPending"] = json!(state.configuration.needs_effects());
                response["configurationWarning"] = json!(state.configuration.last_error);
                response["configurationReconciliationRequired"] =
                    json!(uncertain || state.configuration.needs_effects());
                response["clipboardWarning"] = json!(state.clipboard.as_ref().and_then(|s|s.warning.as_ref()));
                response["clipboardCleanupError"] = json!(state.clipboard.as_ref().and_then(|s|s.cleanup_error.as_ref()));
                if uncertain {
                    response["error"] = json!(format!(
                        "Configuration may have been saved. Reload it before trying again. {}",
                        response["error"].as_str().unwrap_or("")
                    ));
                }
                let _ = request.respond(response);
            }
            Some(ConfigContext::Native(origin)) => {
                if let Some(ui) = origin.ui.upgrade() {
                    let window = if ui.is_management {
                        &mut *management
                    } else {
                        &mut *palette
                    };
                    let mut current = window.editing.view();
                    if let Some(view) = current.as_mut() {
                        view.saving = false;
                    }
                    let same = current == origin.before;
                    if same {
                        window.editing.set_saving(false);
                    }
                    if same && origin.ownership() {
                        match completed.result {
                            Ok(payload) => {
                                if let Some(mut editing) = payload.editing {
                                    let resumes_owned_input = origin
                                        .before
                                        .as_ref()
                                        .and_then(|v| v.suspended_input_token)
                                        .is_some_and(|parent| {
                                            !ui.editor_cancelled(parent)
                                                && editing.view().is_some_and(|v| {
                                                    v.resumed_input_from == Some(parent)
                                                })
                                        });
                                    // Closing/acknowledging a saved form survives slow
                                    // owner delivery. Opening a different form does not.
                                    if !origin.live()
                                        && !resumes_owned_input
                                        && editing.token().is_some()
                                        && editing.token()
                                            != origin.before.as_ref().map(|v| v.token)
                                    {
                                        editing.cancel_all();
                                    }
                                    window.editing = editing;
                                }
                                window.message = [
                                    payload.warning.unwrap_or_default(),
                                    payload.error.unwrap_or_default(),
                                ]
                                .into_iter()
                                .filter(|v| !v.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n");
                                if uncertain {
                                    window.message=format!("Changes may have been saved. Check configuration before trying again. {}",window.message);
                                }
                                if let ConfigAfter::Offer(offer) = &payload.after {
                                    window.hotkey_offer = Some(offer.clone());
                                }
                                if origin.live() {
                                    let result = match payload.after {
                                        ConfigAfter::None | ConfigAfter::Offer(_) => Ok(None),
                                        ConfigAfter::Navigate { kind, value } => {
                                            window.session.actions_open = false;
                                            let r = window.navigate_library(state, &kind, &value);
                                            ui.adopt_query(&window.session.query, window.epoch);
                                            r.map(|_| None)
                                        }
                                        ConfigAfter::Named {
                                            name,
                                            origin: parent,
                                        } => {
                                            let r = perform_named(
                                                state,
                                                window,
                                                &name,
                                                &ui,
                                                None,
                                                origin.dismissal,
                                                origin.deadline,
                                            );
                                            window.editing.bind_origin_inline(parent);
                                            r
                                        }
                                        ConfigAfter::Select(id) => {
                                            let row =
                                                window.session.rows().position(|c| c.id == id);
                                            window.session.select_row(row);
                                            Ok(None)
                                        }
                                        ConfigAfter::Notify(text, undo) => {
                                            window.notify(text, true);
                                            window.offer_undo(undo);
                                            Ok(None)
                                        }
                                    };
                                    if let Err(error) = result {
                                        window.editing.fail(error.clone());
                                        window.message = error;
                                    }
                                }
                            }
                            Err(error) => {
                                window.editing.fail(error.clone());
                                window.message = error;
                            }
                        }
                    } else if same && completed.published {
                        window.editing.cancel_all();
                    }
                    window.sync(state);
                }
            }
            Some(ConfigContext::WatchThenCli(request)) => state.admit_cli_reload(request),
            Some(ConfigContext::Watch) | None => {}
        }
    }
    if state.config_dirty
        && !state.config_busy()
        && state
            .queue_reload(
                ConfigContext::Watch,
                Arc::new(|| true),
                state.configuration.needs_effects(),
            )
            .is_ok()
    {
        state.config_dirty = false;
    }
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    #[test]
    fn unchanged_late_configuration_notice_keeps_fresh_admission_available() {
        let (_temp, mut state, mut management, _, _) = setup();
        let mut control = install_writer(&mut state);
        state.queue_reload(ConfigContext::Watch, Arc::new(||true), false).unwrap();
        settle(&mut state, &mut management);
        assert!(state.configuration.snapshot_is_current(Some(32_000_000)).unwrap());
        assert!(!state.configuration.needs_effects());
        let revision = state.configuration.revision;
        state.configuration_changed();
        let fresh = state.reload_watched();
        // Harvest the real worker even on the causal old-body failure.
        settle(&mut state, &mut management);
        control.stop();
        assert!(fresh.is_ok(), "A byte-identical delayed notice must not revoke fresh admission: {fresh:?}");
        assert_eq!(state.configuration.revision, revision);
    }
    #[test]
    fn late_configuration_notice_retains_changed_invalid_and_pending_reconciliation() {
        for scenario in ["changed", "invalid", "missing", "effects", "dirty", "busy"] {
            let (_temp, mut state, mut management, _, _) = setup();
            let mut control = install_writer(&mut state);
            match scenario {
                "changed" => {
                    let mut value = serde_json::to_value(state.configuration.current()).unwrap();
                    value["commands"][0]["title"] = json!("Own changed command");
                    std::fs::write(&state.configuration.file, serde_json::to_vec(&value).unwrap()).unwrap();
                }
                "invalid" => std::fs::write(&state.configuration.file, b"{").unwrap(),
                "missing" => std::fs::remove_file(&state.configuration.file).unwrap(),
                "effects" => state.configuration.require_reconciliation(),
                "dirty" => state.config_dirty = true,
                "busy" => state.queue_reload(ConfigContext::Watch, Arc::new(||true), false).unwrap(),
                _ => unreachable!(),
            }
            state.configuration_changed();
            assert!(state.config_busy(), "{scenario} must retain the existing writer path");
            assert!(state.reload_watched().is_err(), "{scenario} must not gain premature admission");
            settle(&mut state, &mut management);
            if scenario == "changed" {
                assert_eq!(state.configuration.current().commands[0].title, "Own changed command");
            }
            if matches!(scenario, "invalid" | "missing") {
                assert!(state.configuration.last_error.is_some());
            }
            control.stop();
        }
    }
    #[test]
    fn same_snapshot_notice_recovers_real_invalid_selector_error() {
        let (_temp, mut state, mut management, _, _) = setup();
        let mut control = install_writer(&mut state);
        let revision = state.configuration.revision;
        let selector = state.configuration.paths.root.join("config-location.json");
        std::fs::write(&selector, vec![b' '; 1_000_001]).unwrap();
        state.configuration_changed();
        settle(&mut state, &mut management);
        assert!(state.configuration.last_error.is_some(), "The real oversized selector must fail before recovery");
        assert_eq!(state.configuration.revision, revision);
        std::fs::write(&selector, serde_json::to_vec(&json!({"directory":state.configuration.paths.root})).unwrap()).unwrap();
        assert!(state.configuration.snapshot_is_current(Some(32_000_000)).unwrap());
        assert!(!state.configuration.needs_effects());
        assert!(!state.config_busy() && !state.config_dirty);
        state.configuration_changed();
        settle(&mut state, &mut management);
        control.stop();
        assert!(state.configuration.last_error.is_none(), "A successful same-snapshot reload must clear the previous real selector error");
        assert_eq!(state.configuration.revision, revision);
    }
    #[test]
    fn accepted_configuration_publishes_capture_policy_before_releasing_admission() {
        let (_temp, mut state, mut management, _, _) = setup();
        let (services, _server) = crate::main_services::channel();
        let port = services.clipboard_capture.clone();
        port.publish(&state.configuration.current().clipboard, false);
        state.services = Some(services);
        let mut control = install_writer(&mut state);
        let writer = state.writer.as_mut().unwrap();
        writer.bind_capture(&port);
        let mut store = crate::clipboard_history::Store::open_with_retention(
            &state.configuration.paths.root,
            &state.configuration.current().clipboard,
            writer.retention_phase(),
        ).unwrap();
        store.pause(true, ||true).unwrap();
        state.clipboard = Some(store);
        let mut candidate = serde_json::to_value(state.configuration.current()).unwrap();
        candidate["clipboard"]["enabled"] = json!(false);
        candidate["clipboard"]["excludedApps"] = json!(["dev.fixture.private"]);
        std::fs::write(&state.configuration.file, serde_json::to_vec(&candidate).unwrap()).unwrap();
        state.queue_reload(ConfigContext::Watch, Arc::new(||true), false).unwrap();
        settle(&mut state, &mut management);
        assert!(!port.admission_busy());
        let policy = port.policy().unwrap();
        assert!(!policy.settings.enabled);
        assert_eq!(policy.settings.excluded_apps, ["dev.fixture.private"]);
        assert!(policy.paused);
        control.stop();
    }
    #[test]
    fn configuration_origin_rejects_already_cancelled_parent_or_menu() {
        for menu in [false, true] {
            let (_temp, _state, mut window, ui, _) = setup();
            let parent = window.editing.token().unwrap();
            if menu {
                window.editing.bind_origin_menu(Some(parent));
            } else {
                window.editing.bind_origin_inline(Some(parent));
            }
            // Preserve a live child token above the separately revoked parent.
            let mut before = window.editing.view().unwrap();
            before.token += 1;
            ui.action(if menu {
                Action::CloseActions { token: parent }
            } else {
                Action::CancelEditor { token: parent }
            });
            let origin = ConfigOrigin {
                draft_live: None,
                ui: Arc::downgrade(&ui),
                epoch: ui.latest_epoch(),
                intent: ui.latest_intent(),
                dismissal: ui.latest_dismissal(),
                deadline: Instant::now() + Duration::from_secs(1),
                before: Some(before),
            };
            assert!(!origin.clocks());
        }
    }
    #[test]
    fn expired_owner_delivery_acknowledges_save_but_never_presents_worker_followup() {
        let (_temp, mut state, mut window, ui, _) = setup();
        let _server = install_writer(&mut state);
        let token = window.editing.token().unwrap();
        let deadline = Instant::now() + Duration::from_millis(200);
        let (entered, wait) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        start_configuration_edit(
            &mut state,
            &mut window,
            &ui,
            deadline,
            move |store, editing, apps, _| {
                editing.update_draft(token, 1, Some("before-expiry".into()), None);
                let receipt = editing.save_with_apps(store, token, None, None, apps)?;
                editing.create(store, "snippet", None)?;
                entered.send(()).unwrap();
                hold.recv().unwrap();
                Ok((receipt.warning, ConfigAfter::None))
            },
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(
            deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(2),
        );
        release.send(()).unwrap();
        settle(&mut state, &mut window);
        assert!(window.editing.token().is_none());
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["before-expiry"]
        );
    }
    #[test]
    fn expired_child_save_restores_exact_owned_input_value() {
        let (_temp, mut state, mut window, ui, _) = setup();
        window.editing.cancel_all();
        let command = state
            .configuration
            .current()
            .commands
            .iter()
            .find(|c| c.id == "app.finder")
            .unwrap()
            .clone();
        window
            .editing
            .open(&state.configuration, &command, crate::actions::Mode::Input);
        let input = window.editing.token().unwrap();
        window
            .editing
            .update_input(input, 1, "PRIVATE typed value Ω")
            .unwrap();
        window
            .editing
            .edit_input(&mut state.configuration, crate::actions::Mode::Alias)
            .unwrap();
        let child = window.editing.token().unwrap();
        let _server = install_writer(&mut state);
        let deadline = Instant::now() + Duration::from_millis(200);
        let (entered, wait) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        start_configuration_edit(
            &mut state,
            &mut window,
            &ui,
            deadline,
            move |store, editing, apps, _| {
                editing.update_draft(child, 1, Some("owned-child".into()), None);
                let receipt = editing.save_with_apps(store, child, None, None, apps)?;
                entered.send(()).unwrap();
                hold.recv().unwrap();
                Ok((receipt.warning, ConfigAfter::None))
            },
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(
            deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(2),
        );
        release.send(()).unwrap();
        settle(&mut state, &mut window);
        let resumed = window.editing.view().unwrap();
        assert_eq!(resumed.resumed_input_from, Some(input));
        assert_eq!(resumed.command["input"], "PRIVATE typed value Ω");
        assert_ne!(resumed.token, input);
        assert_ne!(resumed.token, child);
    }
    #[test]
    fn query_change_preserves_owned_autosave_but_denies_stale_second_write() {
        let (_temp, mut state, mut window, ui, _) = setup();
        let _server = install_writer(&mut state);
        let token = window.editing.token().unwrap();
        let (entered, wait) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        start_configuration_edit(
            &mut state,
            &mut window,
            &ui,
            Instant::now() + Duration::from_secs(2),
            move |store, editing, apps, followup_live| {
                entered.send(()).unwrap();
                hold.recv().unwrap();
                editing.update_draft(token, 1, Some("query-saved".into()), None);
                let receipt = editing.save_with_apps(store, token, None, None, apps)?;
                if followup_live() {
                    let second = store
                        .current()
                        .commands
                        .iter()
                        .find(|c| c.id == "app.safari")
                        .unwrap()
                        .clone();
                    crate::actions::set_enabled(store, &second, false)?;
                }
                Ok((receipt.warning, ConfigAfter::None))
            },
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        ui.query("safari");
        process_inputs(&mut state, &mut window, &ui);
        release.send(()).unwrap();
        settle(&mut state, &mut window);
        assert_eq!(window.session.query, "safari");
        assert!(window.editing.token().is_none());
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["query-saved"]
        );
        assert_ne!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.safari")
                .unwrap()
                .enabled,
            Some(false)
        );
    }
    #[test]
    fn direct_owner_replacement_revokes_prepublication_without_needing_ui_cancel() {
        let (_temp, mut state, mut window, ui, _) = setup();
        let _server = install_writer(&mut state);
        let before = state.configuration.snapshot().to_vec();
        let token = window.editing.token().unwrap();
        let (entered, wait) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        start_configuration_edit(
            &mut state,
            &mut window,
            &ui,
            Instant::now() + Duration::from_secs(2),
            move |store, editing, apps, _| {
                entered.send(()).unwrap();
                hold.recv().unwrap();
                editing.update_draft(token, 1, Some("must-not-save".into()), None);
                let receipt = editing.save_with_apps(store, token, None, None, apps)?;
                Ok((receipt.warning, ConfigAfter::None))
            },
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        window.editing.cancel_all();
        window
            .editing
            .create(&state.configuration, "url", None)
            .unwrap();
        let newer = window.editing.view().unwrap();
        assert!(!ui.editor_cancelled(token));
        release.send(()).unwrap();
        settle(&mut state, &mut window);
        assert_eq!(window.editing.view().unwrap(), newer);
        assert_eq!(std::fs::read(&state.configuration.file).unwrap(), before);
    }
    #[test]
    fn save_editor_uses_writer_and_adopts_saved_alias_without_reopening_form() {
        let (_temp, mut state, mut window, ui, _) = setup();
        let _server = install_writer(&mut state);
        let token = window.editing.token().unwrap();
        ui.save_editor(token, Some("fast-finder".into()), None, None);
        process_inputs(&mut state, &mut window, &ui);
        assert!(state.config_busy());
        assert!(window.editing.is_saving());
        settle(&mut state, &mut window);
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["fast-finder"]
        );
        assert!(window.editing.token().is_none());
    }
    #[test]
    fn save_behind_held_internal_watch_preserves_admission_cancel_and_expiry() {
        for outcome in ["save", "cancel", "expire"] {
            let (_temp, mut state, mut window, ui, _) = setup();
            let _server = install_writer(&mut state);
            let token = window.editing.token().unwrap();
            let before = std::fs::read(&state.configuration.file).unwrap();
            let (entered, entry) = mpsc::channel();
            let (release, released) = mpsc::channel();
            state
                .writer
                .as_mut()
                .unwrap()
                .start(
                    &state.configuration,
                    Arc::new(|| true),
                    false,
                    move |store| {
                        entered.send(()).unwrap();
                        released.recv().unwrap();
                        ConfigPayload::reload(store)
                    },
                )
                .unwrap();
            state.config_context = Some(ConfigContext::Watch);
            entry.recv_timeout(Duration::from_secs(2)).unwrap();
            ui.save_editor(token, Some("after-watch".into()), None, None);
            let intent = ui.latest_intent();
            process_inputs(&mut state, &mut window, &ui);
            assert!(window.deferred_save.is_some());
            assert!(window.editing.is_saving());
            assert_eq!(std::fs::read(&state.configuration.file).unwrap(), before);
            // No sleeps or eventual race: the watch is positively held now.
            if outcome == "cancel" {
                ui.action(Action::CancelEditor { token });
                process_inputs(&mut state, &mut window, &ui);
                assert!(window.deferred_save.is_none());
            } else if outcome == "expire" {
                window.deferred_save.as_mut().unwrap().deadline = Instant::now();
                process_inputs(&mut state, &mut window, &ui);
                assert!(window.deferred_save.is_none());
                assert!(!window.editing.is_saving());
                assert!(window.editing.view().unwrap().error.contains("expired"));
            }
            release.send(()).unwrap();
            settle(&mut state, &mut window);
            process_inputs(&mut state, &mut window, &ui);
            settle(&mut state, &mut window);
            assert!(window.deferred_save.is_none());
            if outcome == "save" {
                assert!(window.editing.token().is_none());
                assert_eq!(
                    ui.latest_intent(),
                    intent,
                    "replay must not mint another UI intent"
                );
                assert_eq!(
                    state
                        .configuration
                        .current()
                        .commands
                        .iter()
                        .find(|c| c.id == "app.finder")
                        .unwrap()
                        .aliases,
                    ["after-watch"]
                );
            } else {
                assert_eq!(std::fs::read(&state.configuration.file).unwrap(), before);
            }
        }
    }
    #[test]
    fn inline_transition_saves_previous_then_opens_distinct_followup_token() {
        let (_temp, mut state, mut window, ui, target) = setup();
        let _server = install_writer(&mut state);
        let token = window.editing.token().unwrap();
        ui.begin_inline(
            target,
            crate::actions::Mode::Alias,
            Some((token, Some("first-alias".into()), None)),
        );
        process_inputs(&mut state, &mut window, &ui);
        assert!(window.editing.is_saving());
        settle(&mut state, &mut window);
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["first-alias"]
        );
        let next = window.editing.view().unwrap();
        assert_ne!(next.token, token);
        assert_eq!(next.title, "Safari");
        assert!(!next.saving);
    }
    #[test]
    fn checkbox_after_inline_save_keeps_both_published_changes() {
        let (_temp, mut state, mut window, ui, target) = setup();
        let _server = install_writer(&mut state);
        let token = window.editing.token().unwrap();
        ui.set_enabled(
            target,
            true,
            false,
            Some((token, Some("finder-first".into()), None)),
        );
        process_inputs(&mut state, &mut window, &ui);
        settle(&mut state, &mut window);
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["finder-first"]
        );
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.safari")
                .unwrap()
                .enabled,
            Some(false)
        );
        assert!(window.editing.token().is_none());
    }
    #[test]
    fn published_late_completion_preserves_new_editor_and_never_reuses_worker_token() {
        let (_temp, mut state, mut window, ui, _) = setup();
        let _server = install_writer(&mut state);
        let old = window.editing.token().unwrap();
        let (entered, wait) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        start_configuration_edit(
            &mut state,
            &mut window,
            &ui,
            Instant::now() + Duration::from_secs(3),
            move |store, editing, apps, _| {
                editing.update_draft(old, 1, Some("persisted".into()), None);
                let receipt = editing.save_with_apps(store, old, None, None, apps)?;
                editing.create(store, "snippet", None)?;
                entered.send(editing.token().unwrap()).unwrap();
                hold.recv().unwrap();
                Ok((receipt.warning, ConfigAfter::None))
            },
        )
        .unwrap();
        let discarded = wait.recv_timeout(Duration::from_secs(2)).unwrap();
        ui.action(Action::CancelEditor { token: old });
        process_inputs(&mut state, &mut window, &ui);
        window
            .editing
            .create(&state.configuration, "url", None)
            .unwrap();
        let newer = window.editing.view().unwrap();
        assert!(newer.token > discarded);
        release.send(()).unwrap();
        settle(&mut state, &mut window);
        assert_eq!(window.editing.view().unwrap(), newer);
        assert_eq!(
            state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| c.id == "app.finder")
                .unwrap()
                .aliases,
            ["persisted"]
        );
    }
}
