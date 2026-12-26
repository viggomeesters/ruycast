#[test]
#[ignore = "owned performance benchmark"]
fn benchmark_owned_clipboard_projection_and_lookup() {
    let clips: Vec<rustcast_core::Clip> = (0..200).map(|i| serde_json::from_value(json!({"id":format!("owned-{i}"),"text":"abcdefgh\n".repeat(1800),"date":"2026-01-01T00:00:00Z","source":"fixture"})).unwrap()).collect();
    let mut before = Vec::new(); let mut after = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let rows: Vec<rustcast_core::Command> = clips.iter().map(|clip| {
            let title: String = clip.text.replace(['\n','\r'], " ").chars().take(240).collect();
            serde_json::from_value(json!({"id":format!("clipboard:{}",clip.id),"title":title,"kind":"snippet","target":clip.text,"aliases":[]})).unwrap()
        }).collect();
        std::hint::black_box(rows); before.push(start.elapsed().as_micros());
        let start = Instant::now();
        std::hint::black_box(clips.iter().map(clipboard_command).collect::<Vec<_>>()); after.push(start.elapsed().as_micros());
    }
    before.sort_unstable(); after.sort_unstable();
    eprintln!("owned projection 200x16KiB: before p50={}us p95={}us; after p50={}us p95={}us", before[15], before[28], after[15], after[28]);
    let ids: Vec<_> = (0..1000).map(|i| format!("owned-{i}")).collect();
    let mut linear = Vec::new(); let mut indexed = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let found: Vec<_> = ids.iter().map(|id| ids.iter().find(|candidate| *candidate == id)).collect();
        std::hint::black_box(found); linear.push(start.elapsed().as_micros());
        let start = Instant::now();
        let mut index = std::collections::HashMap::new();
        for id in &ids { index.entry(id.as_str()).or_insert(id); }
        let found: Vec<_> = ids.iter().map(|id| index.get(id.as_str())).collect();
        std::hint::black_box(found); indexed.push(start.elapsed().as_micros());
    }
    linear.sort_unstable(); indexed.sort_unstable();
    eprintln!("owned lookup 1000x1000: linear p50={}us p95={}us; indexed p50={}us p95={}us", linear[15], linear[28], indexed[15], indexed[28]);
    for n in [1, 8, 32, 64, 128] {
        let mut linear = Vec::new(); let mut indexed = Vec::new();
        for _ in 0..30 {
            let start = Instant::now();
            for id in &ids[ids.len()-n..] { std::hint::black_box(ids.iter().find(|candidate| *candidate == id)); }
            linear.push(start.elapsed().as_micros());
            let start = Instant::now();
            let mut index = std::collections::HashMap::with_capacity(ids.len());
            for id in &ids { index.entry(id.as_str()).or_insert(id); }
            for id in &ids[ids.len()-n..] { std::hint::black_box(index.get(id.as_str())); }
            indexed.push(start.elapsed().as_micros());
        }
        linear.sort_unstable(); indexed.sort_unstable();
        eprintln!("owned lookup {n}/1000 late hits p50: linear={}us indexed={}us", linear[15], indexed[15]);
    }
}
#[test]
fn clipboard_lookup_keeps_first_duplicate_across_small_and_large_rows() {
    let clips: Vec<rustcast_core::Clip> = ["first", "second"].into_iter().map(|date| serde_json::from_value(json!({"id":"duplicate","text":"owned","date":date,"source":"fixture"})).unwrap()).collect();
    for row_count in [0, 1, 7, 8, 16_383, 16_384] {
        let index = clipboard_lookup(&clips, row_count);
        assert_eq!(index.is_some(), row_count >= 16_384);
        assert_eq!(lookup_clip(&clips, index.as_ref(), "duplicate").unwrap().date, "first");
        assert!(lookup_clip(&clips, index.as_ref(), "missing").is_none());
    }
}
#[test]
fn clipboard_projection_keeps_full_target_and_legacy_title() {
    for text in ["short\nwith\rbreaks".to_owned(), format!("{}\n尾", "é".repeat(300))] {
        let clip: rustcast_core::Clip = serde_json::from_value(json!({"id":"owned","text":text,"date":"2026-01-01T00:00:00Z","source":"fixture"})).unwrap();
        let actual = clipboard_command(&clip);
        let expected_title: String = clip.text.replace(['\n','\r'], " ").chars().take(240).collect();
        let expected: rustcast_core::Command = serde_json::from_value(json!({"id":"clipboard:owned","title":expected_title,"kind":"snippet","target":clip.text,"aliases":[]})).unwrap();
        assert_eq!(serde_json::to_value(actual).unwrap(), serde_json::to_value(expected).unwrap());
    }
    for (kind, urls, expected) in [("image", vec![], "Image"), ("files", vec!["file:///tmp/owned.txt", "file:///tmp/second.txt"], "owned.txt +1")] {
        let clip: rustcast_core::Clip = serde_json::from_value(json!({"id":"owned","text":"original target","date":"2026-01-01T00:00:00Z","source":"fixture","contentType":kind,"fileURLs":urls})).unwrap();
        let command = clipboard_command(&clip);
        assert_eq!(command.title, expected);
        assert_eq!(command.target, "original target");
    }
}
#[test]
fn original_exact_alias_title_multiterm_and_uppercase_resolution() {
    let (_temp, mut state, window, _, _) = setup();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"].as_array_mut().unwrap().push(json!({
        "id": "link",
        "title": "Finder documentation",
        "kind": "url",
        "target": "https://example.com",
        "aliases": ["docs"]
    }));
    state.configuration.save(&config).unwrap();

    assert_eq!(system::local(&state, "finder", 0)[0].id, "app.finder");
    assert_eq!(system::local(&state, "finder documentation", 0)[0].id, "link");
    assert_eq!(resolve_command(&state, &window, "DOCS").unwrap().0.id, "link");
}

#[test]
fn keys_typed_before_the_fields_are_on_screen_are_not_lost() {
    let (_temp, mut state, _, _, _) = setup();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([{"id":"script.fixture","title":"Inline input","kind":"script","target":"/bin/echo","arguments":["{input}"],"inputPrompt":"Text","aliases":["own"]},{"id":"script.other","title":"Another","kind":"script","target":"/bin/echo","arguments":["{input}"],"inputPrompt":"Text","aliases":["other"]}]);
    state.configuration.save(&config).unwrap();
    let mut window = WindowRuntime::new(crate::session::Session::new(state.configuration.current().commands.clone()), Default::default(), &state);
    let (tx, _rx) = mpsc::sync_channel(8);
    let ui = Connection::new(tx, false);
    window.show(Some(""), Instant::now(), &ui).unwrap();
    let mut typed = |window: &mut WindowRuntime, text: &str| {
        ui.query(text);
        process_inputs(&mut state, window, &ui);
        window.editing.token().map(|token| (token, window.editing.input(token).unwrap().1.to_owned()))
    };
    let (first, text) = typed(&mut window, "own a").unwrap();
    assert_eq!(text, "a");
    let (second, text) = typed(&mut window, "own abc").unwrap();
    assert!(second != first && text == "abc");
    assert!(typed(&mut window, "ow").is_none(), "a letter was taken away");
    assert!(!window.typed_editor.as_ref().is_some_and(|typed| typed.from_start));
    typed(&mut window, "own ").unwrap();
    assert!(window.typed_editor.as_ref().unwrap().from_start);
    typed(&mut window, "own r").unwrap();
    assert!(window.typed_editor.as_ref().unwrap().from_start, "typed while the field was on its way");
    typed(&mut window, "other r").unwrap();
    assert!(!window.typed_editor.as_ref().unwrap().from_start, "another command");
    typed(&mut window, "own r").unwrap();
    assert!(!window.typed_editor.as_ref().unwrap().from_start);
    let (third, _) = typed(&mut window, "own ready").unwrap();
    // Return also belongs to the row that is not on screen yet.
    ui.action(Action::Key("insertNewline:".into()));
    process_inputs(&mut state, &mut window, &ui);
    assert!(window.typed_editor.is_none(), "Return reached the editor {third}: {}", window.message);
}
#[test]
fn text_typed_as_a_search_does_not_become_a_password() {
    let (_temp, state, mut window, _, _) = setup();
    let command = state.configuration.current().commands[0].clone();
    let fields = || crate::template_form::Fields::new(vec![crate::templates::Field { id: "Token".into(), label: "Token".into(), secret: true, ..Default::default() }]);
    let mut open = |tail: &str, from_start: bool| open_typed(&state, &mut window, &command, fields(), tail, from_start).map(|_| window.editing.view().unwrap().template_fields.unwrap().0[0].default_value.clone());
    assert_eq!(open("visible", false).as_deref(), Some(""), "the row opens without it");
    assert_eq!(open("", true).as_deref(), Some(""));
    assert_eq!(open("k", true).as_deref(), Some("k"), "typed when the hidden field was on its way");
}
#[test]
fn interactive_alias_capture_resets_hotkey_source() {
    let (_temp, mut state, _, _, _) = setup();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([{
        "id":"script.fixture",
        "title":"Inline input",
        "kind":"script",
        "target":"/bin/echo",
        "arguments":["{input}"],
        "inputPrompt":"Text",
        "aliases":["echo-inline"]
    }]);
    state.configuration.save(&config).unwrap();
    let mut window = WindowRuntime::new(
        crate::session::Session::new(state.configuration.current().commands.clone()),
        Default::default(),
        &state,
    );
    let (tx, _rx) = mpsc::sync_channel(8);
    let ui = Connection::new(tx, false);
    window.show(Some(""), Instant::now(), &ui).unwrap();
    window.native_source = "hotkey";

    ui.query("echo-inline Café & spaces");
    process_inputs(&mut state, &mut window, &ui);

    assert_eq!(window.native_source, "launcher");
    let editor = window.editing.view().expect("inline alias editor opened");
    assert_eq!(editor.id, "script.fixture");
    assert_eq!(editor.mode, crate::actions::Mode::Input);
    assert!(editor.run_inline);
    assert_eq!(window.editing.input(editor.token).unwrap().1, "Café & spaces");
    assert_eq!(window.session.query, "echo-inline");
}

#[test]
fn original_bounded_typo_fallback_keeps_resolution_literal() {
    let (_temp, mut state, window, _, _) = setup();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([{
        "id": "finder",
        "title": "Finder",
        "kind": "app",
        "target": "com.apple.finder"
    }]);
    state.configuration.save(&config).unwrap();

    match resolve_command(&state, &window, "fnider") {
        Err(error) => assert_eq!(error, "Unknown command."),
        Ok(_) => panic!("literal resolution must not use typo fallback"),
    }
    assert_eq!(resolve_command(&state, &window, "finder").unwrap().0.id, "finder");
}

#[test]
fn disabled_catalog_item_is_filtered_from_typo_fallback() {
    let (_temp, mut state, _window, _, mut enabled) = private_fixture("typo.enabled", false);
    enabled.title = "Calendar".into();
    enabled.kind = "url".into();
    enabled.target = "https://example.com".into();
    let mut disabled = enabled.clone();
    disabled.id = "typo.disabled".into();
    disabled.title = "Finder".into();
    disabled.enabled = Some(false);
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([enabled, disabled]);
    state.configuration.save(&config).unwrap();

    assert!(system::local(&state, "fnider", 0).is_empty());
}

#[test]
fn watched_reload_preserves_one_fresh_cli_reply_cancellation_and_shutdown() {
    use std::io::{BufRead,BufReader,Write}; use std::os::unix::net::UnixStream;
    fn client(socket: std::path::PathBuf) -> std::thread::JoinHandle<Value> {
        std::thread::spawn(move||{let mut stream=UnixStream::connect(socket).unwrap();stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();writeln!(stream,"{}",json!({"op":"reload"})).unwrap();let mut line=String::new();BufReader::new(stream).read_line(&mut line).unwrap();serde_json::from_str(&line).unwrap()})
    }
    for mode in ["complete","cancel","quit"] {
        let (_temp,mut state,mut palette,_ui,_)=private_fixture("watch.old",false);
        let mut management=WindowRuntime::new(crate::session::Session::new(vec![]),Default::default(),&state);
        let(events,requests)=mpsc::sync_channel(32);state.events=events.clone();
        let limits=crate::control::Limits{dispatch:if mode=="cancel"{Duration::from_millis(60)}else{Duration::from_secs(3)},..Default::default()};
        let mut server=crate::control::ControlServer::start(&state.configuration.paths.root,events.clone(),limits).unwrap();
        state.writer=Some(crate::configuration_jobs::Writer::new(server.profile_lease(),events,None));
        let(entered,wait)=mpsc::sync_channel(1);let(release,hold)=mpsc::sync_channel(1);
        state.writer.as_mut().unwrap().start(&state.configuration,Arc::new(||true),false,move|store|{let mut payload=ConfigPayload::reload(store)?;payload.response=Some(json!({"ok":true,"watchOnly":true}));entered.send(()).unwrap();hold.recv_timeout(Duration::from_secs(2)).unwrap();Ok(payload)}).unwrap();
        state.config_context=Some(ConfigContext::Watch);wait.recv_timeout(Duration::from_secs(1)).unwrap();
        let socket=state.configuration.paths.root.join("control.sock");let mut reply=Some(client(socket.clone()));
        let request=match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>request,_=>panic!("owned reload request")};
        state.admit_cli_reload(request);
        assert!(matches!(state.config_context,Some(ConfigContext::WatchThenCli(_))));
        if mode=="complete" {
            let rejected=client(socket);
            let request=match requests.recv_timeout(Duration::from_secs(1)).unwrap(){HostEvent::Request(request)=>request,_=>panic!("second owned reload request")};
            state.admit_cli_reload(request);assert_eq!(rejected.join().unwrap()["ok"],false);
            assert!(matches!(state.config_context,Some(ConfigContext::WatchThenCli(_))));
        }
        let mut replacement=serde_json::to_value(state.configuration.current()).unwrap();
        replacement["commands"].as_array_mut().unwrap().push(json!({"id":"watch.new","title":"New","kind":"script","target":"/owned/fake"}));
        std::fs::write(&state.configuration.file,serde_json::to_vec(&replacement).unwrap()).unwrap();
        if mode=="cancel" {std::thread::sleep(Duration::from_millis(90));}
        let mut closed_before_release=None;
        if mode=="quit" {state.writer.as_ref().unwrap().stop();let mut deliveries=vec![];state.cancel_configuration_reply(&mut deliveries);assert_eq!(deliveries.len(),1);assert!(state.config_context.is_none());let response=reply.take().unwrap().join().unwrap();assert_eq!(response["ok"],false);closed_before_release=Some(response);}
        release.send(()).unwrap();
        let deadline=Instant::now()+Duration::from_secs(2);
        while state.config_busy() || state.config_context.is_some() {finish_configuration(&mut state,&mut palette,&mut management);assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(1));}
        let response=closed_before_release.unwrap_or_else(||reply.take().unwrap().join().unwrap());
        assert_eq!(response["ok"],mode=="complete","{mode}: {response}");
        assert!(response.get("watchOnly").is_none());
        assert_eq!(state.configuration.current().commands.iter().any(|c|c.id=="watch.new"),mode=="complete");
        if mode=="complete" {assert_eq!(response["result"]["commands"],state.configuration.current().commands.len());assert!(response["configurationWrite"].is_object());}
        server.stop();
    }
}
#[test]
fn utility_history_stale_show_logs_original_error_without_mutating_native_intent() {
    let (_temp, mut state, mut window, ui, mut command) = private_fixture("owned-trace-input", false);
    command.kind = "builtin".into(); command.target = "utility-text-history".into();
    let received = Instant::now();
    window.visibility_intent = Some(received+Duration::from_secs(1));
    let before = (window.session.visible,window.session.query.clone(),window.visibility_intent);
    let (_, account) = utilities::open_command(&mut state,&mut window,&ui,&command,received,&json!({"input":"trace-input"}));
    let (result, trace) = account(&mut state);
    assert_eq!(result.unwrap_err(), "A newer palette action superseded this request.");
    assert_eq!((window.session.visible,window.session.query.clone(),window.visibility_intent),before);
    let logs = state.activity.entries(&json!({"commandID":"owned-[redacted]","errorsOnly":true}));
    assert_eq!(logs[0]["message"], "A newer palette action superseded this request.");
    assert_eq!(logs[0]["traceID"], trace.unwrap());
    assert!(!state.activity.counts.contains_key(&command.id));
}
#[test]
fn discovered_application_refreshes_an_existing_palette_query() {
    let (_temp, mut state, mut window, ui, local) = private_fixture("local.fixture", false);
    window.session.set_query("New App");
    let before_revision = window.session.results_revision();
    assert!(window.session.rows().next().is_none());

    let mut discovered = local;
    discovered.id = "discovered.test".into();
    discovered.title = "New App".into();
    discovered.kind = "application".into();
    discovered.target = "/owned/New App.app".into();
    state.applications = vec![discovered];
    state.applications_revision += 1;
    window.sync(&state);
    window.publish(&state, &ui);

    assert_eq!(
        window.session.rows().map(|command| command.id.as_str()).collect::<Vec<_>>(),
        ["discovered.test"]
    );
    assert!(window.session.results_revision() > before_revision);
}

#[test]
fn configuration_reload_deduplicates_discovered_app_in_active_palette() {
    let (_temp, mut state, mut window, ui, local) = private_fixture("local.fixture", false);
    window.session.set_query("New App");
    let before_revision = window.session.results_revision();

    let mut discovered = local.clone();
    discovered.id = "discovered.test".into();
    discovered.title = "New App".into();
    discovered.kind = "app".into();
    discovered.target = "org.test.app".into();
    state.applications = vec![discovered];
    state.applications_revision += 1;
    window.sync(&state);
    window.publish(&state, &ui);
    assert_eq!(
        window.session.rows().map(|command| command.id.as_str()).collect::<Vec<_>>(),
        ["discovered.test"]
    );

    let mut replacement = local;
    replacement.id = "replacement".into();
    replacement.title = "New App".into();
    replacement.kind = "app".into();
    replacement.target = "org.test.app".into();
    let mut changed = serde_json::to_value(state.configuration.current()).unwrap();
    changed["commands"] = json!([replacement]);
    crate::private_storage::write(
        &state.configuration.file,
        &serde_json::to_vec(&changed).unwrap(),
        true,
    )
    .unwrap();
    assert!(state.reload_watched().unwrap());
    window.sync(&state);
    window.publish(&state, &ui);

    assert_eq!(window.session.query, "New App");
    assert_eq!(
        window.session.rows().map(|command| command.id.as_str()).collect::<Vec<_>>(),
        ["replacement"]
    );
    assert!(window.session.results_revision() > before_revision);
}

#[test]
fn prepared_local_catalog_reuses_index_and_separates_ranking_usage_and_projection() {
    let (_temp, mut state, mut window, _ui, mut a) = private_fixture("cache.a", false);
    a.title = "Owned cache".into();
    let mut b = a.clone(); b.id = "cache.b".into();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([a, b]);
    state.configuration.save(&config).unwrap();
    window.session.set_query("palette stays");
    let palette = (window.session.query.clone(), window.session.results_revision(), window.session.selection);
    let ids = |commands: Vec<rustcast_core::Command>| commands.into_iter().map(|c|c.id).collect::<Vec<_>>();
    assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.a", "cache.b"]);
    let work = crate::catalog::preparation_work();
    for _ in 0..1000 { assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.a", "cache.b"]); }
    let after = crate::catalog::preparation_work();
    assert_eq!((after.0-work.0,after.1-work.1,after.2-work.2), (0,0,1000));
    assert_eq!((window.session.query.clone(),window.session.results_revision(),window.session.selection),palette);
    state.ranking.record_success("cache.b", 1_700_000_000.).unwrap();
    assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.b", "cache.a"]);
    let ranked=crate::catalog::preparation_work();
    assert_eq!((ranked.0-after.0,ranked.1-after.1),(0,1));
    for _ in 0..1000 { assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.b", "cache.a"]); }
    let repeated=crate::catalog::preparation_work();
    assert_eq!((repeated.0,repeated.1),(ranked.0,ranked.1));
    state.ranking.reset().unwrap();
    assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.a", "cache.b"]);
    assert_eq!(crate::catalog::preparation_work().1,ranked.1+1);
    state.activity.counts.insert("cache.b".into(),7); state.activity.usage_revision+=1;
    assert_eq!(system::local(&state,"",0)[0].id,"cache.b");
    assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.a", "cache.b"]);
    let before_theme=crate::catalog::preparation_work();
    config["theme"]=json!("graphite"); state.configuration.save(&config).unwrap();
    assert_eq!(ids(system::local(&state,"Owned cache",0)), ["cache.a", "cache.b"]);
    let after_theme=crate::catalog::preparation_work();
    assert_eq!((after_theme.0,after_theme.1),(before_theme.0,before_theme.1));
    config["commands"][0]["title"]=json!("Changed cache");
    config["commands"][0]["enabled"]=json!(false);
    state.configuration.save(&config).unwrap();
    assert_eq!(ids(system::local(&state,"Owned cache",0)),["cache.b"]);
    let changed=crate::catalog::preparation_work(); assert_eq!(changed.0,after_theme.0+1);
    let mut app=b; app.id="app.owned-cache".into(); app.kind="application".into(); app.target="/owned/Cache.app".into();
    state.applications=vec![app]; state.applications_revision+=1;
    assert_eq!(ids(system::local(&state,"Owned cache",0)),["cache.b","app.owned-cache"]);
    assert_eq!(crate::catalog::preparation_work().0,changed.0+1);
    config["commands"][1]["target"]=json!("/owned/new-script");
    config["commands"][1]["arguments"]=json!(["literal {query}","NUL\u{0}tail"]);
    state.configuration.save(&config).unwrap();
    let literal=system::local(&state,"Owned cache",1).remove(0);
    assert_eq!(literal.id,"cache.b");
    assert_eq!(literal.target,"/owned/new-script");
    assert_eq!(literal.arguments,["literal {query}","NUL\u{0}tail"]);

    let mut scenario=serde_json::to_value(state.configuration.current()).unwrap();
    scenario["commands"][0]["id"]=json!("cached.a");
    scenario["commands"][0]["title"]=json!("Identical");
    scenario["commands"][0]["enabled"]=json!(true);
    scenario["commands"][1]["id"]=json!("cached.b");
    scenario["commands"][1]["title"]=json!("Identical");
    scenario["commands"][1]["enabled"]=json!(true);
    state.configuration.save(&scenario).unwrap();
    assert_eq!(ids(system::local(&state,"identical",0)),["cached.a","cached.b"]);
    state.ranking.record_success("cached.b",1_700_000_001.).unwrap();
    assert_eq!(ids(system::local(&state,"identical",0)),["cached.b","cached.a"]);
    scenario["commands"][1]["enabled"]=json!(false);
    state.configuration.save(&scenario).unwrap();
    assert_eq!(ids(system::local(&state,"identical",0)),["cached.a"]);

    let mut replacement=scenario["commands"][0].clone();
    replacement["id"]=json!("cached.replacement");
    replacement["title"]=json!("Identical");
    replacement["kind"]=json!("url");
    replacement["target"]=json!("https://example.com/new");
    replacement["enabled"]=json!(true);
    scenario["commands"]=json!([replacement]);
    state.configuration.save(&scenario).unwrap();
    assert_eq!(ids(system::local(&state,"identical",0)),["cached.replacement"]);
}

#[test]
fn prepared_palette_theme_does_not_reindex_reprepare_or_reevaluate() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("cache.palette", false);
    window.session.set_query("Owned private"); window.publish(&state,&ui);
    let results=window.session.results_revision();
    let selected=window.session.selected().unwrap().id.clone();
    let work=crate::catalog::preparation_work();
    let revision=state.configuration.revision;
    let mut config=serde_json::to_value(state.configuration.current()).unwrap();
    config["theme"]=json!("graphite"); state.configuration.save(&config).unwrap();
    assert!(state.configuration.revision>revision);
    window.sync(&state);
    assert_eq!(window.config_revision,state.configuration.revision);
    assert_eq!(crate::catalog::preparation_work(),work);
    assert_eq!(window.session.results_revision(),results);
    assert_eq!(window.session.selected().unwrap().id,selected);
    config["commands"][0]["title"]=json!("Different command"); state.configuration.save(&config).unwrap();
    window.sync(&state);
    assert!(window.session.results_revision()>results);
    assert!(window.session.selected().is_none());
    assert_eq!(crate::catalog::preparation_work().0,work.0+1);
}

#[test]
fn palette_status_changes_preserve_rows_and_selection_updates_publish() {
    let (_temp, mut state, mut window, ui, mut local) = private_fixture("status.first", false);
    local.title = "Owned private fixture".into();
    local.kind = "url".into();
    local.target = "https://example.com/first".into();
    let mut second = local.clone();
    second.id = "status.second".into();
    second.title = "Owned private fixture second".into();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([local, second]);
    state.configuration.save(&config).unwrap();
    state.clipboard = Some(crate::clipboard_history::Store::open(
        &state.configuration.paths.root,
        &state.configuration.current().clipboard,
    ).unwrap());
    window.sync(&state);
    window.session.launcher_scope = Some(crate::session::LauncherScope::Quicklinks);
    window.session.set_query("Owned private");
    window.session.select_row(Some(0));
    window.publish(&state, &ui);

    let baseline = ui.view();
    let ids = baseline.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["status.first", "status.second"]);
    let selected_id = window.session.selected().unwrap().id.clone();
    let results_revision = window.session.results_revision();
    let preparation = crate::catalog::preparation_work();
    state.clipboard.as_mut().unwrap().pause(true, || true).unwrap();
    window.publish(&state, &ui);

    let clipboard_status = ui.view();
    assert_eq!(clipboard_status.query, baseline.query);
    assert_eq!(clipboard_status.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ids);
    assert_eq!(window.session.results_revision(), results_revision);
    assert_eq!(window.session.selected().unwrap().id, selected_id);
    assert_eq!(clipboard_status.selection, baseline.selection);
    assert_eq!(clipboard_status.rows_revision, baseline.rows_revision);
    assert_eq!(crate::catalog::preparation_work(), preparation);

    state.configuration.last_error = Some("Fixture configuration error".into());
    window.publish(&state, &ui);
    let error_status = ui.view();
    assert_eq!(error_status.message, "Config: Fixture configuration error");
    assert_eq!(error_status.query, baseline.query);
    assert_eq!(error_status.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ids);
    assert_eq!(error_status.selection, baseline.selection);
    assert_eq!(window.session.results_revision(), results_revision);
    assert_eq!(window.session.selected().unwrap().id, selected_id);
    assert_eq!(error_status.rows_revision, baseline.rows_revision);
    assert_eq!(crate::catalog::preparation_work(), preparation);

    window.session.select_row(Some(1));
    window.publish(&state, &ui);
    let selected = ui.view();
    assert_eq!(selected.selection, Some(1));
    assert!(selected.revision > error_status.revision);
    assert_eq!(selected.rows_revision, baseline.rows_revision);
    assert_eq!(selected.query, baseline.query);
    assert_eq!(selected.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ids);
    assert_eq!(window.session.results_revision(), results_revision);
    assert_eq!(window.session.selected().unwrap().id, "status.second");
    assert_eq!(crate::catalog::preparation_work(), preparation);
}

#[test]
fn settings_presentation_ignores_palette_navigation_and_clears_configuration_error() {
    let (_temp, mut state, mut palette, palette_ui, _) = private_fixture("settings.palette", false);
    palette.session.set_query("fixture");
    palette.session.select_row(Some(0));
    palette.publish(&state, &palette_ui);

    let (events, _) = mpsc::sync_channel(8);
    let settings_ui = Connection::new_management(events, true);
    let mut settings = WindowRuntime::new(
        crate::session::Session::management(state.configuration.current().commands.clone()),
        Default::default(),
        &state,
    );
    settings.session.visible = true;
    settings.session.navigate("tab", "advanced").unwrap();
    let revision = state.configuration.revision;
    assert!(state.healthy(true, None));
    state.configuration.last_error = Some("Fixture configuration error".into());
    assert!(!state.healthy(true, None));
    settings.publish(&state, &settings_ui);

    let initial_view = settings_ui.view();
    let initial_surface = initial_view.settings.clone().unwrap();
    assert_eq!(initial_surface.tab, "advanced");
    assert_eq!(initial_surface.message, "Config: Fixture configuration error");
    assert_eq!(initial_surface.directory, state.configuration.file.parent().unwrap().display().to_string());
    assert_eq!(initial_surface.path, state.configuration.file.display().to_string());
    let nav_revision = initial_surface.navigation_revision;

    palette.session.set_query("changed query");
    palette.clipboard_selection = 2;
    palette.publish(&state, &palette_ui);
    settings.publish(&state, &settings_ui);
    let navigated = settings_ui.view();
    assert_eq!(navigated.settings.as_ref(), Some(&initial_surface));
    assert_eq!(navigated.settings.as_ref().unwrap().navigation_revision, nav_revision);
    assert_eq!(state.configuration.revision, revision);

    state.configuration.last_error = None;
    settings.publish(&state, &settings_ui);
    let recovered = settings_ui.view();
    let recovered_surface = recovered.settings.as_ref().unwrap();
    assert!(recovered_surface.message.is_empty());
    assert!(recovered.message.is_empty());
    assert!(recovered.revision > navigated.revision);
    assert_eq!(recovered_surface.tab, "advanced");
    assert_eq!(recovered_surface.directory, initial_surface.directory);
    assert_eq!(recovered_surface.path, initial_surface.path);
    assert_eq!(recovered_surface.navigation_revision, nav_revision);
    assert_eq!(state.configuration.revision, revision);
}

#[test]
fn clipboard_escape_retires_pending_search_and_keeps_return_query() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.import(&json!([{"id":"raycast-owned-a","text":"owned first","date":crate::clipboard_history::now(),"source":"fixture"}]), &settings, || true).unwrap();
    state.clipboard = Some(store);
    window.show(Some("finder"), Instant::now(), &ui).unwrap();
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.begin_clipboard_scan("owned", None);
    ui.action(Action::Key("cancelOperation:".into()));
    process_inputs(&mut state, &mut window, &ui); window.publish(&state, &ui);
    assert!(!window.session.visible);
    assert!(window.clipboard_scan.is_none() && !window.clipboard_unpublished);
    assert_eq!(window.session.catalog.len(), 0);
    let intent = window.query_intent;
    ui.query("retired hidden input"); process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.query_intent, intent);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    let revision=state.clipboard.as_ref().unwrap().revision;
    let id=window.session.selected().and_then(|c|c.id.strip_prefix("clipboard:")).map(str::to_owned);
    ui.action(Action::Clipboard { operation:"back".into(), id, revision, epoch:window.epoch, dismissal:window.dismissal });
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.session.query, "finder");
}
#[test]
fn leaving_the_clipboard_history_does_not_index_the_commands_again() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.import(&json!([{"id":"raycast-owned-a","text":"owned first","date":crate::clipboard_history::now(),"source":"fixture"}]), &settings, || true).unwrap();
    state.clipboard = Some(store);
    window.show(Some(""), Instant::now(), &ui).unwrap();
    window.publish(&state, &ui);
    let launcher = |window: &WindowRuntime| (0..window.session.catalog.len()).map(|i| window.session.catalog.command(i).id.clone()).collect::<Vec<_>>();
    let before = launcher(&window);
    assert!(before.iter().any(|id| id == "script.fixture"));
    for hidden in [false, true] {
        show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
        window.publish(&state, &ui);
        assert_eq!(launcher(&window), ["clipboard:raycast-owned-a"]);
        if hidden { window.session.visible = false; window.sync(&state); }
        let (indexed, ..) = crate::catalog::preparation_work();
        // Without a query, as `ruycast show` does, and with an empty one.
        window.show(hidden.then_some(""), Instant::now(), &ui).unwrap();
        window.publish(&state, &ui);
        assert_eq!(crate::catalog::preparation_work().0, indexed, "hidden={hidden}");
        assert_eq!(launcher(&window), before);
    }
    // What changed meanwhile is taken over all the same.
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"][0]["title"] = json!("Another name");
    state.configuration.save(&config).unwrap();
    window.show(Some("another name"), Instant::now(), &ui).unwrap();
    window.publish(&state, &ui);
    assert_eq!(window.session.selected().unwrap().title, "Another name");
}
/// Every write waits for the disk, together some 35 ms. The view goes first.
#[test]
fn a_view_that_a_command_opens_is_published_before_its_use_is_written() {
    for target in ["snippets", "search-files", "utility-text-history"] {
        let (_temp, mut state, mut window, ui, mut command) = private_fixture("own.view", false);
        command.kind = "builtin".into(); command.target = target.into(); command.arguments.clear();
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        config["commands"] = json!([command]);
        state.configuration.save(&config).unwrap();
        window.session.visible = false;
        window.native_source = "hotkey";
        let log = state.activity.path();
        let usage = state.configuration.paths.root.join("usage.json");
        let before = std::fs::read(&log).ok();
        let shown = ui.view().show_serial;
        admit_native_command(&mut state, &mut window, &ui, ui.latest_dismissal(), command).unwrap();
        window.publish(&state, &ui);
        assert!(ui.view().visible && ui.view().show_serial > shown, "{target}");
        assert_eq!(std::fs::read(&log).ok(), before, "{target} wrote before it was published");
        assert!(!usage.exists(), "{target} counted on disk before it was published");
        assert!(window.run_afterwards(&mut state));
        assert!(usage.exists());
        assert_eq!(state.activity.counts["own.view"], 1, "{target}");
        let phases: Vec<_> = state.activity.entries(&json!({"commandID":"own.view"})).iter().map(|e| e["phase"].as_str().unwrap().to_owned()).collect();
        assert_eq!(phases, ["command.finish", "command.start"], "{target}");
        assert!(!window.run_afterwards(&mut state));
    }
}
/// Whoever clicks while the use is written clicks in the view that is shown.
#[test]
fn a_click_during_the_write_after_an_opening_still_counts() {
    for (target, source) in [("snippets", "hotkey"), ("snippets", "launcher"), ("search-files", "launcher"), ("search-files", "hotkey")] {
        let what = format!("{target} from the {source}");
        let (_temp, mut state, mut window, ui, mut command) = private_fixture("own.view", false);
        command.kind = "builtin".into(); command.target = target.into(); command.arguments.clear();
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        let snippet = |id: &str| json!({"id":id,"title":id,"kind":"snippet","target":"Dear {argument name=\"Name\"}"});
        config["commands"] = json!([command, snippet("own.first"), snippet("own.second")]);
        config["showSuggestions"] = json!(true);
        state.configuration.save(&config).unwrap();
        // The use of this command puts it above the others.
        let earlier = crate::activity::now() - 60.;
        state.ranking.record_success("own.first", earlier).unwrap();
        state.ranking.record_success("own.second", earlier).unwrap();
        window.session.visible = false;
        window.native_source = source;
        admit_native_command(&mut state, &mut window, &ui, ui.latest_dismissal(), command).unwrap();
        window.publish(&state, &ui);
        let ids = |window: &WindowRuntime| window.session.rows().map(|row| row.id.clone()).collect::<Vec<_>>();
        let (shown, rows) = (ui.view(), ids(&window));
        assert!(window.run_afterwards(&mut state));
        window.sync(&state);
        assert_eq!(ids(&window), rows, "{what}");
        assert_eq!(window.session.results_revision(), shown.catalog_revision, "{what}");
        assert_eq!(state.ranking.entries().contains_key("own.view"), source == "launcher", "{what}");
        if target != "snippets" { continue; }
        // The other row, clicked in the first view, and then an action on it.
        let other = rows.iter().rfind(|id| Some(id.as_str()) != window.session.selected().map(|row| row.id.as_str())).unwrap().clone();
        ui.action(Action::Select { id: Some(other.clone()), catalog_revision: shown.catalog_revision, epoch: shown.epoch });
        process_inputs(&mut state, &mut window, &ui);
        assert_eq!(window.session.selected().unwrap().id, other, "{what}");
        let aim = crate::actions::Target { id: other.clone(), catalog_revision: shown.catalog_revision, epoch: shown.epoch };
        ui.action(Action::Named { name: "set-alias".into(), target: Some(aim), menu_token: None });
        process_inputs(&mut state, &mut window, &ui);
        assert_eq!(window.message, "", "{what}");
        assert_eq!(window.editing.view().map(|editor| editor.id), Some(other.clone()), "{what}");
        window.editing.cancel(window.editing.token().unwrap());
        ui.action(Action::Activate { id: other.clone(), catalog_revision: shown.catalog_revision, epoch: shown.epoch });
        process_inputs(&mut state, &mut window, &ui);
        // This snippet asks for its value first.
        assert_eq!(window.field_request.as_ref().map(|request| &request.command.id), Some(&other), "{what}");
        // A view that really changed since is not the one that was clicked.
        window.field_request = None;
        state.ranking.record_success(&other, crate::activity::now() + 1.).unwrap();
        window.sync(&state);
        assert_ne!(ids(&window), rows, "{what}");
        assert_ne!(window.session.results_revision(), shown.catalog_revision, "{what}");
        ui.action(Action::Activate { id: other.clone(), catalog_revision: shown.catalog_revision, epoch: shown.epoch });
        process_inputs(&mut state, &mut window, &ui);
        assert!(window.field_request.is_none() && window.editing.token().is_none(), "{what}");
        let aim = crate::actions::Target { id: other, catalog_revision: shown.catalog_revision, epoch: shown.epoch };
        ui.action(Action::Named { name: "set-alias".into(), target: Some(aim), menu_token: None });
        process_inputs(&mut state, &mut window, &ui);
        assert_eq!(window.message, "Selection changed. Try again.", "{what}");
        assert!(window.editing.token().is_none(), "{what}");
    }
}
/// What is logged is the opening, not the wait for the disk behind it.
#[test]
fn the_logged_time_of_an_opening_ends_when_it_is_open() {
    for target in ["snippets", "utility-text-history"] {
        let (_temp, mut state, mut window, ui, mut command) = private_fixture("own.view", false);
        command.kind = "builtin".into(); command.target = target.into(); command.arguments.clear();
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        config["commands"] = json!([command]);
        state.configuration.save(&config).unwrap();
        window.native_source = "hotkey";
        let started = Instant::now();
        admit_native_command(&mut state, &mut window, &ui, ui.latest_dismissal(), command).unwrap();
        let opened = started.elapsed().as_secs_f64() * 1000.;
        std::thread::sleep(Duration::from_millis(30));
        window.run_afterwards(&mut state);
        let logged = state.activity.entries(&json!({"commandID":"own.view"}))[0]["durationMS"].as_f64().unwrap();
        assert!(logged <= opened, "{target}: {logged} ms logged, open after {opened} ms");
    }
}
#[test]
fn clipboard_pending_search_keeps_pause_and_back_available() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.import(&json!([{"id":"raycast-owned-a","text":"owned first","date":crate::clipboard_history::now(),"source":"fixture"}]), &settings, || true).unwrap();
    state.clipboard = Some(store);
    window.show(Some("finder"), Instant::now(), &ui).unwrap();
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.begin_clipboard_scan("owned", None);
    let revision=state.clipboard.as_ref().unwrap().revision;
    ui.action(Action::Clipboard { operation:"pause".into(), id:None, revision, epoch:window.epoch, dismissal:window.dismissal });
    process_inputs(&mut state, &mut window, &ui);
    assert!(state.clipboard.as_ref().unwrap().paused);
    let revision=state.clipboard.as_ref().unwrap().revision;
    ui.action(Action::Clipboard { operation:"back".into(), id:None, revision, epoch:window.epoch, dismissal:window.dismissal });
    process_inputs(&mut state, &mut window, &ui);
    assert!(!window.session.clipboard_mode);
    assert_eq!(window.session.query, "finder");
}
#[test]
fn typing_in_the_clipboard_history_takes_part() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    state.clipboard = Some(crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap());
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    for (age, waits, text) in [(100, true, "early"), (2_000, false, "later")] {
        window.session.wait(Instant::now() - Duration::from_millis(age), window.on_screen());
        ui.query(text); process_inputs(&mut state, &mut window, &ui);
        assert_eq!(window.session.waits(), waits, "{age}");
    }
}
#[test]
fn clipboard_hidden_reopen_preserves_identity_and_empty_query_selects_new_match() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    let clips: Vec<_> = (0..3).map(|i| json!({"id":format!("raycast-owned-{i}"),"text":format!("shared {i}"),"date":crate::clipboard_history::now(),"source":"fixture"})).collect();
    store.import(&json!(clips), &settings, || true).unwrap();
    state.clipboard = Some(store);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    ui.query("shared"); process_inputs(&mut state, &mut window, &ui);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    window.session.select_row(Some(1)); window.capture_clipboard_results();
    let selected = window.session.selected().unwrap().id.clone();
    let first = window.session.row(0).unwrap().id.strip_prefix("clipboard:").unwrap().to_string();
    window.execution_effect = Some((ui.latest_intent(), true));
    window.session.visible = false; window.sync(&state);
    state.clipboard.as_mut().unwrap().delete(Some(&first), &settings, || true).unwrap();
    window.sync(&state);
    ui.action(Action::Key("owned-noop:".into())); process_inputs(&mut state, &mut window, &ui);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    assert_eq!(window.session.selected().unwrap().id, selected);
    ui.query("rare unique"); process_inputs(&mut state, &mut window, &ui);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    assert_eq!(window.clipboard_selection, 0);
    state.clipboard.as_mut().unwrap().capture(crate::clipboard_history::Payload::Text("rare unique".into()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
    window.sync(&state);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    assert_eq!(window.session.selected().unwrap().target, "rare unique");
}
#[test]
fn deferred_clipboard_key_cannot_cross_mode_or_data_revision() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.import(&json!([{"id":"raycast-owned-a","text":"owned first","date":crate::clipboard_history::now(),"source":"fixture"}]), &settings, || true).unwrap();
    state.clipboard = Some(store);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.publish(&state, &ui);
    window.begin_clipboard_scan("owned", None);
    ui.action(Action::Key("insertNewline:".into()));
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.clipboard_deferred.len(), 1);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    assert_eq!(window.session.row_count(), 1);
    window.show(Some("commands"), Instant::now(), &ui).unwrap();
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(state.execution.count(), 0);
    assert!(!window.session.clipboard_mode);

    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.begin_clipboard_scan("owned", None);
    ui.action(Action::Key("insertNewline:".into()));
    process_inputs(&mut state, &mut window, &ui);
    while window.clipboard_scan.is_some() { window.advance_clipboard_scan(&ui); }
    assert_eq!(window.session.row_count(), 1);
    state.clipboard.as_mut().unwrap().capture(crate::clipboard_history::Payload::Text("owned second".into()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(state.execution.count(), 0);
}
#[test]
fn clipboard_pipeline_unicode_latest_identity_hidden_mutation_and_reentry_use_real_owner() {
    fn finish_scan(window: &mut WindowRuntime, ui: &Connection) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut durations = Vec::new();
        while window.clipboard_scan.is_some() {
            assert!(Instant::now() < deadline);
            let start=Instant::now(); window.advance_clipboard_scan(ui); durations.push(start.elapsed().as_micros());
        }
        if !durations.is_empty() {
            durations.sort_unstable();
            let p95 = (durations.len() * 95).div_ceil(100) - 1;
            eprintln!("owned clipboard search slices: count={} p95={}us max={}us", durations.len(), durations[p95], durations[durations.len()-1]);
        }
    }
    let (_temp, mut state, mut window, ui, _) = private_fixture("script.fixture", false);
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["clipboard"]["limit"] = json!(500);
    state.configuration.save(&config).unwrap();
    let settings = state.configuration.current().clipboard.clone();
    let large = "Über CAFÉ Ω ".repeat(4000);
    let items = (0..200).map(|i| json!({"id":format!("raycast-fixture-{i}"),
        "text":format!("Fixture {i}: {large}"),"date":crate::clipboard_history::now(),"source":"fixture"})).collect::<Vec<_>>();
    let mut store =
        crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    for batch in items.chunks(100) {
        store.import(&json!(batch), &settings, || true).unwrap();
    }
    state.clipboard = Some(store);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.publish(&state, &ui);
    assert_eq!(window.session.row_count(), 200);
    let previous = ui.view();
    ui.query("definitely absent from every fixture");
    process_inputs(&mut state, &mut window, &ui);
    let scan = window.clipboard_scan.as_ref().expect("large query must yield");
    assert!(scan.cursor > 0 && scan.cursor < window.session.catalog.len());
    assert_eq!(window.session.row_count(), 0);
    ui.action(Action::Key("insertNewline:".into()));
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.clipboard_deferred.len(), 1);
    ui.action(Action::Activate { id: previous.rows[0].id.clone(), catalog_revision: previous.catalog_revision, epoch: previous.epoch });
    ui.query("CAFÉ");
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(state.execution.count(), 0);
    assert!(window.clipboard_deferred.is_empty());
    assert!(window.clipboard_scan.is_some());
    ui.action(Action::Key("moveDown:".into()));
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.clipboard_deferred.len(), 1);
    finish_scan(&mut window, &ui);
    process_inputs(&mut state, &mut window, &ui);
    assert_eq!(window.session.selection, Some(1));
    window.publish(&state, &ui);
    let reference = state
        .clipboard
        .as_ref()
        .unwrap()
        .items
        .iter()
        .filter(|clip| {
            objc2_foundation::NSString::from_str(&clip.text).localizedCaseInsensitiveContainsString(
                &objc2_foundation::NSString::from_str("CAFÉ"),
            )
        })
        .map(|clip| format!("clipboard:{}", clip.id))
        .collect::<Vec<_>>();
    assert_eq!(
        window
            .session
            .rows()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>(),
        reference
    );
    assert!(window.session.activated_id.is_none());
    let old = ui.view();
    ui.query("missing stale clipboard query");
    ui.action(Action::Activate {
        id: old.rows[0].id.clone(),
        catalog_revision: old.catalog_revision,
        epoch: old.epoch,
    });
    process_inputs(&mut state, &mut window, &ui);
    window.publish(&state, &ui);
    assert_eq!(window.session.row_count(), 0);
    assert_eq!(state.execution.count(), 0);
    assert!(window.session.activated_id.is_none());
    for i in 0..1000 {
        ui.query(&format!("missing {i}"));
    }
    ui.query("Fixture 42:");
    process_inputs(&mut state, &mut window, &ui);
    finish_scan(&mut window, &ui);
    window.publish(&state, &ui);
    assert_eq!(window.session.query, "Fixture 42:");
    assert_eq!(window.session.row_count(), 1);
    let selected = window.session.selected().unwrap().id.clone();
    assert!(window
        .session
        .selected()
        .unwrap()
        .target
        .starts_with("Fixture 42:"));
    assert_eq!(ui.view().query, "Fixture 42:");
    state
        .clipboard
        .as_mut()
        .unwrap()
        .capture(
            crate::clipboard_history::Payload::Text("Fixture 42: new".into()),
            "fixture".into(),
            crate::clipboard_history::now(),
            &settings,
            || true,
        )
        .unwrap();
    window.publish(&state, &ui);
    finish_scan(&mut window, &ui);
    window.publish(&state, &ui);
    assert_eq!(window.session.row_count(), 2);
    assert_eq!(window.session.selected().unwrap().id, selected);
    assert_eq!(
        ui.view().clipboard.unwrap().selected_id.as_deref(),
        selected.strip_prefix("clipboard:")
    );

    let retained_ids=window.filtered_clips(&state).iter().map(|clip|clip.id.clone()).collect::<Vec<_>>();
    assert_eq!(retained_ids.len(),2);
    let retained_query=window.clipboard_query.clone();
    let retained_selection=window.clipboard_selection;
    let retained_storage=window.filtered_clip_ids.as_ptr();
    window.show(Some("terminal"), Instant::now(), &ui).unwrap();
    window.publish(&state, &ui);
    assert!(!window.session.clipboard_mode);
    assert!(ui.view().clipboard.is_none() && window.clipboard_preview.is_none());
    assert!(window.clipboard_preview_key.is_none());
    assert_eq!(window.filtered_clips(&state).iter().map(|clip|clip.id.clone()).collect::<Vec<_>>(),retained_ids,
        "Commands mode must retain the actual clipboard publication.");
    assert!((0..window.session.catalog.len()).all(|i| !window.session.catalog.command(i).id.starts_with("clipboard:")));
    let revision = state.clipboard.as_ref().unwrap().revision;
    let cached_revision = window.clipboard_revision;
    let data = serde_json::to_value(&state.clipboard.as_ref().unwrap().items).unwrap();
    for i in 0..1000 {
        ui.query(&format!("terminal {i}"));
        process_inputs(&mut state, &mut window, &ui);
        window.publish(&state, &ui);
    }
    process_inputs(&mut state, &mut window, &ui);
    window.publish(&state, &ui);
    assert_eq!(state.clipboard.as_ref().unwrap().revision, revision);
    assert_eq!(window.clipboard_revision, cached_revision);
    assert!(serde_json::to_value(&state.clipboard.as_ref().unwrap().items).unwrap() == data);
    assert!(ui.view().clipboard.is_none() && window.clipboard_preview.is_none());
    assert!(window.clipboard_preview_key.is_none());
    assert_eq!(window.filtered_clips(&state).iter().map(|clip|clip.id.clone()).collect::<Vec<_>>(),retained_ids);
    assert_eq!(window.clipboard_query,retained_query);
    assert_eq!(window.clipboard_selection,retained_selection);
    assert_eq!(window.filtered_clip_ids.as_ptr(),retained_storage);
    assert_eq!(window.clipboard_data_revision,revision);
    assert!((0..window.session.catalog.len()).all(|i| !window.session.catalog.command(i).id.starts_with("clipboard:")));

    state
        .clipboard
        .as_mut()
        .unwrap()
        .delete(selected.strip_prefix("clipboard:"), &settings, || true)
        .unwrap();
    assert_eq!(state.clipboard.as_ref().unwrap().revision, revision + 1);
    let deleted = selected.strip_prefix("clipboard:").unwrap();
    assert!(!state.clipboard.as_ref().unwrap().items.iter().any(|clip| clip.id == deleted));
    let disk: Vec<rustcast_core::Clip> = serde_json::from_slice(&std::fs::read(state.configuration.paths.root.join("clipboard.json")).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(&disk).unwrap(), serde_json::to_value(&state.clipboard.as_ref().unwrap().items).unwrap());
    assert!(!disk.iter().any(|clip| clip.id == deleted));
    window.publish(&state, &ui);
    assert!(ui.view().clipboard.is_none());
    assert_eq!(window.clipboard_revision, cached_revision);
    assert_eq!(window.clipboard_data_revision,revision+1);
    assert_eq!(window.filtered_clips(&state).iter().map(|clip|clip.id.clone()).collect::<Vec<_>>(),retained_ids.iter().filter(|id|id.as_str()!=deleted).cloned().collect::<Vec<_>>());
    assert_eq!(window.clipboard_query,retained_query);
    assert_eq!(window.clipboard_selection,retained_selection,"Hidden pruning preserves the original inactive selection index; re-entry resets it.");
    assert!(window.clipboard_preview.is_none() && window.clipboard_preview_key.is_none());
    assert!((0..window.session.catalog.len()).all(|i| !window.session.catalog.command(i).id.starts_with("clipboard:")));
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.publish(&state, &ui);
    assert_eq!(window.session.row_count(), 200);
    assert!(!window.session.rows().any(|row| row.id == selected));
    let retained = serde_json::to_value(&state.clipboard.as_ref().unwrap().items).unwrap();
    window.show(Some("terminal"), Instant::now(), &ui).unwrap();
    window.publish(&state, &ui);
    state
        .clipboard
        .as_mut()
        .unwrap()
        .delete(None, &settings, || true)
        .unwrap();
    window.publish(&state, &ui);
    assert!(state.clipboard.as_ref().unwrap().items.is_empty() && ui.view().clipboard.is_none());
    assert!(window.filtered_clips(&state).is_empty());
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(state.configuration.paths.root.join("clipboard.json")).unwrap()).unwrap(), json!([]));
    assert!(window.clipboard_preview.is_none() && window.clipboard_preview_key.is_none());
    assert!((0..window.session.catalog.len()).all(|i| !window.session.catalog.command(i).id.starts_with("clipboard:")));
    assert!(!state
        .configuration
        .paths
        .root
        .join("clipboard-assets")
        .exists());
    // The original restores its own retained clips directly. Raycast import
    // deliberately excludes native capture IDs, so restore through the existing
    // owned maintenance transaction rather than weakening import validation.
    state
        .clipboard
        .as_mut()
        .unwrap()
        .update(
            &settings,
            || true,
            |_| Ok(serde_json::from_value(retained).unwrap()),
        )
        .unwrap();
    window.publish(&state,&ui);
    assert!(window.filtered_clips(&state).is_empty(),"Hidden insertion must not repopulate a cleared publication.");
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    window.publish(&state, &ui);
    assert_eq!(window.session.row_count(), 200);
    assert_eq!(window.filtered_clips(&state).len(),200);
    assert!(window.clipboard_query.is_empty());
    assert_eq!(window.clipboard_selection,0);
    assert!(!window.session.rows().any(|row| row.id == selected));
}

#[test]
fn clipboard_hidden_publication_prunes_ids_and_refreshes_payload_without_searching() {
    let (_temp,mut state,mut window,ui,_)=private_fixture("script.fixture",false);
    let settings=state.configuration.current().clipboard.clone();
    let mut store=crate::clipboard_history::Store::open(&state.configuration.paths.root,&settings).unwrap();
    store.import(&json!([
        {"id":"raycast-cache-a","text":"matching original A","source":"fixture","date":crate::clipboard_history::now()},
        {"id":"raycast-cache-b","text":"matching original B","source":"fixture","date":crate::clipboard_history::now()}
    ]),&settings,||true).unwrap();
    state.clipboard=Some(store);
    // An unopened clipboard has no previous publication to populate on insert.
    window.publish(&state,&ui);
    assert!(window.filtered_clips(&state).is_empty());
    assert!(window.clipboard_query.is_empty());
    assert_eq!(window.clipboard_selection,0);
    show_clipboard(&state,&mut window,&ui,Instant::now()).unwrap();
    ui.query("matching");
    process_inputs(&mut state,&mut window,&ui);
    window.publish(&state,&ui);
    let old=ui.view();
    let retained=window.filtered_clips(&state).iter().map(|c|c.id.clone()).collect::<Vec<_>>();
    assert_eq!(retained.len(),2);
    let query=window.clipboard_query.clone();
    let selection=window.clipboard_selection;
    window.show(Some("commands query"),Instant::now(),&ui).unwrap();
    window.publish(&state,&ui);
    let replaced=retained[0].clone();
    let mutate=replaced.clone();
    let new_clip=serde_json::from_value::<rustcast_core::Clip>(json!({"id":"raycast-cache-new","text":"matching NEW","source":"fixture","date":crate::clipboard_history::now()})).unwrap();
    state.clipboard.as_mut().unwrap().update(&settings,||true,move|current|{
        let mut clips=current.to_vec();
        clips.iter_mut().find(|c|c.id==mutate).unwrap().text="changed payload Ω".into();
        clips.insert(0,new_clip);
        Ok(clips)
    }).unwrap();
    window.publish(&state,&ui);
    assert_eq!(window.filtered_clips(&state).iter().map(|c|c.id.clone()).collect::<Vec<_>>(),retained);
    assert_eq!(window.filtered_clips(&state)[0].text,"changed payload Ω");
    assert!(!window.filtered_clips(&state).iter().any(|c|c.id=="raycast-cache-new"));
    assert_eq!(window.clipboard_query,query);
    assert_eq!(window.clipboard_selection,selection);
    assert!(ui.view().clipboard.is_none()&&window.clipboard_preview.is_none());
    // Retaining a publication must not make its old activation live again.
    ui.action(Action::Activate{id:old.rows[0].id.clone(),catalog_revision:old.catalog_revision,epoch:old.epoch});
    process_inputs(&mut state,&mut window,&ui);
    window.publish(&state,&ui);
    assert_eq!(state.execution.count(),0);
    assert!(window.session.activated_id.is_none());
    state.clipboard.as_mut().unwrap().delete(Some(&replaced),&settings,||true).unwrap();
    window.publish(&state,&ui);
    assert_eq!(window.filtered_clips(&state).iter().map(|c|c.id.clone()).collect::<Vec<_>>(),retained[1..]);
    assert_eq!(window.clipboard_selection,selection);
    show_clipboard(&state,&mut window,&ui,Instant::now()).unwrap();
    window.publish(&state,&ui);
    assert!(window.clipboard_query.is_empty());
    assert_eq!(window.filtered_clips(&state).len(),2);
    assert!(window.filtered_clips(&state).iter().any(|c|c.id=="raycast-cache-new"));
    let active_selected=window.session.selected().unwrap().id.strip_prefix("clipboard:").unwrap().to_string();
    state.clipboard.as_mut().unwrap().delete(Some(&active_selected),&settings,||true).unwrap();
    window.publish(&state,&ui);
    assert_eq!(window.clipboard_selection,-1,"The original loses selection when a visible selected identity disappears.");
    assert_eq!(window.session.selection,None);
    assert!(ui.view().clipboard.unwrap().selected_id.is_none());
    ui.query("missing unrelated Ω");
    process_inputs(&mut state,&mut window,&ui);
    window.publish(&state,&ui);
    assert!(window.filtered_clips(&state).is_empty());
    assert_eq!(window.clipboard_selection,0,"An empty active query result keeps the original numeric zero, not null.");
    assert_eq!(window.session.selection,None);
}

#[test]
fn clipboard_query_and_data_change_reset_selection_before_the_same_publication() {
    let (_temp,mut state,mut window,ui,_)=private_fixture("script.fixture",false);
    let settings=state.configuration.current().clipboard.clone();
    let mut store=crate::clipboard_history::Store::open(&state.configuration.paths.root,&settings).unwrap();
    store.import(&json!([
        {"id":"raycast-boundary-a","text":"shared first","source":"fixture","date":crate::clipboard_history::now()},
        {"id":"raycast-boundary-b","text":"shared second","source":"fixture","date":crate::clipboard_history::now()}
    ]),&settings,||true).unwrap();
    state.clipboard=Some(store);
    show_clipboard(&state,&mut window,&ui,Instant::now()).unwrap();
    ui.query("shared");process_inputs(&mut state,&mut window,&ui);window.publish(&state,&ui);
    let inserted=serde_json::from_value::<rustcast_core::Clip>(json!({"id":"raycast-boundary-new","text":"shared new","source":"fixture","date":crate::clipboard_history::now()})).unwrap();
    state.clipboard.as_mut().unwrap().update(&settings,||true,move|current|{
        let mut clips=current.to_vec();clips.insert(0,inserted);Ok(clips)
    }).unwrap();
    ui.query("share");process_inputs(&mut state,&mut window,&ui);window.publish(&state,&ui);
    assert_eq!(window.clipboard_query,"share");
    assert_eq!(window.clipboard_selection,0);
    assert_eq!(window.session.selected().unwrap().id,"clipboard:raycast-boundary-new");
    let retained=window.filtered_clip_ids.clone();
    ui.query("shared first"); // not yet consumed when the owner leaves clipboard
    window.show(Some("commands"),Instant::now(),&ui).unwrap();
    process_inputs(&mut state,&mut window,&ui);window.publish(&state,&ui);
    assert_eq!(window.filtered_clip_ids,retained);
    assert_eq!(window.clipboard_query,"share");
    assert!(window.clipboard_preview.is_none()&&window.clipboard_preview_key.is_none());
}

#[test]
fn clipboard_pipeline_twenty_unrelated_atomic_writes_do_not_notify_configuration_owner() {
    use std::sync::atomic::Ordering;
    let (_temp, mut state, _, _, _) = private_fixture("script.fixture", false);
    let file = state.configuration.file.clone();
    let reads = state.configuration.paths.count_reads_for_test(file.clone());
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert!(!state.configuration.reload().unwrap());
    assert_eq!(
        reads.load(Ordering::Relaxed),
        1,
        "real unchanged reload must read bytes"
    );
    let (tx, rx) = mpsc::sync_channel(32);
    let mut observer =
        crate::observe::ConfigurationObserver::start(state.configuration.paths.clone(), tx)
            .unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        crate::control::HostEvent::ConfigurationChanged
    ));
    observer.acknowledge();
    assert!(!state.reload_watched().unwrap());
    let reads_before = reads.load(Ordering::Relaxed);
    assert!(
        reads_before > 1,
        "real initial observer event must reach configuration read"
    );
    let before = state.configuration.snapshot().to_vec();
    for i in 0..20 {
        crate::private_storage::write(
            &state.configuration.paths.root.join("unrelated.json"),
            i.to_string().as_bytes(),
            true,
        )
        .unwrap();
    }
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(250)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(state.configuration.snapshot(), before);
    assert_eq!(
        reads.load(Ordering::Relaxed),
        reads_before,
        "unrelated writes must not reread configuration bytes"
    );
    let mut changed = serde_json::to_value(state.configuration.current()).unwrap();
    changed["clipboard"]["limit"] = json!(51);
    crate::private_storage::write(&file, &serde_json::to_vec(&changed).unwrap(), true).unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        crate::control::HostEvent::ConfigurationChanged
    ));
    observer.acknowledge();
    assert!(state.reload_watched().unwrap());
    assert!(
        reads.load(Ordering::Relaxed) > reads_before,
        "changed configuration must still reach real read boundary"
    );
    assert_eq!(state.configuration.current().clipboard.limit, 51);
    assert_eq!(
        serde_json::from_slice::<Value>(state.configuration.snapshot()).unwrap(),
        changed
    );
    observer.stop();
}

#[test]
fn an_edit_in_place_is_reported_without_waiting_for_the_slow_check() {
    let (_temp, state, _, _, _) = private_fixture("script.fixture", false);
    let file = state.configuration.file.clone();
    let (tx, rx) = mpsc::sync_channel(32);
    let mut observer = crate::observe::ConfigurationObserver::start(state.configuration.paths.clone(), tx).unwrap();
    let reported = |limit| {
        let seen = rx.recv_timeout(Duration::from_millis(limit)).is_ok();
        observer.acknowledge();
        seen
    };
    assert!(reported(2000), "the first look");
    while reported(300) {}
    let bytes = std::fs::read(&file).unwrap();
    // The folder does not change here, and the file is replaced in between.
    for round in 0..2 {
        std::fs::write(&file, [bytes.as_slice(), &vec![b' '; round + 1]].concat()).unwrap();
        assert!(reported(2000), "edit in place, round {round}");
        while reported(300) {}
        crate::private_storage::write(&file, &bytes, true).unwrap();
        assert!(reported(2000), "replaced file, round {round}");
        while reported(300) {}
    }
    observer.stop();
}

#[test]
fn clipboard_pipeline_observed_atomic_inplace_invalid_and_identical_recovery_reach_owner_views() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let (_temp, mut state, mut palette, ui, _) = private_fixture("script.fixture", false);
    let mut management = WindowRuntime::new(crate::session::Session::management(vec![]), Default::default(), &state);
    let (tx, rx) = mpsc::sync_channel(32);
    state.events = tx.clone();
    let mut control = install_writer(&mut state);
    let mut observer = crate::observe::ConfigurationObserver::start(state.configuration.paths.clone(), tx).unwrap();
    let apply_observed = |state: &mut SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime| {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let event = rx.recv_timeout(until.saturating_duration_since(Instant::now())).expect("real configuration vnode event");
            if matches!(event, HostEvent::ConfigurationChanged) { break; }
        }
        observer.acknowledge();
        state.config_dirty = true;
        state.queue_reload(ConfigContext::Watch, Arc::new(||true), false).unwrap();
        state.config_dirty = false;
        settle(state, management);
        palette.publish(state, &ui);
    };
    apply_observed(&mut state, &mut palette, &mut management);
    let mut changed = serde_json::to_value(state.configuration.current()).unwrap();
    changed["commands"].as_array_mut().unwrap().push(json!({"id":"fixture.atomic","title":"Atomic update","kind":"url","target":"https://example.test/atomic"}));
    crate::private_storage::write(&state.configuration.file, &serde_json::to_vec(&changed).unwrap(), true).unwrap();
    apply_observed(&mut state, &mut palette, &mut management);
    assert!(state.configuration.current().commands.iter().any(|command| command.id == "fixture.atomic"));
    assert!(ui.view().rows.iter().any(|row| row.id == "fixture.atomic"));
    changed["commands"].as_array_mut().unwrap().push(json!({"id":"fixture.inplace","title":"In-place update","kind":"url","target":"https://example.test/inplace"}));
    let retained_file = std::fs::File::open(&state.configuration.file).unwrap();
    let inode = retained_file.metadata().unwrap().ino();
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(&state.configuration.file).unwrap();
    file.write_all(&serde_json::to_vec(&changed).unwrap()).unwrap();
    drop(file);
    assert_eq!(std::fs::metadata(&state.configuration.file).unwrap().ino(), inode);
    apply_observed(&mut state, &mut palette, &mut management);
    assert!(state.configuration.current().commands.iter().any(|command| command.id == "fixture.inplace"));
    assert!(ui.view().rows.iter().any(|row| row.id == "fixture.inplace"));
    let valid = std::fs::read(&state.configuration.file).unwrap();
    assert_eq!(state.configuration.snapshot(), valid);
    let revision = state.configuration.revision;
    let rows = ui.view().rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    crate::private_storage::write(&state.configuration.file, b"not json", true).unwrap();
    apply_observed(&mut state, &mut palette, &mut management);
    assert!(state.configuration.last_error.is_some());
    assert!(ui.view().message.starts_with("Config:"));
    assert_eq!(state.configuration.revision, revision);
    assert_eq!(state.configuration.snapshot(), valid);
    assert_eq!(ui.view().rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>(), rows);
    crate::private_storage::write(&state.configuration.file, &valid, true).unwrap();
    apply_observed(&mut state, &mut palette, &mut management);
    assert!(state.configuration.last_error.is_none());
    assert!(ui.view().message.is_empty());
    assert_eq!(state.configuration.revision, revision);
    assert_eq!(state.configuration.snapshot(), valid);
    assert_eq!(std::fs::read(&state.configuration.file).unwrap(), valid);
    assert_eq!(ui.view().rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>(), rows);
    observer.stop();
    control.stop();
}

fn private_fixture(
    id: &str,
    provider: bool,
) -> (
    Temp,
    SharedState,
    WindowRuntime,
    Arc<Connection>,
    rustcast_core::Command,
) {
    let (temp, mut state, _, _, _) = setup();
    std::fs::write(
        state.configuration.paths.home.join(".ruycast-test-fixture"),
        b"own-disposable-fixture-v1",
    )
    .unwrap();
    let command:rustcast_core::Command=serde_json::from_value(json!({"id":id,"title":"Owned private fixture","kind":"script","target":"/owned/fake","arguments":if provider{vec!["personal_bridge.py"]}else{vec![]}})).unwrap();
    let mut config = serde_json::to_value(state.configuration.current()).unwrap();
    config["commands"] = json!([command]);
    state.configuration.save(&config).unwrap();
    let (tx, _) = mpsc::sync_channel(32);
    let ui = Connection::new(tx, true);
    let mut window = WindowRuntime::new(
        crate::session::Session::new(vec![command.clone()]),
        Default::default(),
        &state,
    );
    window.session.visible = true;
    window.execution_serial = 7;
    window.session.set_query("fixture");
    window.publish(&state, &ui);
    (temp, state, window, ui, command)
}
pub(super) fn private_finished(
    state: &SharedState,
    window: &WindowRuntime,
    ui: &Arc<Connection>,
    command: &rustcast_core::Command,
    payload: Value,
    initial_result: Option<u64>,
) -> crate::execution::Finished<ExecutionContext> {
    let mut capture = rustcast_core::script::Capture::empty();
    capture.stdout.eof = true;
    capture.stdout.valid_utf8 = true;
    crate::execution::Finished {
        late: false,
        id: 1,
        run: None,
        context: ExecutionContext {
            outside: false,
            values: Value::Null,
            diagnostic_id: None,
            capture_result: None,
            initial_result,
            analytics: None,
            snippet_hide: None,
            destination: ExecutionDestination::Native {
                source: "launcher",
                ui: Arc::downgrade(ui),
                epoch: window.epoch,
                dismissal: ui.latest_dismissal(),
                intent: ui.latest_intent(),
                serial: window.execution_serial,
                input_token: None,
                result_origin: None,
            },
            command: command.clone(),
            file: state.configuration.file.clone(),
            trace: "owned-private-trace".into(),
            logged_id: command.id.clone(),
            log_secrets: Vec::new(),
            started: Instant::now(),
            origin: ExecutionOrigin::Saved,
            requested_key: None,
            _services: Default::default(),
        },
        result: Ok(crate::execution::Outcome::Script(
            crate::supervision::Outcome {
                response: json!({"ok":true,"result":{"stdout":payload.to_string(),"stderr":"","exitCode":0}}),
                capture: Some(capture),
            },
        )),
    }
}
#[test]
fn private_native_choices_detail_and_pinned_plain_success_clear_without_clearing_newer_results() {
    let (_temp, mut state, mut window, ui, command) = private_fixture("provider.fixture", true);
    let payload = json!({"ok":true,"detail":"Owned report","choices":{"title":"Owned choices","placeholder":"Find","items":[{"id":"one","title":"One","subtitle":"","value":"synthetic-secret-choice"}]}});
    let first = private_finished(&state, &window, &ui, &command, payload.clone(), None);
    let mut management = WindowRuntime::new(
        crate::session::Session::new(vec![]),
        Default::default(),
        &state,
    );
    finish_executions(&mut state, &mut window, &mut management, vec![first]);
    let surface = window.results.surface().unwrap();
    assert_eq!(surface.detail.as_deref(), Some("Owned report"));
    assert_eq!(surface.rows.len(), 1);
    assert!(!format!("{surface:?}").contains("synthetic-secret-choice"));
    let token = surface.token;
    let success = private_finished(
        &state,
        &window,
        &ui,
        &command,
        json!({"ok":true}),
        Some(token),
    );
    finish_executions(&mut state, &mut window, &mut management, vec![success]);
    assert!(window.results.token().is_none());
    assert!(ui.result_cancelled(token));
    let proof = {
        let mut c = rustcast_core::script::Capture::empty();
        c.stdout.eof = true;
        c.stdout.valid_utf8 = true;
        c
    };
    let interpreted = crate::script_result::interpret_command(
        &command,
        json!({"ok":true,"result":{"stdout":payload.to_string()}}),
        false,
        crate::script_result::Audience::Native,
        Some(&proof),
    );
    window
        .results
        .present(&command, &state.configuration.file, interpreted, None)
        .unwrap();
    let newer = window.results.token().unwrap();
    let stale = private_finished(
        &state,
        &window,
        &ui,
        &command,
        json!({"ok":true}),
        Some(token),
    );
    finish_executions(&mut state, &mut window, &mut management, vec![stale]);
    assert_eq!(window.results.token(), Some(newer));
    let logs = std::fs::read_to_string(state.configuration.paths.root.join("command-log.json"))
        .unwrap_or_default();
    assert!(!logs.contains("synthetic-secret-choice"));
}

#[test]
fn generic_capture_envelopes_and_bound_followups_never_enter_capture_opener() {
    let (_temp, mut state, mut window, ui, command) = private_fixture("capture.quick-note", false);
    assert!(state.services.is_none());
    let mut management = WindowRuntime::new(
        crate::session::Session::new(vec![]),
        Default::default(),
        &state,
    );
    for payload in [
        json!({"ok":true,"detail":"Owned capture report","result":{"note_path":"/synthetic/never-open.md"}}),
        json!({"ok":true,"choices":{"title":"Owned choices","placeholder":"Select","items":[{"id":"one","title":"One","subtitle":"","value":"literal"}]},"result":{"note_path":"/synthetic/never-open.md"}}),
    ] {
        let completed = private_finished(&state, &window, &ui, &command, payload.clone(), None);
        finish_executions(&mut state, &mut window, &mut management, vec![completed]);
        let surface = window
            .results
            .surface()
            .expect("Generic capture presentation must survive");
        assert!(
            surface.error.is_empty(),
            "Unexpected capture-opener error: {}",
            surface.error
        );
        assert_eq!(surface.detail.as_deref(), payload["detail"].as_str());
        assert_eq!(surface.has_choices, payload["choices"].is_object());
        assert!(window.message.is_empty(), "{}", window.message);
        assert_eq!(
            state.execution.count(),
            0,
            "Generic results must not enqueue an opener"
        );
    }
    let token = window.results.token().unwrap();
    let request = window
        .results
        .prepare(token, Some("one"), &command, &state.configuration.file)
        .unwrap();
    let origin = window
        .results
        .admit(request, &command, &state.configuration.file, |_, _, _| {
            Ok(())
        })
        .unwrap();
    let mut followup = private_finished(
        &state,
        &window,
        &ui,
        &command,
        json!({"ok":true,"result":{"note_path":"/synthetic/never-open-followup.md"}}),
        None,
    );
    let ExecutionDestination::Native { result_origin, .. } = &mut followup.context.destination
    else {
        panic!("owned native destination")
    };
    *result_origin = Some(Arc::new(origin));
    finish_executions(&mut state, &mut window, &mut management, vec![followup]);
    assert!(
        window.results.token().is_none(),
        "Successful bound follow-up must close cleanly"
    );
    assert!(window.message.is_empty(), "{}", window.message);
    assert_eq!(state.execution.count(), 0);
}
#[test]
#[cfg(feature = "test-tools")]
fn capture_native_saved_truth_on_missing_sdk_opener_and_stale_intent_has_no_native_effect() {
    for stale in [false, true] {
        let (_temp, mut state, mut window, ui, command) =
            private_fixture("capture.quick-note", false);
        let (services, _server) = crate::main_services::channel();
        state.services = Some(services);
        let completed = private_finished(
            &state,
            &window,
            &ui,
            &command,
            json!({"ok":true,"note_path":"/owned/never-open.md"}),
            None,
        );
        if stale {
            ui.global_action();
        }
        let mut management = WindowRuntime::new(
            crate::session::Session::new(vec![]),
            Default::default(),
            &state,
        );
        finish_executions(&mut state, &mut window, &mut management, vec![completed]);
        if stale {
            assert_eq!(state.execution.count(), 0);
            continue;
        }
        assert_eq!(state.execution.count(), 1);
        let end = Instant::now() + Duration::from_secs(2);
        let completed = loop {
            let result = state.execution.harvest();
            if !result.is_empty() {
                break result;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        };
        finish_executions(&mut state, &mut window, &mut management, completed);
        assert!(
            window.message.starts_with("Note saved"),
            "{}",
            window.message
        );
        assert_eq!(state.execution.count(), 0);
        window.publish(&state, &ui);
        assert!(ui.view().message.starts_with("Note saved"));
        println!("UI-COPY {}", ui.view().message);
    }
}

#[cfg(feature = "test-tools")]
static PRIVATE_OPEN_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "test-tools")]
static PRIVATE_OPEN_MODE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "test-tools")]
static PRIVATE_OPEN_RELEASE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "test-tools")]
static PRIVATE_OPEN_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
#[cfg(feature = "test-tools")]
unsafe extern "C-unwind" fn private_open(
    _this: *mut objc2::runtime::AnyObject,
    _sel: objc2::runtime::Sel,
    url: *mut objc2_foundation::NSURL,
) -> objc2::runtime::Bool {
    use std::sync::atomic::Ordering;
    PRIVATE_OPEN_CALLS.fetch_add(1, Ordering::SeqCst);
    *PRIVATE_OPEN_URL.lock().unwrap() = unsafe { url.as_ref() }
        .and_then(|url| url.absoluteString())
        .map(|s| s.to_string());
    if PRIVATE_OPEN_MODE.load(Ordering::SeqCst) == 2 {
        let end = Instant::now() + Duration::from_secs(3);
        while !PRIVATE_OPEN_RELEASE.load(Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    objc2::runtime::Bool::new(PRIVATE_OPEN_MODE.load(Ordering::SeqCst) != 1)
}

#[test]
#[cfg(feature = "test-tools")]
#[ignore = "Requires unchanged complete owned workspace SDK shim installed before process startup"]
fn capture_native_owned_sdk_success_failure_and_unknown_open_use_one_granted_dispatch() {
    use std::sync::atomic::Ordering;
    let fixture_home = std::path::PathBuf::from(
        std::env::var_os("RUYCAST_WORKSPACE_FIXTURE_HOME").expect("owned fixture home"),
    );
    assert!(crate::workspace::fixture_installed(&fixture_home));
    use objc2::ClassType;
    let method = objc2_app_kit::NSWorkspace::class()
        .instance_method(objc2::sel!(openURL:))
        .unwrap();
    let old = unsafe {
        method.set_implementation(std::mem::transmute::<
            unsafe extern "C-unwind" fn(
                *mut objc2::runtime::AnyObject,
                objc2::runtime::Sel,
                *mut objc2_foundation::NSURL,
            ) -> objc2::runtime::Bool,
            objc2::runtime::Imp,
        >(private_open))
    };
    struct Restore<'a>(&'a objc2::runtime::Method, objc2::runtime::Imp);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            PRIVATE_OPEN_RELEASE.store(true, Ordering::SeqCst);
            unsafe {
                self.0.set_implementation(self.1);
            }
        }
    }
    let _restore = Restore(method, old);
    for mode in 0..3 {
        PRIVATE_OPEN_CALLS.store(0, Ordering::SeqCst);
        PRIVATE_OPEN_MODE.store(mode, Ordering::SeqCst);
        PRIVATE_OPEN_RELEASE.store(false, Ordering::SeqCst);
        *PRIVATE_OPEN_URL.lock().unwrap() = None;
        let (_temp, mut state, mut window, ui, command) =
            private_fixture("capture.quick-note", false);
        let (events, receive) = mpsc::sync_channel(32);
        state.events = events.clone();
        state.execution =
            crate::execution::Manager::new(state.configuration.paths.home.clone(), events);
        let (services, server) = crate::main_services::channel();
        state.services = Some(services);
        let note = state.configuration.paths.home.join("Owned Ω &?# +.md");
        let expected = crate::script_result::capture_open_request(
            &command,
            &json!({"ok":true,"result":{"note_path":note}}),
        )
        .unwrap()
        .unwrap()
        .target;
        let completed = private_finished(
            &state,
            &window,
            &ui,
            &command,
            json!({"ok":true,"note_path":note}),
            None,
        );
        let mut management = WindowRuntime::new(
            crate::session::Session::new(vec![]),
            Default::default(),
            &state,
        );
        finish_executions(&mut state, &mut window, &mut management, vec![completed]);
        assert_eq!(state.execution.count(), 1);
        let end = Instant::now() + Duration::from_secs(3);
        let completed = loop {
            for event in receive.try_iter() {
                match event {
                    HostEvent::OpenCommit(commit) => {
                        handle_open_grant(&mut state, &mut window, &mut management, commit, false)
                    }
                    HostEvent::OpenHide(commit) => {
                        handle_open_grant(&mut state, &mut window, &mut management, commit, true)
                    }
                    _ => {}
                }
            }
            server.drain_with_hide(
                || panic!("private result must not read clipboard"),
                |token| ui.acknowledge_open_hide(&token.key, || true),
            );
            if mode == 2 && PRIVATE_OPEN_CALLS.load(Ordering::SeqCst) == 1 {
                ui.global_action();
            }
            let completed = state.execution.harvest();
            if !completed.is_empty() {
                break completed;
            }
            assert!(Instant::now() < end, "owned open did not complete");
            std::thread::sleep(Duration::from_millis(2));
        };
        if mode == 2 {
            let context = &completed[0].context;
            assert!(context.capture_result.is_some());
            let Ok(crate::execution::Outcome::Workspace(opened)) = &completed[0].result else {
                panic!("owned workspace outcome")
            };
            assert_eq!(opened.response["code"], "open-outcome-unknown");
            assert_eq!(opened.response["actionCompleted"], true);
        }
        PRIVATE_OPEN_RELEASE.store(true, Ordering::SeqCst);
        finish_executions(&mut state, &mut window, &mut management, completed);
        assert_eq!(PRIVATE_OPEN_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(
            PRIVATE_OPEN_URL.lock().unwrap().as_deref(),
            Some(expected.as_str())
        );
        if mode == 0 {
            assert!(window.message.is_empty());
        } else if mode == 1 {
            assert!(window.message.starts_with("Note saved"));
        }
        let end = Instant::now() + Duration::from_secs(2);
        while state.execution.live_workers() > 0 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(state.execution.shutdown().is_empty());
    }
}

#[test]
fn clipboard_pipeline_admitted_maintenance_waits_for_held_capture() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    const NAME: &str =
        "runtime::inline_tests::clipboard_pipeline_admitted_maintenance_waits_for_held_capture";
    const CHILD: &str = "RUYCAST_HELD_CAPTURE_CHILD";
    if let Some(base) = std::env::var_os(CHILD).map(std::path::PathBuf::from) {
        assert!(base.is_absolute());
        assert_eq!(
            std::fs::read(base.join(".ruycast-test-fixture")).unwrap(),
            b"own-disposable-fixture-v1"
        );
        let (_temp, mut state, mut window, _, _) = setup();
        let profile = base.join("p");
        state.configuration = crate::profile::ConfigStore::open(ProfilePaths::new(
            profile.clone(),
            base.clone(),
            None,
        ))
        .unwrap();
        let (tx, rx) = mpsc::sync_channel(32);
        state.events = tx.clone();
        let mut server = crate::control::ControlServer::start(
            &profile,
            tx.clone(),
            crate::control::Limits {
                dispatch: Duration::from_secs(10),
                ..Default::default()
            },
        )
        .unwrap();
        state.writer = Some(crate::configuration_jobs::Writer::new(
            server.profile_lease(),
            tx,
            None,
        ));
        let mut management = WindowRuntime::new(
            crate::session::Session::new(vec![]),
            Default::default(),
            &state,
        );
        let marker = base.join("entered");
        let release = base.join("release");
        let port = crate::clipboard_history::CapturePort::default();
        let mut completed = Vec::new();
        for operation in [
            "clipboard.import",
            "clipboard.delete",
            "reload",
            "clipboard.clear",
        ] {
            std::fs::write(&marker, b"unarmed").unwrap();
            let _ = std::fs::remove_file(&release);
            let settings = state.configuration.current().clipboard.clone();
            port.publish(&settings, false);
            let mut store = state.clipboard.take().unwrap_or_else(|| {
                crate::clipboard_history::Store::open(&profile, &settings).unwrap()
            });
            store.delete(None, &settings, || true).unwrap();
            store
                .capture(
                    crate::clipboard_history::Payload::Text("baseline".into()),
                    "fixture".into(),
                    crate::clipboard_history::now(),
                    &settings,
                    || true,
                )
                .unwrap();
            let baseline = store.items[0].id.clone();
            let capture = format!("capture before {operation}");
            let text = capture.clone();
            let owned_settings = settings.clone();
            let lease = port.acquire().unwrap();
            std::fs::remove_file(&marker).unwrap();
            let worker = std::thread::spawn(move || {
                let _lease = lease;
                let receipt = store
                    .capture(
                        crate::clipboard_history::Payload::Text(text),
                        "fixture".into(),
                        crate::clipboard_history::now(),
                        &owned_settings,
                        || true,
                    )
                    .unwrap();
                assert!(receipt.durable);
                store
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while !marker.exists() {
                assert!(
                    !worker.is_finished(),
                    "capture failed to enter existing fsync shim"
                );
                assert!(Instant::now() < deadline, "capture did not reach fsync");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(!worker.is_finished());
            assert!(!release.exists());
            assert!(port.acquire().is_none());
            let disk: Value =
                serde_json::from_slice(&std::fs::read(profile.join("clipboard.json")).unwrap())
                    .unwrap();
            assert!(disk
                .as_array()
                .unwrap()
                .iter()
                .any(|clip| clip["text"] == capture));
            if operation == "reload" {
                let mut config = serde_json::to_value(state.configuration.current()).unwrap();
                config["clipboard"]["limit"] = json!(100);
                crate::private_storage::write(
                    &state.configuration.file,
                    &serde_json::to_vec(&config).unwrap(),
                    true,
                )
                .unwrap();
            }
            let request = match operation {
                "clipboard.import" => {
                    json!({"op":operation,"items":[{"id":"raycast-admitted","text":"imported","date":crate::clipboard_history::now(),"source":"fixture"}]})
                }
                "clipboard.delete" => json!({"op":operation,"id":baseline}),
                _ => json!({"op":operation}),
            };
            let socket = profile.join("control.sock");
            let client = std::thread::spawn(move || {
                let mut socket = UnixStream::connect(socket).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(8)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                writeln!(socket, "{request}").unwrap();
                let mut response = String::new();
                BufReader::new(socket).read_line(&mut response).unwrap();
                serde_json::from_str::<Value>(&response).unwrap()
            });
            let envelope = loop {
                match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
                    HostEvent::Request(envelope) => break envelope,
                    _ => continue,
                }
            };
            assert_eq!(envelope.value["op"], operation);
            assert!(envelope.context.is_live());
            assert!(
                !worker.is_finished(),
                "admission must occur while capture is held"
            );
            assert!(port.acquire().is_none());
            assert!(!release.exists());
            std::fs::write(&release, b"release own capture").unwrap();
            state.clipboard = Some(worker.join().unwrap());
            assert!(port.acquire().is_some());
            if operation == "reload" {
                let context = envelope.context.clone();
                state
                    .queue_reload(
                        ConfigContext::Cli(envelope),
                        Arc::new(move || context.is_live()),
                        false,
                    )
                    .unwrap();
                settle(&mut state, &mut management);
                assert_eq!(state.configuration.current().clipboard.limit, 100);
            } else {
                clipboard_request(&mut state, &mut window, None, envelope);
            }
            let response = client.join().unwrap();
            assert_eq!(response["ok"], true, "{operation}: {response}");
            let store = state.clipboard.as_ref().unwrap();
            let disk: Value =
                serde_json::from_slice(&std::fs::read(profile.join("clipboard.json")).unwrap())
                    .unwrap();
            assert_eq!(disk, serde_json::to_value(&store.items).unwrap());
            let mut texts = store
                .items
                .iter()
                .map(|clip| clip.text.clone())
                .collect::<Vec<_>>();
            texts.sort();
            let mut expected = match operation {
                "clipboard.import" => vec!["baseline".to_string(), capture, "imported".to_string()],
                "clipboard.delete" => vec![capture],
                "reload" => vec!["baseline".to_string(), capture],
                _ => vec![],
            };
            expected.sort();
            assert_eq!(texts, expected);
            assert!(!profile.join("clipboard-assets").exists());
            completed.push(operation);
        }
        server.stop();
        std::fs::write(
            base.join("results.json"),
            serde_json::to_vec(&completed).unwrap(),
        )
        .unwrap();
        return;
    }
    let fixture_parent = std::path::PathBuf::from(
        std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("explicit owned fixture parent"),
    );
    assert!(fixture_parent.is_absolute() && fixture_parent.is_dir());
    let parent = std::env::temp_dir();
    let base = parent.join(format!("h{:x}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    let canonical_base = base.canonicalize().unwrap();
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _cleanup = Temp(base.clone());
    std::fs::write(
        base.join(".ruycast-test-fixture"),
        b"own-disposable-fixture-v1",
    )
    .unwrap();
    std::fs::write(base.join("entered"), b"unarmed").unwrap();
    let dylib = crate::test_fixtures::fcntl(&base.join("fixture-build.log"));
    let log = base.join("child.log");
    let output = std::fs::File::create(&log).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
        .env(CHILD, &base)
        .env("HOME", &base)
        .env("TMPDIR", &base)
        .env("RUYCAST_NATIVE_TEST_FIXTURE_DIR", &base)
        .env("CARGO_INCREMENTAL", "0")
        .env("DYLD_INSERT_LIBRARIES", &dylib)
        .env("RUYCAST_TEST_FSYNC_DIRECTORY", canonical_base.join("p"))
        .env("RUYCAST_TEST_FSYNC_MARKER", base.join("entered"))
        .env("RUYCAST_TEST_FSYNC_RELEASE", base.join("release"))
        .env("RUYCAST_TEST_FSYNC_DELAY_ONLY", "1")
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!(
                "owned child timeout: {}",
                std::fs::read_to_string(&log).unwrap()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "owned child {status}: {}",
        std::fs::read_to_string(&log).unwrap()
    );
    let results: Vec<String> =
        serde_json::from_slice(&std::fs::read(base.join("results.json")).unwrap()).unwrap();
    assert_eq!(
        results,
        [
            "clipboard.import",
            "clipboard.delete",
            "reload",
            "clipboard.clear"
        ]
    );
    println!("owned held-capture admission and owner results: {results:?}");
}
#[test]
fn a_removed_command_comes_back_in_its_place_with_its_alias_and_hotkey() {
    let (_temp, mut state, mut window, ui, _) = setup();
    let _server = install_writer(&mut state);
    window.editing.cancel_all();
    let mut value: Value = serde_json::from_slice(state.configuration.snapshot()).unwrap();
    let at = value["commands"].as_array().unwrap().iter().position(|c| c["id"] == "app.finder").unwrap();
    value["commands"][at]["aliases"] = json!(["own-alias"]);
    value["commands"][at]["hotkey"] = json!("ctrl+alt+f8");
    state.configuration.save(&value).unwrap();
    let before = state.configuration.snapshot().to_vec();
    let command = state.configuration.current().commands[at].clone();
    let undo = || Action::Named { name: "undo".into(), target: None, menu_token: None };
    for changed in [false, true] {
        window.editing.open(&state.configuration, &command, crate::actions::Mode::Remove);
        ui.save_editor(window.editing.token().unwrap(), None, None, None);
        process_inputs(&mut state, &mut window, &ui);
        settle(&mut state, &mut window);
        assert!(!state.configuration.current().commands.iter().any(|c| c.id == command.id));
        assert!(window.passive_notice.as_ref().is_some_and(|notice| matches!(notice.action, Some(crate::connected::NoticeAction::Undo(_))) && notice.success));
        if changed {
            // The same ID was added again meanwhile: it is not replaced.
            let mut value: Value = serde_json::from_slice(state.configuration.snapshot()).unwrap();
            value["commands"].as_array_mut().unwrap().push(json!({"id":command.id,"title":"Other","kind":"url","target":"https://example.org"}));
            state.configuration.save(&value).unwrap();
        }
        ui.action(undo());
        process_inputs(&mut state, &mut window, &ui);
        settle(&mut state, &mut window);
        if changed {
            assert!(window.message.contains("exists again"), "{}", window.message);
            assert!(state.undo.latest().is_some(), "a failed undo can be tried again");
        } else {
            assert_eq!(serde_json::from_slice::<Value>(state.configuration.snapshot()).unwrap(), serde_json::from_slice::<Value>(&before).unwrap());
            assert!(state.undo.latest().is_none());
        }
    }
}
#[test]
fn a_new_quicklink_takes_the_browser_tab_and_else_only_a_real_link() {
    use crate::system_search::Tab;
    let tab = |url: &str| Tab { window: 1, index: 1, title: "Own page".into(), url: url.into() };
    for (browser, shown, copied, expected) in [
        ("com.apple.Safari", Some("https://example.org/tab"), "https://example.org/copied", ("https://example.org/tab", "Own page")),
        ("com.google.Chrome", Some("chrome://settings"), "https://me:secret@example.org/{copied}", ("https://example.org/%7Bcopied%7D", "New Quicklink")),
        ("com.apple.Safari", None, "words that are not a link", ("https://", "New Quicklink")),
        ("invalid.ruycast.owned", Some("https://example.org/tab"), "", ("https://", "New Quicklink")),
    ] {
        let (_temp, mut state, mut window, ui, _) = setup();
        window.editing.cancel_all();
        let fixture = state.system.fixture.as_ref().unwrap().clone();
        let mut apps = crate::system_search::fixture::Fixture::default().apps.into_inner().unwrap();
        apps[0].bundle_identifier = Some(browser.into());
        *fixture.apps.lock().unwrap() = apps;
        *fixture.selected.lock().unwrap() = shown.map(tab);
        let (client, server) = crate::main_services::channel();
        state.services = Some(client);
        let until = Instant::now() + Duration::from_secs(4);
        perform_named(&mut state, &mut window, "new-quicklink", &ui, None, ui.latest_dismissal(), until).unwrap();
        while window.creation_request.is_some() {
            assert!(Instant::now() < until);
            finish_creation(&mut state, &mut window, &ui);
            server.drain_with_prefill(|| panic!("not a snippet"), |_| panic!("not a run"), || Ok(Some(copied.into())));
            std::thread::sleep(Duration::from_millis(2));
        }
        let command = window.editing.view().unwrap().command;
        assert_eq!((command["target"].as_str().unwrap(), command["title"].as_str().unwrap()), expected, "{browser}");
    }
}
#[test]
fn clipboard_actions_have_their_own_keys_and_act_on_the_chosen_items() {
    let (_temp, mut state, _, _, _) = setup();
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.undo = state.undo.clone();
    for text in ["one", "two", "three"] {
        store.capture(crate::clipboard_history::Payload::Text(text.into()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
    }
    state.clipboard = Some(store);
    let (tx, _rx) = mpsc::sync_channel(32);
    let ui = Connection::new(tx, true);
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    let act = |state: &mut SharedState, window: &mut WindowRuntime, name: &str| {
        ui.action(Action::Named { name: name.into(), target: None, menu_token: None });
        process_inputs(state, window, &ui);
        window.publish(state, &ui);
    };
    let texts = |state: &SharedState| state.clipboard.as_ref().unwrap().items.iter().map(|clip| clip.text.clone()).collect::<Vec<_>>();
    window.publish(&state, &ui);
    act(&mut state, &mut window, "clipboard.choose");
    window.session.select_row(Some(2));
    window.clipboard_selection = 2;
    act(&mut state, &mut window, "clipboard.choose");
    let items = ui.view().action_items;
    assert_eq!(items[0].title, "Paste 2 Chosen Items");
    let mut keys: Vec<_> = items.iter().filter_map(|item| item.shortcut).collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all);
    act(&mut state, &mut window, "clipboard.delete");
    assert_eq!(texts(&state), ["two"]);
    assert!(window.session.selected().is_some(), "the next item is selected");
    act(&mut state, &mut window, "undo");
    assert_eq!(texts(&state), ["three", "two", "one"]);
    act(&mut state, &mut window, "clipboard.edit");
    let token = window.editing.token().expect("text form");
    let mut command = window.editing.view().unwrap().command;
    command["target"] = json!("edited");
    ui.save_editor(token, None, None, Some(command));
    process_inputs(&mut state, &mut window, &ui);
    assert!(window.editing.token().is_none() && window.session.clipboard_mode);
    assert_eq!(texts(&state)[0], "edited");
    assert_eq!(texts(&state).len(), 4);
}

#[test]
fn hidden_items_are_never_touched_and_one_chosen_item_counts() {
    let (_temp, mut state, _, _, _) = setup();
    let settings = state.configuration.current().clipboard.clone();
    let mut store = crate::clipboard_history::Store::open(&state.configuration.paths.root, &settings).unwrap();
    store.undo = state.undo.clone();
    for text in ["https://example.org", "two {clipboard}", "three"] {
        store.capture(crate::clipboard_history::Payload::Text(text.into()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
    }
    state.clipboard = Some(store);
    let (tx, _rx) = mpsc::sync_channel(32);
    let ui = Connection::new(tx, true);
    let mut window = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
    show_clipboard(&state, &mut window, &ui, Instant::now()).unwrap();
    let act = |state: &mut SharedState, window: &mut WindowRuntime, name: &str| {
        ui.action(Action::Named { name: name.into(), target: None, menu_token: None });
        process_inputs(state, window, &ui);
        window.publish(state, &ui);
    };
    let texts = |state: &SharedState| state.clipboard.as_ref().unwrap().items.iter().map(|clip| clip.text.clone()).collect::<Vec<_>>();
    let titles = |ui: &Connection| ui.view().action_items.iter().map(|item| item.title.clone()).collect::<Vec<_>>();
    window.publish(&state, &ui);
    // One chosen item, and another one highlighted: the titles say it.
    act(&mut state, &mut window, "clipboard.choose");
    window.session.select_row(Some(1));
    window.clipboard_selection = 1;
    window.stamp = None;
    window.publish(&state, &ui);
    for title in ["Paste 1 Chosen Item", "Copy 1 Chosen Item", "Pin 1 Chosen Item", "Delete 1 Chosen Item"] {
        assert!(titles(&ui).contains(&title.to_string()), "{title}: {:?}", titles(&ui));
    }
    let id = |state: &SharedState, at: usize| state.clipboard.as_ref().unwrap().items[at].id.clone();
    assert_eq!(clipboard::paste_values(&state, &window, false)["_ids"], id(&state, 0));
    // A filter that hides the chosen item also ends its choice.
    act(&mut state, &mut window, "clipboard.filter:Links");
    assert!(window.clipboard_view.chosen.is_empty());
    act(&mut state, &mut window, "clipboard.delete");
    assert_eq!(texts(&state), ["three", "two {clipboard}"]);
    // So does a search.
    act(&mut state, &mut window, "clipboard.filter:All");
    window.session.select_row(Some(0));
    window.clipboard_selection = 0;
    act(&mut state, &mut window, "clipboard.choose");
    window.begin_clipboard_scan("two", None);
    while window.clipboard_scan.is_some() {
        window.advance_clipboard_scan(&ui);
    }
    assert!(window.clipboard_view.chosen.is_empty());
    act(&mut state, &mut window, "clipboard.delete");
    assert_eq!(texts(&state), ["three"]);
    // A notice brings back its own removal, whatever was removed later.
    let Some(crate::connected::NoticeAction::Undo(latest)) = window.passive_notice.as_ref().unwrap().action else { panic!("no Undo") };
    act(&mut state, &mut window, &format!("undo:{}", latest - 1));
    assert_eq!(texts(&state).len(), 2);
    assert!(texts(&state).contains(&"https://example.org".to_string()));
    act(&mut state, &mut window, "undo");
    assert_eq!(texts(&state), ["three", "two {clipboard}", "https://example.org"]);
    act(&mut state, &mut window, "undo");
    assert!(window.message.contains("nothing to undo"));
    // A snippet made from a text gives that text back.
    window.begin_clipboard_scan("two", None);
    while window.clipboard_scan.is_some() {
        window.advance_clipboard_scan(&ui);
    }
    act(&mut state, &mut window, "clipboard.snippet");
    assert_eq!(window.editing.view().unwrap().command["target"], "two {literal-brace}clipboard}");
}
#[test]
fn an_undo_that_is_refused_or_cancelled_can_be_tried_again() {
    let (_temp, mut state, mut window, ui, _) = setup();
    window.editing.cancel_all();
    let removed = crate::undo::Removed::Command { file: state.configuration.file.clone(), index: 0, value: json!({"id":"own.gone","title":"Gone","kind":"url","target":"https://example.org"}) };
    state.undo.offer("Remove Gone".into(), removed).unwrap();
    // No writer: refused at once.
    let until = Instant::now() + Duration::from_secs(3);
    assert!(clipboard::undo(&mut state, &mut window, &ui, None, until).is_err());
    assert!(state.undo.latest().is_some());
    // Started, and given up before it ran.
    let _server = install_writer(&mut state);
    let _ = clipboard::undo(&mut state, &mut window, &ui, None, Instant::now());
    settle(&mut state, &mut window);
    assert!(!state.configuration.current().commands.iter().any(|c| c.id == "own.gone"));
    assert!(state.undo.latest().is_some());
    clipboard::undo(&mut state, &mut window, &ui, None, until).unwrap();
    settle(&mut state, &mut window);
    assert_eq!(state.configuration.current().commands[0].id, "own.gone");
    assert!(state.undo.latest().is_none());
}
#[test]
fn quitting_ends_undo_and_leaves_no_image_behind() {
    let (_temp, mut state, _, _, _) = setup();
    let settings = state.configuration.current().clipboard.clone();
    let root = state.configuration.paths.root.clone();
    let mut store = crate::clipboard_history::Store::open(&root, &settings).unwrap();
    store.undo = state.undo.clone();
    store.capture(crate::clipboard_history::Payload::Image(include_bytes!("../../assets/app-icon.png").to_vec()), "fixture".into(), crate::clipboard_history::now(), &settings, || true).unwrap();
    let asset = root.join(store.items[0].data_file.as_ref().unwrap());
    store.delete(None, &settings, || true).unwrap();
    state.clipboard = Some(store);
    assert!(asset.exists());
    clipboard::finish(&mut state);
    assert!(!asset.exists() && state.undo.latest().is_none());
}

#[test]
fn an_empty_list_is_pending_until_every_source_answered_for_this_text() {
    let (_temp, mut state, mut window, ui, _) = private_fixture("pending.fixture", false);
    window.show(Some("zzqx"), Instant::now(), &ui).unwrap();
    window.system.enter(crate::system_search::Scope::Windows);
    window.publish(&state, &ui);
    let view = ui.view();
    assert!(view.pending, "the search has only started: {:?} {:?} {} {}", view.query, view.rows, view.visible, state.config_busy());
    let until = Instant::now() + Duration::from_secs(5);
    while ui.view().pending {
        assert!(Instant::now() < until, "the search did not end");
        std::thread::sleep(Duration::from_millis(5));
        window.publish(&state, &ui);
    }
    // While the configuration is written or read again nothing is known.
    state.config_dirty = true;
    window.publish(&state, &ui);
    assert!(ui.view().pending);
    state.config_dirty = false;
    window.publish(&state, &ui);
    assert!(ui.view().pending, "the search starts again");
}
