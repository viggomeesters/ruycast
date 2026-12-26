#[test]
#[ignore = "manual synthetic combine benchmark"]
fn benchmark_combined_rows() {
    use super::*;
    use std::{hint::black_box, time::Instant};
    for size in [500, 1_000, 10_000] {
        let commands: Vec<rustcast_core::Command> = (0..size).map(|i| serde_json::from_value(json!({
            "id": format!("item-{i}"), "title": format!("Sample item {i}"), "kind": "script", "target": "x".repeat(512),
            "aliases": if i % 17 == 0 { vec!["sample"] } else { vec![] }
        })).unwrap()).collect();
        let catalog = crate::catalog::Catalog::new(commands.clone());
        let tabs: Vec<_> = commands.iter().take(20).cloned().collect();
        let rows = catalog.search("sample", 0);
        let mut before = Vec::new();
        let mut after = Vec::new();
        for _ in 0..50 {
            let start = Instant::now();
            let ids: std::collections::HashSet<_> = tabs.iter().map(|c| &c.id).collect();
            let (alias, other): (Vec<_>, Vec<_>) = rows.iter().map(|&i| catalog.command(i).clone()).filter(|c| !ids.contains(&c.id))
                .partition(|c| c.aliases.iter().any(|a| a.to_lowercase() == "sample"));
            let mut old: Vec<_> = alias.into_iter().chain(tabs.iter().cloned()).chain(other).collect();
            old.truncate(100);
            before.push(start.elapsed().as_micros());
            let start = Instant::now();
            let new = combine_local_rows(&catalog, &rows, "sample", &tabs, 100);
            after.push(start.elapsed().as_micros());
            assert_eq!(serde_json::to_value(black_box(old)).unwrap(), serde_json::to_value(black_box(new)).unwrap());
        }
        before.sort_unstable(); after.sort_unstable();
        eprintln!("size={size} matches={} old_p50={}us old_p95={}us new_p50={}us new_p95={}us", rows.len(), before[24], before[47], after[24], after[47]);
    }
}
#[test]
fn combined_rows_match_original_full_clone_merge() {
    use super::*;
    let commands: Vec<rustcast_core::Command> = (0..240).map(|i| serde_json::from_value(json!({
        "id": format!("item-{i}"), "title": format!("Sample item {}", i % 20), "kind": "script", "target": format!("payload-{i}"),
        "aliases": if i % 17 == 0 { vec!["sample"] } else { vec![] }
    })).unwrap()).collect();
    let catalog = crate::catalog::Catalog::new(commands.clone());
    let tabs = vec![commands[3].clone(), commands[3].clone(), commands[150].clone()];
    for query in ["", " ", "sample", "sampl", "smaple", "item-3", "not-found"] {
        for local_limit in [0, 100] {
            let rows = catalog.search(query, local_limit);
            let ids: std::collections::HashSet<_> = tabs.iter().map(|c| &c.id).collect();
            let q = query.trim().to_lowercase();
            let (alias, other): (Vec<_>, Vec<_>) = rows.iter().map(|&i| catalog.command(i).clone()).filter(|c| !ids.contains(&c.id))
                .partition(|c| !q.is_empty() && c.aliases.iter().any(|a| a.to_lowercase() == q));
            let reference: Vec<_> = alias.into_iter().chain(tabs.iter().cloned()).chain(other).collect();
            for limit in [0, 1, 2, 20, 100, 1000] {
                let expected: Vec<_> = reference.iter().take(if limit == 0 { usize::MAX } else { limit }).collect();
                let actual = combine_local_rows(&catalog, &rows, query, &tabs, limit);
                assert_eq!(serde_json::to_value(&actual).unwrap(), serde_json::to_value(expected).unwrap(), "query={query:?}, local_limit={local_limit}, limit={limit}");
            }
        }
    }
}
use super::*;
#[test]
fn interruption_reason_never_invents_a_single_cause_for_overlapping_changes() {
    assert_eq!(interruption_reason(&[("dismissed", true), ("configuration", false)]), "dismissed");
    assert_eq!(interruption_reason(&[("dismissed", true), ("configuration", true)]), "multiple");
    assert_eq!(interruption_reason(&[("scope", false)]), "unknown");
    let changes = [("dismissed", true), ("configuration", true)];
    assert_eq!(pending_action_response(None, false, &changes)["cancellationReason"], "multiple");
    assert_eq!(pending_action_response(Some(&Err(os::CANCELLED.into())), false, &changes)["cancellationReason"], "unknown");
    assert_eq!(pending_action_response(Some(&Err("Provider refused".into())), false, &changes)["error"], "Provider refused");
    assert_eq!(pending_action_response(Some(&Ok(())), false, &changes)["ok"], true);
    for value in [json!({"ok":true,"result":{"state":"completed"}}), json!({"ok":true,"result":{"x":1,"y":2,"width":3,"height":4}}), json!({"ok":true,"result":{"state":"reloaded"}})] {
        assert_eq!(shutdown_cli_response(Some(Ok(value.clone()))), value);
    }
    assert_eq!(shutdown_cli_response(Some(Err(os::CANCELLED.into())))["cancellationReason"], "unknown");
    assert_eq!(shutdown_cli_response(None)["cancellationReason"], "shutdown");
}
#[test]
fn revoked_pending_layout_records_interruption_without_claiming_effect() {
    check_pending_layout_interruption("scope");
}
#[test]
fn shutdown_records_a_pending_layout_once_without_claiming_effect() {
    check_pending_layout_interruption("shutdown");
}
#[test]
fn dismissal_is_not_double_counted_as_supersession() {
    check_pending_layout_interruption("dismissed");
}
#[test]
fn query_change_and_dismissal_are_multiple_observed_changes() {
    check_pending_layout_interruption("multiple");
}
fn check_pending_layout_interruption(reason: &str) {
    let (_temp, mut state, _, _, _) = super::super::inline_tests::setup();
    let fixture = Arc::new(os::fixture::Fixture::default());
    state.system.service = os::service::Service::new(fixture.clone());
    state.system.fixture = Some(fixture);
    let (services, _main) = crate::main_services::channel();
    state.services = Some(services);
    let (events, _receive) = mpsc::sync_channel(8);
    let ui = Connection::new(events, true);
    let mut value = serde_json::to_value(os::command("fixture.layout".into(), "Owned layout".into(), None)).unwrap();
    value["kind"] = json!("window");
    value["target"] = json!("left-half");
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"].as_array_mut().unwrap().push(value);
    state.configuration.save(&config).unwrap();
    let command = state.configuration.current().commands.iter().find(|c| c.id == "fixture.layout").unwrap().clone();
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
    window.session.visible = false;
    super::super::admit_hotkey_command(&mut state, &mut window, &ui, command);
    if reason == "shutdown" {
        finish_shutdown(&mut state, &mut [&mut window]);
        finish_shutdown(&mut state, &mut [&mut window]);
    } else if reason == "dismissed" || reason == "multiple" {
        if reason == "multiple" { ui.query("a new query"); }
        ui.action(crate::connected::Action::Key("cancelOperation:".into()));
        poll_native(&mut state, &mut window, &ui);
    } else {
        window.system.action.as_ref().unwrap().scope_live.store(false, Ordering::Release);
        poll_native(&mut state, &mut window, &ui);
    }
    let log = state.activity.entries(&json!({"commandID":"fixture.layout","errorsOnly":true}));
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["code"], "interrupted");
    let observed = log[0]["cancellationReason"].as_str().unwrap();
    assert!(observed == "unknown" || observed == reason, "{observed}");
    assert!(log[0]["message"].as_str().unwrap().contains("outcome may be unknown"));
    assert!(log[0].get("applied").is_none());
    let analytics = state.analytics.client().snapshot();
    assert_eq!(analytics.events.last().unwrap().code, "interrupted");
}
#[test]
fn started_provider_can_finish_after_interruption_without_a_false_outcome() {
    let (_temp, mut state, _, _, _) = super::super::inline_tests::setup();
    let fixture = Arc::new(os::fixture::Fixture::default());
    state.system.service = os::service::Service::new(fixture.clone());
    state.system.fixture = Some(fixture.clone());
    let (services, _main) = crate::main_services::channel();
    state.services = Some(services);
    let (events, _receive) = mpsc::sync_channel(8);
    let ui = Connection::new(events, true);
    let mut value = serde_json::to_value(os::command("fixture.layout".into(), "Owned layout".into(), None)).unwrap();
    value["kind"] = json!("window"); value["target"] = json!("left-half");
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"].as_array_mut().unwrap().push(value);
    state.configuration.save(&config).unwrap();
    let command = state.configuration.current().commands.iter().find(|c| c.id == "fixture.layout").unwrap().clone();
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
    window.session.visible = false;
    super::super::admit_hotkey_command(&mut state, &mut window, &ui, command);
    let service = os::service::Service::new(fixture);
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let ticket = Ticket { deadline: Instant::now() + Duration::from_secs(3), live: Arc::new(|| true) };
    let pending = service.effect(ticket, Arc::new(|| {}), move |_| {
        entered_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        done_tx.send(()).unwrap();
        Ok(())
    }).unwrap();
    window.system.action.as_mut().unwrap().pending = ActionPending::Action(pending);
    entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    window.system.action.as_ref().unwrap().scope_live.store(false, Ordering::Release);
    poll_native(&mut state, &mut window, &ui);
    let log = state.activity.entries(&json!({"commandID":"fixture.layout","errorsOnly":true}));
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["code"], "interrupted");
    assert!(log[0]["message"].as_str().unwrap().contains("outcome may be unknown"));
    assert!(log[0].get("applied").is_none());
    release_tx.send(()).unwrap();
    done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(state.activity.entries(&json!({"commandID":"fixture.layout","errorsOnly":true})).len(), 1);
}
#[test]
fn window_hotkey_survives_closed_clipboard() {
    assert_eq!(check_window_hotkey(true, 1), 500);
}

#[test]
fn quick_repeats_of_a_half_all_count_without_an_error() {
    for (presses, width) in [(1, 500), (2, 333), (3, 667), (4, 500)] {
        assert_eq!(check_window_hotkey(false, presses), width, "{presses} presses");
    }
}

/// The width in the end of a window that got this many quick presses.
fn check_window_hotkey(clipboard_closed: bool, presses: usize) -> i64 {
    let (_temp, mut state, _, _, _) = super::super::inline_tests::setup();
    let fixture = Arc::new(os::fixture::Fixture::default());
    state.system.service = os::service::Service::new(fixture.clone());
    state.system.fixture = Some(fixture.clone());
    let (services, main) = crate::main_services::channel();
    state.services = Some(services);
    let (events, _receive) = mpsc::sync_channel(8);
    let ui = Connection::new(events, true);
    let command = os::command("fixture.layout".into(), "Owned layout".into(), None);
    let mut serialized = serde_json::to_value(command).unwrap();
    serialized["kind"] = json!("window");
    serialized["target"] = json!("left-half");
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"].as_array_mut().unwrap().push(serialized);
    state.configuration.save(&config).unwrap();
    let command = state.configuration.current().commands.iter()
        .find(|c| c.id == "fixture.layout").unwrap().clone();
    let mut window = WindowRuntime::new(
        crate::session::Session::new(vec![]), Default::default(), &state
    );
    window.session.visible = false;
    window.session.clipboard_mode = clipboard_closed;
    super::super::admit_hotkey_command(&mut state, &mut window, &ui, command.clone());
    assert!(window.system.action_running(), "layout hotkey must be admitted");

    let intent = ui.latest_intent();
    for _ in 1..presses {
        super::super::admit_hotkey_command(&mut state, &mut window, &ui, command.clone());
        assert_eq!(ui.latest_intent(), intent, "a queued repeat changed the running move");
    }
    assert!(window.passive_notice.is_none());
    poll_native(&mut state, &mut window, &ui);
    assert!(window.system.action_running(), "pending layout was cancelled");

    let screen = rustcast_core::Frame { x: 0., y: 0., width: 1000., height: 800. };
    let deadline = Instant::now() + Duration::from_secs(3);
    while window.system.action_running() || window.system.queued.is_some() {
        main.system.drain_with_screens(
            || panic!("fixture already supplies foreground identity"),
            |_, _| panic!("layout should not activate an app"),
            || Ok(vec![screen]),
        );
        poll_native(&mut state, &mut window, &ui);
        assert!(Instant::now() < deadline, "owned layout failed to settle");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(fixture.effects.lock().unwrap().len(), if presses == 1 { 3 } else { 6 });
    assert!(window.message.is_empty() && window.passive_notice.is_none());
    assert!(!window.session.visible);
    let nodes = fixture.nodes.lock().unwrap();
    nodes[&os::Element(2)].frame.unwrap().width.round() as i64
}

#[test]
fn a_window_hotkey_takes_over_from_a_running_arrangement() {
    let (_temp, mut state, _, _, _) = super::super::inline_tests::setup();
    let fixture = Arc::new(os::fixture::Fixture::default());
    state.system.service = os::service::Service::new(fixture.clone());
    state.system.fixture = Some(fixture.clone());
    let (services, main) = crate::main_services::channel();
    state.services = Some(services);
    let (events, _receive) = mpsc::sync_channel(8);
    let ui = Connection::new(events, true);
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([
        {"id":"fixture.arrange","title":"Work","kind":"window","target":"arrangement","windows":[
            {"app":"invalid.ruycast.owned","frame":{"x":0.5,"y":0.5,"width":0.25,"height":0.25}}]},
        {"id":"fixture.half","title":"Half","kind":"window","target":"left-half"}
    ]);
    state.configuration.save(&config).unwrap();
    let commands = state.configuration.current().commands.clone();
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
    window.session.visible = false;
    // Each read is slow, so the arrangement is still busy at the hotkey.
    fixture.delay_ms.store(20, Ordering::Release);
    super::super::admit_hotkey_command(&mut state, &mut window, &ui, commands[0].clone());
    assert!(matches!(window.system.action.as_ref().unwrap().pending, ActionPending::Arrange(_)));
    let pressed = Instant::now();
    super::super::admit_hotkey_command(&mut state, &mut window, &ui, commands[1].clone());
    fixture.delay_ms.store(0, Ordering::Release);
    let screen = rustcast_core::Frame { x: 0., y: 0., width: 1000., height: 800. };
    while window.system.action_running() || window.system.queued.is_some() {
        main.system.drain_with_screens(|| Ok(None), |_, _| Ok(()), || Ok(vec![screen]));
        poll_native(&mut state, &mut window, &ui);
        assert!(pressed.elapsed() < Duration::from_secs(3), "the hotkey waited for the arrangement");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(window.passive_notice.is_none(), "giving way is not an error");
    let frame = fixture.nodes.lock().unwrap()[&os::Element(2)].frame.unwrap();
    assert_eq!((frame.x, frame.width, frame.height), (0., 500., 800.));
}

#[test]
fn typo_fallback_matches_palette_and_local_cli_without_disabled_items() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let mut case = BrowserCase::new();
    case.state.system.main_tabs_enabled = false;
    let mut config = serde_json::to_value(case.state.configuration.current()).unwrap();
    config["commands"] = json!([
        {"id":"typo.enabled","title":"Calendar","kind":"url","target":"https://example.com"},
        {"id":"typo.disabled","title":"Finder","kind":"url","target":"https://example.com","enabled":false}
    ]);
    case.state.configuration.save(&config).unwrap();
    case.window.sync(&case.state);
    case.window.session.set_query("calender");
    let palette_ids = case.window.session.rows().map(|row| row.id.as_str()).collect::<Vec<_>>();
    assert_eq!(palette_ids, ["typo.enabled"]);

    let (events, requests) = mpsc::sync_channel(8);
    let server = crate::control::ControlServer::start(
        &case.state.configuration.paths.root,
        events,
        crate::control::Limits::default(),
    )
    .unwrap();
    let socket = case.state.configuration.paths.root.join("control.sock");
    let client = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        serde_json::to_writer(&mut stream, &json!({"op":"search","mode":"commands","query":"calender"})).unwrap();
        stream.write_all(b"\n").unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        line.clear();
        let extra = reader.read_line(&mut line).unwrap();
        (response, extra)
    });
    let request = match requests.recv_timeout(Duration::from_secs(1)).unwrap() {
        HostEvent::Request(request) => request,
        _ => panic!("expected owned CLI search request"),
    };
    assert!(cli_search(&mut case.state, request));
    let (response, extra) = client.join().unwrap();
    drop(server);

    assert_eq!(response["ok"], true);
    assert_eq!(
        response["result"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(),
        palette_ids
    );
    assert_eq!(extra, 0, "local typo search must send one response");
    assert_eq!(case.window.session.query, "calender");
    assert_eq!(case.window.session.rows().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["typo.enabled"]);
}

#[test]
fn cli_direct_title_typo_outranks_higher_recency_subsequence() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let mut case = BrowserCase::new();
    case.state.system.main_tabs_enabled = false;
    case.state.applications.clear();
    let mut config = serde_json::to_value(case.state.configuration.current()).unwrap();
    config["commands"] = json!([
        {"id":"typo.finder","title":"Finder","kind":"url","target":"https://example.com"},
        {"id":"typo.distractor","title":"Find Reminders","kind":"url","target":"https://example.com"}
    ]);
    case.state.configuration.save(&config).unwrap();
    case.state.ranking.record_success("typo.distractor", 10_000.).unwrap();
    case.window.sync(&case.state);
    case.window.session.set_query("fnider");
    let expected = ["typo.finder", "typo.distractor"];
    assert_eq!(case.window.session.rows().map(|row| row.id.as_str()).collect::<Vec<_>>(), expected);

    let (events, requests) = mpsc::sync_channel(8);
    let server = crate::control::ControlServer::start(
        &case.state.configuration.paths.root,
        events,
        crate::control::Limits::default(),
    )
    .unwrap();
    let socket = case.state.configuration.paths.root.join("control.sock");
    let client = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        serde_json::to_writer(&mut stream, &json!({"op":"search","mode":"commands","query":"fnider"})).unwrap();
        stream.write_all(b"\n").unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        line.clear();
        let extra = reader.read_line(&mut line).unwrap();
        (response, extra)
    });
    let request = match requests.recv_timeout(Duration::from_secs(1)).unwrap() {
        HostEvent::Request(request) => request,
        _ => panic!("expected owned CLI search request"),
    };
    assert!(cli_search(&mut case.state, request));
    let (response, extra) = client.join().unwrap();
    drop(server);

    assert_eq!(response["ok"], true);
    assert_eq!(response["result"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(), expected);
    assert_eq!(extra, 0, "direct title typo search must send one response");
    assert_eq!(case.window.session.query, "fnider");
    assert_eq!(case.window.session.rows().map(|row| row.id.as_str()).collect::<Vec<_>>(), expected);
}

#[test]
fn cli_snippet_mode_returns_all_matching_rows_from_mixed_catalog() {
    let mut case = BrowserCase::new();
    let mut config = serde_json::to_value(case.state.configuration.current()).unwrap();
    let mut commands = Vec::new();
    for index in 0..140 {
        commands.push(json!({
            "id": format!("fixture.url.{index}"),
            "title": format!("Unrelated URL {index}"),
            "kind": "url",
            "target": format!("https://example.invalid/{index}")
        }));
    }
    for index in 0..117 {
        let title = if index < 12 {
            format!("Needle snippet {index}")
        } else {
            format!("Saved snippet {index}")
        };
        commands.push(json!({
            "id": format!("fixture.snippet.{index}"),
            "title": title,
            "kind": "snippet",
            "target": format!("Snippet body {index} {{cursor}}"),
            "keyword": format!(";saved{index}")
        }));
    }
    config["commands"] = json!(commands);
    rustcast_core::validate(&config).unwrap();
    std::fs::write(
        &case.state.configuration.file,
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    assert!(case.state.configuration.reload().unwrap());

    let old_general_page = local(&case.state, "", 100)
        .into_iter()
        .filter(|command| command.kind == "snippet")
        .collect::<Vec<_>>();
    assert!(old_general_page.is_empty());

    let all = cli_local_search(
        &case.state,
        &json!({"op":"search","query":"","mode":"snippets","limit":0}),
    );
    assert_eq!(all.len(), 117);
    assert!(all.iter().all(|command| command.kind == "snippet"));
    let mut titles: Vec<_> = all.iter().map(|command| command.title.to_lowercase()).collect();
    let listed = titles.clone();
    titles.sort();
    assert_eq!(listed, titles, "without use or change data snippets are alphabetical");
    let matching = cli_local_search(
        &case.state,
        &json!({"op":"search","query":"needle","mode":"snippets","limit":0}),
    );
    assert_eq!(matching.len(), 12);
    assert!(matching.iter().all(|command| command.title.contains("Needle")));
}
#[test]
fn cli_quicklinks_and_the_full_catalogue_are_complete_without_mixing_them() {
    let mut case = BrowserCase::new();
    let mut config = serde_json::to_value(case.state.configuration.current()).unwrap();
    let mut commands: Vec<_> = (0..140)
        .map(|index| json!({"id":format!("fixture.url.{index}"),"title":format!("Link {index}"),"kind":"url","target":format!("https://example.invalid/{index}")}))
        .collect();
    commands.push(json!({"id":"fixture.path","title":"Folder","kind":"path","target":"/"}));
    commands.push(json!({"id":"fixture.off","title":"Off","kind":"script","target":"/usr/bin/true","enabled":false}));
    config["commands"] = json!(commands);
    std::fs::write(&case.state.configuration.file, serde_json::to_vec(&config).unwrap()).unwrap();
    assert!(case.state.configuration.reload().unwrap());
    case.state.applications = serde_json::from_value(json!([
        {"id":"discovered.dev.fixture.app","title":"Found","kind":"app","target":"dev.fixture.app"},
        {"id":"settings.com.apple.fixture","title":"Pane","kind":"url","target":"x-apple.systempreferences:com.apple.fixture"}
    ])).unwrap();
    case.state.applications_revision += 1;

    let quicklinks = cli_local_search(&case.state, &json!({"op":"search","query":"","mode":"quicklinks","limit":0}));
    assert_eq!(quicklinks.len(), 142, "every quicklink and the shipped web search, no System Settings pane");
    assert_eq!(cli_local_search(&case.state, &json!({"mode":"quicklinks","limit":3})).len(), 3);

    let ids = |all| cli_commands(&case.state, all).into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(false).len(), commands.len(), "the default stays the configured commands");
    let all = ids(true);
    for id in ["fixture.off", "builtin.restart", "discovered.dev.fixture.app", "settings.com.apple.fixture"] {
        assert_eq!(all.iter().filter(|found| *found == id).count(), 1, "{id}");
    }
}
#[test]
fn system_action_error_log_retains_worker_message_and_response_trace() {
    use std::io::{BufRead, BufReader, Write}; use std::os::unix::net::UnixStream;
    let mut case = BrowserCase::new();
    let (events, requests) = mpsc::sync_channel(8);
    let server = crate::control::ControlServer::start(&case.state.configuration.paths.root, events, Default::default()).unwrap();
    let socket = case.state.configuration.paths.root.join("control.sock");
    let client = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(socket).unwrap(); stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        writeln!(stream, "{}", json!({"op":"execute","id":"owned.system.error"})).unwrap();
        let mut line = String::new(); BufReader::new(stream).read_line(&mut line).unwrap(); serde_json::from_str::<Value>(&line).unwrap()
    });
    let request = match requests.recv_timeout(Duration::from_secs(1)).unwrap() { HostEvent::Request(request) => request, _ => panic!("owned request") };
    let command: rustcast_core::Command = serde_json::from_value(json!({"id":"owned.system.error","title":"Owned","kind":"builtin","target":"analytics"})).unwrap();
    let record = record_start(&mut case.state, &command, "cli", &json!({}));
    let pending = case.state.system.service.effect(Ticket { deadline: Instant::now()+Duration::from_secs(2), live: Arc::new(||true) }, Arc::new(||{}), |_|Err("Owned action unavailable token=private-token".into())).unwrap();
    let revision = case.state.configuration.revision;
    case.state.system.cli.push(Cli {request,pending:CliPending::Action(pending),scope:Scope::MainTabs,revision,record:Some(record)});
    let deadline = Instant::now()+Duration::from_secs(2);
    while !case.state.system.cli.is_empty() { poll_cli(&mut case.state); assert!(Instant::now()<deadline); std::thread::sleep(Duration::from_millis(1)); }
    let response = client.join().unwrap(); drop(server);
    assert_eq!(response["error"], "Owned action unavailable token=private-token");
    let logs = case.state.activity.entries(&json!({"commandID":"owned.system.error","errorsOnly":true}));
    assert_eq!(logs[0]["message"], "Owned action unavailable token=[redacted]");
    assert_eq!(logs[0]["code"], "unavailable");
    assert!(response["diagnosticID"].is_string());
    assert_eq!(logs[0]["traceID"], response["diagnosticID"]);
    assert!(case.fixture.effects.lock().unwrap().is_empty());
}
type BrowserHold = (mpsc::SyncSender<()>, mpsc::Receiver<()>);
struct HeldConsent {
    browser_hold: Mutex<Option<BrowserHold>>,
    browser_threads: Mutex<Vec<std::thread::ThreadId>>,
    denied:bool,
    fixture:Arc<os::fixture::Fixture>,
    entered:mpsc::SyncSender<()>,
    release:Mutex<mpsc::Receiver<()>>,
}
impl os::Platform for HeldConsent {
    fn identity(&self,pid:i32)->Option<os::Identity>{self.fixture.identity(pid)}
    fn trusted(&self)->bool{self.fixture.trusted()}
    fn applications(&self,t:&Ticket)->Result<Vec<Application>,String>{self.fixture.applications(t)}
    fn application(&self,pid:i32,t:&Ticket)->Result<os::Element,String>{self.fixture.application(pid,t)}
    fn pid(&self,n:os::Element)->Option<i32>{self.fixture.pid(n)}
    fn string(&self,n:os::Element,k:&str,t:&Ticket)->Result<Option<String>,String>{self.fixture.string(n,k,t)}
    fn boolean(&self,n:os::Element,k:&str,t:&Ticket)->Result<Option<bool>,String>{self.fixture.boolean(n,k,t)}
    fn integer(&self,n:os::Element,k:&str,t:&Ticket)->Result<Option<i64>,String>{self.fixture.integer(n,k,t)}
    fn elements(&self,n:os::Element,k:&str,l:usize,e:bool,t:&Ticket)->Result<Vec<os::Element>,String>{self.fixture.elements(n,k,l,e,t)}
    fn element(&self,n:os::Element,k:&str,t:&Ticket)->Result<Option<os::Element>,String>{self.fixture.element(n,k,t)}
    fn same(&self,a:os::Element,b:os::Element)->bool{self.fixture.same(a,b)}
    fn restore(&self,n:os::Element,t:&Ticket)->Result<(),String>{self.fixture.restore(n,t)}
    fn action(&self,n:os::Element,a:&str,t:&Ticket)->Result<(),String>{self.fixture.action(n,a,t)}
    fn safari(&self,t:&Ticket)->Result<os::Identity,String>{self.fixture.safari(t)}
    fn safari_windows(&self,b:os::Identity,t:&Ticket)->Result<Vec<i32>,String>{
        self.browser_threads.lock().unwrap().push(std::thread::current().id());
        let held=self.browser_hold.lock().unwrap().take();
        if let Some((entered,release))=held {
            entered.send(()).map_err(|_|"owned browser entry disconnected")?;
            release.recv_timeout(Duration::from_secs(5)).map_err(|_|"owned browser release timed out")?;
        }
        self.fixture.safari_windows(b,t)
    }
    fn safari_tabs(&self,b:os::Identity,w:i32,t:&Ticket)->Result<Vec<os::Tab>,String>{self.fixture.safari_tabs(b,w,t)}
    fn safari_select(&self,b:os::Identity,v:&os::Tab,t:&Ticket)->Result<(),String>{self.fixture.safari_select(b,v,t)}
    fn safari_selected(&self,b:os::Identity,v:&os::Tab,t:&Ticket)->Result<bool,String>{self.fixture.safari_selected(b,v,t)}
    fn safari_front_window(&self,b:os::Identity,w:i32,t:&Ticket)->Result<(),String>{self.fixture.safari_front_window(b,w,t)}
    fn shortcuts(&self,t:&Ticket)->Result<Vec<rustcast_core::Command>,String>{self.fixture.shortcuts(t)}
    fn safari_consent(&self,t:&Ticket)->Result<(),String>{
        self.fixture.safari_consent(t)?;
        if !self.denied {self.fixture.safari_denied.store(false,Ordering::Release);}
        self.entered.send(()).map_err(|_|"owned consent entry disconnected")?;
        self.release.lock().unwrap().recv_timeout(Duration::from_secs(2)).map_err(|_|"owned consent release timed out")?;
        // An already-entered OS request may complete after cancellation.
        // Only its publication is revocable; this never calls real TCC.
        if self.denied {os::native::complete_safari_consent(t,||-1743)}else{Ok(())}
    }
}
#[test]
fn ordinary_edits_skip_worker_and_second_publication_during_tab_backoff() {
    let (_temp, mut state, _, _, _) = super::super::inline_tests::setup();
    let fixture = Arc::new(os::fixture::Fixture::default());
    fixture.apps.lock().unwrap().clear();
    state.system.service = os::service::Service::new(fixture.clone());
    state.system.fixture = Some(fixture.clone());
    let (events, completed) = mpsc::sync_channel(8);
    state.events = events;
    let (ui_tx, _ui_rx) = mpsc::sync_channel(8);
    let ui = Connection::new(ui_tx, true);
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![
        os::command("fixture.outlook".into(), "Outlook".into(), None),
    ]), Default::default(), &state);
    window.session.visible = true;
    ui.query("out");
    process_inputs(&mut state, &mut window, &ui);
    tick(&mut window, &state, &ui);
    completed.recv_timeout(Duration::from_secs(3)).unwrap();
    tick(&mut window, &state, &ui);
    assert!(state.system.service.main_tabs_backing_off());

    for query in ["outl", "outlo", "outlook", "outl"] {
        ui.query(query);
        process_inputs(&mut state, &mut window, &ui);
        tick(&mut window, &state, &ui);
        assert!(window.system.search.is_none());
        assert_eq!(window.session.selected().unwrap().id, "fixture.outlook");
        let revision = window.session.results_revision();
        tick(&mut window, &state, &ui);
        assert_eq!(window.session.results_revision(), revision);
    }

    state.system.service.refresh();
    assert!(!state.system.service.main_tabs_backing_off());
    window.system.refresh();
    tick(&mut window, &state, &ui);
    assert!(window.system.search.is_some());
}

fn held_consent_completion(change:&str)->(bool,Option<String>,Option<String>){
    let (_temp,mut state,_,_,_)=super::super::inline_tests::setup();
    let fixture=Arc::new(os::fixture::Fixture::default());
    fixture.safari_denied.store(true,Ordering::Release);
    fixture.tabs.lock().unwrap().push(os::Tab{window:51,index:2,title:"Owned replacement Tab".into(),url:"https://example.invalid/replacement".into()});
    let (entered,wait)=mpsc::sync_channel(1);let (release,hold)=mpsc::sync_channel(1);
    state.system.service=os::service::Service::new(Arc::new(HeldConsent{browser_hold:Default::default(),browser_threads:Default::default(),denied:change=="denied",fixture:fixture.clone(),entered,release:Mutex::new(hold)}));
    state.system.fixture=Some(fixture.clone());
    state.system.main_tabs_enabled=true;
    let (events,completed)=mpsc::sync_channel(8);state.events=events;
    let (ui_tx,_ui_rx)=mpsc::sync_channel(8);let ui=Connection::new(ui_tx,true);
    let mut window=WindowRuntime::new(crate::session::Session::new(vec![os::command("fixture.first".into(),"Owned first".into(),None),os::command("fixture.second".into(),"Owned second".into(),None)]),Default::default(),&state);
    state.applications=vec![
        os::command("fixture.first".into(),"Owned first".into(),None),
        os::command("fixture.second".into(),"Owned second".into(),None),
    ];
    window.session.visible=true;
    ui.query("Owned");assert!(!process_inputs(&mut state,&mut window,&ui));
    let initial_deadline=Instant::now()+Duration::from_secs(2);
    loop {
        tick(&mut window,&state,&ui);
        if window.system.search.is_none()&&window.system.completed.is_some(){break;}
        assert!(Instant::now()<initial_deadline,"initial owned denied search did not complete");
        std::thread::sleep(Duration::from_millis(1));
    }
    completed.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(window.system.snapshot.commands.is_empty());
    assert_eq!(window.session.rows().map(|c|c.id.as_str()).collect::<Vec<_>>(),["fixture.first","fixture.second"]);
    consent(&state,&mut window,&ui,ConsentOrigin::Explicit).unwrap();
    wait.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(*fixture.effects.lock().unwrap(),["consent"]);
    match change {
        "arrow"=>{ui.action(Action::Key("moveDown:".into()));assert!(!process_inputs(&mut state,&mut window,&ui));}
        "down-up"=>{ui.action(Action::Key("moveDown:".into()));ui.action(Action::Key("moveUp:".into()));assert!(!process_inputs(&mut state,&mut window,&ui));}
        "select"=>{ui.action(Action::Select{id:Some("fixture.second".into()),catalog_revision:window.session.results_revision(),epoch:window.epoch});assert!(!process_inputs(&mut state,&mut window,&ui));}
        "default"|"denied"=>(),
        "actions"=>{ui.action(Action::ToggleActions);assert!(!process_inputs(&mut state,&mut window,&ui));}
        "actions-closed"=>{ui.action(Action::ToggleActions);ui.action(Action::ToggleActions);assert!(!process_inputs(&mut state,&mut window,&ui));}
        "actions-cycle"=>{
            ui.action(Action::ToggleActions);assert!(!process_inputs(&mut state,&mut window,&ui));
            let selection_revision=ui.consent_selection_revision();
            ui.action(Action::Key("moveDown:".into()));assert!(!process_inputs(&mut state,&mut window,&ui));
            assert_eq!(ui.consent_selection_revision(),selection_revision,"menu navigation changed palette selection revision");
            poll_native(&mut state,&mut window,&ui);
            assert!(window.system.action.is_some(),"an interaction must not cancel an entered consent before it completes");
            ui.action(Action::ToggleActions);assert!(!process_inputs(&mut state,&mut window,&ui));
        }
        "editor"|"editor-cycle"=>{
            let command=state.configuration.current().commands.iter().find(|c|c.id=="app.finder").unwrap().clone();
            window.editing.transition_inline(&mut state.configuration,&command,crate::actions::Mode::Alias,None,||true).unwrap();
            let revision=ui.consent_selection_revision();
            ui.action(Action::Key("moveDown:".into()));assert!(!process_inputs(&mut state,&mut window,&ui));
            assert_eq!(ui.consent_selection_revision(),revision,"editor navigation changed palette selection revision");
            poll_native(&mut state,&mut window,&ui);
            assert!(window.system.action.is_some());
            if change=="editor-cycle"{window.editing.cancel(window.editing.token().unwrap());}
        }
        "hide"=>{ui.action(Action::Key("cancelOperation:".into()));assert!(!process_inputs(&mut state,&mut window,&ui));}
        "mode"=>window.system.enter(Scope::Shortcuts),
        "query"=>{ui.query("Owned replacement");assert!(!process_inputs(&mut state,&mut window,&ui));}
        "config"=>{state.configuration.revision+=1;state.system.invalidate_if_revision(state.configuration.revision);}
        _=>panic!("unknown owned consent change"),
    }
    let selected=window.session.selected().map(|c|c.id.clone());
    let completed_before=window.system.completed.clone();
    let reads_before=fixture.reads.load(Ordering::Acquire);
    release.send(()).unwrap();
    completed.recv_timeout(Duration::from_secs(1)).unwrap();
    poll_native(&mut state,&mut window,&ui);
    assert!(window.system.action.is_none());
    if !matches!(change,"actions"|"editor"|"hide"|"mode"|"config") {
        let until=Instant::now()+Duration::from_secs(2);
        loop {
            tick(&mut window,&state,&ui);
            if fixture.reads.load(Ordering::Acquire)>reads_before && window.system.search.is_none()&&(change=="denied"||!window.system.snapshot.commands.is_empty()){break;}
            assert!(Instant::now()<until,"owned consent refresh did not complete");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(fixture.reads.load(Ordering::Acquire)>reads_before,"consent completion did not run a fresh provider request");
        assert!(!window.system.refreshing,"consent preservation was not one-shot");
        if change=="denied" {
            assert!(window.system.snapshot.commands.is_empty());
            assert!(fixture.safari_denied.load(Ordering::Acquire));
            assert_eq!(window.session.rows().map(|c|c.id.as_str()).collect::<Vec<_>>(),["fixture.first","fixture.second"]);
            assert!(window.message.is_empty(),"explicit consent status must not replace the ordinary read result");
        }
        let reads=fixture.reads.load(Ordering::Acquire);
        poll_native(&mut state,&mut window,&ui);
        tick(&mut window,&state,&ui);
        assert_eq!(fixture.reads.load(Ordering::Acquire),reads,"completed consent refreshed twice");
        if change=="query"{
            assert_eq!(window.session.query,"Owned replacement");
            assert_eq!(window.system.snapshot.commands.len(),1);
            assert_eq!(window.system.snapshot.commands[0].title,"Owned replacement Tab");
        }
    } else {
        assert_eq!(fixture.reads.load(Ordering::Acquire),reads_before,"stale consent completion refreshed the provider");
        assert_eq!(window.system.completed,completed_before,"stale consent completion invalidated the actual completed search");
    }
    assert_eq!(*fixture.effects.lock().unwrap(),["consent"],"consent effect was repeated");
    (fixture.reads.load(Ordering::Acquire)>reads_before,selected,window.session.selected().map(|c|c.id.clone()))
}
#[test]
fn held_denied_consent_refreshes_local_results_once_without_granting_access(){
    let (refreshed,_,_)=held_consent_completion("denied");
    assert!(refreshed);
}
#[test]
fn held_consent_navigation_refreshes_without_resetting_the_selected_row(){
    let (refreshed,before,after)=held_consent_completion("arrow");
    assert_eq!(before.as_deref(),Some("fixture.second"));
    assert!(refreshed,"completed consent did not refresh after ordinary selection navigation");
    assert_eq!(after,before);
}
#[test]
fn held_consent_default_and_closed_actions_choose_the_new_default_tab(){
    for change in ["default","actions-closed","actions-cycle","editor-cycle"]{
        let (refreshed,_,after)=held_consent_completion(change);
        assert!(refreshed,"{change}");
        assert!(after.is_some_and(|id|id.starts_with("system.tab:root.")),"{change}");
    }
}
#[test]
fn held_consent_down_up_and_direct_selection_preserve_user_navigation(){
    for change in ["down-up","select"]{
        let (refreshed,before,after)=held_consent_completion(change);
        assert!(refreshed,"{change}");assert_eq!(after,before,"{change}");
    }
}
#[test]
fn held_consent_current_query_is_refreshed_once_without_old_query_rows(){
    assert!(held_consent_completion("query").0);
}
#[test]
fn held_consent_rejects_current_interaction_hide_mode_and_configuration_changes(){
    for change in ["actions","editor","hide","mode","config"]{
        let (refreshed,before,after)=held_consent_completion(change);
        assert!(!refreshed,"{change}");assert_eq!(after,before,"{change}");
    }
}
#[test]
fn entering_another_mode_revokes_retained_action_ticket_without_reusing_authority() {
    let mut owner = Owner::default();
    let original = owner.scope_live.clone();
    assert!(original.load(Ordering::Acquire));
    owner.enter(Scope::Tabs);
    assert!(!original.load(Ordering::Acquire));
    let dedicated = owner.scope_live.clone();
    assert!(dedicated.load(Ordering::Acquire));
    owner.enter(Scope::MainTabs);
    assert!(!dedicated.load(Ordering::Acquire));
    assert!(!original.load(Ordering::Acquire));
    assert!(owner.scope_live.load(Ordering::Acquire));
}
#[test]
fn native_and_cli_share_fractional_validated_budget_without_truncation() {
    let mut command: rustcast_core::Command = serde_json::from_value(json!({"id":"apple-shortcut.11111111-2222-3333-4444-555555555555","title":"Owned budget","kind":"script","target":"/usr/bin/shortcuts","arguments":["run","11111111-2222-3333-4444-555555555555"]})).unwrap();
    assert_eq!(action_budget(&command).unwrap(), Duration::from_secs(30));
    for value in [0.1, 0.9, 1.9, 300.] {
        command.timeout = Some(value);
        assert_eq!(action_budget(&command).unwrap().as_secs_f64(), value);
    }
    for value in [0., -1., f64::NAN, f64::INFINITY, 301.] {
        command.timeout = Some(value);
        assert!(action_budget(&command).is_err());
    }
}

fn ordinary_ax_search(scope: Scope, read_delay_ms: usize, identity_delay: bool, menu_tail: usize) -> Result<Results,String> {
    let fixture=Arc::new(os::fixture::Fixture::default());
    if menu_tail > 0 {
        install_disabled_menu_tail(&fixture, menu_tail);
    }
    fixture.delay_ms.store(read_delay_ms,Ordering::Release);
    if identity_delay {
        *fixture.before_identity.lock().unwrap()=Some(Box::new(|_|std::thread::sleep(Duration::from_millis(2100))));
    }
    let service=os::service::Service::new(fixture.clone());
    // Both ordinary runtime callers use this exact scope request budget;
    // CLI additionally retains min(context.deadline()). The provider owns
    // its separate original two-second traversal clock.
    let request=Ticket{deadline:Instant::now()+scope.budget(),live:Arc::new(||true)};
    let pending=service.search(scope,String::new(),fixture.previous(),request,Arc::new(||{})).unwrap();
    let until=Instant::now()+Duration::from_secs(10);
    let result=loop {
        if let Some(result)=pending.poll(){break result}
        assert!(Instant::now()<until,"owned caller-bound search did not terminate");
        std::thread::sleep(Duration::from_millis(2));
    };
    println!("owned {scope:?} request_budget={:?} identity_delay={identity_delay} rows={:?}",scope.budget(),result.as_ref().map(|rows|rows.commands.len()));
    assert!(fixture.effects.lock().unwrap().is_empty());
    result
}
fn install_disabled_menu_tail(fixture: &os::fixture::Fixture, count: usize) {
    let pid = fixture.previous().unwrap().identity.pid;
    let tail = (9..9 + count as u64).map(os::Element).collect::<Vec<_>>();
    fixture.edit(os::Element(6), |menu| {
        menu.lists.insert(
            "AXChildren".into(),
            std::iter::once(os::Element(7)).chain(tail.iter().copied()).collect(),
        );
    });
    let mut nodes = fixture.nodes.lock().unwrap();
    for element in tail {
        let mut node = os::fixture::Node { pid, ..Default::default() };
        node.strings.insert("AXRole".into(), "AXMenuItem".into());
        node.strings.insert("AXTitle".into(), String::new());
        node.bools.insert("AXEnabled".into(), false);
        nodes.insert(element, node);
    }
}
#[test]
fn ax_request_budget_windows_delivers_original_internal_partial_results() {
    let rows=ordinary_ax_search(Scope::Windows,250,false,0).expect("ordinary Window request must permit its private two-second partial result");
    assert_eq!(rows.commands.len(),1);
}
#[test]
fn ax_request_budget_menus_delivers_original_internal_partial_results() {
    let rows=ordinary_ax_search(Scope::Menus,40,false,1400).expect("ordinary Menu request must permit its private two-second partial result");
    assert_eq!(rows.commands.len(),1);
}
#[test]
fn ax_request_budget_menu_identity_does_not_spend_private_traversal_clock() {
    let rows=ordinary_ax_search(Scope::Menus,0,true,0).expect("original Menu identity validation precedes its private two-second traversal clock");
    assert_eq!(rows.commands.len(),2);
}
struct BrowserCase {
    state: SharedState,
    window: WindowRuntime,
    ui: Arc<Connection>,
    fixture: Arc<os::fixture::Fixture>,
    platform: Arc<HeldConsent>,
    _temp: super::super::inline_tests::Temp,
}
impl BrowserCase {
    fn new() -> Self {
        let (temp,mut state,_,_,_)=super::super::inline_tests::setup();
        let fixture=Arc::new(os::fixture::Fixture::default());
        fixture.tabs.lock().unwrap().push(os::Tab{window:51,index:2,title:"Owned Other Tab".into(),url:"https://example.invalid/other".into()});
        let (entered,_)=mpsc::sync_channel(1);let (_,release)=mpsc::sync_channel(1);
        let platform=Arc::new(HeldConsent{browser_hold:Default::default(),browser_threads:Default::default(),denied:false,fixture:fixture.clone(),entered,release:Mutex::new(release)});
        state.system.service=os::service::Service::new(platform.clone());
        state.system.fixture=Some(fixture.clone());state.system.main_tabs_enabled=true;
        let (tx,_)=mpsc::sync_channel(8);let ui=Connection::new(tx,true);
        state.applications=vec![os::command("fixture.local".into(),"Owned Local Command".into(),None),os::command("fixture.second".into(),"Owned Second Command".into(),None)];
        let mut window=WindowRuntime::new(crate::session::Session::new(state.applications.clone()),Default::default(),&state);window.session.visible=true;
        Self{state,window,ui,fixture,platform,_temp:temp}
    }
    fn hold(&self)->(mpsc::Receiver<()>,mpsc::SyncSender<()>) {
        let (entered,wait)=mpsc::sync_channel(1);let (release,hold)=mpsc::sync_channel(1);
        assert!(self.platform.browser_hold.lock().unwrap().replace((entered,hold)).is_none());
        (wait,release)
    }
    fn query(&mut self,query:&str) {
        self.window.sync(&self.state);
        self.ui.query(query);assert!(!process_inputs(&mut self.state,&mut self.window,&self.ui));
        tick(&mut self.window,&self.state,&self.ui);
    }
    fn settle(&mut self) {
        let deadline=Instant::now()+Duration::from_secs(2);
        loop {
            tick(&mut self.window,&self.state,&self.ui);
            if self.window.system.search.is_none()&&self.window.system.completed.is_some(){break}
            assert!(Instant::now()<deadline,"owned main browser request did not settle");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
#[test]
#[ignore = "manual benchmark for the owner publication boundary"]
fn main_launcher_optional_publication_timing() {
    let mut samples = Vec::new();
    for sample in 0..88 {
        let mut case = BrowserCase::new();
        case.state.applications.extend((0..340).map(|index| {
            os::command(
                format!("fixture.editor.{index}"),
                format!("Fictional Editor {index}"),
                None,
            )
        }));
        case.state.applications_revision += 1;
        let (events, wake) = mpsc::sync_channel(8);
        case.state.events = events;
        case.window.sync(&case.state);
        case.window.publish(&case.state, &case.ui);
        let query = "Owned";
        // The old path has a second local catalog. Exclude its one-time preparation
        // from this comparison of recurring edits and optional publication.
        std::hint::black_box(local(&case.state, query, 100));
        let (entered, release) = case.hold();

        let start = Instant::now();
        case.ui.query(query);
        case.window.sync(&case.state);
        assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
        case.window.publish(&case.state, &case.ui);
        let first = Instant::now();
        let local_view = case.ui.view();
        assert_eq!(local_view.query, query);
        assert_eq!(local_view.epoch, case.window.epoch);
        assert_eq!(
            local_view.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["fixture.local", "fixture.second"]
        );
        assert_eq!(local_view.selection, Some(0));

        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        let released = Instant::now();
        release.send(()).unwrap();
        assert!(matches!(wake.recv_timeout(Duration::from_secs(1)).unwrap(), HostEvent::UiWake));
        let adoption = Instant::now();
        case.window.publish(&case.state, &case.ui);
        let final_at = Instant::now();
        let final_view = case.ui.view();
        assert_eq!(final_view.query, query);
        assert_eq!(final_view.epoch, local_view.epoch);
        assert!(final_view.rows_revision > local_view.rows_revision);
        let tab_ids: Vec<_> = case.window.system.snapshot.commands.iter().map(|command| command.id.as_str()).collect();
        assert_eq!(case.window.system.snapshot.commands.iter().map(|command| command.title.as_str()).collect::<Vec<_>>(), ["Owned Tab", "Owned Other Tab"]);
        assert_eq!(
            final_view.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            [tab_ids[0], tab_ids[1], "fixture.local", "fixture.second"]
        );
        assert_eq!(final_view.selection, Some(0));
        assert!(case.fixture.effects.lock().unwrap().is_empty());
        if sample >= 8 {
            samples.push([
                (first - start).as_nanos(),
                (final_at - adoption).as_nanos(),
                (final_at - released).as_nanos(),
            ]);
        }
    }
    for (column, label) in ["queryToFirst", "wakeToFinal", "releaseToFinal"].into_iter().enumerate() {
        let mut sorted: Vec<_> = samples.iter().map(|row| row[column]).collect();
        sorted.sort_unstable();
        println!("{label} n={} p50_ns={} p95_ns={}", sorted.len(), sorted[39], sorted[75]);
    }
}

#[test]
fn system_search_worker_completion_requires_current_owner_adoption_before_publication() {
    for superseded in [false, true] {
        let owner = std::thread::current().id();
        let mut case = BrowserCase::new();
        let (events, completed) = mpsc::sync_channel(8);
        case.state.events = events;
        let (entered, release) = case.hold();
        case.query("Owned");
        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_ne!(case.platform.browser_threads.lock().unwrap()[0], owner);
        case.window.publish(&case.state, &case.ui);
        let rows = serde_json::to_value(case.window.session.rows().cloned().collect::<Vec<_>>()).unwrap();
        let revision = case.window.session.results_revision();
        let view = case.ui.view();
        assert!(case.window.system.snapshot.commands.is_empty());
        release.send(()).unwrap();
        // This is Service's real wake, sent after its result channel write.
        // Completion alone must not adopt rows or publish a new view.
        assert!(matches!(completed.recv_timeout(Duration::from_secs(1)).unwrap(), HostEvent::UiWake));
        assert_eq!(serde_json::to_value(case.window.session.rows().cloned().collect::<Vec<_>>()).unwrap(), rows);
        assert_eq!(case.window.session.results_revision(), revision);
        assert!(case.window.system.snapshot.commands.is_empty());
        assert_eq!(case.ui.view(), view);
        if superseded {
            let epoch = case.window.epoch;
            case.ui.query("Other");
            assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
            assert_ne!(case.window.epoch, epoch);
            // The old successful completion is already queued. The real
            // owner must discard it instead of publishing its two tabs.
            case.window.publish(&case.state, &case.ui);
            assert!(case.window.system.snapshot.commands.is_empty());
            assert!(!case.ui.view().rows.iter().any(|row| row.id.starts_with("system.tab:")));
            case.settle();
        }
        assert_eq!(std::thread::current().id(), owner);
        case.window.publish(&case.state, &case.ui);
        let expected = if superseded { 1 } else { 2 };
        assert_eq!(case.window.system.snapshot.commands.len(), expected);
        let published = case.ui.view();
        assert_eq!(published.epoch, case.window.epoch);
        assert_eq!(published.query, if superseded { "Other" } else { "Owned" });
        let tabs = published.rows.iter().filter(|row| row.id.starts_with("system.tab:")).collect::<Vec<_>>();
        assert_eq!(tabs.len(), expected);
        assert!(tabs.iter().all(|row| case.window.system.snapshot.commands.iter().any(|command| command.id == row.id)));
        if superseded {
            assert_eq!(case.window.system.snapshot.commands[0].title, "Owned Other Tab");
        }
        assert!(case.fixture.effects.lock().unwrap().is_empty());
    }
}
#[test]
fn main_launcher_shows_only_its_own_commands_until_typed_and_after_clear() {
    let mut case = BrowserCase::new();
    let quiet = |case: &BrowserCase| {
        let session = &case.window.session;
        assert!(session.home().is_some() && session.selection == Some(0));
        assert!(session.rows().all(|row| !row.id.starts_with("system.")));
        assert!(case.window.system.search.is_none());
    };
    case.query("");
    quiet(&case);

    case.query("Owned");
    assert!(case.window.session.rows().any(|row| row.id == "fixture.local"));

    case.window.system.refreshing = true;
    case.query("");
    quiet(&case);
    assert!(!case.window.system.refreshing);

    case.query("Owned");
    assert!(case.window.session.rows().any(|row| row.id == "fixture.local"));
    assert!(case.fixture.effects.lock().unwrap().is_empty());
}
#[test]
fn browser_busy_main_cli_preserves_local_results_and_exactly_one_response() {
    use std::io::{BufRead,BufReader,Write};
    use std::os::unix::net::UnixStream;
    let mut case=BrowserCase::new();let (entered,release)=case.hold();case.query("Owned");
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(case.window.session.rows().map(|c|c.id.as_str()).collect::<Vec<_>>(),["fixture.local","fixture.second"],"local rows must not wait for held Safari");
    case.window.session.select_row(Some(1));
    let palette_query=case.window.session.query.clone();
    let palette_rows=serde_json::to_value(case.window.session.rows().collect::<Vec<_>>()).unwrap();
    let palette_selection=case.window.session.selection;
    let palette_revision=case.window.session.results_revision();
    let (events,requests)=mpsc::sync_channel(8);
    let server=crate::control::ControlServer::start(&case.state.configuration.paths.root,events,crate::control::Limits::default()).unwrap();
    let socket=case.state.configuration.paths.root.join("control.sock");
    let started=Instant::now();
    let client=std::thread::spawn(move||{
        let mut stream=UnixStream::connect(socket).unwrap();stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        serde_json::to_writer(&mut stream,&json!({"op":"search","mode":"commands","query":"Owned Local"})).unwrap();stream.write_all(b"\n").unwrap();
        let mut reader=BufReader::new(stream);let mut line=String::new();reader.read_line(&mut line).unwrap();let response:Value=serde_json::from_str(&line).unwrap();
        line.clear();let extra=reader.read_line(&mut line).unwrap();(response,extra)
    });
    let request=match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>request,_=>panic!("expected owned CLI request")};
    assert!(cli_search(&mut case.state,request));
    poll_cli(&mut case.state);
    assert_eq!(case.window.session.query,palette_query,"CLI search changed the active palette query");
    assert_eq!(serde_json::to_value(case.window.session.rows().collect::<Vec<_>>()).unwrap(),palette_rows,"CLI search changed the full active palette rows");
    assert_eq!(case.window.session.selection,palette_selection,"CLI search changed palette selection");
    assert_eq!(case.window.session.results_revision(),palette_revision,"CLI search invalidated the active palette");
    let (response,extra)=client.join().unwrap();let elapsed=started.elapsed();
    release.send(()).unwrap();case.settle();poll_cli(&mut case.state);drop(server);
    assert_eq!(response["ok"],true,"busy optional provider must preserve CLI locals: {response}");
    assert_eq!(response["result"].as_array().unwrap().iter().map(|row|row["id"].as_str().unwrap()).collect::<Vec<_>>(),["fixture.local"]);
    assert!(elapsed<Duration::from_millis(900),"optional busy worker delayed CLI locals: {elapsed:?}");
    assert_eq!(extra,0,"late provider must not produce a second wire response");
    assert!(case.state.system.cli.is_empty());assert!(case.fixture.effects.lock().unwrap().is_empty());
}

#[test]
fn browser_catalog_change_clears_stale_rows_with_tab_actions_open() {
    let mut case = BrowserCase::new();
    case.query("Owned");
    case.settle();
    case.ui.action(Action::ToggleActions);
    assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
    case.window.publish(&case.state, &case.ui);
    let before = case.ui.view();
    assert!(before.actions_open);
    assert!(before.rows[before.selection.unwrap()].id.starts_with("system.tab:"));
    assert!(before.rows.iter().any(|row| row.id == "fixture.local"));

    let (_entered, _release) = case.hold();
    case.state.applications.retain(|command| command.id != "fixture.local");
    case.state.applications_revision += 1;
    case.window.publish(&case.state, &case.ui);
    let after = case.ui.view();
    assert!(!after.actions_open);
    assert_eq!(
        after.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["fixture.second"]
    );
    assert!(case.fixture.effects.lock().unwrap().is_empty());
}

#[test]
fn exact_alias_stays_first_when_safari_tabs_arrive_late() {
    let mut case = BrowserCase::new();
    case.state.applications[0].aliases.push("owned".into());
    let (entered, release) = case.hold();
    case.query("  OwNeD  ");
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(case.window.session.rows().next().unwrap().id, "fixture.local");
    assert_eq!(case.window.session.selected().unwrap().id, "fixture.local");

    release.send(()).unwrap();
    case.settle();
    let rows: Vec<_> = case.window.session.rows().map(|row| row.id.as_str()).collect();
    assert_eq!(rows[0], "fixture.local");
    assert!(rows[1].starts_with("system.tab:root."));
    assert_eq!(case.window.session.selected().unwrap().id, "fixture.local");
    assert!(case.fixture.effects.lock().unwrap().is_empty());

    case.query("");
    assert!(case.window.session.rows().all(|row| !row.id.starts_with("system.")));
}

#[test]
fn browser_late_main_provider_preserves_navigation_without_retargeting_actions() {
    for interaction in ["navigate","actions"] {
        let mut case=BrowserCase::new();let (entered,release)=case.hold();case.query("Owned");entered.recv_timeout(Duration::from_secs(1)).unwrap();
        let action=if interaction=="navigate"{Action::Key("moveDown:".into())}else{Action::ToggleActions};
        case.ui.action(action);assert!(!process_inputs(&mut case.state,&mut case.window,&case.ui));
        let selected=case.window.session.selected().unwrap().id.clone();
        release.send(()).unwrap();case.settle();
        assert_eq!(case.window.session.selected().unwrap().id,selected,"late provider retargeted {interaction}");
        if interaction=="actions" {
            assert!(case.window.session.actions_open);
            assert!(case.window.system.snapshot.commands.is_empty());
            assert!(!case.window.session.rows().any(|row|row.id.starts_with("system.tab:")));
        } else {
            assert_eq!(selected,"fixture.second");
            assert_eq!(case.window.system.snapshot.commands.len(),2);
            assert!(case.window.session.rows().next().unwrap().id.starts_with("system.tab:root."));
        }
        assert!(case.fixture.effects.lock().unwrap().is_empty());
    }
}

#[test]
fn browser_main_provider_keeps_navigation_queued_before_admission() {
    for apply_before_admission in [false, true] {
        let mut case = BrowserCase::new();
        let (entered, release) = case.hold();
        case.ui.query("Owned");
        assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
        case.ui.action(Action::Key("moveDown:".into()));
        if apply_before_admission {
            assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
        }
        tick(&mut case.window, &case.state, &case.ui);
        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        if !apply_before_admission {
            assert!(!process_inputs(&mut case.state, &mut case.window, &case.ui));
        }
        assert_eq!(case.window.session.selected().unwrap().id, "fixture.second");

        release.send(()).unwrap();
        case.settle();
        assert!(case.window.session.row(0).unwrap().id.starts_with("system.tab:"));
        assert_eq!(case.window.session.selected().unwrap().id, "fixture.second");

        case.query("owned");
        case.settle();
        assert!(case.window.session.selected().unwrap().id.starts_with("system.tab:"));
    }
}

#[test]
fn browser_late_main_provider_never_crosses_hide_or_mode_change() {
    for hide in [true,false] {
        let mut case=BrowserCase::new();let (entered,release)=case.hold();case.query("Owned");entered.recv_timeout(Duration::from_secs(1)).unwrap();
        if hide {case.ui.action(Action::Key("cancelOperation:".into()));assert!(!process_inputs(&mut case.state,&mut case.window,&case.ui));assert!(!case.window.session.visible);}else{show_launcher_scope(&mut case.window,&case.ui,"snippets",Some(""),Instant::now()).unwrap();}
        release.send(()).unwrap();
        tick(&mut case.window,&case.state,&case.ui);
        if !hide {assert_eq!(case.window.session.launcher_scope,Some(crate::session::LauncherScope::Snippets));}
        assert!(!case.window.session.rows().any(|row|row.id.starts_with("system.tab:")));
        assert!(!case.window.system.snapshot.commands.iter().any(|row|row.id.starts_with("system.tab:")));
        if hide {assert!(case.window.system.snapshot.commands.is_empty());}
        assert!(case.fixture.effects.lock().unwrap().is_empty());
    }
}
#[test]
fn browser_superseded_query_and_old_deadline_cannot_cancel_or_republish_latest_rows() {
    let mut case=BrowserCase::new();let (entered,release)=case.hold();case.query("Owned");entered.recv_timeout(Duration::from_secs(1)).unwrap();
    let mut old=case.window.system.search.take().unwrap();
    case.query("Other");release.send(()).unwrap();case.settle();
    assert_eq!(case.window.session.query,"Other");
    assert_eq!(case.window.system.snapshot.commands.len(),1);
    assert_eq!(case.window.system.snapshot.commands[0].title,"Owned Other Tab");
    let ids=case.window.session.rows().map(|c|c.id.clone()).collect::<Vec<_>>();
    let completed=case.window.system.completed.clone();
    old.pending.deadline=Instant::now();assert!(old.pending.poll().unwrap().is_err());
    tick(&mut case.window,&case.state,&case.ui);
    assert_eq!(case.window.system.completed,completed);
    assert_eq!(case.window.session.rows().map(|c|c.id.clone()).collect::<Vec<_>>(),ids);
    assert!(case.window.system.search.is_none());assert!(case.fixture.effects.lock().unwrap().is_empty());
}
#[test]
fn launcher_ranks_each_edit_once_during_retry_and_tab_adoption() {
    let mut case = BrowserCase::new();
    case.window.sync(&case.state);
    let (entered, release) = case.hold();
    let before = crate::catalog::preparation_work().2;

    case.query("Owned");
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(crate::catalog::preparation_work().2 - before, 1);
    assert_eq!(case.window.session.rows().next().unwrap().id, "fixture.local");

    case.query("Other");
    assert!(case.window.system.retry.is_some());
    let first_revision = case.window.session.results_revision();
    for _ in 0..3 {
        case.window.system.retry.as_mut().unwrap().deadline = Instant::now();
        tick(&mut case.window, &case.state, &case.ui);
    }
    assert_eq!(crate::catalog::preparation_work().2 - before, 2);
    assert_eq!(case.window.session.results_revision(), first_revision);

    release.send(()).unwrap();
    case.settle();
    assert_eq!(crate::catalog::preparation_work().2 - before, 2);
    assert_eq!(case.window.session.rows().next().unwrap().title, "Owned Other Tab");
}

#[test]
fn ordinary_show_without_query_restores_unfiltered_ranks_and_keeps_selection() {
    let mut case = BrowserCase::new();
    case.state.applications[0].kind = "snippet".into();
    case.state.applications[1].kind = "snippet".into();
    case.state.applications.push(os::command("fixture.third".into(), "Owned Third Command".into(), None));
    case.window.sync(&case.state);
    show_launcher_scope(&mut case.window, &case.ui, "snippets", Some("Owned"), Instant::now()).unwrap();
    assert_eq!(case.window.session.row_count(), 2);
    case.window.session.select_row(Some(1));
    let selected = case.window.session.selected().unwrap().id.clone();
    case.window.show(None, Instant::now(), &case.ui).unwrap();
    tick(&mut case.window, &case.state, &case.ui);
    assert_eq!(case.window.session.selected().unwrap().id, selected);
    assert!(case.window.session.rows().any(|c|c.id == "fixture.third"));
}

#[test]
fn recency_refresh_keeps_selected_id_in_the_adopted_provider_projection() {
    let mut case = BrowserCase::new();
    case.query("Owned");
    case.settle();
    let selected = case.window.session.rows().position(|c| c.id == "fixture.local").unwrap();
    case.window.session.select_row(Some(selected));
    let before = crate::catalog::preparation_work().2;
    case.state.ranking.record_success("fixture.second", crate::activity::now()).unwrap();
    case.state.activity.usage_revision = case.state.activity.usage_revision.wrapping_add(1);
    case.window.publish(&case.state, &case.ui);

    let ids = case.window.session.rows().map(|c|c.id.as_str()).collect::<Vec<_>>();
    assert!(ids[0].starts_with("system.tab:"));
    let second_index = ids.iter().position(|id| *id == "fixture.second").unwrap();
    let local_index = ids.iter().position(|id| *id == "fixture.local").unwrap();
    assert!(second_index < local_index);
    assert_eq!(case.window.session.selected().unwrap().id, "fixture.local");
    assert_eq!(crate::catalog::preparation_work().2 - before, 1);
    assert!(!case.window.system.busy());
}

#[test]
fn removing_selected_local_command_retires_actions_and_publishes_current_rows() {
    let mut case = BrowserCase::new();
    case.query("Owned");
    case.settle();
    let selected = case.window.session.rows().position(|c| c.id == "fixture.local").unwrap();
    case.window.session.select_row(Some(selected));
    case.window.session.actions_open = true;
    case.state.applications.retain(|c| c.id != "fixture.local");
    case.state.applications_revision += 1;
    case.window.publish(&case.state, &case.ui);
    assert!(!case.window.session.actions_open);
    let view = case.ui.view();
    assert!(view.rows.iter().any(|row| row.id == "fixture.second"));
    assert!(view.rows.iter().all(|row| row.id != "fixture.local"));
}

#[test]
fn configuration_reload_publishes_current_local_rows_during_optional_search_retry() {
    let mut case = BrowserCase::new();
    let discovered = &mut case.state.applications[0];
    discovered.kind = "app".into();
    discovered.target = "org.example.owned".into();
    let mut configured = discovered.clone();
    configured.id = "fixture.configured".into();

    let (entered, release) = case.hold();
    case.query("Owned");
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    case.query("Owned Local");
    assert!(case.window.system.search.is_none());
    assert_eq!(case.window.session.rows().next().unwrap().id, "fixture.local");
    let deadline = Instant::now() + Duration::from_secs(60);
    case.window.system.retry.as_mut().expect("held worker must cause a retry").deadline = deadline;
    tick(&mut case.window, &case.state, &case.ui);
    assert_eq!(case.window.system.retry.as_ref().unwrap().deadline, deadline);

    let mut updated = serde_json::to_value(case.state.configuration.current()).unwrap();
    updated["commands"] = json!([configured]);
    crate::private_storage::write(
        &case.state.configuration.file,
        &serde_json::to_vec(&updated).unwrap(),
        true,
    )
    .unwrap();
    assert!(case.state.reload_watched().unwrap());
    case.window.publish(&case.state, &case.ui);
    release.send(()).unwrap();

    assert_eq!(case.window.session.query, "Owned Local");
    assert_eq!(
        case.ui.view().rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["fixture.configured"]
    );
}
#[test]
fn browser_main_missing_denied_throttle_cache_and_explicit_refresh_never_prompt() {
    for missing in [false,true] {
        let mut case=BrowserCase::new();assert_eq!(case.fixture.reads.load(Ordering::Acquire),0,"startup must not read Safari");
        let apps=case.fixture.apps.lock().unwrap().clone();
        if missing {case.fixture.apps.lock().unwrap().clear();}else{case.fixture.safari_denied.store(true,Ordering::Release);}
        case.query("Owned");case.settle();
        assert_eq!(case.window.session.rows().map(|c|c.id.as_str()).collect::<Vec<_>>(),["fixture.local","fixture.second"]);
        assert!(case.window.message.is_empty());assert!(case.window.system.snapshot.commands.is_empty());
        let failed_reads=case.fixture.reads.load(Ordering::Acquire);assert!(failed_reads>0);
        case.query("Owned Local");case.settle();
        assert_eq!(case.fixture.reads.load(Ordering::Acquire),failed_reads,"failed reads were not throttled");
        assert_eq!(case.window.session.rows().next().unwrap().id,"fixture.local");
        case.fixture.safari_denied.store(false,Ordering::Release);*case.fixture.apps.lock().unwrap()=apps;
        case.state.system.service.refresh();case.window.system.refresh();case.query("Other");case.settle();
        assert_eq!(case.window.system.snapshot.commands.len(),1);let token=case.window.system.snapshot.commands[0].id.clone();
        let refreshed_reads=case.fixture.reads.load(Ordering::Acquire);assert!(refreshed_reads>failed_reads);
        case.query("Owned");case.settle();
        assert_eq!(case.fixture.reads.load(Ordering::Acquire),refreshed_reads+1,"cache hit may recheck browser identity, not rediscover metadata");
        assert!(case.window.system.snapshot.commands.iter().any(|row|row.id==token));
        assert_eq!(case.window.system.snapshot.commands.len(),2);assert!(case.fixture.effects.lock().unwrap().is_empty());
    }
}
#[test]
fn browser_safari_send_crossing_the_real_deadline_stops_before_foreground_effects() {
    let fixture=Arc::new(os::fixture::Fixture::default());
    let provider=os::providers::Provider::new(fixture.clone(),false);
    let fresh=Ticket{deadline:Instant::now()+Duration::from_secs(2),live:Arc::new(||true)};
    let rows=provider.search(Scope::Tabs,"",None,&fresh).unwrap();
    let deadline=Instant::now()+Duration::from_secs(1);
    let reached=Arc::new(AtomicBool::new(false));let observed=reached.clone();
    *fixture.after_safari_select.lock().unwrap()=Some(Box::new(move |_|{
        assert!(Instant::now()<deadline,"initial reads/select did not reach the owned send before its deadline");
        observed.store(true,Ordering::Release);
        // A single bounded wait inside the owned send models its real
        // absolute deadline elapsing; no UI or original OS call occurs.
        std::thread::sleep(deadline.saturating_duration_since(Instant::now())+Duration::from_millis(1));
        assert!(Instant::now()>=deadline);
    }));
    let result=provider.execute(&rows.commands[0].id,None,&Ticket{deadline,live:Arc::new(||true)},&fixture.activate());
    assert!(reached.load(Ordering::Acquire),"owned select/send was not reached");
    assert!(Instant::now()>=deadline,"test did not cross the real deadline");
    assert_eq!(result,Err(os::CANCELLED.into()));
    assert_eq!(*fixture.effects.lock().unwrap(),["select-tab"],"expired post-send result reached foreground effects");
}
#[test]
fn browser_expired_queued_activation_never_reaches_main_queue_eligible_or_effect() {
    let (client,main)=os::main_bridge::channel();let (wake,wait)=mpsc::channel();main.attach_wake(Arc::new(move||{let _=wake.send(());}));wait.recv().unwrap();
    let ticket=Ticket{deadline:Instant::now()+Duration::from_millis(30),live:Arc::new(||true)};
    let worker=std::thread::spawn(move||client.activate(os::Identity{pid:730001,uid:0,seconds:1,micros:0},&ticket));
    wait.recv_timeout(Duration::from_secs(1)).unwrap();std::thread::sleep(Duration::from_millis(60));
    main.drain_with(||panic!("expired activation reached foreground/eligibility"),|_,_|panic!("expired activation reached native effect"));
    assert!(worker.join().unwrap().is_err());
}
#[test]
fn browser_dedicated_busy_and_expired_cli_requests_remain_errors() {
    use std::io::{BufRead,BufReader,Write};use std::os::unix::net::UnixStream;
    for expired in [false,true] {
        let mut case=BrowserCase::new();let (entered,release)=case.hold();
        let scope=if expired{Scope::MainTabs}else{Scope::Tabs};
        let pending=case.state.system.service.search(scope,"Owned".into(),None,Ticket{deadline:Instant::now()+Duration::from_secs(2),live:Arc::new(||true)},Arc::new(||{})).unwrap();entered.recv_timeout(Duration::from_secs(1)).unwrap();
        let (events,requests)=mpsc::sync_channel(8);let limits=crate::control::Limits{dispatch:if expired{Duration::from_millis(15)}else{Duration::from_secs(2)},..Default::default()};
        let server=crate::control::ControlServer::start(&case.state.configuration.paths.root,events,limits).unwrap();let socket=case.state.configuration.paths.root.join("control.sock");
        let client=std::thread::spawn(move||{let mut stream=UnixStream::connect(socket).unwrap();stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();serde_json::to_writer(&mut stream,&json!({"op":"search","mode":if expired{"commands"}else{"tabs"},"query":"Owned"})).unwrap();stream.write_all(b"\n").unwrap();let mut line=String::new();BufReader::new(stream).read_line(&mut line).unwrap();serde_json::from_str::<Value>(&line).unwrap()});
        let request=match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>request,_=>panic!("expected owned request")};
        if expired{std::thread::sleep(Duration::from_millis(25));assert!(!request.context.is_live());}
        assert!(cli_search(&mut case.state,request));let response=client.join().unwrap();release.send(()).unwrap();drop(pending);drop(server);
        assert_eq!(response["ok"],false,"dedicated/expired error was masked: {response}");
        assert!(case.state.system.cli.is_empty());assert!(case.fixture.effects.lock().unwrap().is_empty());
    }
}

#[test]
fn browser_eight_pending_cli_requests_do_not_block_live_local_root_results() {
    use std::io::{BufRead,BufReader,Write};use std::os::unix::net::UnixStream;
    fn client(socket:std::path::PathBuf,value:Value)->std::thread::JoinHandle<Value>{
        std::thread::spawn(move||{let mut stream=UnixStream::connect(socket).unwrap();stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();serde_json::to_writer(&mut stream,&value).unwrap();stream.write_all(b"\n").unwrap();let mut line=String::new();BufReader::new(stream).read_line(&mut line).unwrap();serde_json::from_str(&line).unwrap()})
    }
    let mut case=BrowserCase::new();let(events,requests)=mpsc::sync_channel(32);case.state.events=events.clone();
    let server=crate::control::ControlServer::start(&case.state.configuration.paths.root,events,Default::default()).unwrap();let socket=case.state.configuration.paths.root.join("control.sock");
    let mut clients=vec![];let mut held=None;
    for index in 0..8 {
        if index==7{case.state.system.service.refresh();held=Some(case.hold());}
        clients.push(client(socket.clone(),json!({"op":"search","mode":"commands","query":"Owned"})));
        let request=loop{match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>break request,HostEvent::UiWake=>(),_=>panic!("unexpected owned request event")}};
        assert!(cli_search(&mut case.state,request));
        assert_eq!(case.state.system.cli.len(),index+1,"each retained CLI record must come from a real admitted request");
        if index<7 {
            assert!(matches!(requests.recv_timeout(Duration::from_secs(1)).unwrap(),HostEvent::UiWake));
            // The worker's actual wake follows result publication. Give
            // its immediately following stack guard time to exit before
            // admitting the next request; no retry or synthetic Cli row.
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let (entered,release)=held.unwrap();entered.recv_timeout(Duration::from_secs(1)).unwrap();
    let start=Instant::now();let last=client(socket,json!({"op":"search","mode":"commands","query":"Owned","limit":1}));
    let request=match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>request,_=>panic!("expected ninth real CLI request")};
    assert!(cli_search(&mut case.state,request));let response=last.join().unwrap();let elapsed=start.elapsed();
    release.send(()).unwrap();
    let deadline=Instant::now()+Duration::from_secs(2);
    while !case.state.system.cli.is_empty(){poll_cli(&mut case.state);assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(1));}
    for client in clients{assert_eq!(client.join().unwrap()["ok"],true);}
    drop(server);
    assert_eq!(response["ok"],true,"optional queue capacity must not reject live local root search: {response}");
    assert_eq!(response["result"].as_array().unwrap().len(),1,"fallback must retain caller limit");
    assert_eq!(response["result"][0]["id"],"fixture.local");
    assert!(elapsed<Duration::from_millis(900));assert!(case.fixture.effects.lock().unwrap().is_empty());
}
#[test]
fn an_action_for_the_command_line_whose_time_is_up_was_not_interrupted() {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    for late in [true, false] {
        let mut case = BrowserCase::new();
        let (events, requests) = mpsc::sync_channel(8);
        let limits = crate::control::Limits { dispatch: if late { Duration::from_millis(50) } else { Duration::from_secs(300) }, ..Default::default() };
        let _server = crate::control::ControlServer::start(&case.state.configuration.paths.root, events, limits).unwrap();
        let mut client = Some(UnixStream::connect(case.state.configuration.paths.root.join("control.sock")).unwrap());
        writeln!(client.as_mut().unwrap(), "{}", json!({"op":"execute","id":"owned.hangs"})).unwrap();
        let Ok(HostEvent::Request(request)) = requests.recv_timeout(Duration::from_secs(30)) else { panic!("owned request") };
        let command: rustcast_core::Command = serde_json::from_value(json!({"id":"owned.hangs","title":"Owned","kind":"builtin","target":"analytics"})).unwrap();
        let record = record_start(&mut case.state, &command, "cli", &json!({}));
        let (release, wait) = mpsc::channel::<()>();
        let pending = case.state.system.service.effect(Ticket { deadline: Instant::now() + Duration::from_secs(300), live: Arc::new(|| true) }, Arc::new(|| {}), move |_| { let _ = wait.recv(); Ok(()) }).unwrap();
        let context = request.context.clone();
        let revision = case.state.configuration.revision;
        case.state.system.cli.push(Cli { request, pending: CliPending::Action(pending), scope: Scope::MainTabs, revision, record: Some(record) });
        if !late { client = None; }
        let end = Instant::now() + Duration::from_secs(30);
        while context.is_live() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(2)); }
        poll_cli(&mut case.state);
        release.send(()).unwrap();
        let log = case.state.activity.entries(&json!({"commandID":"owned.hangs","errorsOnly":true}));
        assert_eq!((log.len(), log[0]["code"].as_str()), (1, Some(if late { "timeout" } else { "interrupted" })));
        assert_eq!(case.state.activity.own_failures(7)["failures"], i64::from(late));
        drop(client);
    }
}
