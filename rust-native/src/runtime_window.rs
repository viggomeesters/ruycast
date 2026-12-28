//! One window: what it shows, how it opens and what it publishes.
use super::*;

pub(super) type Stamp = (
    u64,
    Option<usize>,
    bool,
    u64,
    u64,
    String,
    Option<String>,
    Option<String>,
    u64,
    (bool, u64, Option<crate::actions::EditorView>, crate::action_menu::State, bool),
    (
        u64,
        u64,
        Option<(u64, bool)>,
        bool,
        (u64, bool, u64, Option<u64>),
    ),
    (Option<crate::connected::PassiveNotice>, Option<Arc<crate::analytics_dashboard::Surface>>, Option<(u64,u64,u64)>, bool, Option<String>, (Option<String>, Option<String>), Option<crate::settings_surface::ClipboardStatus>, u64, u64, bool, [bool; 4], (Option<Instant>, crate::file_index::State, Option<u64>)),
);
impl WindowRuntime {
    /// The failure report Return copies: only while the launcher still shows
    /// that failure for that row, with nothing else (menu, editor, result
    /// panel, Library, clipboard history) in front of it.
    pub(super) fn copyable_failure(&self) -> Option<(&str, &str)> {
        let (id, query, epoch, text) = self.failure_report.as_ref()?;
        (*query == self.session.query
            && *epoch == self.epoch
            && !self.message.is_empty()
            && self.session.visible
            && self.session.selected().is_some_and(|c| &c.id == id)
            && !self.session.actions_open
            && self.session.library.is_none()
            && !self.session.clipboard_mode
            && self.utility.mode.is_none()
            && self.editing.token().is_none()
            && self.results.token().is_none())
        .then_some((id.as_str(), text.as_str()))
    }
    pub(super) fn new(
        session: crate::session::Session,
        editing: crate::actions::Editing,
        shared: &SharedState,
    ) -> Self {
        let field_preparation = crate::template_form::Preparation::new(shared.events.clone());
        #[cfg(feature = "test-tools")]
        let field_preparation = if shared.fixture {
            field_preparation.fixture(shared.configuration.paths.home.clone())
        } else {
            field_preparation
        };
        Self {
            afterwards: vec![],
            kept_catalog: None,
            inline_command_keys: InlineCommandKeys::default(),
            clipboard_preview:None,
            clipboard_preview_key:None,
            system: Default::default(),
            utility:Default::default(),
            dashboard: Default::default(),
            dashboard_request: None,
            deferred_save: None,
            native_source: "launcher",
            passive_notice: None,
            notice_serial: 0,
            creation_request: None,
            field_preparation,
            field_request: None,
            typed_editor: None,
            session,
            clipboard_scan: None,
            clipboard_view: Default::default(),
            file_job: None,
            clipboard_unpublished: false,
            clipboard_hidden_cleared: false,
            clipboard_hidden_selected: None,
            clipboard_deferred: std::collections::VecDeque::new(),
            editing,
            epoch: 0,
            visibility_intent: None,
            query_intent: None,
            message: String::new(),
            hotkey_offer: None,
            failure_report: None,
            #[cfg(feature = "test-tools")]
            last_named_refusal: None,
            dismissal: 0,
            show_serial: 0,
            input_intent: 0,
            execution_serial: 0,
            execution_effect: None,
            config_revision: u64::MAX,
            ranking_revision: shared.ranking.revision,
            usage_revision: u64::MAX,
            applications_revision: shared.applications_revision,
            clipboard_revision:u64::MAX,
            clipboard_return_query:None,
            filtered_clip_ids:Vec::new(),
            clipboard_query:String::new(),
            clipboard_selection:0,
            clipboard_data_revision:u64::MAX,
            clipboard_results_revision:None,
            stamp: None,
            last_view: None,
            row_by_id: Default::default(),
            results: Default::default(),
            open_with: Default::default(),
            open_in: None,
            choice: None,
        }
    }
    /// For work that waits for the disk and that the view does not need.
    pub(super) fn after_publish(&mut self, work: impl FnOnce(&mut SharedState, &mut WindowRuntime) + 'static) {
        self.afterwards.push(Box::new(work));
    }
    /// True when there was something.
    pub(super) fn run_afterwards(&mut self, state: &mut SharedState) -> bool {
        let work = std::mem::take(&mut self.afterwards);
        let any = !work.is_empty();
        for work in work {
            work(state, self);
        }
        any
    }
    pub(super) fn retire_creation(&mut self) {
        if let Some(r) = self.creation_request.take() {
            self.editing.cancel(r.token);
            self.stamp = None;
        }
    }
    pub(super) fn navigate_library(&mut self, state: &SharedState, kind: &str, value: &str) -> Result<(), String> {
        if let (Some(navigation), ("filter", "unused")) = (self.session.library.as_mut(), (kind, value)) {
            navigation.unused = crate::insights::unused(&state.analytics.client().snapshot(), &state.configuration.current().commands, crate::activity::now())
                .into_iter().collect();
        }
        self.session.navigate(kind, value)
    }
    /// Leaves the dashboard for the commands that a suggestion is about.
    pub(super) fn follow_suggestion(&mut self, state: &SharedState, ui: &Connection, shortcut: Option<&str>) -> Result<(), String> {
        let command = match shortcut {
            Some(id) => Some(crate::management_commands::catalog(&state.configuration.current().commands).into_iter()
                .chain(state.applications.iter().cloned()).find(|c| c.id == id).ok_or("This command is no longer available.")?),
            None => None,
        };
        self.dashboard.retire();
        self.message.clear();
        self.navigate_library(state, "tab", "commands")?;
        if let Some(command) = command {
            let row = self.session.rows().position(|row| row.id == command.id);
            self.session.select_row(row);
            self.editing.open(&state.configuration, &command, crate::actions::Mode::Hotkey);
        } else {
            self.navigate_library(state, "filter", "unused")?;
        }
        ui.adopt_query(&self.session.query, self.epoch);
        Ok(())
    }
    pub(super) fn sync(&mut self, state: &SharedState) {
        self.settle();
        if !self.session.clipboard_mode {self.prune_hidden_clipboard_results(state);}
        state.system.invalidate_if_revision(state.configuration.revision);
        if self.utility.mode.is_some() { return; }
        if self.session.clipboard_mode {
            if !self.session.visible {
                if !self.clipboard_hidden_cleared {
                    self.capture_clipboard_results();
                    self.clipboard_hidden_selected = if self.clipboard_selection < 0 { Some(None) } else { self.filtered_clip_ids.get(self.clipboard_selection as usize).map(|id|Some(id.clone())) };
                    self.session.set_query(""); self.session.replace_commands(Vec::new());
                    self.clipboard_hidden_cleared=true;
                }
                self.clipboard_scan=None; self.clipboard_unpublished=false; self.clipboard_deferred.clear();
                self.prune_hidden_clipboard_results(state); return;
            }
            if self.clipboard_hidden_cleared {
                self.clipboard_hidden_cleared=false; self.clipboard_revision=u64::MAX;
                self.clipboard_selection=match self.clipboard_hidden_selected.take() { Some(Some(id)) => self.filtered_clip_ids.iter().position(|value|value == &id).map_or(-1, |i|i as isize), Some(None) => -1, None => 0 };
                self.session.set_query(&self.clipboard_query.clone());
            }
            if let Some(store)=&state.clipboard {if self.clipboard_revision!=store.revision {
                let query_changed=self.clipboard_query!=self.session.query;
                if query_changed {self.clipboard_selection=0;}
                let preserve = self.clipboard_scan.as_ref().map(|scan| scan.preserve.clone()).unwrap_or_else(|| {
                    if !self.session.visible || query_changed || self.clipboard_results_revision.is_none() { return None; }
                    if self.clipboard_selection < 0 { return Some(None); }
                    self.filtered_clip_ids.get(self.clipboard_selection as usize).map(|id|Some(format!("clipboard:{id}")))
                });
                let query = self.session.query.clone();
                self.session.set_query("");
                let rows=clipboard::rows(store,self);self.session.replace_commands(rows);
                self.clipboard_revision=store.revision;self.stamp=None;
                if query.is_empty() {
                    if let Some(selected) = preserve { self.clipboard_selection=selected.and_then(|id|self.session.rows().position(|row|row.id==id)).map_or(-1,|i|i as isize); }
                    self.session.select_row(usize::try_from(self.clipboard_selection).ok());
                } else { self.begin_clipboard_scan(&query, preserve); }
            }}self.capture_clipboard_results();return;
        }
        if self.usage_revision != state.activity.usage_revision {
            if self.session.library.is_none() {
                self.session
                    .catalog
                    .set_usage(state.activity.counts.clone());
                if self.session.query.is_empty() {
                    self.session.refresh_preserving_selection();
                }
            }
            self.usage_revision = state.activity.usage_revision;
        }
        if self.config_revision != state.configuration.revision
            || (self.session.library.is_none()
                && self.applications_revision != state.applications_revision)
        {
            let commands = if self.session.library.is_some() {
                crate::management_commands::catalog(&state.configuration.current().commands)
            } else {
                crate::applications::merge(
                    &crate::management_commands::catalog(&state.configuration.current().commands),
                    &state.applications,
                )
            };
            let home = self.session.extras.home.clone();
            if self.session.library.is_none() {
                let config = state.configuration.current();
                self.session.extras = crate::session::Extras {
                    calculator: config.calculator != Some(false),
                    fallbacks: crate::fallback::commands(config),
                    passwords: password_names(config),
                    home: (config.show_suggestions != Some(false)).then(|| config.favorites.clone().unwrap_or_default()),
                };
            }
            self.session.replace_commands(commands);
            if self.session.extras.home != home {
                self.session.refresh_home();
            }
            self.config_revision = state.configuration.revision;
            self.applications_revision = state.applications_revision;
        }
        if self.ranking_revision != state.ranking.revision {
            if self.session.library.is_none() {
                self.session
                    .catalog
                    .prepare_recency(state.ranking.entries());
                self.session.catalog.prepare_opened(state.ranking.opened());
                self.session.refresh_preserving_selection();
            }
            self.ranking_revision = state.ranking.revision;
        }
    }
    pub(super) fn notify(&mut self, text: String, success: bool) {
        self.notice_serial = self.notice_serial.wrapping_add(1);
        self.passive_notice = Some(crate::connected::PassiveNotice {
            serial: self.notice_serial,
            epoch: self.epoch,
            intent: self.input_intent,
            dismissal: self.dismissal,
            text,
            success,
            action: None,
            about: Default::default(),
        });
    }
    /// A notice that belongs to this moment and not to an older view. Until it
    /// was shown it can be dropped, so the caller compares its number.
    pub(super) fn offer(&mut self, text: String, action: Option<crate::connected::NoticeAction>, ui: &Connection) -> u64 {
        self.notify(text, false);
        if let Some(notice) = &mut self.passive_notice {
            (notice.epoch, notice.intent, notice.dismissal) = (ui.latest_epoch(), ui.latest_intent(), ui.latest_dismissal());
            notice.action = action;
        }
        self.notice_serial
    }
    /// Adds Undo to the notice that was just given.
    pub(super) fn offer_undo(&mut self, removal: Option<u64>) {
        if let Some(notice) = &mut self.passive_notice {
            notice.action = removal.map(crate::connected::NoticeAction::Undo);
        }
    }
    pub(super) fn publish(&mut self, state: &SharedState, ui: &Arc<Connection>) {
        ui.mark_open_handled();
        self.settle();
        if !ui.is_management {
            self.inline_command_keys.prepare(
                state.configuration.revision,
                &state.configuration.current().commands,
            );
        }
        self.sync(state);
        if !self.runs_choice(state, ui) {
            // Left with Escape, refused or cancelled: that teaches nothing.
            self.choice = None;
        }
        self.open_with.poll();
        menu::highlight(state, self);
        self.advance_clipboard_scan(ui);
        let clipboard=if self.session.clipboard_mode && self.session.visible && self.editing.token().is_none() {
            state.clipboard.as_ref().map(|store|{
                let clip=if self.clipboard_unpublished{None}else{usize::try_from(self.clipboard_selection).ok().and_then(|i|self.filtered_clip_ids.get(i)).and_then(|id|store.items.iter().find(|c|&c.id==id))};
                let key=clip.map(|c|(c.id.clone(),store.revision));
                if self.clipboard_preview.is_none(){self.clipboard_preview=crate::clipboard_preview::Worker::new(state.fixture).ok();}
                if self.clipboard_preview_key!=key {
                    if let Some(preview)=&mut self.clipboard_preview{preview.load(&state.configuration.paths.root,clip);}
                    self.clipboard_preview_key=key;self.stamp=None;
                }
                if let Some(preview)=&mut self.clipboard_preview{if preview.poll(){self.stamp=None;}}
                let preview=self.clipboard_preview.as_ref();
                crate::clipboard_history::Surface{enabled:state.configuration.current().clipboard.enabled,held:state.welcome.holds(),searching:self.clipboard_unpublished,revision:store.revision,selected_id:clip.map(|c|c.id.clone()),text:clip.map(|c|c.text.clone()).unwrap_or_default(),source:clip.map(|c|c.source.clone()).unwrap_or_default(),date:clip.map(|c|c.date.clone()).unwrap_or_default(),kind:clip.and_then(|c|c.content_type.clone()).unwrap_or_else(||"text".into()),files:clip.and_then(|c|c.file_urls.clone()).unwrap_or_default(),paused:store.paused,loading:preview.is_some_and(|p|p.loading),preview:preview.and_then(|p|p.image.clone()),error:preview.and_then(|p|p.error.clone()),
                    pinned:clip.is_some_and(|c|c.pinned),filter:self.clipboard_view.filter,recognized:clip.and_then(|c|c.recognized_text.clone()),
                    chosen:self.clipboard_view.chosen.len(),place:clip.and_then(|c|self.clipboard_view.chosen.iter().position(|id|id==&c.id))}
            })
        }else{if let Some(mut preview)=self.clipboard_preview.take(){preview.load(&state.configuration.paths.root,None);}self.clipboard_preview_key=None;None};
        let clipboard_status=state.clipboard.as_ref().map(|s|crate::settings_surface::ClipboardStatus{count:s.items.len(),paused:s.paused,pause_error:s.pause_error.clone(),cleanup_error:s.cleanup_error.clone(),warning:s.warning.clone(),recovery:s.recovery.clone()});
        system::tick(self,state,ui);
        let dashboard_active = self.session.visible && self.session.library.as_ref().is_some_and(|n|n.tab=="dashboard");
        self.dashboard.activate(dashboard_active);
        if dashboard_active {
            if let Some(token)=self.results.token(){ui.cancel_result(token);self.results.clear();}
        }
        let dashboard = if dashboard_active {
            Some(self.dashboard.surface(&state.analytics.client(), ||known_commands(state), crate::activity::now(), state.diagnostics.busy(), [state.configuration.revision,state.applications_revision], (state.activity.log_revision,||state.activity.summary(7))))
        } else { None };
        let executing = state.execution.any(|c| matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if std::ptr::eq(owner.as_ptr(),ui.as_ref())));
        let searches_system = self.session.visible && self.session.library.is_none() && !self.session.clipboard_mode
            && self.session.launcher_scope.is_none() && self.utility.mode.is_none() && self.results.token().is_none()
            && (self.system.scope != crate::system_search::Scope::MainTabs || !self.session.query.is_empty());
        // An empty list is only empty when every source has answered for this
        // text, and a changing configuration ends the search before that.
        let pending = searches_system && !self.system.answered(system::search_stamp(state, self));
        let paused = (self.session.visible && self.session.library.as_ref().is_some_and(|library| library.tab == "general")).then(|| paused::explanation(state)).flatten();
        let stamp = (
            self.session.results_revision(),
            self.session.selection,
            self.session.visible,
            state.configuration.revision,
            self.epoch,
            self.message.clone(),
            state.problem(),
            state.configuration.current().theme.clone(),
            self.dismissal,
            (
                self.session.actions_open,
                self.editing.menu_token,
                self.editing.view(),
                self.editing.menu.clone(),
                self.open_with.pending(),
            ),
            (
                self.show_serial,
                self.input_intent,
                self.execution_effect,
                executing,
                self.results.stamp(),
            ),
            (self.passive_notice.clone(), dashboard.clone(), self.dashboard_request, state.config_busy(), state.analytics.client().storage_error(), (state.keyboard.as_ref().and_then(|k|k.error()),paused.clone()),clipboard_status.clone(),self.session.navigation_revision, state.system.monitor.revision, state.healthy(false,None), [pending, self.session.waits(), state.welcome.holds(), self.utility.asked()], (self.session.waits_since(), self.system.index, state.undo.latest().map(|(id, _)| id))),
        );
        if self.stamp.as_ref() == Some(&stamp) {
            return;
        }
        self.stamp = Some(stamp);
        let message = if self.message.is_empty() {
            state
                .configuration
                .last_error
                .as_ref()
                .map(|error| format!("Config: {error}"))
                .or_else(|| state.problem())
                .unwrap_or_else(|| {
                    if self.session.waits() {
                        crate::session::LINK_NOTICE.into()
                    } else if executing {
                        "Running…".into()
                    } else if searches_system && self.system.scope == crate::system_search::Scope::Files {
                        // An empty list says it itself.
                        self.system.index.warning().filter(|_| self.session.row_count() > 0).unwrap_or_default().into()
                    } else {
                        String::new()
                    }
                })
        } else {
            self.message.clone()
        };
        let cached = self.last_view.as_ref().filter(|v| {
            v.catalog_revision == self.session.results_revision() && v.script_result.is_none()
        });
        let mut view = if let Some(cached) = cached {
            let mut view = cached.clone();
            view.selection = self
                .session
                .selected()
                .and_then(|c| self.row_by_id.get(&c.id).copied());
            view
        } else {
            let view = View::from_session(
                &self.session,
                self.epoch,
                state.configuration.revision,
                state.configuration.current().theme.clone(),
                message.clone(),
            );
            self.row_by_id = view
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| !r.is_group)
                .map(|(i, r)| (r.id.clone(), i))
                .collect();
            view
        };
        if self.session.clipboard_mode {
            if let Some(store) = &state.clipboard {
                let clips = clipboard_lookup(&store.items, view.rows.len());
                for row in Arc::make_mut(&mut view.rows) {
                    if let Some(clip) = row.id.strip_prefix("clipboard:").and_then(|id| lookup_clip(&store.items, clips.as_ref(), id)) {
                        clipboard::describe(row, clip, &self.clipboard_view);
                    }
                }
            }
        }
        let config=state.configuration.current();
        let requires_input=crate::runtime_health::Requirements::from_config(config).input();
        view.menu_bar=Some(crate::menu_bar::State{requires_input,visible:state.configuration.current().menu_bar_visible.unwrap_or(true),healthy:state.healthy(false,None),stopped_services:crate::background::titles(&state.background_failures())});
        view.settings = if self.session.visible && self.editing.view().is_none() {
            self.session.library.as_ref().filter(|n|["general","advanced","clipboard","welcome"].contains(&n.tab.as_str())).map(|n|Arc::new(crate::settings_surface::Surface {
                navigation_revision:self.session.navigation_revision,
                tab:n.tab.clone(),revision:state.configuration.revision,epoch:self.epoch,dismissal:self.dismissal,
                configuration:serde_json::from_slice(state.configuration.snapshot()).unwrap_or_default(),
                directory:state.configuration.file.parent().map(|p|p.display().to_string()).unwrap_or_default(),
                path:state.configuration.file.display().to_string(),busy:state.config_busy(),offer:self.hotkey_offer.clone().filter(|offer|offer.conflict.text==message && offer.conflict.offer.is_some()),message:message.clone(),clipboard:clipboard_status.clone(),failure_days:state.activity.failure_days(),paused:paused.clone(),
                fallbacks:if n.tab=="general"{crate::fallback::choices(state.configuration.current())}else{Default::default()},
                guide:(n.tab=="welcome").then(||state.welcome.guide(state.configuration.current())),
            }))
        } else {None};
        view.clipboard=clipboard;
        view.utility_scope=self.utility.mode.clone();
        view.utility_busy=self.utility.busy;
        if let Some(mode)=&self.utility.mode {
            let action=if utilities::kind(mode)==Some("text"){ "Use Text" }else{"Copy"};
            view.rows=Arc::new(view.rows.iter().cloned().map(|mut row|{row.action=action;row}).collect());
        }
        view.dashboard = dashboard;
        view.monitor=if ui.is_management{None}else{state.system.monitor.surface()};
        view.dashboard_request = self.dashboard_request;
        view.execution_running = executing || self.system.action_running();
        view.background_tab_consent_only = !executing && self.system.background_tab_consent_pending();
        view.system_scope = Some(self.system.scope);
        view.process_sort=self.system.process_sort;
        view.system_busy = self.system.busy();
        view.pending = pending;
        view.waits = self.session.waits_since();
        view.file_index = if searches_system { self.system.index } else { Default::default() };
        view.denied = searches_system.then(|| crate::system_search::Denied::of(&self.message)).flatten();
        view.system_metadata = self.system.snapshot.metadata.clone();
        view.system_subtitles = system::subtitles(&self.system.snapshot);
        if self.session.library.is_none() { view.system_subtitles.extend(crate::outside::subtitles(self.session.rows())); }
        view.system_subtitles.extend(self.utility.subtitles());
        view.completion_intent = self.execution_effect.map(|e| e.0);
        view.visible = self.session.visible;
        view.epoch = self.epoch;
        view.config_revision = state.configuration.revision;
        view.theme = state.configuration.current().theme.clone();
        view.message = if view.clipboard.is_some() || view.settings.as_ref().is_some_and(|s|s.tab=="clipboard") {
            clipboard_status.as_ref().and_then(|s|s.error()).map(str::to_owned).unwrap_or(message)
        } else { message };
        if self.utility.busy && view.message.is_empty(){view.message=self.utility.progress().into();}
        view.passive_notice = self.passive_notice.clone();
        view.undo = state.undo.latest().map(|(id, _)| id);
        view.dismissal = self.dismissal;
        view.show_serial = self.show_serial;
        view.selection_scroll_serial = self.session.selection_scroll_serial;
        view.actions_open = self.session.actions_open;
        view.menu_token = self.editing.menu_token;
        view.action_target = crate::actions::target(&self.session, self.epoch);
        if self.editing.run_inline() {
            view.action_target = None;
        }
        menu::fill(&mut view, state, self);
        view.editor = if self.creation_request.is_some() {
            None
        } else {
            self.editing.view()
        };
        view.app_choices = state.app_choices.clone();
        view.app_choices_pending = state.discovery_pending;
        view.separate_command_keys = state
            .configuration
            .current()
            .separate_command_keys
            .unwrap_or(true);
        if let Some(result) = self.results.surface() {
            view.query = result.query.clone().unwrap_or_default();
            view.rows = Arc::new(if result.detail_visible {
                vec![]
            } else {
                result
                    .rows
                    .iter()
                    .map(|r| crate::connected::Row {
                        id: r.id.clone(),
                        icon: crate::presentation::Icon::Symbol("text.alignleft"),
                        detail: None,
                        app: None,
                        keyword: None,
                        title: r.title.clone(),
                        kind: r.subtitle.clone(),
                        hotkey: None,
                        imported_hotkey: None,
                        action: "Choose",
                        is_group: false,
                        aliases: vec![],
                        enabled: result.query_valid && !result.busy,
                    })
                    .collect()
            });
            view.selection = if result.detail_visible {
                None
            } else {
                result.selection
            };
            view.action_target = None;
            view.message = if result.error.is_empty() && result.busy {
                "Running…".into()
            } else {
                result.error.clone()
            };
            view.script_result = Some(result);
        }
        if let Some((id, _)) = self.copyable_failure() {
            let id = id.to_owned();
            view.rows = Arc::new(view.rows.iter().cloned().map(|mut r| {
                if r.id == id { r.action = "Copy Error Report"; }
                r
            }).collect());
        }
        if view.clipboard.is_some() {
            view.rows=Arc::new(view.rows.iter().cloned().map(|mut r|{r.action="Paste";r.kind="Clipboard".into();r}).collect());
            view.action_target=crate::actions::target(&self.session,self.epoch);
        }
        self.last_view = Some(view.clone());
        ui.publish(view);
    }
    /// What somebody at the screen would see change when a command ends.
    pub(super) fn shown(&self) -> (bool, u64, String, (u64, bool, u64, Option<u64>)) {
        (self.session.visible, self.show_serial, self.message.clone(), self.results.stamp())
    }
    pub(super) fn on_screen(&self) -> crate::session::OnScreen {
        (self.show_serial, self.results.token(), self.editing.token())
    }
    /// Ends the wait of something from outside that is no longer on screen.
    pub(super) fn settle(&mut self) {
        self.session.settle(self.on_screen());
    }
    /// The person closes the launcher with its own shortcut or menu item.
    pub(super) fn put_away(&mut self, ui: &Connection) {
        self.retire_creation();
        self.field_preparation.cancel();
        self.field_request = None;
        self.editing.cancel_all();
        self.session.actions_open = false;
        self.session.visible = false;
        // An older outcome must not bring the window back.
        self.execution_effect = None;
        ui.cancel_open_hide();
    }
    /// A run from outside shows something here. Nothing in it is chosen or runs
    /// until the person at the keyboard takes part; see `Session::receive`.
    pub(super) fn arrive(&mut self) {
        if !self.session.visible {
            return;
        }
        self.session.wait(Instant::now(), self.on_screen());
        self.results.unselect();
        self.session.actions_open = false;
        self.stamp = None;
    }
    /// Fills in what a link asked for, in the view that is open now.
    pub(super) fn receive(&mut self, query: &str, now: Instant, ui: &Connection) {
        self.session.extras_allowed = self.session.launcher_scope.is_none() && self.system.scope == crate::system_search::Scope::MainTabs;
        self.session.receive(Some(query), now, self.on_screen());
        ui.adopt_query(query, self.epoch);
        self.stamp = None;
    }
    pub(super) fn show(
        &mut self,
        query: Option<&str>,
        received: Instant,
        ui: &Connection,
    ) -> Result<(), String> {
        if self.visibility_intent.is_some_and(|last| received < last) {
            return Err("A newer palette action superseded this request.".into());
        }
        ui.begin_open_trace(self.show_serial.wrapping_add(1), received);
        self.failure_report = None;
        let leaving_clipboard = self.session.clipboard_mode;
        if self.session.clipboard_mode {if !self.clipboard_hidden_cleared {self.capture_clipboard_results();}self.clipboard_scan=None;self.clipboard_unpublished=false;self.clipboard_hidden_cleared=false;self.clipboard_hidden_selected=None;self.clipboard_deferred.clear();self.session.clipboard_mode=false;
            // The index of all commands takes longer to make than the rest of an
            // opening. `sync` still replaces what has changed since.
            match self.kept_catalog.take() {
                Some(catalog) => drop(self.session.change_catalog(catalog)),
                None => self.config_revision = u64::MAX,
            }
        }
        let leaving_launcher_scope = self.session.launcher_scope.take().is_some() | leaving_clipboard;
        self.native_source = "launcher";
        if !ui.is_management { self.system.enter(crate::system_search::Scope::MainTabs); }
        self.utility=Default::default();
        self.field_preparation.cancel();
        self.field_request = None;
        ui.cancel_open_hide();
        self.visibility_intent = Some(received);
        let accepted_query = query.filter(|_| self.query_intent.is_none_or(|last| received >= last));
        self.session.extras_allowed = !ui.is_management;
        self.session.receive(None, received, self.on_screen());
        if let Some(query) = accepted_query {
            self.session.set_query(query);
            self.query_intent = Some(received);
            ui.adopt_query(query, self.epoch);
        } else if leaving_launcher_scope {
            self.session.refresh_preserving_selection();
        }
        if let Some(t) = self.results.token() {
            ui.cancel_result(t);
        }
        self.results.clear();
        self.execution_effect = None;
        self.session.visible = true;
        self.show_serial = self.show_serial.wrapping_add(1);
        self.session.actions_open = false;
        self.message.clear();
        // Opening existing Settings preserves its open draft; palette show starts a fresh search.
        if !ui.is_management {
            self.editing.cancel_all();
        }
        Ok(())
    }
    pub(super) fn status(&self, ui: &Connection) -> Value {
        let (revision, display_rows) = ui.view_summary();
        json!({"utilityMode":self.utility.mode,"utilityBusy":self.utility.busy,"systemSearchBusy":self.system.busy()||self.last_view.as_ref().is_some_and(|view|view.pending),"systemActionRunning":self.system.action_running(),"systemScope":format!("{:?}",self.system.scope),"creationPreparing":self.creation_request.is_some(),"templatePreparing":self.field_request.is_some(),"connected":true,"revision":revision,"appliedRevision":ui.applied_revision(),"visible":self.session.visible,"queryEpoch":self.epoch,"selectedId":self.session.selected().map(|c|&c.id),"rows":self.session.row_count(),"displayRows":display_rows,"editorOpen":self.editing.token().is_some(),"tab":self.session.library.as_ref().map(|n|&n.tab),"filter":self.session.library.as_ref().map(|n|&n.filter)})
    }
}
pub(super) fn show_launcher_scope(window: &mut WindowRuntime, ui: &Connection, mode: &str, query: Option<&str>, received: Instant) -> Result<(), String> {
    let scope = crate::session::LauncherScope::parse(mode).ok_or("Unknown launcher mode.")?;
    window.show(query.or(Some("")), received, ui)?;
    window.session.launcher_scope = Some(scope);
    let accepted_query = window.session.query.clone();
    window.session.set_query(&accepted_query);
    window.stamp = None;
    Ok(())
}
