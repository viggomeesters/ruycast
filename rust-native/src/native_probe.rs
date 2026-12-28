//! What the tests of the hidden windows can ask and do. Never in the app itself.
use super::*;
#[path = "native_probe_forms.rs"]
mod forms;
#[path = "native_probe_keys.rs"]
mod keys;
#[path = "native_probe_pages.rs"]
mod pages;
#[path = "native_probe_recorder.rs"]
mod recorder;
#[path = "native_probe_runs.rs"]
mod runs;

pub(super) fn native_probe(
    controller: &Controller,
    connection: &std::sync::Arc<ruycast_native::connected::Connection>,
    request: &serde_json::Value,
) -> serde_json::Value {
    // Called only by the feature-gated hidden runtime. No global events,
    // external services, personal/general clipboard access or arbitrary output
    // path is offered. Fixed snippet controls affect only its owned named
    // board and synthetic foreground PID behind the complete SDK stamp.
    let groups = [keys::probe, forms::probe, recorder::probe, pages::probe, runs::probe];
    let known = groups.iter().map(|probe| probe(controller, connection, request)).find(|answer| answer.as_ref().err().is_none_or(|error| error != UNKNOWN));
    let result = match (known, request["action"].as_str()) {
        (Some(answer), _) => answer,
        (None, Some("read")) => read(controller, connection),
        (None, _) => Err(UNKNOWN.into()),
    };
    result.unwrap_or_else(|error| serde_json::json!({"ok":false,"error":error}))
}
pub(super) const UNKNOWN: &str = "Unknown native probe action";
/// What the window shows now, which is also the answer to most actions.
pub(super) fn read(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    let menu_controls=state.surface.actions.buttons().iter().filter(|b|!b.isHidden() && !state.surface.actions.view.isHidden()).map(|button|{
        let frame=button.frame();
        let content=state.panel.contentView();
        let center=content.as_ref().map(|v|v.convertPoint_fromView(NSPoint::new(button.bounds().size.width/2.,button.bounds().size.height/2.),Some(button)));
        let hit=content.as_ref().zip(center).and_then(|(v,p)|v.hitTest(p)).is_some_and(|h|std::ptr::eq::<objc2::runtime::AnyObject>(&*h as *const _ as *const _,&**button as *const _ as *const _));
        let inside=content.as_ref().zip(center).is_some_and(|(v,p)|{let b=v.bounds();p.x>=b.origin.x&&p.y>=b.origin.y&&p.x<b.origin.x+b.size.width&&p.y<b.origin.y+b.size.height});
        serde_json::json!({"title":button.title().to_string(),"frame":[frame.origin.x,frame.origin.y,frame.size.width,frame.size.height],"hit":hit,"inside":inside})
    }).collect::<Vec<_>>();
    let mut response = serde_json::json!({"ok":true,"result":{"rows":state.table.numberOfRows(),"selectedRow":state.table.selectedRow(),"selectedId":state.session.borrow().selected().map(|row|row.id.to_string()),"actionSelection":state.session.borrow().surface().menu.selected,"menuControls":menu_controls,"responderMenu":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*state.surface.actions.view as *const _ as *const _) || state.surface.actions.focused()),"responderSearch":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*state.input as *const _ as *const _) || r.downcast_ref::<NSTextView>().and_then(|t|t.delegate()).is_some_and(|d|std::ptr::eq::<objc2::runtime::AnyObject>(&*d as *const _ as *const _,&*state.input as *const _ as *const _))),"input":state.input.stringValue().to_string(),"modelQuery":state.session.borrow().query(),"scriptResult":state.session.borrow().script_result(),"resultPanel":state.result_panel.probe(),"appearance":state.panel.effectiveAppearance().name().to_string(),"explicitAppearance":state.panel.appearance().map(|a|a.name().to_string()),"windowShown":state.panel.isVisible(),"blockedOrders":state.panel.ivars().blocked_orders.get(),"orderingAllowed":state.panel.ivars().ordering_allowed,"hiddenVisibilityRepairs":state.panel.ivars().hidden_repairs.get(),"lastHiddenVisibilityRepair":state.panel.ivars().last_hidden_repair.borrow().clone(),"windowKey":state.panel.isKeyWindow(),"windowMain":state.panel.isMainWindow(),"prefillTestRuns":connection.test_prefill_runs(),"actionsVisible":!state.surface.actions.view.isHidden(),"actionLabels":state.surface.actions.buttons().iter().filter(|b|!b.isHidden() && !state.surface.actions.view.isHidden()).map(|b|b.title().to_string()).collect::<Vec<_>>(),"actionShortcuts":state.surface.actions.keys(),"formVisible":!state.surface.form.isHidden(),"saveEnabled":state.surface.save.isEnabled(),"runInputInline":state.session.borrow().surface().editor.is_some_and(|e|e.run_inline),"inlineVisible":state.surface.inline_visible.get(),"aliasValue":state.surface.alias.stringValue().to_string(),"recording":state.surface.record.recording(),"recordingPreparing":state.surface.record.preparing(),"editorSaving":state.session.borrow().editor_saving(),"editorRequestPending":state.surface.pending.get().is_some(),"commandScrollY":state.surface.command.scroll.contentView().bounds().origin.y,"commandScrollMaxY":state.surface.command.scroll.documentView().map(|v|(v.frame().size.height-state.surface.command.scroll.contentView().bounds().size.height).max(0.)),"editorToken":state.session.borrow().surface().editor.map(|e|e.token),"editorId":state.session.borrow().surface().editor.map(|e|e.id),"screenText":screen_text(controller),"accessibilityText":accessibility_text(controller)}});
    let recorder = serde_json::json!({"recorderResponder":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*state.surface.record as *const _ as *const _)),"recorderAccessibilityLabel":NSAccessibilityButton::accessibilityLabel(&**state.surface.record).map(|label|label.to_string()),"recorderAcquireStarts":state.recorder_acquire_starts.get(),"recorderPendingInputs":connection.pending_owned_inputs(),"keyEventHandled":state.key_event_handled.get()});
    response["result"].as_object_mut().expect("Native read object").extend(recorder.as_object().expect("Recorder read object").clone());
    let lifecycle = serde_json::json!({"availableActions":state.session.borrow().surface().items.iter().map(|item|item.title.clone()).collect::<Vec<_>>(),"releasedWhenClosed":state.panel.isReleasedWhenClosed(),"panelOpaque":state.panel.isOpaque(),"panelHasShadow":state.panel.hasShadow(),"panelBackgroundAlpha":state.panel.backgroundColor().alphaComponent(),"panelLevel":state.panel.level(),"movableByWindowBackground":state.panel.isMovableByWindowBackground(),"collectionBehavior":state.panel.collectionBehavior().0,"outsideGeneration":state.outside_generation.get(),"outsideArmed":state.outside.borrow().is_some(),"outsideGlobalInstalled":state.outside.borrow().as_ref().is_some_and(|m|m.global.is_some()),"outsideLocalInstalled":state.outside.borrow().as_ref().is_some_and(|m|m.local.is_some())});
    response["result"].as_object_mut().expect("Native read object").extend(lifecycle.as_object().expect("Lifecycle read object").clone());
    response["result"]["arguments"] = state.surface.arguments.inspect();
    response["result"]["editorAttempt"] = serde_json::json!(state.session.borrow().surface().editor.map(|editor| editor.attempt));
    response["result"]["announced"] = serde_json::json!(state.announced.take());
    Ok(response)
}
pub(super) enum DeferredInputProbe {
    NotApplicable,
    Allowed,
    Refused(serde_json::Value),
}
fn deferred_input_refusal(gate: &str, observed: serde_json::Value) -> DeferredInputProbe {
    DeferredInputProbe::Refused(serde_json::json!({"firstRejectedGate":gate,"observed":observed}))
}
pub(super) fn deferred_input_probe(current: &Controller, connected: &std::sync::Arc<ruycast_native::connected::Connection>, hidden: bool, request: &serde_json::Value) -> DeferredInputProbe {
    let state = current.ivars();
    if !hidden || !state.defer_input_child.get() {
        return DeferredInputProbe::NotApplicable;
    }
    if connected.stop_requested() {
        return deferred_input_refusal("owner-stop-requested", serde_json::json!({"hidden":hidden,"deferInputChild":true,"stopRequested":true}));
    }
    if connected.stopped() {
        return deferred_input_refusal("owner-stopped", serde_json::json!({"hidden":hidden,"deferInputChild":true,"stopped":true}));
    }
    let allowed = match request["action"].as_str() {
        Some("defer-input-child") => request["defer"].as_bool().is_some(),
        Some("run-inline-read" | "run-inline-type" | "run-inline-mark") => true,
        Some("key-event") => request["code"] == 53 && request["flags"] == 0 && request["chars"] == "",
        _ => false,
    };
    if !allowed { return DeferredInputProbe::NotApplicable; }
    let model = state.session.borrow();
    let Model::Live { view, connection } = &*model else {
        return deferred_input_refusal("session-not-live", serde_json::json!({"action":request["action"],"hidden":hidden,"deferInputChild":true}));
    };
    let Some(parent) = view.editor.as_ref() else {
        return deferred_input_refusal("local-editor-missing", serde_json::json!({"action":request["action"],"localRevision":view.revision,"localEpoch":view.epoch,"localDismissal":view.dismissal,"localEditorPresent":false}));
    };
    if !parent.run_inline {
        return deferred_input_refusal("local-editor-not-inline", serde_json::json!({"action":request["action"],"localRevision":view.revision,"localEpoch":view.epoch,"localDismissal":view.dismissal,"localEditorRunInline":false,"localEditorToken":parent.token}));
    }
    if parent.mode != ruycast_native::actions::Mode::Input {
        return deferred_input_refusal("local-editor-not-input", serde_json::json!({"action":request["action"],"localRevision":view.revision,"localEpoch":view.epoch,"localDismissal":view.dismissal,"localEditorRunInline":parent.run_inline,"localEditorToken":parent.token}));
    }
    let physical_input_token = state.run_inline_token.get();
    if physical_input_token != parent.token {
        return deferred_input_refusal("physical-input-token-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"localEpoch":view.epoch,"localDismissal":view.dismissal,"localEditorRunInline":parent.run_inline,"localEditorToken":parent.token,"physicalInputToken":physical_input_token}));
    }
    let next = connected.view();
    let Some(published) = next.editor.as_ref() else {
        return deferred_input_refusal("published-editor-missing", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"physicalInputToken":physical_input_token,"publishedEditorPresent":false}));
    };
    // This fixture deliberately holds publication before presentation. Only
    // observe/cancel/edit its actual still-presented parent; never dispatch an
    // Alias action, Return or another input through an unacknowledged view.
    // The owner may publish another child revision or the fresh resumed Input
    // while this same local field editor remains deliberately unpresented.
    // Bind that published lineage to the held physical parent instead of
    // requiring two independently read publication revisions to stay equal.
    if published.id != parent.id {
        return deferred_input_refusal("published-editor-id-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":false}));
    }
    if published.mode == ruycast_native::actions::Mode::Alias {
        if published.run_inline {
            return deferred_input_refusal("published-alias-is-inline", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"alias","publishedRunInline":true}));
        }
        if published.suspended_input_token != Some(parent.token) {
            return deferred_input_refusal("published-alias-parent-token-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"alias","publishedRunInline":published.run_inline,"publishedSuspendedInputToken":published.suspended_input_token}));
        }
    } else if published.mode == ruycast_native::actions::Mode::Input {
        if !published.run_inline {
            return deferred_input_refusal("published-resume-not-inline", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"input","publishedRunInline":false}));
        }
        if published.token <= parent.token {
            return deferred_input_refusal("published-resume-token-not-newer", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"input","publishedRunInline":published.run_inline}));
        }
        if published.suspended_input_token.is_some() {
            return deferred_input_refusal("published-resume-still-suspended", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"input","publishedRunInline":published.run_inline,"publishedSuspendedInputToken":published.suspended_input_token}));
        }
        if published.resumed_input_from != Some(parent.token) {
            return deferred_input_refusal("published-resume-parent-token-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"publishedMode":"input","publishedRunInline":published.run_inline,"publishedResumedInputFrom":published.resumed_input_from}));
        }
    } else {
        return deferred_input_refusal("published-editor-mode-not-lineage", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true}));
    }
    if !std::sync::Arc::ptr_eq(connection, connected) {
        return deferred_input_refusal("connection-identity-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":false}));
    }
    let applied_revision = connected.applied_revision();
    if view.revision != applied_revision {
        return deferred_input_refusal("local-revision-not-applied", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    if next.revision <= view.revision {
        return deferred_input_refusal("published-revision-not-newer", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    if view.epoch != next.epoch {
        return deferred_input_refusal("local-published-epoch-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    let latest_epoch = connected.latest_epoch();
    if view.epoch != latest_epoch {
        return deferred_input_refusal("local-latest-epoch-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"latestEpoch":latest_epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    if view.dismissal != next.dismissal {
        return deferred_input_refusal("local-published-dismissal-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"latestEpoch":latest_epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    let latest_dismissal = connected.latest_dismissal();
    if view.dismissal != latest_dismissal {
        return deferred_input_refusal("local-latest-dismissal-mismatch", serde_json::json!({"action":request["action"],"localRevision":view.revision,"publishedRevision":next.revision,"appliedRevision":applied_revision,"localEpoch":view.epoch,"publishedEpoch":next.epoch,"latestEpoch":latest_epoch,"localDismissal":view.dismissal,"publishedDismissal":next.dismissal,"latestDismissal":latest_dismissal,"localEditorToken":parent.token,"publishedEditorToken":published.token,"physicalInputToken":physical_input_token,"publishedEditorIdMatches":true,"connectionIdentityMatches":true}));
    }
    DeferredInputProbe::Allowed
}
pub(super) fn acknowledge_probe_view(current: &Controller, connected: &std::sync::Arc<ruycast_native::connected::Connection>, hidden: bool, application: &NSApplication) -> Result<(), String> {
    if connected.stop_requested() || connected.stopped() { return Err("Native owner stopped.".into()); }
    let next = connected.view();
    if next.revision > connected.applied_revision() && !apply_connected_view(current, connected, next, hidden, application) {
        return Err("Native view could not be adopted.".into());
    }
    let latest = connected.view();
    let model = current.ivars().session.borrow();
    let same_model = matches!(&*model, Model::Live { view, connection } if std::sync::Arc::ptr_eq(connection,connected) && view.revision==latest.revision && view.epoch==latest.epoch && view.dismissal==latest.dismissal);
    if !same_model || latest.revision != connected.applied_revision() || latest.epoch < connected.latest_epoch() || latest.dismissal < connected.latest_dismissal() || connected.stop_requested() || connected.stopped() {
        return Err("Native view changed before probe dispatch.".into());
    }
    Ok(())
}
pub(super) struct ShutdownWitness {
    pub(super) owners: Vec<Weak<Controller>>,
    pub(super) client: ruycast_native::keyboard_service::Client,
    pub(super) output: std::path::PathBuf,
}
unsafe extern "C" fn observe_shutdown_sdk(context: *mut std::ffi::c_void) {
    // Complete owned SDK invokes synchronously on main, while the controller
    // retains this Rc. No native keyboard/registry borrow is touched here.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let witness = unsafe { &*context.cast::<ShutdownWitness>() };
        let panels: Vec<_> = witness
            .owners
            .iter()
            .map(|weak| {
                let owner = weak.load().expect("Own shutdown controller");
                let state = owner.ivars();
                let connection_stopped = match &*state.session.borrow() {
                    Model::Live { connection, .. } => connection.stop_requested(),
                    _ => false,
                };
                serde_json::json!({"visible":state.panel.isVisible(),
                "modelVisible":state.session.borrow().visible(),
                "recording":state.surface.record.recording(),
                "preparing":state.surface.record.preparing(),
                "connectionStopped":connection_stopped})
            })
            .collect();
        let proof = serde_json::json!({"mainThread":MainThreadMarker::new().is_some(),
            "running":witness.client.running(), "recording":witness.client.recording(),
            "panels":panels,"pid":std::process::id()});
        std::fs::write(&witness.output, proof.to_string()).expect("Own shutdown witness");
    }));
}
pub(super) fn arm_shutdown_witness(
    owner: &Controller,
    force_visible: bool,
) -> Result<serde_json::Value, String> {
    crate::native_keyboard::fixture_hid(&serde_json::json!({"control":"state"}))?;
    let peer = owner
        .ivars()
        .peer
        .borrow()
        .as_ref()
        .and_then(Weak::load)
        .ok_or("Own peer required")?;
    let client = owner
        .ivars()
        .keyboard
        .borrow()
        .as_ref()
        .cloned()
        .ok_or("Own keyboard required")?;
    let home = std::env::var_os("RUYCAST_KEYBOARD_FIXTURE_HOME").ok_or("Own home required")?;
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"ruycast_hid_fixture_hook".as_ptr()) };
    if symbol.is_null() {
        return Err("Own SDK hook missing".into());
    }
    // Titled AppKit windows may constrain their frame during editor setup.
    // Validate both before any ordering or hook installation.
    for panel in [&*owner.ivars().panel, &*peer.ivars().panel] {
        if panel.ivars().ordering_allowed
            || panel.isVisible()
            || panel.isKeyWindow()
            || panel.isMainWindow()
        {
            return Err("Only hidden prohibited fixture panels may be positioned".into());
        }
    }
    for panel in [&*owner.ivars().panel, &*peer.ivars().panel] {
        panel.setFrameOrigin(NSPoint::new(-20000., -20000.));
        if force_visible {
            panel.fixture_force_visible()?;
        }
    }
    let witness = std::rc::Rc::new(ShutdownWitness {
        owners: vec![Weak::new(owner), Weak::new(&*peer)],
        client,
        output: std::path::PathBuf::from(home).join("shutdown-sdk-witness.json"),
    });
    let hook: unsafe extern "C" fn(
        *const std::ffi::c_char,
        unsafe extern "C" fn(*mut std::ffi::c_void),
        *mut std::ffi::c_void,
    ) = unsafe { std::mem::transmute(symbol) };
    *owner.ivars().shutdown_witness.borrow_mut() = Some(witness.clone());
    unsafe {
        hook(
            c"manager_close".as_ptr(),
            observe_shutdown_sdk,
            std::rc::Rc::as_ptr(&witness).cast_mut().cast(),
        )
    };
    Ok(
        serde_json::json!({"panelsVisible":[owner.ivars().panel.isVisible(),peer.ivars().panel.isVisible()],
        "recordersActive":[owner.ivars().surface.record.active(),peer.ivars().surface.record.active()],
        "mainOrKey":[owner.ivars().panel.isKeyWindow() || owner.ivars().panel.isMainWindow(),peer.ivars().panel.isKeyWindow() || peer.ivars().panel.isMainWindow()]}),
    )
}
// One explicit owned-fixture interleave, never a production dispatch repair.
#[derive(Clone, Copy)]
pub(super) enum AliasGapDispatch { CapturedStale, Acknowledged }
pub(super) struct AliasProbeGap {
    pub(super) dispatch: AliasGapDispatch,
    pub(super) owner: Weak<Controller>,
    pub(super) connection: std::sync::Weak<ruycast_native::connected::Connection>,
    pub(super) directory: std::fs::File,
    pub(super) after_revision: u64,
    pub(super) entered: serde_json::Value,
}
thread_local! {
    static ALIAS_PROBE_GAP: RefCell<Option<AliasProbeGap>> = const { RefCell::new(None) };
    static ALIAS_PROBE_GAP_USED: Cell<bool> = const { Cell::new(false) };
}
pub(super) struct AliasProbeGapCleanup;
impl Drop for AliasProbeGapCleanup {
    fn drop(&mut self) { ALIAS_PROBE_GAP.with(|gap| { gap.borrow_mut().take(); }); }
}
pub(super) fn alias_gap_write(directory: &std::fs::File, name: &std::ffi::CStr, value: &serde_json::Value) -> Result<(), String> {
    use std::{io::Write, os::fd::{AsRawFd, FromRawFd}};
    let bytes = serde_json::to_vec(value).map_err(|_| "Owned gap scalar encoding failed.")?;
    if bytes.len() > 4096 { return Err("Owned gap scalar bound exceeded.".into()); }
    let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW, 0o600) };
    if fd < 0 { return Err("Owned gap witness could not be created.".into()); }
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|_| "Owned gap witness could not be committed.".into())
}
fn alias_gap_release(directory: &std::fs::File) -> Result<bool, String> {
    use std::{io::Read, os::{fd::{AsRawFd, FromRawFd}, unix::fs::MetadataExt}};
    let fd = unsafe { libc::openat(directory.as_raw_fd(), c"alias-main-gap-release".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK) };
    if fd < 0 {
        return if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound { Ok(false) } else { Err("Owned gap release could not be opened.".into()) };
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let metadata = file.metadata().map_err(|_| "Owned gap release metadata unavailable.")?;
    if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() } || metadata.nlink() != 1 || metadata.mode() & 0o077 != 0 || metadata.len() > 16 {
        return Err("Owned gap release is not a private regular marker.".into());
    }
    let mut bytes = Vec::new();
    file.take(17).read_to_end(&mut bytes).map_err(|_| "Owned gap release could not be read.")?;
    if bytes != b"release\n" { return Err("Owned gap release marker differs.".into()); }
    Ok(true)
}
pub(super) fn alias_gap_scalars(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>) -> Result<serde_json::Value, String> {
    let model = controller.ivars().session.borrow();
    let Model::Live { view, connection: owner } = &*model else { return Err("Owned gap requires a connected model.".into()); };
    if !std::sync::Arc::ptr_eq(owner, connection) { return Err("Owned gap connection changed.".into()); }
    let published = connection.view();
    let row = controller.ivars().table.selectedRow();
    let selected = usize::try_from(row).ok().and_then(|i| view.rows.get(i));
    let current = published.selection.and_then(|i| published.rows.get(i));
    Ok(serde_json::json!({"modelRevision":view.revision,"appliedRevision":connection.applied_revision(),"modelEpoch":view.epoch,"modelCatalog":view.catalog_revision,"modelConfig":view.config_revision,"publishedRevision":published.revision,"publishedEpoch":published.epoch,"publishedCatalog":published.catalog_revision,"publishedConfig":published.config_revision,"selectedRow":row,"sameSelectedId":selected.zip(current).is_some_and(|(a,b)|a.id==b.id),"sameQuery":view.query==published.query,"windowShown":controller.ivars().panel.isVisible(),"windowKey":controller.ivars().panel.isKeyWindow(),"windowMain":controller.ivars().panel.isMainWindow()}))
}
pub(super) fn alias_gap_arm(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, dispatch: AliasGapDispatch) -> Result<serde_json::Value, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    if !connection.hidden_tests || connection.is_management || connection.stop_requested() || connection.stopped()
        || !controller.ivars().session.borrow().visible() || controller.ivars().session.borrow().surface().editor.is_some()
        || controller.ivars().panel.isVisible() || controller.ivars().panel.isKeyWindow() || controller.ivars().panel.isMainWindow() {
        return Err("An idle hidden owned launcher is required for this gap.".into());
    }
    let home = std::env::var_os("RUYCAST_WORKSPACE_FIXTURE_HOME").map(std::path::PathBuf::from).ok_or("Owned gap fixture home absent.")?;
    let uid = unsafe { libc::geteuid() };
    let private_dir = |path: &std::path::Path| -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
            && std::fs::canonicalize(path).is_ok_and(|p|p==path)
    };
    let regular = |path: &std::path::Path| -> bool { std::fs::symlink_metadata(path).is_ok_and(|m|m.is_file() && m.uid()==uid && m.nlink()==1 && m.len()<=64) };
    let parent = home.parent().ok_or("Owned gap fixture parent absent.")?;
    if !home.is_absolute() || !private_dir(&home) || !private_dir(parent)
        || !regular(&parent.join(".ruycast-ui-fixture-parent")) || std::fs::read(parent.join(".ruycast-ui-fixture-parent")).ok().as_deref()!=Some(b"owned-ui-fixture-parent-v1") || !regular(&home.join(".ruycast-test-fixture"))
        || !ruycast_native::workspace::fixture_installed(&home)
        || controller.ivars().probe_output.borrow().as_ref().and_then(|p|p.parent()).is_none_or(|p|p!=home.join("p")) {
        return Err("Owned gap requires the existing private marked fixture boundary.".into());
    }
    if ALIAS_PROBE_GAP_USED.with(Cell::get) { return Err("Owned gap is one-shot.".into()); }
    let directory = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW).open(&home).map_err(|_| "Owned gap directory unavailable.")?;
    let scalars = alias_gap_scalars(controller, connection)?;
    alias_gap_write(&directory, c"alias-main-gap-arm.json", &scalars)?;
    ALIAS_PROBE_GAP_USED.with(|used|used.set(true));
    ALIAS_PROBE_GAP.with(|gap| *gap.borrow_mut() = Some(AliasProbeGap { dispatch,owner:Weak::new(controller),connection:std::sync::Arc::downgrade(connection),directory,after_revision:connection.applied_revision(),entered:serde_json::Value::Null }));
    Ok(scalars)
}
pub(super) fn alias_gap_pause(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, hidden: bool, applied: bool) -> Result<Option<AliasProbeGap>, String> {
    if !applied { return Ok(None); }
    let gap = ALIAS_PROBE_GAP.with(|slot| {
        let mut slot = slot.borrow_mut();
        let matches = slot.as_ref().is_some_and(|gap| gap.owner.load().is_some_and(|owner|std::ptr::eq(&*owner,controller)) && gap.connection.upgrade().is_some_and(|owner|std::sync::Arc::ptr_eq(&owner,connection)) && connection.applied_revision()>gap.after_revision);
        if matches {slot.take()} else {None}
    });
    let Some(mut gap) = gap else {return Ok(None)};
    if !hidden || !connection.hidden_tests || connection.stop_requested() || connection.stopped() { return Err("Owned gap owner retired.".into()); }
    gap.entered = alias_gap_scalars(controller, connection)?;
    alias_gap_write(&gap.directory, c"alias-main-gap-entered.json", &gap.entered)?;
    let deadline = std::time::Instant::now()+std::time::Duration::from_secs(4);
    let mut advanced = false;
    let mut queued = false;
    let result = (|| {
        loop {
            if connection.stop_requested() || connection.stopped() {return Err("Owned gap stopped.".to_owned());}
            if std::time::Instant::now()>=deadline {return Err("Owned gap exceeded four seconds.".to_owned());}
            let current = alias_gap_scalars(controller, connection)?;
            if !advanced && current["publishedConfig"].as_u64()>gap.entered["modelConfig"].as_u64() && current["publishedCatalog"].as_u64()>gap.entered["modelCatalog"].as_u64() {
                alias_gap_write(&gap.directory,c"alias-main-gap-advanced.json",&current)?;advanced=true;
            }
            if advanced && !queued && connection.pending_owned_inputs()["native_probes"]==1 {
                alias_gap_write(&gap.directory,c"alias-main-gap-queued.json",&current)?;queued=true;
            }
            if alias_gap_release(&gap.directory)? {
                if !advanced || !queued {return Err("Owned gap released before catalog and queued-probe witnesses.".to_owned());}
                alias_gap_write(&gap.directory,c"alias-main-gap-ended.json",&serde_json::json!({"released":true,"advanced":advanced,"queued":queued}))?;
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    })();
    if let Err(error) = &result {
        // The closed errors below contain no request values, paths or OS data.
        let class=match error.as_str() {
            "Owned gap stopped."=>"stopped",
            "Owned gap exceeded four seconds."=>"deadline",
            "Owned gap release could not be opened."=>"release-open",
            "Owned gap release metadata unavailable."=>"release-metadata",
            "Owned gap release is not a private regular marker."=>"release-shape",
            "Owned gap release could not be read."=>"release-read",
            "Owned gap release marker differs."=>"release-bytes",
            "Owned gap released before catalog and queued-probe witnesses."=>"release-premature",
            _=>"witness-or-owner",
        };
        let _=alias_gap_write(&gap.directory,c"alias-main-gap-ended.json",&serde_json::json!({"released":false,"advanced":advanced,"queued":queued,"stopped":connection.stop_requested(),"errorClass":class}));
    }
    result?;
    Ok(Some(gap))
}
pub(super) fn alias_gap_taken(gap: &AliasProbeGap, controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, requests: &[ruycast_native::control::Envelope]) -> Result<(), String> {
    let alias = requests.iter().filter(|r|r.context.is_live() && r.value["op"]=="native.test" && r.value["action"]=="key-event" && r.value["code"]==43 && r.value["flags"]==((1_u64<<20)|(1_u64<<19)) && r.value["chars"]==",").count();
    let scalars = alias_gap_scalars(controller, connection)?;
    alias_gap_write(&gap.directory,c"alias-main-gap-taken.json",&serde_json::json!({"entered":gap.entered,"beforeDispatch":scalars,"requests":requests.len(),"aliasRequests":alias}))?;
    if requests.len()!=1 || alias!=1 {return Err("Owned gap did not take exactly one live Alias probe.".into());}
    Ok(())
}
/// Runs `steps` one after another while the runtime thread is held. A step waits
/// until the app reached the state in its `when`, not for a time.
pub(super) fn schedule_keyboard_fixture(
    controller: &Controller,
    steps: std::sync::Arc<Vec<serde_json::Value>>,
    index: usize,
    home: std::path::PathBuf,
    profile: std::path::PathBuf,
    deadline: std::time::Instant,
) -> Result<(), String> {
    let owner = Weak::new(controller);
    let timer = crate::main_loop::Timer::new(controller.mtm(), 0.005, move || {
        let Some(owner) = owner.load() else { return };
        owner.guard_callback(|| {
            let client = owner.ivars().keyboard.borrow().as_ref().cloned().expect("Own keyboard client");
            let (step, health) = (&steps[index], client.hook_health());
            let when = &step["when"];
            let ready = profile.join("owner-delay-started").exists()
                && when["forwarded"].as_u64().is_none_or(|count| client.hook_forwarded() >= count)
                && when["on"].as_bool().is_none_or(|on| (health.status == "On") == on);
            let mut next = index;
            if ready {
                let release = step["control"] == "release-owner";
                let result = match step["control"].as_str() {
                    Some("release-owner") => Ok(serde_json::Value::Null),
                    Some("carbon") => crate::native_keyboard::fixture_emit(step["key"].as_u64().unwrap_or(11) as u32, step["modifiers"].as_u64().unwrap_or(256) as u32, None).map(|status| serde_json::json!({"status":status})),
                    _ => crate::native_keyboard::fixture_hid(step),
                };
                let proof = serde_json::json!({"ownerEntered":true,"ownerStillHeld":!profile.join("owner-delay-finished").exists(),"forwarded":client.hook_forwarded(),"hookEpoch":client.hook_epoch(),"health":health,"result":result});
                std::fs::write(home.join(format!("hid-schedule-{index}.json")), proof.to_string()).expect("Own HID schedule witness");
                if release {
                    std::fs::write(profile.join("owner-delay-release"), b"release").expect("Own owner release");
                }
                next += 1;
            }
            // A step that never gets its state leaves no file; the test names it.
            if next < steps.len() && std::time::Instant::now() < deadline {
                schedule_keyboard_fixture(&owner, steps.clone(), next, home.clone(), profile.clone(), deadline).expect("Own keyboard step timer");
            }
        });
    })?;
    controller.ivars().timers.borrow_mut().push(timer);
    Ok(())
}
pub(super) fn fixture_typing_edit(controller: &Controller, query: &str) {
    let input = &controller.ivars().input;
    input.setStringValue(&NSString::from_str(query));
    unsafe {
        let note = NSNotification::notificationWithName_object(
            ns_string!("NSControlTextDidChangeNotification"), Some(&**input),
        );
        let _: () = msg_send![controller, controlTextDidChange: &*note];
    }
    controller.end_selection();
}
pub(super) fn inline_tracking_trace(controller: &Controller, phase: &str) {
    use std::io::Write;
    let state = controller.ivars();
    let path = state
        .probe_output
        .borrow()
        .as_ref()
        .map(|p| p.with_file_name("inline-tracking-trace.jsonl"));
    let Some(path) = path.filter(|p| p.exists()) else {
        return;
    };
    let mode = objc2_core_foundation::CFRunLoop::main()
        .and_then(|r| r.current_mode())
        .map(|m| m.to_string());
    let data = state.session.borrow().surface();
    let event = serde_json::json!({"phase":phase,"mode":mode,"pending":state.surface.pending.get(),"editorToken":data.editor.as_ref().map(|e|e.token),"editorSaving":data.editor.as_ref().is_some_and(|e|e.saving),"inline":state.surface.inline_visible.get()});
    if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(path) {
        let _ = writeln!(file, "{event}");
    }
}
