//! What the pages and other windows send: Settings, the dashboard, the monitor,
//! the clipboard history and the results of a script.
use super::*;

impl Controller {
    pub(crate) fn monitor_control(&self,token:u64,operation:ruycast_native::monitor::Operation){self.guard_callback(||{if let Some(connection)=self.ivars().session.borrow().os_connection(){connection.monitor_action(token,operation);}});}
    pub(crate) fn monitor_layout(&self){self.guard_callback(||{if let Some(monitor)=self.ivars().monitor.borrow().as_ref(){monitor.layout();}});}
    pub(crate) fn process_sort_bound(&self,sort:ruycast_native::processes::Sort,epoch:u64,dismissal:u64){self.guard_callback(||{if self.ivars().session.borrow().process_state().is_some_and(|(_,e,d)|e==epoch&&d==dismissal){if let Some(connection)=self.ivars().session.borrow().os_connection(){if connection.latest_epoch()==epoch&&connection.latest_dismissal()==dismissal{connection.action(ruycast_native::connected::Action::ProcessSort(sort));}}}});}
    pub(super) fn process_dashboard_request(&self) {
        let request=self.ivars().session.borrow().dashboard_request();
        let Some((serial,intent,dismissal))=request else{return;};
        if self.ivars().handled_dashboard_request.get()==serial{return;}
        let connection=self.ivars().session.borrow().dashboard_connection();
        let Some(connection)=connection else{return;};
        if connection.latest_intent()!=intent || connection.latest_dismissal()!=dismissal {
            self.ivars().handled_dashboard_request.set(serial);return;
        }
        if self.ivars().surface.pending.get().is_some() || self.inline_has_marked_text() || self.ivars().session.borrow().editor_saving(){return;}
        self.ivars().handled_dashboard_request.set(serial);
        if self.ivars().session.borrow().dashboard().is_some() {return;}
        self.library_navigate("tab","dashboard");
    }
    pub(crate) fn clipboard_control(&self,operation:&str,id:Option<String>,revision:u64,epoch:u64,dismissal:u64){self.guard_callback(||self.ivars().session.borrow().clipboard_action(operation,id,revision,epoch,dismissal));}
    pub(crate) fn dashboard_control(&self,token:u64,operation:ruycast_native::analytics_dashboard::Operation) {
        self.guard_callback(|| {
            if self.ivars().dashboard.dialog_open() {return;}
            let connection=self.ivars().session.borrow().dashboard_connection();
            if let Some(connection)=connection {connection.dashboard_action(token,operation);}
        });
    }
    pub(crate) fn dashboard_live(&self,token:u64)->bool {
        let model=self.ivars().session.borrow();
        match &*model {
            Model::Live {view,connection} => view.visible && view.dashboard.as_ref().is_some_and(|s|s.token==token)
                && !connection.stop_requested() && !connection.stopped()
                && connection.latest_dismissal()==view.dismissal && connection.latest_epoch()==view.epoch,
            _=>false,
        }
    }
    pub(crate) fn dashboard_export_dialog(&self,token:u64) {
        self.guard_callback(|| {
            let connection=self.ivars().session.borrow().dashboard_connection();
            if let Some(connection)=connection.filter(|_|self.dashboard_live(token)) {
                self.ivars().dashboard.begin_export(self,token,&self.ivars().panel,connection.hidden_tests);
            }
        });
    }
    pub(crate) fn dashboard_export_completed(&self,serial:u64,token:u64,accepted:bool,panel:Option<&NSSavePanel>) {
        self.guard_callback(|| {
            if !self.ivars().dashboard.finish_dialog(serial) || !accepted {return;}
            let path=panel.and_then(|p|p.URL()).filter(|u|u.isFileURL()).and_then(|url| {
                let mut bytes=vec![0i8;libc::PATH_MAX as usize];
                if !unsafe {url.getFileSystemRepresentation_maxLength(std::ptr::NonNull::new(bytes.as_mut_ptr()).expect("nonempty path buffer"),bytes.len())} {return None;}
                use std::os::unix::ffi::OsStrExt;
                let bytes=unsafe{std::ffi::CStr::from_ptr(bytes.as_ptr())};
                Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes.to_bytes())))
            });
            let op=path.map(ruycast_native::analytics_dashboard::Operation::Export).unwrap_or(ruycast_native::analytics_dashboard::Operation::ExportPathUnavailable);
            self.dashboard_control(token,op);
        });
    }
    pub(crate) fn result_query_changed(&self, token: u64, text: &str, marked: bool) {
        self.guard_callback(|| {
            if let Model::Live { view, connection } = &*self.ivars().session.borrow() {
                if view.visible
                    && view
                        .script_result
                        .as_ref()
                        .is_some_and(|r| r.token == token && !r.detail_visible && !r.busy)
                {
                    connection.query_result(token, text, marked);
                }
            }
        });
    }
    pub(crate) fn result_query_key(&self, token: u64, key: &str, marked: bool) -> bool {
        self.guard_callback(|| {
            let valid = self
                .ivars()
                .session
                .borrow()
                .script_result()
                .is_some_and(|r| r.token == token && !r.detail_visible);
            if !valid {
                return false;
            }
            if key == "cancelOperation:" && !marked {
                self.result_back();
                return true;
            }
            let handled = self.ivars().session.borrow_mut().key(key, marked);
            if handled {
                self.reconcile();
            }
            handled
        })
        .unwrap_or(false)
    }
    pub(crate) fn result_back(&self) {
        self.guard_callback(|| {
            let detail = self
                .ivars()
                .session
                .borrow()
                .script_result()
                .is_some_and(|r| r.detail_visible);
            if detail {
                self.ivars().restore_result_focus.set(true);
            }
            self.ivars().session.borrow_mut().result_back();
            self.reconcile();
        });
    }
    pub(crate) fn result_text_back(&self, token: u64) {
        let valid = self
            .ivars()
            .session
            .borrow()
            .script_result()
            .is_some_and(|r| r.token == token && r.detail_visible);
        if valid {
            self.result_back();
        }
    }
    pub(crate) fn result_control(&self, token: u64, name: &str) {
        self.guard_callback(|| {
            let state = self.ivars();
            if state.result_panel.has_marked()
                || state
                    .input
                    .currentEditor()
                    .and_then(|e| e.downcast::<NSTextView>().ok())
                    .is_some_and(|t| unsafe { msg_send![&*t, hasMarkedText] })
            {
                return;
            }
            let mut model = state.session.borrow_mut();
            if model.visible() && model.script_result().is_some_and(|r| r.token == token) {
                if model.script_result().is_some_and(|r| r.detail_visible)
                    && ["close", "choices"].contains(&name)
                {
                    state.restore_result_focus.set(true);
                }
                model.result_action(token, name, None);
                if name == "close" {
                    model.mark_result_closing(token);
                }
            }
            drop(model);
            self.reconcile();
        });
    }
    pub(crate) fn management_graphite(&self)->bool{self.ivars().session.borrow().theme()==Some("graphite")}
    pub(crate) fn clipboard_settings_control(&self,revision:u64,epoch:u64,dismissal:u64,navigation:u64,key:&str,value:serde_json::Value){
        let valid=match &*self.ivars().session.borrow(){Model::Live{view,..}=>view.settings.as_ref().is_some_and(|s|s.tab=="clipboard"&&s.navigation_revision==navigation),_=>false};
        if valid{self.settings_control_bound(revision,epoch,dismissal,key,value);}
    }
    pub(crate) fn settings_live(&self,s:&ruycast_native::settings_surface::Surface)->bool {
        match &*self.ivars().session.borrow(){Model::Live{view,connection}=>view.visible && view.settings.as_ref().is_some_and(|v|v.revision==s.revision&&v.tab==s.tab)
            && !connection.stop_requested()&&!connection.stopped()&&connection.latest_dismissal()==s.dismissal&&connection.latest_epoch()==s.epoch,_=>false}
    }
    pub(crate) fn settings_control_bound(&self,revision:u64,epoch:u64,dismissal:u64,key:&str,value:serde_json::Value){
        let valid=match &*self.ivars().session.borrow(){Model::Live{view,connection}=>view.visible&&view.epoch==epoch&&view.dismissal==dismissal&&connection.latest_epoch()==epoch&&connection.latest_dismissal()==dismissal,_=>false};
        if valid{self.settings_control(revision,key,value);}
    }
    pub(crate) fn settings_hidden(&self)->bool {match &*self.ivars().session.borrow(){Model::Live{connection,..}=>connection.hidden_tests,_=>true}}
    pub(crate) fn settings_control(&self,revision:u64,key:&str,value:serde_json::Value){
        self.guard_callback(||{
            let surface=match &*self.ivars().session.borrow(){Model::Live{view,..}=>view.settings.clone(),_=>None};
            let Some(s)=surface.filter(|s|s.revision==revision&&!s.busy&&self.settings_live(s))else{return;};
            if self.ivars().settings.dialog_open(){return;}
            let model=self.ivars().session.borrow();let Model::Live{connection,..}=&*model else{return;};let connection=connection.clone();drop(model);
            let operation=match key{
                "clipboard-paused"=>{let Some(paused)=value.as_bool().filter(|_|s.tab=="clipboard")else{return;};ruycast_native::settings_surface::Operation::ClipboardPause(paused)},
                "choose-folder"|"choose-scripts"=>{self.ivars().settings.choose(self,key,connection.hidden_tests,&self.ivars().panel);return;},
                "feedback"=>ruycast_native::settings_surface::Operation::Feedback(value.as_str().unwrap_or_default().into()),
                "failure-days"=>{let Some(days)=value.as_i64()else{return;};ruycast_native::settings_surface::Operation::FailureDays(days)},
                "reload"=>ruycast_native::settings_surface::Operation::Reload,
                "guide-step"=>ruycast_native::settings_surface::Operation::Guide(value.as_u64().map(|step|step as usize)),
                "guide-done"=>{self.ivars().panel.close();return;},
                "guide-launcher"=>{if let Some(peer)=connection.peer(){peer.action(ruycast_native::connected::Action::Open);}return;},
                "guide-open"=>{self.library_navigate("tab","welcome");return;},
                "open-config"|"open-scripts"|"accessibility"|"input-monitoring"|"ask-accessibility"|"ask-input-monitoring"|"keyboard-settings"=>ruycast_native::settings_surface::Operation::Feedback(self.ivars().settings.open(self,key,&s,connection.hidden_tests)),
                _=>ruycast_native::settings_surface::Operation::Set{key:key.into(),value},
            };
            connection.action(ruycast_native::connected::Action::Setting{revision:s.revision,navigation_revision:s.navigation_revision,operation});
        });
    }
    /// While the guide shows what System Settings can change. Only a change
    /// does anything; a covered window looks again when it is uncovered.
    pub(crate) fn look_at_guide(&self) {
        self.guard_callback(|| {
            let settings = &self.ivars().settings;
            // This look is done; the next is planned below or by the page.
            settings.stop_watching();
            let Some(s) = settings.surface().filter(|s| self.settings_live(s)) else { return };
            let hidden = self.settings_hidden();
            let covered = !hidden && !self.ivars().panel.occlusionState().contains(NSWindowOcclusionState::Visible);
            if covered {
                return;
            }
            // A test window does not depend on the screen of the Mac it runs on.
            if hidden || !ruycast_native::clipboard_pace::locked() {
                if settings.permission_changed(hidden) {
                    self.reconcile();
                }
                if settings.recording_token().is_none() && settings.hotkey_changed(&s, hidden) {
                    self.settings_control(s.revision, "guide-step", serde_json::Value::Null);
                }
            }
            settings.look_later(self);
        });
    }
    pub(crate) fn settings_folder_completed(&self,serial:u64,accepted:bool,panel:Option<&NSOpenPanel>){
        self.guard_callback(||{
            if !self.ivars().settings.finish_dialog(serial)||!accepted{return;}
            let path=panel.and_then(|p|p.URL()).filter(|u|u.isFileURL()).and_then(|url|{
                let mut bytes=vec![0i8;libc::PATH_MAX as usize];
                if !unsafe{url.getFileSystemRepresentation_maxLength(std::ptr::NonNull::new(bytes.as_mut_ptr()).expect("path buffer"),bytes.len())}{return None;}
                unsafe{std::ffi::CStr::from_ptr(bytes.as_ptr())}.to_str().ok().map(str::to_owned)
            });
            if let Some(path)=path{self.settings_directory(path);}
        });
    }
    pub(super) fn settings_directory(&self,path:String){
        if let Some(s)=self.ivars().settings.surface().filter(|s|self.settings_live(s)){
            if let Model::Live{connection,..}=&*self.ivars().session.borrow(){connection.action(ruycast_native::connected::Action::Setting{revision:s.revision,navigation_revision:s.navigation_revision,operation:self.ivars().settings.folder_chosen(path)});}
        }
    }
    pub(crate) fn menu_bar_state(&self)->Option<ruycast_native::menu_bar::State>{match &*self.ivars().session.borrow(){Model::Live{view,..}=>view.menu_bar.clone(),_=>None}}
    pub(crate) fn menu_bar_action(&self,serial:u64,index:isize){self.guard_callback(||{
        if !self.ivars().menu_bar.live(serial){return;}
        let connection=match &*self.ivars().session.borrow(){Model::Live{connection,..} if !connection.stop_requested()&&!connection.stopped()=>connection.clone(),_=>return};
        match index{0=>connection.action(ruycast_native::connected::Action::Show),1=>{if let Some(peer)=connection.peer(){peer.action(ruycast_native::connected::Action::Show);}},2=>connection.request_stop(),3=>self.ivars().menu_bar.restart_services(),_=>{}}
    });}
}
