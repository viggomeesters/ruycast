//! What the tests set and read in place of macOS.
use super::*;

#[cfg(feature = "test-tools")]
pub(in crate::runtime) fn fixture(state: &SharedState, request: &Value) -> Value {
    let Some(f) = &state.system.fixture else {
        return json!({"ok":false,"error":"Owned OS fixture unavailable."});
    };
    if std::env::var("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH").as_deref() != Ok("owned") {
        return json!({"ok":false,"error":"Owned OS fixture not enabled."});
    }
    match request["action"].as_str().unwrap_or("read") {
        "bridge-audit"=>return json!({"ok":true,"result":state.services.as_ref().map(|s|s.system.fixture_audit())}),
        "bridge-startup-probe"=>{
            let Some(services)=state.services.as_ref() else{return json!({"ok":false,"error":"Owned main service unavailable."});};
            let ticket=Ticket{deadline:Instant::now()+Duration::from_secs(2),live:Arc::new(||true)};
            let result=(||{let foreground=services.system.foreground(&ticket)?;let screens=services.system.screens(&ticket)?;services.system.effect(crate::system_actions::Effect::ActivityMonitor,&ticket)?;Ok::<_,String>(json!({"foregroundAbsent":foreground.is_none(),"screens":screens,"audit":services.system.fixture_audit()}))})();
            return match result{Ok(result)=>json!({"ok":true,"result":result}),Err(error)=>json!({"ok":false,"error":error})};
        },
        "read" => {}
        "process-cpu" => {
            let Ok(identity) = serde_json::from_value::<os::Identity>(request["identity"].clone()) else {
                return json!({"ok":false,"error":"Invalid owned process identity."});
            };
            let Some(cpu) = request["cpuPercent"].as_f64().filter(|v|v.is_finite() && *v>=0.) else {
                return json!({"ok":false,"error":"Invalid owned process CPU sample."});
            };
            let Ok(mut rows) = f.process_fixture.rows.lock() else {
                return json!({"ok":false,"error":"Owned process fixture unavailable."});
            };
            let Some(row) = rows.iter_mut().find(|row|row.identity==identity) else {
                return json!({"ok":false,"error":"Owned process identity not found."});
            };
            row.cpu_percent=cpu;
        }
        "clear-effects" => {
            f.effects.lock().unwrap().clear();
            f.element_effects.lock().unwrap().clear();
        }
        "trust" => {
            let Some(v) = request["value"].as_bool() else {
                return json!({"ok":false});
            };
            f.trusted.store(v, Ordering::Release);
        }
        "delay" => f.delay_ms.store(
            request["milliseconds"].as_u64().unwrap_or(0).min(5000) as usize,
            Ordering::Release,
        ),
        "select-text" => {
            f.edit(os::Element(1), |n| {
                n.elements.insert("AXFocusedUIElement".into(), os::Element(2));
            });
            f.edit(os::Element(2), |n| {
                n.strings.insert("AXSelectedText".into(), request["text"].as_str().unwrap_or("").into());
            });
        }
        "rename-window" => f.edit(os::Element(2), |n| {
            n.strings
                .insert("AXTitle".into(), "Changed Owned Window".into());
        }),
        "rename-menu" => f.edit(os::Element(7), |n| {
            n.strings
                .insert("AXTitle".into(), "Changed Owned Menu".into());
        }),
        "menu-variant" => {
            let variant=request["variant"].as_str().unwrap_or("");
            if !["enabled","disabled","long","empty","denied","loading","refreshed","first-only","second-only"].contains(&variant) {
                return json!({"ok":false,"error":"Unknown owned menu fixture variant."});
            }
            f.delay_ms.store(if variant=="loading"{500}else{0},Ordering::Release);
            f.trusted.store(variant!="denied",Ordering::Release);
            let identity=os::Identity{pid:730001,uid:unsafe{libc::getuid()},seconds:11,micros:22};
            *f.apps.lock().unwrap()=vec![os::Application{identity,name:match variant{"long"=>"A Long Application Name","refreshed"=>"Refreshed Fixture",_=>"TextEdit Fixture"}.into(),bundle_identifier:Some("invalid.ruycast.owned".into())}];
            *f.application_roots.lock().unwrap()=[(identity.pid,os::Element(1))].into();
            let node=|title:&str,role:&str,enabled:Option<bool>,children:Vec<os::Element>|{
                let mut value=os::fixture::Node{pid:identity.pid,..Default::default()};
                value.strings.insert("AXTitle".into(),title.into());value.strings.insert("AXRole".into(),role.into());
                if let Some(enabled)=enabled{value.bools.insert("AXEnabled".into(),enabled);}
                value.lists.insert("AXChildren".into(),children);value
            };
            let mut nodes=f.nodes.lock().unwrap();
            nodes.entry(os::Element(1)).or_default().pid=identity.pid;
            nodes.get_mut(&os::Element(1)).unwrap().elements.insert("AXMenuBar".into(),os::Element(4));
            nodes.insert(os::Element(4),node("","AXMenuBar",Some(true),vec![os::Element(5)]));
            nodes.insert(os::Element(5),node("File","AXMenuBarItem",Some(true),vec![os::Element(6)]));
            let mut children=if ["empty","loading"].contains(&variant){vec![]}else{vec![os::Element(7),os::Element(9),os::Element(8),os::Element(10),os::Element(11)]};
            if variant=="long" {
                children[0]=os::Element(40);
                nodes.insert(os::Element(40),node("Export","AXMenuItem",Some(true),vec![os::Element(41)]));
                nodes.insert(os::Element(41),node("","AXMenu",Some(true),vec![os::Element(42)]));
                nodes.insert(os::Element(42),node("Presentation and Sharing","AXMenuItem",Some(true),vec![os::Element(43)]));
                nodes.insert(os::Element(43),node("","AXMenu",Some(true),vec![os::Element(7)]));
            }
            nodes.insert(os::Element(6),node("","AXMenu",Some(true),children));
            let mut first=node(if variant=="long"{"Export Presentation with All Linked Resources…"}else{"Open…"},"AXMenuItem",Some(variant!="second-only"),vec![]);
            first.strings.insert("AXMenuItemCmdChar".into(),if variant=="long"{"+"}else{"o"}.into());
            first.ints.insert("AXMenuItemCmdModifiers".into(),if variant=="long"{7}else{0});
            let mut second=node("Open…","AXMenuItem",Some(variant!="first-only"),vec![]);
            second.strings.insert("AXMenuItemCmdChar".into(),"o".into());second.ints.insert("AXMenuItemCmdModifiers".into(),0);
            nodes.insert(os::Element(7),first);nodes.insert(os::Element(9),second);
            nodes.insert(os::Element(8),node("Save","AXMenuItem",Some(false),vec![]));
            nodes.insert(os::Element(10),node("Unknown State","AXMenuItem",None,vec![]));
            let mut unreadable=node("Unreadable Submenu","AXMenuItem",Some(true),vec![os::Element(12)]);unreadable.unreadable_lists=true;
            nodes.insert(os::Element(11),unreadable);nodes.insert(os::Element(12),node("Hidden Child","AXMenuItem",Some(true),vec![]));
            drop(nodes);
            state.system.service.refresh();
        }
        "files" => {
            let home = &state.configuration.paths.home;
            let names = request["names"].as_array().into_iter().flatten().filter_map(Value::as_str);
            *f.file_paths.lock().unwrap() = names.map(|name| home.join(name).to_string_lossy().into_owned()).collect();
            state.system.service.refresh();
        }
        "file-index" => {
            use crate::file_index::State as Index;
            if let Some(name) = request["state"].as_str() {
                let Some(next) = Index::ALL.into_iter().find(|state| state.name() == name) else {
                    return json!({"ok":false,"error":"Unknown state of the index."});
                };
                *f.file_index.lock().unwrap() = next;
                state.system.index.lock().unwrap_or_else(|p| p.into_inner()).looked = None;
            }
            if let Some(delay) = request["delay"].as_u64() { f.index_delay.store(delay, Ordering::Release); }
            return json!({"ok":true,"result":{"looks":f.index_looks.load(Ordering::Acquire)}});
        }
        "window-variant" => {
            let variant=request["variant"].as_str().unwrap_or("");
            if !["normal","minimized","long","empty","denied","loading"].contains(&variant) {
                return json!({"ok":false,"error":"Unknown owned window fixture variant."});
            }
            f.delay_ms.store(if variant=="loading"{500}else{0},Ordering::Release);
            f.trusted.store(variant!="denied",Ordering::Release);
            let first=os::Identity{pid:730001,uid:unsafe{libc::getuid()},seconds:11,micros:22};
            let second=os::Identity{pid:730002,..first};
            *f.apps.lock().unwrap()=vec![
                os::Application{identity:first,name:if variant=="long"{"A Long Application Name"}else{"Editor Fixture"}.into(),bundle_identifier:Some("invalid.ruycast.owned".into())},
                os::Application{identity:second,name:"Browser Fixture".into(),bundle_identifier:Some("invalid.ruycast.owned.secondary".into())},
            ];
            *f.application_roots.lock().unwrap()=[(first.pid,os::Element(1)),(second.pid,os::Element(30))].into();
            let mut nodes=f.nodes.lock().unwrap();
            let mut app=os::fixture::Node{pid:second.pid,..Default::default()};
            app.strings.insert("AXRole".into(),"AXApplication".into());
            app.lists.insert("AXWindows".into(),if variant=="empty"{vec![]}else{vec![os::Element(33)]});
            nodes.insert(os::Element(30),app);
            nodes.get_mut(&os::Element(1)).unwrap().lists.insert("AXWindows".into(),if variant=="empty"{vec![]}else{vec![os::Element(2),os::Element(31),os::Element(3),os::Element(32)]});
            for (id,pid,title,minimized) in [
                (2,first.pid,if variant=="long"{"Project Notes with a Very Long Document Name and Unsaved Changes"}else{"Project Notes"},Some(false)),
                (31,first.pid,"Project Notes",Some(false)),(3,first.pid,"Draft",Some(true)),
                (32,first.pid,"Inspector",None),(33,second.pid,"",None),
            ] {
                let mut node=os::fixture::Node{pid,..Default::default()};
                node.strings.insert("AXRole".into(),"AXWindow".into());node.strings.insert("AXTitle".into(),title.into());
                node.bools.insert("AXEnabled".into(),true);
                if let Some(value)=minimized {node.bools.insert("AXMinimized".into(),value);}
                nodes.insert(os::Element(id),node);
            }
            drop(nodes);
            state.system.service.refresh();
        }
        "shortcut-variant" => {
            let variant=request["variant"].as_str().unwrap_or("");
            if !["normal","duplicate","long","empty","error","loading"].contains(&variant) {
                return json!({"ok":false,"error":"Unknown owned shortcut fixture variant."});
            }
            f.delay_ms.store(if variant=="loading"{500}else{0},Ordering::Release);
            f.shortcuts_failure.store(variant=="error",Ordering::Release);
            let source=match variant {
                "duplicate"=>"Focus (11111111-2222-3333-4444-555555555555)\nFocus (99999999-8888-7777-6666-555555555555)\n",
                "long"=>"Focus (aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee)\nA Very Long Shortcut Name for a Daily Focus Routine and Workspace Setup (11111111-2222-3333-4444-555555555555)\nDaily Notes (99999999-8888-7777-6666-555555555555)\n",
                "empty"|"error"|"loading"=>"",
                _=>"Focus (aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee)\nFocus (11111111-2222-3333-4444-555555555555)\nDaily Notes (99999999-8888-7777-6666-555555555555)\n",
            };
            *f.shortcuts.lock().unwrap()=match os::apple_shortcuts::parse(source.as_bytes()){Ok(rows)=>rows,Err(error)=>return json!({"ok":false,"error":error})};
            state.system.service.refresh();
        }
        "browser-variant" => {
            let variant=request["variant"].as_str().unwrap_or("");
            if !["normal","duplicate","long","empty","denied","loading"].contains(&variant) {
                return json!({"ok":false,"error":"Unknown owned browser fixture variant."});
            }
            f.delay_ms.store(if variant=="loading"{500}else{0},Ordering::Release);
            f.safari_denied.store(variant=="denied",Ordering::Release);
            let mut tabs=vec![
                os::Tab{window:101,index:1,title:"Project Notes".into(),url:"https://example.test/notes".into()},
                os::Tab{window:101,index:2,title:"Project Notes".into(),url:"https://example.test/other".into()},
            ];
            if variant=="long" {
                tabs[0].title="A Very Long Safari Tab Title for Project Notes and a Daily Workspace Review".into();
                tabs[0].url="https://example.test/projects/a-long-address-for-workspace-notes-and-daily-review".into();
            }
            if ["empty","denied","loading"].contains(&variant){tabs.clear();}
            *f.tabs.lock().unwrap()=tabs;
            state.system.service.refresh();
        }
        "rename-tab" => {
            if let Some(tab) = f.tabs.lock().unwrap().first_mut() {
                tab.title = "Changed Owned Tab".into();
            }
        }
        "restart" => f.apps.lock().unwrap()[0].identity.seconds += 1,
        "empty-tabs" => f.tabs.lock().unwrap().clear(),
        _ => return json!({"ok":false,"error":"Unknown owned fixture action."}),
    }
    json!({"ok":true,"result":{"reads":f.reads.load(Ordering::Acquire),"effects":f.effects.lock().unwrap().clone(),"elementEffects":f.element_effects.lock().unwrap().clone()}})
}
