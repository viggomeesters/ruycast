//! What the tests of the runtime share, and the tests of several parts at once.
use super::*;

pub(super) struct Temp(std::path::PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub(super) fn setup() -> (
    Temp,
    SharedState,
    WindowRuntime,
    Arc<Connection>,
    crate::actions::Target,
) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir()
        .join(format!(
            "ir{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    std::fs::create_dir(&root).unwrap();
    let temp = Temp(root.clone());
    let HostState {
        configuration,
        ranking,
        ..
    } = HostState::open(ProfilePaths::new(root.join("profile"), root, None))
    .unwrap();
    let (execution_tx, _execution_rx) = mpsc::sync_channel(32);
    let activity = crate::activity::Activity::open(&configuration.paths.root).unwrap();
    let mut shared = SharedState {
        recovered_files: vec![],
        outside: Default::default(),
        permissions:crate::permissions::Source::new(true),
        welcome: welcome::Welcome::new(&configuration.paths, false, true),
        weekly: weekly::Weekly::new(&configuration.paths.root, false, true),
        paused: Default::default(),
        clipboard: None,
        reader: Default::default(),
        undo: Default::default(),
        clipboard_queries: None,
        system: system::Shared::new(true, None),
        utility:utilities::State::new(&configuration.paths,true,None,execution_tx.clone()).unwrap(),
        keyboard: None,
        deferred_hotkey: None,
        writer: None,
        config_context: None,
        config_dirty: false,
        app_choices: Default::default(),
        events: execution_tx.clone(),
        fixture: true,
        services: None,
        open_validation_stamp: None,
        execution: crate::execution::Manager::new(
            configuration.paths.home.clone(),
            execution_tx,
        ),
        activity,
        diagnostics: Default::default(),
    analytics: crate::analytics::Writer::open(&configuration.paths.root, None).unwrap(),
        arguments: crate::argument_values::ArgumentValues::open(&configuration.paths.root),
        remembering: std::collections::HashMap::new(),
        configuration,
        ranking,
        applications: vec![],
        applications_revision: 0,
        discovery_pending: false,
        discovery_error: None,
    };
    let mut w = WindowRuntime::new(
        crate::session::Session::management(shared.configuration.current().commands.clone()),
        Default::default(),
        &shared,
    );
    w.session.visible = true;
    let a = w
        .session
        .rows()
        .find(|c| c.id == "app.finder")
        .unwrap()
        .clone();
    w.editing
        .transition_inline(
            &mut shared.configuration,
            &a,
            crate::actions::Mode::Alias,
            None,
            || true,
        )
        .unwrap();
    let (tx, _rx) = mpsc::sync_channel(1);
    let ui = Connection::new_management(tx, true);
    let target = crate::actions::Target {
        id: "app.safari".into(),
        catalog_revision: w.session.results_revision(),
        epoch: 0,
    };
    (temp, shared, w, ui, target)
}
pub(super) fn install_writer(state: &mut SharedState) -> crate::control::ControlServer {
    let server = crate::control::ControlServer::start(
        &state.configuration.paths.root,
        state.events.clone(),
        crate::control::Limits::default(),
    )
    .unwrap();
    state.writer = Some(crate::configuration_jobs::Writer::new(
        server.profile_lease(),
        state.events.clone(),
        None,
    ));
    server
}
pub(super) fn settle(state: &mut SharedState, management: &mut WindowRuntime) {
    let mut palette = WindowRuntime::new(
        crate::session::Session::new(vec![]),
        Default::default(),
        state,
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while state.config_busy() || state.config_dirty {
        finish_configuration(state, &mut palette, management);
        assert!(Instant::now() < deadline, "configuration did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

include!("runtime_private_tests.rs");

#[test]
fn every_kind_of_command_with_a_password_keeps_typed_text_to_itself() {
    let mut value = rustcast_core::default_config();
    value["commands"] = json!([
        {"id":"own.link","title":"L","kind":"url","target":"https://a.test/?k={argument name=\"Key\" type=\"password\"}","aliases":["link"]},
        {"id":"own.script","title":"S","kind":"script","target":"/bin/x","arguments":["{argument name=\"Key\"}","{argument name=\"Key\" type=\"password\"}"],"aliases":["login"]},
        {"id":"own.wrong","title":"W","kind":"script","target":"/bin/x","arguments":["--key={argument name=\"Key\" type=\"password\"}"]},
        {"id":"own.plain","title":"P","kind":"script","target":"/bin/x","arguments":["{argument name=\"Who\"}"]},
        {"id":"own.old","title":"O","kind":"script","target":"/bin/x","arguments":["{input}"],"inputPrompt":"Text"}
    ]);
    let mut names: Vec<_> = password_names(&rustcast_core::validate(&value).unwrap()).into_iter().collect();
    names.sort();
    assert_eq!(names, ["link", "login", "own.link", "own.script", "own.wrong"]);
}
