//! Brings the screen in line with the model.
use super::*;
use crate::native_surface::SurfaceData;

pub(super) const COMMANDS_SEARCH_PROMPT: &str = "Search commands…";

impl Controller {
    /// Shows what the model says now. Everything on screen follows from it.
    pub(super) fn reconcile(&self) {
        let state = self.ivars();
        ui::set_graphite(self.management_graphite());
        state.reconciling.set(true);
        let viewport_resized = self.reconcile_layout();
        let management = state.session.borrow().management();
        let graphite = self.management_graphite();
        if state.graphite.replace(graphite) != graphite {
            // Same appearance, other colors: AppKit does not see this change.
            state.rendered_revision.set(u64::MAX);
            if let Some(chrome) = &state.chrome { chrome.cells.clear(); }
            if let Some(content) = state.panel.contentView() { redraw_all(&content); }
        }
        let library_tab = state.session.borrow().library_info().map(|library| library.tab.clone());
        if management {
            if let Some(parent)=state.panel.contentView(){
                let size=parent.bounds().size;
                let offer = inline_offer(state).is_some();
                let has_filter = !matches!(library_tab.as_deref(), Some("snippets" | "quicklinks"));
                state.input.setFrame(crate::native_library::search_frame(size, has_filter));
                state.footer.setFrame(crate::native_library::status_frame(size, "", false));
                state.footer.setFont(Some(&ui::font(Type::Secondary)));
                state.footer.setTextColor(Some(&ui::color(ui::Role::Muted)));
                state.notice.setFrame(notice_frame(state, size.width));
                state.scroll.setFrame(crate::native_library::list_frame(size, state.session.borrow().message(), offer));
            }
        }
        if let Some(surface)=state.session.borrow().monitor(){
            if surface.shown&&state.monitor.borrow().is_none(){*state.monitor.borrow_mut()=Some(crate::native_monitor::Monitor::new(self,self.mtm(),state.session.borrow().os_connection().is_some_and(|c|c.hidden_tests)));}
            if let Some(monitor)=state.monitor.borrow().as_ref(){monitor.apply(self,surface,state.session.borrow().theme());}
        }
        let count = self.reconcile_rows(viewport_resized, management);
        self.update_footer();
        let data = state.session.borrow().surface();
        let editing = self.reconcile_editor(&data, management, count);
        self.reconcile_prompt(&data, management, &library_tab);
        let dashboard=state.session.borrow().dashboard();
        state.process_controls.apply(self,state.session.borrow().process_state());
        state.dashboard.apply(self,dashboard.clone());
        let settings=match &*state.session.borrow(){Model::Live{view,..}=>view.settings.clone(),_=>None};
        state.settings.apply(self,settings.clone().filter(|s|["general","advanced","welcome"].contains(&s.tab.as_str())));
        if !state.session.borrow().management(){let menu=match &*state.session.borrow(){Model::Live{view,..}=>view.menu_bar.clone(),_=>None};state.menu_bar.apply(self,menu,!state.panel.ivars().ordering_allowed);}
        if dashboard.is_some() || settings.is_some() {
            state.input.setHidden(true);state.heading.setHidden(true);state.scroll.setHidden(true);
            state.empty.setHidden(true);state.footer.setHidden(true);state.notice.setHidden(true);
            state.surface.form.setHidden(true);state.surface.actions.close();
            state.surface.inline_clip.setHidden(true);state.surface.actions_button.setHidden(true);
        }
        self.menu_shown(&data);
        if management { self.speak(&data, None); }
        if !management {
            self.apply_launcher(&data);
            let model = state.session.borrow();
            state.clipboard_panel.apply(self, model.clipboard(), model.epoch(), model.dismissal(), &state.scroll, !state.panel.ivars().ordering_allowed);
            if model.clipboard().is_some() {
                let prompt = ns_string!("Search clipboard…");
                crate::native_results::set_prompt(&state.input, &prompt.to_string());
                for column in state.table.tableColumns() { column.setWidth(state.scroll.frame().size.width); }
            }
        }
        state.surface.feedback(&state.notice, data.editor.as_ref(), false);
        if state.session.borrow().clipboard().is_some(){state.table.setFrameSize(NSSize::new(state.scroll.contentSize().width,state.table.frame().size.height));}
        let title_width = state.table.tableColumns().iter()
            .find(|column| column.identifier().to_string() == "title")
            .map(|column| column.width());
        // AppKit can resize the first column before reconcile. Rebuild its
        // compound cells from the final width instead of shrinking alias badges.
        if state.rendered_title_width.replace(title_width) != title_width {
            let selection = state.session.borrow().selection();
            state.table.reloadData();
            #[cfg(feature = "test-tools")]
            state.typing_full_reloads.set(state.typing_full_reloads.get() + 1);
            if let Some(index) = selection {
                state.table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(index), false,
                );
            } else {
                unsafe { state.table.deselectAll(None); }
            }
        }
        if data.actions_open {
            if let Some(parent) = state.panel.contentView() {
                let menu = &*state.surface.actions.view;
                let front = parent.subviews().lastObject().is_some_and(|last| std::ptr::eq::<NSView>(&*last, menu as &NSView));
                // Moving a view ends the typing in it.
                if !front {
                    parent.addSubview_positioned_relativeTo(menu, NSWindowOrderingMode::Above, None);
                    state.panel.makeFirstResponder(Some(&state.surface.actions.search));
                }
            }
        }
        self.reconcile_clipboard_preferences(&settings);
        self.reconcile_toolbar(&data, &dashboard, &settings, count, editing);
        state.reconciling.set(false);
        self.process_dashboard_request();
        self.reconcile_performance_input();
        self.reconcile_outside_monitors();
    }
    /// Where everything stands. True when the list got another height.
    fn reconcile_layout(&self) -> bool {
        let state = self.ivars();
        #[cfg(feature = "test-tools")]
        let layout_started = std::time::Instant::now();
        #[cfg(feature = "test-tools")]
        state.typing_full_reloads.set(0);
        let viewport_resized = self.fit_launcher();
        let removal = state.session.borrow().undo_id();
        if removal > state.undo_seen.get() {
            state.undo_seen.set(removal);
            // Text undo starts again here: what it holds later was typed after
            // the removal, and then ⌘Z is about that text first. A field that
            // is being edited has an undo manager of its own, not the window's.
            let editor = state.input.currentEditor().or_else(|| state.surface.actions.search.currentEditor());
            if let Some(text) = editor.and_then(|editor| editor.downcast::<NSTextView>().ok()) {
                text.breakUndoCoalescing();
                if let Some(manager) = text.undoManager() {
                    manager.removeAllActions();
                }
            }
        }
        let show_scroller = {
            let model = state.session.borrow();
            model.management() || model.clipboard().is_some()
        };
        if state.scroll.hasVerticalScroller() != show_scroller {
            state.scroll.setHasVerticalScroller(show_scroller);
        }
        if let Some(parent) = state.panel.contentView() {
            let size = parent.bounds().size;
            let (search_layout, management, graphite) = {
                let model = state.session.borrow();
                let data = model.surface();
                let listed = model.visible() && !model.management() && model.clipboard().is_none()
                    && data.editor.is_none() && !data.actions_open && model.script_result().is_none();
                (listed.then(|| (size, model.show_serial())), model.management(), model.theme() == Some("graphite"))
            };
            let previous = state.search_layout.replace(search_layout);
            if search_layout.is_none() || previous != search_layout {
                state.surface.layout(size.width, size.height, management);
                if let Some(content) = parent.downcast_ref::<PaletteContent>() {
                    content.setNeedsDisplay(true);
                }
                state.surface.theme(graphite);
            }
            if !management {
                self.layout_launcher();
            }
        }
        #[cfg(feature = "test-tools")]
        state.typing_layout_time.set(layout_started.elapsed());
        viewport_resized
    }
    /// The rows and the selected one. Gives back how many there are.
    fn reconcile_rows(&self, viewport_resized: bool, management: bool) -> usize {
        let state = self.ivars();
        #[cfg(feature = "test-tools")]
        let rows_started = std::time::Instant::now();
        let revision = state.session.borrow().results_revision();
        let bindings = state.session.borrow().library_binding_stamp();
        if state.rendered_revision.get() != revision || state.rendered_bindings.get() != bindings {
            state.table.reloadData();
            #[cfg(feature = "test-tools")]
            state.typing_full_reloads.set(state.typing_full_reloads.get() + 1);
            state.rendered_revision.set(revision);
            state.rendered_bindings.set(bindings);
        }
        #[cfg(feature = "test-tools")]
        state.typing_rows_time.set(rows_started.elapsed());
        let (count, selection, reveal_selection) = {
            let session = state.session.borrow();
            let selection = session.selection();
            let mut previous = state.rendered_navigation.borrow_mut();
            let scroll_serial = session.selection_scroll_serial();
            let reveal = viewport_resized || previous.as_ref().is_none_or(|(query, show, last_scroll)| {
                query != session.query()
                    || *show != session.show_serial()
                    || *last_scroll != scroll_serial
            });
            if reveal {
                *previous = Some((session.query().to_owned(), session.show_serial(), scroll_serial));
            }
            (session.row_count(), selection, reveal)
        };
        if management {
            let message = state.session.borrow().message().to_string();
            let progress = message == "Loading…" || message == ruycast_native::session::LINK_NOTICE || (message == "Running…" && state.session.borrow().execution_running());
            state.notice.setTextColor(Some(&ui::color(if progress { ui::Role::Muted } else { ui::Role::Danger })));
            state.notice.setStringValue(&NSString::from_str(&message));
            state.notice.setHidden(message.is_empty());
            // The bar of Settings is as tall as its message.
            crate::native_surface::wrap(&state.notice);
            state.empty.setHidden(count != 0);
        }
        if let Some(index) = selection {
            if state.table.selectedRow() != index as isize {
                state.table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(index),
                    false,
                );
            }
            if reveal_selection {
                // Keep a day/group heading directly above the selection in view.
                if index > 0 && state.session.borrow().row(index - 1).is_some_and(|r| r.is_group) {
                    state.table.scrollRowToVisible(index as isize - 1);
                }
                state.table.scrollRowToVisible(index as isize);
            }
        } else {
            unsafe {
                state.table.deselectAll(None);
            }
        }
        count
    }
    /// The open editor and the field that has the focus. True for one that takes
    /// the place of the list.
    fn reconcile_editor(&self, data: &SurfaceData, management: bool, count: usize) -> bool {
        let state = self.ivars();
        let was_inline = state.surface.inline_visible.get();
        let inline_row = data.editor.as_ref().filter(|e| e.inline).and_then(|e| {
            let model = state.session.borrow();
            (0..model.row_count())
                .find(|&i| model.row(i).is_some_and(|r| !r.is_group && r.id == e.id))
        });
        if let Some(parent) = state.panel.contentView() {
            state.surface.position_inline(
                data.editor.as_ref(),
                &state.table,
                &state.scroll,
                &parent,
                inline_row,
            );
        }
        let run_inline = data.editor.as_ref().filter(|e| e.run_inline);
        let entered_inline = run_inline.is_some_and(|e| state.run_inline_token.get() != e.token);
        self.reconcile_run_inline(run_inline, entered_inline);
        let editing = data.editor.is_some()
            && run_inline.is_none()
            && data.visible
            && !state.surface.inline_visible.get();
        let restore =
            (was_inline || state.surface.arguments.visible() || !state.surface.form.isHidden() || !state.surface.actions.view.isHidden())
                && data.editor.is_none()
                && !data.actions_open;
        let arguments = run_inline.is_some_and(|editor| editor.template_fields.is_some());
        if !arguments { state.argument_hint.borrow_mut().clear(); }
        state.input.setHidden(editing || arguments);
        state.heading.setHidden(true);
        state.scroll.setHidden(editing);
        state.footer.setHidden(editing || !management);
        if editing {
            state.empty.setHidden(true);
        }
        if state.session.borrow().management() {
            let shown = state.table.rowsInRect(state.table.visibleRect());
            for row in shown.location..(shown.location + shown.length).min(count) {
                let id = state.session.borrow().row(row).map(|r| r.id.to_string());
                for (column, mode) in [
                    (1, ruycast_native::actions::Mode::Alias),
                    (2, ruycast_native::actions::Mode::Hotkey),
                ] {
                    if let Some(view) =
                        state
                            .table
                            .viewAtColumn_row_makeIfNecessary(column, row as isize, true)
                    {
                        view.setHidden(data.editor.as_ref().is_some_and(|e| {
                            e.inline && Some(e.id.as_str()) == id.as_deref() && e.mode == mode
                        }));
                    }
                }
            }
        }
        state.surface.apply(data, &state.panel);
        if let Some(content) = state.panel.contentView() {
            let width = content.bounds().size.width;
            state.notice.setFrame(notice_frame(state, width));
        }
        self.lift_notice();
        let link_open=state.surface.command.link_open();
        state.surface.cancel.setEnabled(!link_open);
        state.surface.cancel.setHidden(link_open);
        if link_open {state.surface.save.setHidden(true);state.surface.bar.offer.setHidden(true);state.surface.enable_save(false);state.surface.record.stop();state.surface.record.setEnabled(false);state.surface.remove.setEnabled(false);}
        if let Some(toolbar)=state.toolbar.as_ref(){for button in &toolbar.tabs{button.setEnabled(!link_open);}}



        if state.surface.pending.get().is_none() {
            state.pending_input_menu.set(None);
        }

        let input_disabled = run_inline.is_some()
            && (state.surface.pending.get().is_some()
                || run_inline.is_some_and(|editor| editor.saving)
                || data.execution_running
                || data.actions_open);
        if state.input.isEnabled() == input_disabled {
            state.input.setEnabled(!input_disabled);
        }
        if state.run_inline_disabled.replace(input_disabled)
            && !input_disabled
            && run_inline.is_some()
            && !arguments
            && data.visible
        {
            state.panel.makeFirstResponder(Some(&state.input));
            if let Some(text) = state
                .input
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok())
            {
                if let Some(range) = state.run_inline_selection.take() {
                    let len = text.string().length();
                    let location = range.location.min(len);
                    text.setSelectedRange(objc2_foundation::NSRange::new(
                        location,
                        range.length.min(len - location),
                    ));
                }
            }
        }

        if entered_inline && !arguments && !input_disabled && data.visible {
            state.panel.makeFirstResponder(Some(&state.input));
            if let Some(text) = state
                .input
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok())
            {
                text.setSelectedRange(objc2_foundation::NSRange::new(text.string().length(), 0));
            }
        }
        state
            .heading
            .setAccessibilityLabel(Some(&state.heading.stringValue()));
        state
            .footer
            .setAccessibilityLabel(Some(&state.footer.stringValue()));
        if let Some(toolbar) = &state.toolbar {
            if let Some(parent)=state.panel.contentView(){let size=parent.bounds().size;toolbar.layout(size.width,size.height);}
            toolbar.apply(state.session.borrow().library_info(), editing);
        }
        if data.actions_open && !editing {
            if !state.surface.actions.focused() {
                state.panel.makeFirstResponder(Some(&state.surface.actions.search));
            }
        } else if restore && data.visible {
            if state.session.borrow().script_result().is_some() {
                state.result_panel.focus_query();
                state.result_panel.focus();
            } else {
                state.panel.makeFirstResponder(Some(&state.input));
                self.end_selection();
            }
        }
        editing
    }
    /// The search field as the input of a command, and back to searching.
    fn reconcile_run_inline(&self, run_inline: Option<&ruycast_native::actions::EditorView>, entered_inline: bool) {
        let state = self.ivars();
        if let Some(editor) = run_inline {
            if entered_inline && editor.resumed_input_from != Some(state.run_inline_token.get()) {
                state.input.setStringValue(&NSString::from_str(
                    editor.command["input"].as_str().unwrap_or(""),
                ));
                if let Some(text) = state
                    .input
                    .currentEditor()
                    .and_then(|e| e.downcast::<NSTextView>().ok())
                {
                    if let Some(undo) = text.undoManager() {
                        undo.removeAllActions();
                    }
                }
                state.run_inline_selection.set(None);
            }
            if entered_inline {
                state.run_inline_token.set(editor.token);
                state.pending_input_menu.set(None);
            }
            let prompt = NSString::from_str(if editor.task_date.is_some() {
                "Date, e.g. tomorrow"
            } else {editor.command["inputPrompt"].as_str().unwrap_or("Input")});
            crate::native_results::set_prompt(&state.input, &prompt.to_string());
        } else if state.run_inline_token.replace(0) != 0 {
            state.run_inline_selection.set(None);
            state.pending_input_menu.set(None);
            if let Some(text) = state
                .input
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok())
            {
                unsafe {
                    let _: () = msg_send![&*text, unmarkText];
                }
                if let Some(undo) = text.undoManager() {
                    undo.removeAllActions();
                }
            }
            state
                .input
                .setStringValue(&NSString::from_str(state.session.borrow().query()));
            crate::native_results::set_prompt(&state.input, LAUNCHER_PROMPT);
        }
    }
    /// Save errors show in the notice, which sits below the editor form and
    /// so was hidden behind it (#2028). Lift it above the form while the
    /// form shows, and back under the actions menu otherwise.
    fn lift_notice(&self) {
        let state = self.ivars();
        if let Some(parent) = unsafe { state.notice.superview() } {
            let views = parent.subviews();
            let index = |view: &NSView| {
                (0..views.count()).find(|&i| std::ptr::eq(&*views.objectAtIndex(i), view))
            };
            let notice = index(&state.notice);
            let form = index(&state.surface.form);
            let menu = index(&state.surface.actions.view);
            let place = if !state.surface.form.isHidden() {
                (notice < form).then_some((objc2_app_kit::NSWindowOrderingMode::Above, &*state.surface.form as &NSView))
            } else {
                (notice > menu).then_some((objc2_app_kit::NSWindowOrderingMode::Below, &*state.surface.actions.view as &NSView))
            };
            if let Some((mode, relative)) = place {
                parent.addSubview_positioned_relativeTo(&state.notice, mode, Some(relative));
            }
        }
    }
    /// A script result, or what the search field asks for.
    fn reconcile_prompt(&self, data: &SurfaceData, management: bool, library_tab: &Option<String>) {
        let state = self.ivars();
        let result = state.session.borrow().script_result().cloned();
        state
            .result_panel
            .apply(self, result.as_ref(), data.visible);
        if let Some(r) = result {
            state.surface.form.setHidden(true);
            state.surface.inline_clip.setHidden(true);
            state.input.setHidden(true);
            state.input.setEnabled(!r.busy);
            let prompt = NSString::from_str(&r.placeholder);
            crate::native_results::set_prompt(&state.input, &prompt.to_string());
            if r.detail_visible && !data.actions_open {
                state.result_panel.focus();
            }
        } else {
            state
                .empty
                .setStringValue(&NSString::from_str("No commands found"));
            if !data.editor.as_ref().is_some_and(|e| e.run_inline) {
                let prompt = NSString::from_str(if management {
                    match library_tab.as_deref() {
                        Some("snippets") => "Search snippets…",
                        Some("quicklinks") => "Search quicklinks…",
                        _ => COMMANDS_SEARCH_PROMPT,
                    }
                } else {
                    data.launcher_scope.map(|s| s.placeholder())
                        .or_else(|| data.system_scope.map(|s| s.placeholder()))
                        .unwrap_or(LAUNCHER_PROMPT)
                });
                if management {
                    ui::set_hint(&state.input, &prompt.to_string());
                } else {
                    crate::native_results::set_prompt(&state.input, &prompt.to_string());
                }
            }
        }
        if let Some(mode)=state.session.borrow().utility_scope(){
            if data.editor.is_none(){let prompt=NSString::from_str(match rustcast_core::builtins::history(&mode){Some(rustcast_core::builtins::History::Password)=>"Search password history…",Some(rustcast_core::builtins::History::Username)=>"Search username history…",_=>"Search text history…"});crate::native_results::set_prompt(&state.input, &prompt.to_string());}
        }
    }
    fn reconcile_clipboard_preferences(&self, settings: &Option<std::sync::Arc<ruycast_native::settings_surface::Surface>>) {
        let state = self.ivars();
        let preferences=settings.as_ref().filter(|s|s.tab=="clipboard");
        let epoch=preferences.map_or(0,|s|s.epoch);let dismissal=preferences.map_or(0,|s|s.dismissal);
        let navigation=preferences.map_or(0,|s|s.navigation_revision);
        let owner=Weak::new(self);
        state.clipboard_preferences.authority([epoch,dismissal,navigation]);
        state.clipboard_preferences.apply(preferences.map(|s|&s.configuration["clipboard"]),preferences.map_or(0,|s|s.revision),preferences.is_some_and(|s|s.busy),std::rc::Rc::new(move|revision,value|{
            let (key,value)=match value{Ok(value)=>("clipboard",value),Err(message)=>("feedback",serde_json::json!(message))};
            if let Some(owner)=owner.load(){owner.clipboard_settings_control(revision,epoch,dismissal,navigation,key,value);}
        }));
        if let Some(p)=preferences {
            let owner=Weak::new(self);let revision=p.revision;
            let status=p.clipboard.as_ref();
            state.clipboard_preferences.recording(status.map_or(0,|s|s.count),status.is_some_and(|s|s.paused),Some(std::rc::Rc::new(move||{
                if let Some(owner)=owner.load(){owner.clipboard_settings_control(revision,epoch,dismissal,navigation,"clipboard-paused",serde_json::json!(false));}
            })));
            let message=status.and_then(|s|s.error()).unwrap_or(&p.message);
            state.clipboard_preferences.layout(message);
            state.scroll.setHidden(true);state.input.setHidden(true);state.heading.setHidden(true);state.empty.setHidden(true);state.footer.setHidden(true);
        }
    }
    /// The bars around a page of the Settings window.
    fn reconcile_toolbar(&self, data: &SurfaceData, dashboard: &Option<std::sync::Arc<ruycast_native::analytics_dashboard::Surface>>, settings: &Option<std::sync::Arc<ruycast_native::settings_surface::Surface>>, count: usize, editing: bool) {
        let state = self.ivars();
        if let Some(toolbar) = &state.toolbar {
            let size = state.panel.contentView().map_or(NSSize::new(760., 480.), |view| view.bounds().size);
            let model = state.session.borrow();
            let list = dashboard.is_none() && settings.is_none() && !editing;
            let empty = list && count == 0 && model.script_result().is_none();
            toolbar.show_empty(self, model.library_info().filter(|_| empty), !model.query().trim().is_empty(), size);
            state.empty.setHidden(true);
            toolbar.columns(list.then_some(&*state.table), size);
            // The bar holds one line: a message goes before the shortcuts.
            state.footer.setHidden(!list || !state.notice.isHidden());
            if list {
                let message = state.notice.stringValue().to_string();
                toolbar.status(&message, None, size.width, inline_offer(state).filter(|conflict| conflict.text == message));
            } else {
                let (message, tone) = page_status(dashboard.as_deref(), settings.as_deref());
                let offer = settings.as_ref().and_then(|settings| settings.offer.as_ref()).map(|offer| offer.conflict.clone());
                toolbar.status(&message, Some(tone), size.width, offer.filter(|conflict| conflict.text == message));
            }
            toolbar.enable_offer(state.surface.pending.get().is_none() && !data.editor.as_ref().is_some_and(|editor| editor.saving) && !settings.as_ref().is_some_and(|settings| settings.busy));
            let tab = model.library_info().map(|info| info.tab.clone()).unwrap_or_default();
            drop(model);
            if !editing {
                let mut order = if dashboard.is_some() { state.dashboard.order() }
                    else if tab == "clipboard" { state.clipboard_preferences.controls() }
                    else if settings.is_some() { state.settings.controls() }
                    else { std::iter::once(state.input.clone().into_super().into_super()).chain(toolbar.empty_button()).collect() };
                if list && data.editor.as_ref().is_some_and(|editor| editor.inline && editor.mode == ruycast_native::actions::Mode::Hotkey) {
                    // From the hotkey of a row straight to what can be done.
                    order.push(state.surface.record.clone().into_super().into_super().into_super().into_super());
                    order.push(state.surface.remove.clone().into_super().into_super());
                }
                order.extend(toolbar.offer_button());
                toolbar.key_loop(order);
            }
            // Type to search right after choosing a list, however it was chosen.
            let entered = *state.shown_tab.borrow() != tab;
            if entered && list && data.visible && !toolbar.has_focus(&state.panel) {
                state.panel.makeFirstResponder(Some(&state.input));
            }
            if !editing { *state.shown_tab.borrow_mut() = tab; }
        }
    }
    /// Redraws the labels on the right, e.g. for an Auto Quit countdown. Rows
    /// that did not change keep their views.
    pub(crate) fn refresh_kind_column(&self) {
        let table = &self.ivars().table;
        let column = table.columnWithIdentifier(if self.ivars().chrome.is_some() { ns_string!("title") } else { ns_string!("kind") });
        let rows = table.numberOfRows();
        if column < 0 || rows <= 0 {
            return;
        }
        table.reloadDataForRowIndexes_columnIndexes(
            &NSIndexSet::indexSetWithIndexesInRange(objc2_foundation::NSRange::new(0, rows as usize)),
            &NSIndexSet::indexSetWithIndex(column as usize),
        );
    }
    pub(super) fn update_footer(&self) {
        if self.ivars().chrome.is_some() {
            return;
        }
        let session = self.ivars().session.borrow();
        let commands = session.library_info().is_some_and(|library| library.tab == "commands");
        let value = session
            .selected()
            .map(|command| {
                if commands && !command.system {
                    format!("{} ↵   Edit Alias ⌥⌘,   Edit Hotkey ⇧⌘,", command.action)
                } else {
                    format!("{} ↵", command.action)
                }
            })
            .unwrap_or_default();
        self.ivars()
            .footer
            .setStringValue(&NSString::from_str(&value));
    }
    pub(super) fn performance_field(&self) -> u64 {
        (&*self.ivars().input as *const NSTextField as usize) as u64
    }
    pub(super) fn cancel_performance_input(&self) {
        ruycast_native::performance_trace::shared().cancel_input(Some(self.performance_field()));
    }
    pub(super) fn reconcile_performance_input(&self) {
        let state = self.ivars();
        let hidden = state.input.isHidden();
        let (cancel, reconciled) = {
            let model = state.session.borrow();
            let current = match &*model {
                Model::Live { view, connection } => view.epoch == connection.latest_epoch()
                    && view.dismissal == connection.latest_dismissal(),
                _ => true,
            };
            // The retained field changes role for run input; that retires its
            // search reconciliation just as dismantling the old field does.
            (!model.visible() || hidden || model.run_inline() || state.failed.get(), current)
        };
        let trace = ruycast_native::performance_trace::shared();
        if cancel { trace.cancel_input(Some(self.performance_field())); }
        else if reconciled { trace.did_reconcile_field(self.performance_field()); }
    }
}
fn redraw_all(view: &NSView) {
    view.setNeedsDisplay(true);
    for child in view.subviews() { redraw_all(&child); }
}
/// What the bar at the bottom says on the settings pages without a list.
fn page_status(dashboard: Option<&ruycast_native::analytics_dashboard::Surface>, settings: Option<&ruycast_native::settings_surface::Surface>) -> (String, ui::Role) {
    let clipboard = settings.filter(|s| s.tab == "clipboard").and_then(|s| s.clipboard.as_ref()).and_then(|s| s.error());
    let message = dashboard
        .map(|s| s.storage_error.clone().unwrap_or_else(|| s.message.clone()))
        .or_else(|| clipboard.map(str::to_owned))
        .or_else(|| settings.map(|s| s.message.clone()))
        .unwrap_or_default();
    let tone = match message.as_str() {
        "Diagnostics exported" => ui::Role::Success,
        "Running…" | "Loading…" => ui::Role::Muted,
        _ => ui::Role::Danger,
    };
    (message, tone)
}
/// The hotkey of a row that was refused and can be taken over.
fn inline_offer(state: &State) -> Option<ruycast_native::hotkey_conflict::Conflict> {
    state.session.borrow().surface().editor.filter(|editor| editor.inline).and_then(|editor| editor.offer().cloned())
}
/// Where a message shows outside a form; a form has its own bar.
pub(super) fn notice_frame(state: &State, width: f64) -> NSRect {
    if state.panel.ivars().management && state.surface.form.isHidden() {
        crate::native_library::status_frame(NSSize::new(width, 0.), &state.notice.stringValue().to_string(), inline_offer(state).is_some())
    } else {
        rect(space::GUTTER, size::ACTION_BAR, width - 2. * space::GUTTER, Type::Secondary.line())
    }
}
pub(super) fn refresh_icon_rows(current: &Controller, changes: &crate::native_rows::Changes) {
    let state = current.ivars();
    let session = state.session.borrow();
    if !session.visible() || !(changes.websites.progressed || changes.progress) {
        return;
    }
    state.surface.command.icons_changed();
    let indices = crate::native_rows::affected_indices(&state.table, &session, changes);
    if let Some(clipboard) = session.clipboard() {
        if crate::native_rows::clipboard_changed(&clipboard.source, changes) {
            state.clipboard_panel.refresh_source(clipboard, !state.panel.ivars().ordering_allowed);
        }
    }
    drop(session);
    if indices.is_empty() {
        return;
    }
    if let Some(column) = state.table.tableColumns().iter().position(|column| column.identifier().to_string() == "title") {
        let rows = objc2_foundation::NSMutableIndexSet::new();
        for index in indices { rows.addIndex(index); }
        let columns = NSIndexSet::indexSetWithIndex(column);
        state.table.reloadDataForRowIndexes_columnIndexes(&rows, &columns);
    }
}
