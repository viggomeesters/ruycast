//! The windows of Ruycast, on the main thread. The launcher and Settings are
//! both a `Controller`: it holds the views, listens to AppKit and shows what the
//! runtime publishes. The parts are in `native_*.rs`; here are the owner itself
//! and the loop of the app.
use crate::native_model::Model;
use objc2::rc::{autoreleasepool, Retained, Weak};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{
    ns_string, NSIndexSet, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString,
};
use ruycast_native::{
    performance_trace::{OpeningLayoutPhase, OpeningRun},
    components as ui, presentation,
    session::{fixture, Session},
    theme::Type,
};
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};

const LAUNCHER_PROMPT: &str = "Search apps, tabs or commands…";
#[path = "native_launcher.rs"]
mod launcher;
#[path = "native_empty.rs"]
mod empty_list;
#[path = "native_panel.rs"]
mod panel;
#[path = "native_outside.rs"]
mod outside;
#[path = "native_build.rs"]
mod build;
#[path = "native_reconcile.rs"]
mod reconcile;
#[path = "native_view.rs"]
mod view;
#[path = "native_keys.rs"]
mod keys;
#[path = "native_editing.rs"]
mod editing;
#[path = "native_recording.rs"]
mod recording;
#[path = "native_pages.rs"]
mod pages;
#[path = "native_check.rs"]
mod check;
#[cfg(feature = "test-tools")]
#[path = "native_probe.rs"]
mod probe;
use outside::*;
use panel::*;
use reconcile::*;
use view::*;
#[cfg(feature = "test-tools")]
use check::*;
#[cfg(feature = "test-tools")]
use probe::*;
pub use check::{check, check_profile};
pub(crate) use empty_list::{show as show_empty, Shown};
pub(crate) use recording::RecordMenuContext;

#[cfg(feature="test-tools")]
type ClipboardFixture=std::rc::Rc<dyn Fn(&serde_json::Value)->Result<serde_json::Value,String>>;
pub(crate) struct State {
    outside: RefCell<Option<OutsideMonitors>>,
    outside_generation: Cell<u64>,
    outside_stopped: Cell<bool>,
    monitor:RefCell<Option<crate::native_monitor::Monitor>>,
    process_controls:crate::native_os_controls::Controls,
    failed: Cell<bool>,
    toast: RefCell<Option<crate::native_notice::Service>>,
    peer: RefCell<Option<Weak<Controller>>>,
    toolbar: Option<crate::native_library::Toolbar>,
    /// The settings page that was last on screen.
    shown_tab: RefCell<String>,
    graphite: Cell<bool>,
    clipboard_preferences:crate::native_clipboard_preferences::Preferences,
    clipboard_panel: crate::native_clipboard::Panel,
    dashboard: crate::native_dashboard::Dashboard,
    settings: crate::native_settings::Settings,
    menu_bar:crate::native_menu_bar::Service,
    handled_dashboard_request: Cell<u64>,
    /// The removal that ⌘Z brings back, as last seen.
    undo_seen: Cell<Option<u64>>,
    surface: crate::native_surface::Surface,
    result_panel: crate::native_result::ResultPanel,
    session: RefCell<Model>,
    panel: Retained<PalettePanel>,
    launcher_height: Cell<f64>,
    /// Where the parts of the launcher are now, and whether it is only a field.
    placed: Cell<Option<(ruycast_native::launcher_layout::Parts, bool)>>,
    chrome: Option<crate::native_results::Chrome>,
    source_callback_started: Cell<Option<std::time::Instant>>,
    #[cfg(feature = "test-tools")]
    typing_layout_time: Cell<std::time::Duration>,
    #[cfg(feature = "test-tools")]
    typing_rows_time: Cell<std::time::Duration>,
    #[cfg(feature = "test-tools")]
    typing_full_reloads: Cell<u8>,
    #[cfg(feature = "test-tools")]
    last_opening_geometry: Cell<Option<(bool, u64)>>,
    hidden_launcher_screen: Cell<Option<NSRect>>,
    input: Retained<NSTextField>,
    table: Retained<ResultTable>,
    heading: Retained<NSTextField>,
    empty: Retained<NSTextField>,
    footer: Retained<NSTextField>,
    #[cfg(feature = "test-tools")]
    held_record_menu: RefCell<Option<Retained<NSMenu>>>,
    notice: Retained<NSTextField>,
    #[cfg(feature = "test-tools")]
    stale_text: RefCell<Option<Retained<crate::native_editor::CommandText>>>,
    #[cfg(feature = "test-tools")]
    stale_enabled: RefCell<Option<Retained<crate::native_library::EnabledButton>>>,
    #[cfg(feature = "test-tools")]
    stale_input_menu: RefCell<Option<Retained<NSButton>>>,
    timers: RefCell<Vec<crate::main_loop::Timer>>,
    #[cfg(feature = "test-tools")]
    clipboard_fixture:RefCell<Option<ClipboardFixture>>,
    #[cfg(feature = "test-tools")]
    source_failure: Cell<bool>,
    #[cfg(feature = "test-tools")]
    stop_before_keyboard_pump: Cell<bool>,
    #[cfg(feature = "test-tools")]
    shutdown_witness: RefCell<Option<std::rc::Rc<ShutdownWitness>>>,
    probe_output: RefCell<Option<std::path::PathBuf>>,
    scroll: Retained<NSScrollView>,
    reconciling: Cell<bool>,
    restore_result_focus: Cell<bool>,
    resident_timer: RefCell<Option<crate::main_loop::Timer>>,
    held: RefCell<Option<launcher::Held>>,
    held_timer: RefCell<Option<crate::main_loop::Timer>>,
    spoken: RefCell<launcher::Spoken>,
    /// Which argument is still missing, until something is typed.
    argument_hint: RefCell<String>,
    #[cfg(feature = "test-tools")]
    announced: RefCell<Vec<String>>,
    resident_due: Cell<Option<(u64, u64)>>,
    keyboard: RefCell<Option<ruycast_native::keyboard_service::Client>>,
    run_inline_token: Cell<u64>,
    run_inline_disabled: Cell<bool>,
    run_inline_selection: Cell<Option<objc2_foundation::NSRange>>,
    pending_input_menu: Cell<Option<u64>>,
    inline_autosave_allowed: Cell<bool>,
    inline_autosave: RefCell<Option<crate::main_loop::Timer>>,
    rendered_revision: Cell<u64>,
    rendered_navigation: RefCell<Option<(String, u64, u64)>>,
    rendered_bindings: Cell<Option<(u64, u64, u64)>>,
    rendered_title_width: Cell<Option<f64>>,
    search_layout: Cell<Option<(NSSize, u64)>>,
    opening_for_input: Cell<Option<OpeningRun>>,
    #[cfg(feature = "test-tools")]
    defer_input_child: Cell<bool>,
    #[cfg(feature = "test-tools")]
    recorder_acquire_starts: Cell<u64>,
    #[cfg(feature = "test-tools")]
    key_event_handled: Cell<Option<bool>>,
    /// A key that a test repeats is not the current event of the app.
    #[cfg(feature = "test-tools")]
    key_event_repeats: Cell<bool>,
}
define_class!(
    // SAFETY: NSObject has no subclassing requirements; all AppKit ivars are
    // main-thread confined. The owner outlives the weak NSTextField delegate.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    pub(crate) struct Controller;
    unsafe impl NSObjectProtocol for Controller {}
    unsafe impl NSControlTextEditingDelegate for Controller {
        #[unsafe(method(control:textShouldBeginEditing:))]
        fn should_begin_alias(&self, control: &NSControl, _: &NSText) -> bool {
            self.guard_callback(|| {
                let state = self.ivars();
                !std::ptr::eq(control, &*state.surface.alias as &NSControl)
                    || (state.surface.pending.get().is_none()
                        && !state.session.borrow().editor_saving())
            }).unwrap_or(false)
        }

        #[unsafe(method(controlTextDidBeginEditing:))]
        fn began(&self, _: &NSNotification) {
            self.guard_callback(|| {
                for field in [&*self.ivars().input,&*self.ivars().surface.alias].into_iter().chain(self.ivars().surface.command.fields.borrow().iter().map(|f|&*f.input)){
                if let Some(editor) = field.currentEditor() {
                    if let Some(text) = editor.downcast_ref::<NSTextView>() { text.setAllowsUndo(true); }
                }}
            });
        }
        #[unsafe(method(control:textShouldEndEditing:))]
        fn should_end_inline(&self,control:&NSControl,text:&NSText)->bool{
            self.guard_callback(||{
                let state=self.ivars();let inline=state.session.borrow().surface().editor.is_some_and(|e|e.inline);
                if !state.reconciling.get() && inline && state.session.borrow().visible() && std::ptr::eq(control,&*state.surface.alias as &NSControl){
                    return !text.downcast_ref::<NSTextView>().is_some_and(|t|unsafe{msg_send![t,hasMarkedText]});
                }
                true
            }).unwrap_or(false)
        }
        #[unsafe(method(controlTextDidEndEditing:))]
        fn ended(&self,note:&NSNotification){self.guard_callback(||{
            let same=note.object().is_some_and(|o|std::ptr::eq::<objc2::runtime::AnyObject>(&*o,&*self.ivars().surface.alias as *const _ as *const _));
            if same{self.inline_focus_ended();}
        });}
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, note: &NSNotification) {
            let opening = self.ivars().opening_for_input.get().map(|run| (run, std::time::Instant::now()));
            self.guard_callback(|| {
                if self.ivars().reconciling.get(){return;}
                self.form_edited();
                if self.ivars().session.borrow().run_inline(){
                    let same = note.object().is_some_and(|o|std::ptr::eq::<objc2::runtime::AnyObject>(&*o,&*self.ivars().input as *const _ as *const _));
                    if same {
                        let field = self.ivars().input.currentEditor();
                        let text = field.as_ref().and_then(|e|e.downcast_ref::<NSTextView>());
                        if !text.is_some_and(|t|unsafe{msg_send![t,hasMarkedText]}) {
                            let value = text.map(|t|t.string()).unwrap_or_else(||self.ivars().input.stringValue());
                            self.ivars().session.borrow().preview_input(value.to_string());
                        }
                    }
                    return;
                }
                let editor=self.ivars().session.borrow().surface().editor;
                let live_search = editor.is_none()
                    && matches!(&*self.ivars().session.borrow(), Model::Live { view, connection }
                        if view.visible && !view.actions_open && view.script_result.is_none() && !connection.is_management);
                if let Some(editor)=editor{
                    if editor.run_inline { return; }
                    let query=note.object().is_some_and(|o|std::ptr::eq::<objc2::runtime::AnyObject>(&*o,&*self.ivars().input as *const _ as *const _));
                    if !editor.inline || !query{return;}
                    if editor.mode==ruycast_native::actions::Mode::Alias{self.save_editor();}else{self.cancel_editor();}
                }
                let field_editor=self.ivars().input.currentEditor();
                let text=field_editor.as_ref().and_then(|e|e.downcast_ref::<NSTextView>());
                let marked=text.is_some_and(|t|unsafe{msg_send![t,hasMarkedText]});
                let value=text.map(|t|t.string()).unwrap_or_else(||self.ivars().input.stringValue());
                let own_field = note.object().is_some_and(|o|std::ptr::eq::<objc2::runtime::AnyObject>(&*o,&*self.ivars().input as *const _ as *const _));
                if own_field { ruycast_native::performance_trace::shared().input_changed(self.performance_field()); }
                {
                    let _timing = own_field.then(||ruycast_native::performance_trace::shared().scope(ruycast_native::performance_trace::Stage::InputModel));
                    let mut model = self.ivars().session.borrow_mut();
                    let opening = opening.filter(|_| {
                        own_field && live_search
                            && (text.is_some() || (cfg!(feature = "test-tools") && !self.ivars().panel.ivars().ordering_allowed))
                            && matches!(&*model, Model::Live { view, .. } if ordinary_search_view(view))
                    });
                    model.set_query_composing(&value.to_string(), marked, opening);
                }
                // AppKit already owns the edited text. Render the next search
                // snapshot once the runtime publishes it instead of repainting
                // the old rows on the text-change callback.
                if own_field && live_search {
                    self.reconcile_performance_input();
                } else {
                    self.reconcile();
                }
            });
        }
        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn command(&self, control: &NSControl, text: &NSTextView, selector: Sel) -> bool {
            self.guard_callback(|| {
                // Query the native input client rather than guessing IME state.
                let marked: bool = unsafe { msg_send![text, hasMarkedText] };
                if self.ivars().session.borrow().script_result().is_some(){
                    if !marked && !self.ivars().session.borrow().script_result().is_some_and(|r|r.detail_visible) && self.ivars().session.borrow().query()!=self.ivars().input.stringValue().to_string(){self.ivars().session.borrow_mut().set_query(&self.ivars().input.stringValue().to_string());}
                    let handled=self.ivars().session.borrow_mut().key(&selector.name().to_string_lossy(),marked);if handled{self.reconcile();}return handled;
                }
                if std::ptr::eq(control,&*self.ivars().surface.alias as &NSControl){
                    if marked{return false;}
                    if selector==sel!(insertNewline:){self.save_editor();return true;}
                    if selector==sel!(cancelOperation:){self.cancel_editor();return true;}
                    return false;
                }
                if self.ivars().session.borrow().run_inline() {
                    if marked{return false;}
                    if self.ivars().session.borrow().input_menu_open() { let handled=self.ivars().session.borrow_mut().key(&selector.name().to_string_lossy(),false); return handled; }
                    if selector==sel!(insertNewline:){if !self.repeats(){self.inline_input_control(ruycast_native::connected::InputOperation::Run);}return true;}
                    if selector==sel!(insertLineBreak:) || selector==sel!(insertNewlineIgnoringFieldEditor:){self.inline_input_control(ruycast_native::connected::InputOperation::Expand);return true;}

                    if selector==sel!(cancelOperation:){if !self.cancel_pending_input_menu(){self.cancel_editor();}return true;}
                    if selector==sel!(moveDown:) || selector==sel!(moveUp:) || selector==sel!(insertTab:){return true;}
                    return false;
                }
                if self.ivars().session.borrow().surface().editor.is_some(){if !marked && selector==sel!(cancelOperation:){self.cancel_editor();return true;}return false;}
                if !marked && self.ivars().session.borrow().query()!=self.ivars().input.stringValue().to_string() {
                    self.ivars().session.borrow_mut().set_query(&self.ivars().input.stringValue().to_string());
                }
                let can_prepare_resident = selector == sel!(cancelOperation:)
                    && self.ivars().panel.ivars().ordering_allowed
                    && !self.ivars().panel.ivars().management
                    && self.ivars().session.borrow().visible()
                    && self.ivars().session.borrow().clipboard().is_none();
                let handled = self
                    .ivars()
                    .session
                    .borrow_mut()
                    .key(&selector.name().to_string_lossy(), marked);
                if handled {
                    self.reconcile();
                    if !self.ivars().session.borrow().visible() {
                        self.ivars().panel.orderOut(None);
                        if can_prepare_resident {
                            self.schedule_resident_launcher();
                        }
                    }
                }
                handled
            })
            .unwrap_or(false)
        }
    }
    unsafe impl NSTextFieldDelegate for Controller {}
    unsafe impl NSApplicationDelegate for Controller{
        #[unsafe(method(application:openURLs:))]
        fn open_links(&self, _: &NSApplication, urls: &objc2_foundation::NSArray<objc2_foundation::NSURL>) { self.guard_callback(|| {
            let connection = self.ivars().session.borrow().os_connection();
            // One address at a time; the runtime reads and refuses it.
            if let (Some(connection), Some(address)) = (connection, urls.firstObject().and_then(|url| url.absoluteString())) {
                connection.link(address.to_string());
            }
        }); }
        #[unsafe(method(applicationDidBecomeActive:))]
        fn app_became_active(&self,_:&NSNotification){self.guard_callback(||{self.ivars().menu_bar.refresh(self, ruycast_native::performance_trace::MenuHealthTrigger::Activation);self.reconcile();});}
        #[unsafe(method(applicationDidResignActive:))]
        fn app_resigned(&self,_:&NSNotification){self.guard_callback(||{
            self.ivars().inline_autosave_allowed.set(false);self.ivars().settings.stop_recording();self.ivars().surface.stop();
            let peer=self.ivars().peer.borrow().as_ref().and_then(Weak::load);
            if let Some(peer)=peer{peer.ivars().inline_autosave_allowed.set(false);peer.ivars().settings.stop_recording();peer.ivars().surface.stop();}
        });}
    }

    unsafe impl NSTableViewDataSource for Controller {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.guard_callback(|| self.ivars().session.borrow().row_count() as isize).unwrap_or(0)
        }
    }
    unsafe impl NSTableViewDelegate for Controller {
        #[unsafe(method(tableView:heightOfRow:))]
        fn row_height(&self,_:&NSTableView,row:isize)->f64 {self.guard_callback(||{let session=self.ivars().session.borrow();let scope=launcher::row_scope(&session);session.row(row as usize).map_or(ruycast_native::theme::size::ROW,|r|if session.management(){crate::native_rows::library_height(&r)}else{crate::native_results::height(&r,scope)})}).unwrap_or(ruycast_native::theme::size::ROW)}
        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_background(&self, _: &NSTableView, _: isize) -> Option<Retained<NSTableRowView>> {
            self.guard_callback(|| crate::native_results::ResultRow::new(self.mtm()).into_super())
        }
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn row_view(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            self.guard_callback(|| {
                let column = column?;
                let identifier = column.identifier();
                let name = identifier.to_string();
                let session = self.ivars().session.borrow();
                let command = session.row(usize::try_from(row).ok()?)?;
                let hidden = !self.ivars().panel.ivars().ordering_allowed;
                #[cfg(feature = "test-tools")]
                if name=="title" && !command.is_group {
                    crate::native_rows::record_website_work(|work| work.binds.push(row as usize));
                }
                if let Some(chrome) = &self.ivars().chrome {
                    let countdown = command.app.filter(|_| !command.system).and_then(crate::native_auto_quit::countdown);
                    return Some(chrome.cells.view(self.mtm(), &command, launcher::row_scope(&session), column.width(), hidden, countdown));
                }
                if command.is_group && name!="title"{return None;}
                if name=="title" {
                    return Some(if command.is_group {crate::native_rows::library_group(self.mtm(),command.title,column.width())}
                        else {crate::native_rows::library_title(self.mtm(),&command,column.width(),hidden)});
                }
                if name=="enabled" {
                    if let Model::Live{view,..}=&*session {
                        let target=ruycast_native::actions::Target{id:command.id.to_string(),epoch:view.epoch,catalog_revision:view.catalog_revision};
                        let button=crate::native_library::EnabledButton::new(self,target,view.dismissal,command.enabled,command.title,column.width());
                        return Some(button.into_super().into_super().into_super().into_super());
                    }
                }
                if session.management() && ["aliases","shortcut"].contains(&name.as_str()) {
                    if let Model::Live{view,..}=&*session {
                        let mode=if name=="aliases"{ruycast_native::actions::Mode::Alias}else{ruycast_native::actions::Mode::Hotkey};
                        let text=if mode==ruycast_native::actions::Mode::Alias {(!command.aliases.is_empty()).then(||command.aliases.join(", "))}else{command.hotkey.map(|k|presentation::shortcut(k).0)};
                        let target=ruycast_native::actions::Target{id:command.id.to_string(),epoch:view.epoch,catalog_revision:view.catalog_revision};
                        let button=crate::native_library::BindingButton::new(self,target,view.dismissal,mode,text.as_deref(),command.title,column.width());
                        button.setHidden(view.editor.as_ref().is_some_and(|e|e.inline && e.id==command.id && e.mode==mode));
                        return Some(button.into_super().into_super().into_super().into_super());
                    }
                }
                let text = match name.as_str() {
                    "aliases"=>command.aliases.join(", "),
                    "enabled"=>if command.enabled{"Enabled".into()}else{"Disabled".into()},
                    "shortcut" => command.hotkey.map(presentation::shortcut).map(|v|v.0).unwrap_or_default(),
                    "kind" => presentation::row_kind_label(command.id, command.kind).into(),
                    _ => command.title.to_string(),
                };
                if name == "kind" {
                    let height = ruycast_native::theme::size::ROW;
                    let view = NSView::initWithFrame(NSView::alloc(self.mtm()), rect(0., 0., column.width(), height));
                    let field = ui::text(self.mtm(), &text, Type::Secondary, ui::Role::Muted);
                    let text_height = field.intrinsicContentSize().height.ceil();
                    // A label draws its text two points in, a button in the other columns does not.
                    field.setFrame(rect(-2., (height - text_height) / 2., column.width(), text_height));
                    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                    field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
                    view.setAccessibilityElement(true);
                    view.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
                    view.setAccessibilityLabel(Some(&NSString::from_str(&text)));
                    view.addSubview(&field);
                    return Some(view);
                }
                let view = unsafe { table.makeViewWithIdentifier_owner(&identifier, None) };
                let field = if let Some(view) = view {
                    view.downcast::<NSTextField>().ok()?
                } else {
                    let field = label(self.mtm(), "", rect(0., 0., column.width(), 24.), 13.);
                    field.setIdentifier(Some(&identifier));
                    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                    if name != "title" {
                        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
                        field.setFont(Some(&NSFont::systemFontOfSize(11.)));
                    }
                    field
                };
                if name=="title"{let font=if command.is_group{NSFont::boldSystemFontOfSize(11.)}else{NSFont::systemFontOfSize(13.)};let color=if command.is_group{NSColor::secondaryLabelColor()}else{NSColor::labelColor()};field.setFont(Some(&font));field.setTextColor(Some(&color));}
                field.setStringValue(&NSString::from_str(&text));
                field.setFrame(rect(0.,9.,column.width(),22.));
                let accessible = if name=="shortcut" {
                    command.hotkey.map(presentation::shortcut).map(|v|v.1).unwrap_or_default()
                } else { text };
                field.setAccessibilityLabel(Some(&NSString::from_str(&accessible)));
                Some(field.into_super().into_super())
            }).flatten()
        }
        #[unsafe(method(tableView:shouldSelectRow:))]
        fn should_select(&self,_:&NSTableView,row:isize)->bool{self.guard_callback(||self.ivars().session.borrow().row(row as usize).is_some_and(|r|!r.is_group)).unwrap_or(false)}
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &NSNotification) {
            self.guard_callback(|| {
                if self.ivars().reconciling.get() { return; }
                let index = usize::try_from(self.ivars().table.selectedRow()).ok();
                self.ivars().session.borrow_mut().select_row(index);
                self.update_footer();
                if self.ivars().chrome.is_some() {
                    let data = self.ivars().session.borrow().surface();
                    self.apply_launcher(&data);
                }
            });
        }
    }
    impl Controller {
        #[unsafe(method(inlineScrolled:))]
        fn inline_scrolled(&self,_:&NSNotification){self.guard_callback(||{
            let state=self.ivars();if state.reconciling.get(){return;}
            let data=state.session.borrow().surface();
            if !data.editor.as_ref().is_some_and(|e|e.inline){return;}
            let row=data.editor.as_ref().and_then(|e|{let model=state.session.borrow();(0..model.row_count()).find(|&i|model.row(i).is_some_and(|r|!r.is_group && r.id==e.id))});
            if let Some(parent)=state.panel.contentView(){state.surface.position_inline(data.editor.as_ref(),&state.table,&state.scroll,&parent,row);}
        });}
        #[unsafe(method(selectLibraryTab:))]
        fn select_tab(&self,sender:&NSButton){self.guard_callback(||{if let Some(tab)=crate::native_library::TABS.get(sender.tag() as usize){self.ivars().surface.stop();self.library_navigate("tab",tab);}});}
        #[unsafe(method(launcherBack:))]
        fn launcher_back(&self, _: &NSButton) { self.guard_callback(|| self.leave_scope()); }
        #[unsafe(method(emptyAction:))]
        fn empty_pressed(&self, _: &NSButton) { self.guard_callback(|| self.empty_clicked()); }
        #[unsafe(method(runPrimary:))]
        fn primary(&self, _: &NSButton) { self.guard_callback(|| self.run_primary()); }
        #[unsafe(method(filterLibrary:))]
        fn filter_library(&self,sender:&NSPopUpButton){self.guard_callback(||{if let Some(filter)=crate::native_library::FILTERS.get(sender.indexOfSelectedItem() as usize){self.library_navigate("filter",filter);}});}
        #[unsafe(method(addLibraryCommand:))]
        fn add_command(&self,sender:&NSPopUpButton){self.guard_callback(||{let name=match sender.indexOfSelectedItem(){1=>"new-snippet",2=>"new-quicklink",3=>"new-script",_=>return};sender.selectItemAtIndex(0);if self.ivars().session.borrow().surface().editor.is_some_and(|e|e.inline){self.library_create(name);}else{self.ivars().session.borrow_mut().named(name,false,None);}});}
        #[unsafe(method(toggleActions:))]
        fn toggle_action_button(&self,_:Option<&NSObject>){self.guard_callback(||{if self.ivars().session.borrow().surface().editor.is_some_and(|e|e.run_inline){self.toggle_input_menu();}else{self.sync_query();if self.menu_open(){self.ivars().session.borrow_mut().close_menu();}else{self.open_menu();}self.reconcile();}});}
        #[unsafe(method(chooseAction:))]
        fn choose_action(&self,sender:&NSButton){self.guard_callback(||{
            if !self.ivars().surface.actions.current(sender) {return;}
            let data=self.ivars().session.borrow().surface();
            if let Some(item)=data.menu.items.get(sender.tag() as usize){self.run_menu_item(item,true);}
        });}
        #[unsafe(method(openAppChoice:))]
        fn open_app_action(&self,button:&crate::native_editor::AppButton){self.guard_callback(||{
            let token=button.ivars().token.get();
            if self.app_choice_valid(token) && self.ivars().surface.command.application.borrow().as_ref().is_some_and(|b|std::ptr::eq(&**b,button)){
                self.ivars().surface.command.open_app(token);self.app_save_state(token);
            }
        });}
        #[unsafe(method(cancelEditor:))]
        fn cancel_action(&self,_:Option<&NSObject>){self.cancel_editor();}
        #[unsafe(method(saveEditor:))]
        fn save_action(&self,_:Option<&NSObject>){self.save_editor();}
        #[unsafe(method(managementResized:))]
        fn management_resized(&self,_:&NSNotification){self.guard_callback(||{if !self.ivars().reconciling.get(){self.reconcile();}});}
        #[unsafe(method(guideUncovered:))]
        fn guide_uncovered(&self,_:&NSNotification){self.guard_callback(||self.look_at_guide());}
        #[unsafe(method(recordSetting:))]
        fn record_setting(&self,sender:&NSButton){self.guard_callback(||{self.ivars().settings.record(self,sender.tag() as usize);});}
        #[unsafe(method(recordShortcut:))]
        fn record_action(&self,_:Option<&NSObject>){self.guard_callback(||{
            let data=self.ivars().session.borrow().surface();
            if !data.visible || !data.editor.is_some_and(|e|[ruycast_native::actions::Mode::Hotkey,ruycast_native::actions::Mode::Edit].contains(&e.mode)) || (self.ivars().surface.form.isHidden() && !self.ivars().surface.inline_visible.get()) || self.ivars().surface.pending.get().is_some() || (!self.ivars().panel.isKeyWindow() && !data.allow_hidden){return;}
            if self.ivars().surface.record.active(){self.ivars().surface.record.stop();}else{self.ivars().surface.record.begin();}
        });}
        #[unsafe(method(addArgument:))]
        fn add_argument(&self,_:Option<&NSObject>){self.change_argument(None);}
        #[unsafe(method(removeArgument:))]
        fn remove_argument(&self,sender:&NSButton){self.change_argument(usize::try_from(sender.tag()).ok());}
        #[unsafe(method(activateRow:))]
        fn activate_row(&self, _: Option<&NSObject>) {
            self.guard_callback(|| {
                if self.ivars().session.borrow().script_result().is_some() && self.ivars().panel.firstResponder().and_then(|r|r.downcast_ref::<NSTextView>().map(|t|unsafe{msg_send![t,hasMarkedText]})).unwrap_or(false){return;}
                let row=usize::try_from(self.ivars().table.selectedRow()).ok();
                let inline=self.ivars().session.borrow().surface().editor.is_some_and(|e|e.inline);
                if inline {
                    let binding={let model=self.ivars().session.borrow();if let Model::Live{view,..}=&*model{row.and_then(|i|view.rows.get(i)).filter(|r|!r.is_group).map(|r|(ruycast_native::actions::Target{id:r.id.clone(),catalog_revision:view.catalog_revision,epoch:view.epoch},view.dismissal))}else{None}};
                    if let Some((target,dismissal))=binding{self.library_inline(target,dismissal,ruycast_native::actions::Mode::Edit);}
                    return;
                }
                self.ivars().session.borrow_mut().activate_row(usize::try_from(self.ivars().table.selectedRow()).ok());
                self.reconcile();
                if !self.ivars().session.borrow().visible() { self.ivars().panel.orderOut(None); }
            });
        }
    }
);
impl Controller {
    pub(crate) fn guard_callback<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        if self.ivars().failed.get()
            || self.ivars().panel.ivars().failed.get()
            || self.ivars().table.ivars().get()
        {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(value) => Some(value),
            Err(_) => {
                // No panic unwinds across an Objective-C callback. Hide the
                // isolated panel; never execute a partially selected intent.
                self.ivars().failed.set(true);
                self.ivars().panel.orderOut(None);
                None
            }
        }
    }
    pub(crate) fn hidden_fixture(&self) -> bool {
        !self.ivars().panel.ivars().ordering_allowed
    }
    fn undo_action(&self) -> impl Fn(u64) + 'static {
        let owner = Weak::new(self);
        move |removal| if let Some(owner) = owner.load() { owner.guard_callback(|| owner.ivars().session.borrow().undo(removal)); }
    }
}
/// This guard outlives every native operation and runs on all early returns,
/// before the retained delegate owner is dropped. It cannot move off-main.
struct Cleanup<'a>(&'a Controller);
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        self.0.ivars().outside_stopped.set(true);
        self.0.stop_outside_monitors();
        self.0.cancel_performance_input();
        if let Model::Live { connection, .. } = &*self.0.ivars().session.borrow() { connection.cancel_open_trace(); }
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(self.0);
        }
        self.0.ivars().inline_autosave.borrow_mut().take();
        self.0.ivars().dashboard.cleanup();
        self.0.ivars().settings.cleanup();
        self.0.ivars().menu_bar.cleanup();
        self.0.ivars().clipboard_preferences.cleanup();
        if let Some(monitor)=self.0.ivars().monitor.borrow().as_ref(){monitor.cleanup();}
        self.0.ivars().process_controls.cleanup();
        self.0.ivars().clipboard_panel.cleanup();
        self.0.ivars().result_panel.cleanup();
        self.0.ivars().surface.cleanup();
        if let Some(toolbar) = &self.0.ivars().toolbar {
            toolbar.cleanup();
        }
        *self.0.ivars().panel.ivars().owner.borrow_mut() = None;
        unsafe {
            self.0.ivars().input.setDelegate(None);
            self.0.ivars().table.setDataSource(None);
            self.0.ivars().table.setDelegate(None);
            self.0.ivars().table.setTarget(None);
            self.0.ivars().table.setAction(None);
            if let Some(chrome) = &self.0.ivars().chrome {
                for button in [&*chrome.back as &NSButton, &chrome.bar.primary] {
                    button.setTarget(None);
                    button.setAction(None);
                }
                chrome.cells.clear();
            }
        }
        self.0.ivars().panel.close();
    }
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn label(mtm: MainThreadMarker, text: &str, frame: NSRect, size: f64) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFrame(frame);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    label
}
/// Native runtime: one worker HostState/session, immutable main view
/// snapshots and a source-driven AppKit loop. Startup never opens a panel.
pub fn run(
    paths: ruycast_native::profile::ProfilePaths,
    hidden: bool,
) -> Result<serde_json::Value, String> {
    if hidden && !cfg!(feature = "test-tools") {
        return Err("Hidden native runtime requires the test-tools feature.".into());
    }
    autoreleasepool(|_| {
        use ruycast_native::connected::Connection;
        use std::sync::mpsc;
        let mtm = MainThreadMarker::new().ok_or("AppKit requires main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(if hidden {
            NSApplicationActivationPolicy::Prohibited
        } else {
            NSApplicationActivationPolicy::Accessory
        });
        let _edit_menu = crate::native_edit_menu::install(mtm);
        let (tx, rx) = mpsc::sync_channel(32);
        let clipboard = std::rc::Rc::new(crate::native_services::Clipboard::new(mtm, &paths, hidden)?);
        let _clipboard_watch = clipboard.watch();
        let (services_client, services) = ruycast_native::main_services::channel();
        services.system.fixture(hidden);
        #[cfg(feature = "test-tools")]
        if hidden && std::env::var_os("RUYCAST_NATIVE_TEST_MORE_CONTRAST").is_some() {
            ui::MORE_CONTRAST.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(feature = "test-tools")]
        services.system.require_fixture(hidden);
        let background_events = tx.clone();
        let background = std::rc::Rc::new(RefCell::new(crate::native_background::Owner::new(
            mtm,
            services_client.background.clone(),
            Some(crate::native_services::ClipboardMonitor::new(mtm, clipboard.clone(), services_client.clipboard_capture.clone(), tx.clone())),
            (!hidden).then(|| paths.clone()),
            std::sync::Arc::new(move || { let _ = background_events.try_send(ruycast_native::control::HostEvent::UiWake); }),
        )));
        let paste_client = services_client.paste();
        let mut paste = crate::native_paste::Service::new(
            mtm,
            &paths,
            false,
            hidden,
            std::sync::Arc::new(move || paste_client.notify()),
            clipboard.own_writes(),
        );
        let hide_trace = hidden.then(|| paths.root.join("native-hide.jsonl"));
        let connection = Connection::new(tx.clone(), hidden);
        let management_connection = Connection::new_management(tx.clone(), hidden);
        Connection::link_windows(&connection, &management_connection);
        #[cfg(not(feature = "test-tools"))]
        let wants_fixture = false;
        #[cfg(feature = "test-tools")]
        let wants_fixture =
            hidden && std::env::var("RUYCAST_NATIVE_TEST_KEYBOARD").as_deref() == Ok("1");
        #[cfg(feature = "test-tools")]
        if wants_fixture
            && (!ruycast_native::workspace::fixture_installed(&paths.home)
                || std::env::var_os("RUYCAST_KEYBOARD_FIXTURE_HOME")
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    != std::fs::canonicalize(&paths.home).ok())
        {
            return Err("Owned keyboard fixture home is required.".into());
        }
        let keyboard = if !hidden || wants_fixture {
            Some(crate::native_keyboard::Service::new(
                mtm,
                hidden,
                tx.clone(),
                connection.clone(),
                clipboard.own_writes(),
            )?)
        } else {
            None
        };
        if let Some(keyboard) = &keyboard {
            services_client.attach_keyboard(keyboard.client());
        }

        let management =
            Controller::new(mtm, 760., false, Model::live(management_connection.clone()));
        let _management_cleanup = Cleanup(&management);


        let width = 760.;
        #[cfg(feature = "test-tools")]
        let width = if hidden {
            std::env::var("RUYCAST_NATIVE_TEST_WIDTH")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|w| [480., 600., 760.].contains(w))
                .unwrap_or(width)
        } else {
            width
        };
        let controller = Controller::new(mtm, width, false, Model::live(connection.clone()));
        let _cleanup = Cleanup(&controller);
        #[cfg(feature="test-tools")]
        if hidden {let board=clipboard.clone();let port=services_client.clipboard_capture.clone();let events=tx.clone();*controller.ivars().clipboard_fixture.borrow_mut()=Some(std::rc::Rc::new(move|value|board.fixture(value,&port,&events)));}
        if let Some(keyboard) = &keyboard {
            *controller.ivars().keyboard.borrow_mut() = Some(keyboard.client());
            *management.ivars().keyboard.borrow_mut() = Some(keyboard.client());
        }

        *controller.ivars().peer.borrow_mut() = Some(Weak::new(&*management));
        *management.ivars().peer.borrow_mut() = Some(Weak::new(&*controller));
        app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        struct DelegateCleanup<'a>(&'a NSApplication);
        impl Drop for DelegateCleanup<'_> {
            fn drop(&mut self) {
                self.0.setDelegate(None);
            }
        }
        let _delegate_cleanup = DelegateCleanup(&app);
        controller.ivars().panel.setAppearance(None);
        management.ivars().panel.setAppearance(None);
        if hidden {
            *controller.ivars().probe_output.borrow_mut() =
                Some(paths.root.join("native-probe.png"));
            *management.ivars().probe_output.borrow_mut() =
                Some(paths.root.join("native-settings-probe.png"));
            controller
                .ivars()
                .panel
                .makeFirstResponder(Some(&controller.ivars().input));
        }
        let windows = vec![
            (controller.clone(), connection.clone()),
            (management.clone(), management_connection.clone()),
        ];
        if let Some(keyboard) = &keyboard {
            let owners = [Weak::new(&*controller), Weak::new(&*management)];
            keyboard.set_shutdown_preparation(std::rc::Rc::new(move || {
                // Controller keyboard cells hold Client handles, not the
                // native Service RefCell currently borrowed by pump/stop.
                let owners: Vec<_> = owners.iter().filter_map(Weak::load).collect();
                let owners: Vec<_> = owners.iter().map(|owner| &**owner).collect();
                revoke_and_hide(&owners);
            }));
        }
        let application = app.clone();
        let fail_connection = connection.clone();
        let fail_app = app.clone();
        let fail_windows = [controller.clone(), management.clone()];
        let keyboard_wake = keyboard.as_ref().map(|k| k.client());
        let keyboard = std::rc::Rc::new(RefCell::new(keyboard));
        let recovery_keyboard = keyboard.clone();

        let source_background = background.clone();
        #[cfg(feature = "test-tools")]
        let _alias_probe_gap_cleanup = AliasProbeGapCleanup;
        let source = crate::main_loop::Source::new(
            mtm,
            move || {
                let _callback_clock = (cfg!(feature = "test-tools")
                    || windows[0].0.ivars().opening_for_input.get().is_some()).then(|| {
                    struct CallbackClock<'a>([&'a Cell<Option<std::time::Instant>>; 2]);
                    impl Drop for CallbackClock<'_> {
                        fn drop(&mut self) {
                            for clock in self.0 { clock.set(None); }
                        }
                    }
                    let clocks = [
                        &windows[0].0.ivars().source_callback_started,
                        &windows[1].0.ivars().source_callback_started,
                    ];
                    let started = std::time::Instant::now();
                    for clock in clocks { clock.set(Some(started)); }
                    CallbackClock(clocks)
                });
                #[cfg(feature = "test-tools")]
                if windows[0].0.ivars().source_failure.replace(false) {
                    panic!("owned source callback failure");
                }
                // Normal writer quit may revoke Client before Connection::finish.
                let (keyboard_failed, keyboard_stopped) = keyboard
                    .borrow()
                    .as_ref()
                    .map_or((false, false), |k| (k.failed(), !k.running()));
                if windows[0].1.stop_requested()
                    || windows[0].1.stopped()
                    || keyboard_failed
                    || keyboard_stopped
                {
                    if keyboard_failed && !windows[0].1.stop_requested() {
                        windows[0].0.ivars().failed.set(true);
                    }
                    revoke_and_hide(&[&windows[0].0, &windows[1].0]);
                    let keyboard_retired = keyboard
                        .borrow_mut()
                        .as_mut()
                        .is_none_or(|keyboard| keyboard.stop());
                    source_background.borrow_mut().stop();
                    paste.stop();
                    for ticket in services.take_pastes() {
                        let outcome = ticket.authority.dispatch.retire();
                        ticket.finish(outcome);
                    }
                    if windows[0].1.stopped() && keyboard_retired {
                        stop_application(&application);
                    }
                    return;
                }
                #[cfg(feature = "test-tools")]
                if windows[0].0.ivars().stop_before_keyboard_pump.replace(false) {
                    keyboard.borrow().as_ref().expect("Owned keyboard").client().stop();
                }
                let mut keyboard_owner = keyboard.borrow_mut();
                if let Some(keyboard) = keyboard_owner.as_mut() {
                    keyboard.pump();
                    if keyboard.failed() {
                        windows[0].0.ivars().failed.set(true);
                        windows[0].1.request_stop();
                        return;
                    }
                }
                if keyboard_owner.as_ref().is_some_and(|keyboard| !keyboard.running()) {
                    drop(keyboard_owner);
                    revoke_and_hide(&[&windows[0].0, &windows[1].0]);
                    let retired = keyboard.borrow_mut().as_mut().is_none_or(|keyboard| keyboard.stop());
                    if windows[0].1.stopped() && retired {
                        stop_application(&application);
                    }
                    return;
                }
                source_background.borrow_mut().pump();
                if crate::native_auto_quit::take_countdown_changed(){windows[0].0.refresh_kind_column();}
                let icons_changed=crate::native_rows::poll();
                windows[0].0.ivars().menu_bar.pump(&windows[0].0);
                for (current, connected) in &windows {
                    refresh_icon_rows(current, &icons_changed);
                    let view = connected.view();
                    if view.visible
                        && !current.ivars().session.borrow().visible()
                        && !connected.open_hide_masks(view.epoch)
                    {
                        paste.remember_target();
                        services.system.remember();
                    }
                }
                services.drain_with_prefill(|| clipboard.read(), |token| {
                    let ui = token.ui.upgrade().ok_or("Window owner stopped.")?;
                    let (current, _) = windows.iter().find(|(_, connected)| std::sync::Arc::ptr_eq(connected, &ui)).ok_or("Window owner changed.")?;
                    let before = current.ivars().panel.isVisible();
                    let result = ui.acknowledge_open_hide(&token.key, || {
                        current.cancel_resident_preparation();
                        current.ivars().session.borrow_mut().set_visible(false);
                        current.ivars().panel.orderOut(None);
                        !current.ivars().panel.isVisible()
                    });
                    if result.is_ok() {
                        if let Some(path) = &hide_trace {
                            use std::io::Write;
                            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e|e.to_string())?;
                            writeln!(file,"{}",serde_json::json!({"trace":token.key.trace,"serial":token.key.serial,"epoch":token.key.epoch,"intent":token.key.intent,"dismissal":token.key.dismissal,"mainThread":MainThreadMarker::new().is_some(),"beforeVisible":before,"afterVisible":current.ivars().panel.isVisible()})).map_err(|e|e.to_string())?;
                        }
                    }
                    result
                }, ||clipboard.prefill());
                let result = paste.pump(services.take_pastes(), |token| {
                    let ui = token.ui.upgrade().ok_or("Window owner stopped.")?;
                    let (current, _) = windows
                        .iter()
                        .find(|(_, connected)| std::sync::Arc::ptr_eq(connected, &ui))
                        .ok_or("Window owner changed.")?;
                    let before=current.ivars().panel.isVisible();
                    let result=ui.acknowledge_open_hide(&token.key, || {
                        current.cancel_resident_preparation();
                        current.ivars().session.borrow_mut().set_visible(false);
                        current.ivars().panel.orderOut(None);
                        !current.ivars().panel.isVisible()
                    });
                    if result.is_ok() {
                        if let Some(path)=&hide_trace {
                            use std::io::Write;
                            let mut file=std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e|e.to_string())?;
                            writeln!(file,"{}",serde_json::json!({"kind":"snippet","trace":token.key.trace,"serial":token.key.serial,"epoch":token.key.epoch,"intent":token.key.intent,"dismissal":token.key.dismissal,"mainThread":MainThreadMarker::new().is_some(),"beforeVisible":before,"afterVisible":current.ivars().panel.isVisible()})).map_err(|e|e.to_string())?;
                        }
                    }
                    result.map(|_|())
                });
                if result.is_err() {
                    paste.stop();
                    windows[0].0.ivars().failed.set(true);
                    windows[0].1.request_stop();
                    return;
                }
                if windows[0].1.stop_requested() || windows[0].1.stopped() {
                    drop(keyboard_owner);
                    revoke_and_hide(&[&windows[0].0, &windows[1].0]);
                    let retired = keyboard
                        .borrow_mut()
                        .as_mut()
                        .is_none_or(|keyboard| keyboard.stop());
                    if windows[0].1.stopped() && retired {
                        stop_application(&application);
                    }
                    return;
                }
                for (current, connected) in &windows {
                    current
                        .ivars()
                        .timers
                        .borrow_mut()
                        .retain(|timer| timer.valid());
                    if connected.latest_dismissal() > current.ivars().session.borrow().dismissal() {
                        if current.ivars().session.borrow().visible() {
                            connected.note_local_hide();
                        }
                        current.ivars().session.borrow_mut().set_visible(false);
                        current.ivars().panel.orderOut(None);
                    }
                    let next = connected.view();
                    #[cfg(feature = "test-tools")]
                    let mut gap_applied = false;
                    if next.revision > connected.applied_revision() && apply_connected_view(current, connected, next, hidden, &application) {
                        #[cfg(feature = "test-tools")]
                        { gap_applied = true; }
                    }
                    #[cfg(feature = "test-tools")]
                    let gap = match alias_gap_pause(current, connected, hidden, gap_applied) {
                        Ok(gap) => gap,
                        Err(_) => { connected.request_stop(); return; }
                    };
                    let requests = connected.take_probes();
                    #[cfg(feature = "test-tools")]
                    if let Some(gap) = &gap {
                        if alias_gap_taken(gap, current, connected, &requests).is_err() { connected.request_stop(); return; }
                    }
                    for request in requests {
                        if !request.context.is_live() {
                            continue;
                        }
                        #[cfg(feature = "test-tools")]
                        {
                            // Only the one proved, explicitly stale Alias fixture
                            // keeps the old dispatch as the paired negative.
                            let captured_stale = gap.as_ref().is_some_and(|g| matches!(g.dispatch, AliasGapDispatch::CapturedStale));
                            let deferred_probe = if gap.is_none() {
                                deferred_input_probe(current, connected, hidden, &request.value)
                            } else {
                                DeferredInputProbe::NotApplicable
                            };
                            let (deferred_input, deferred_witness) = match deferred_probe {
                                DeferredInputProbe::NotApplicable => (false, None),
                                DeferredInputProbe::Allowed => (true, None),
                                DeferredInputProbe::Refused(witness) => (false, Some(witness)),
                            };
                            if !captured_stale && !deferred_input {
                                if let Err(error) = acknowledge_probe_view(current, connected, hidden, &application) {
                                    let mut response = serde_json::json!({"ok":false,"error":error});
                                    let diagnostic_action = matches!(request.value["action"].as_str(), Some("run-inline-read" | "run-inline-type" | "run-inline-mark"))
                                        || (request.value["action"] == "key-event" && request.value["code"] == 53 && request.value["flags"] == 0 && request.value["chars"] == "");
                                    if error == "Native view could not be adopted." && diagnostic_action {
                                        if let Some(witness) = deferred_witness {
                                            response["deferredInputRefusal"] = witness;
                                        }
                                    }
                                    let _ = request.respond(response);
                                    continue;
                                }
                            }
                            if !request.context.is_live() { continue; }
                            if let Some(gap) = &gap {
                                let witness = alias_gap_scalars(current, connected).and_then(|scalars|alias_gap_write(&gap.directory,c"alias-main-gap-dispatch.json",&serde_json::json!({"acknowledged":!captured_stale,"beforeInput":scalars})));
                                if witness.is_err() { connected.request_stop(); return; }
                            }
                        }
                        let value = current
                        .guard_callback(|| native_probe(current, connected, &request.value))
                        .unwrap_or_else(
                            || serde_json::json!({"ok":false,"error":"Native callback failed."}),
                        );
                        let _ = request.respond(value);
                    }
                    if current.ivars().failed.get()
                        || current.ivars().panel.ivars().failed.get()
                        || current.ivars().table.ivars().get()
                    {
                        connected.request_stop();
                    }
                }
                if !hidden {
                    let management_open = windows[1].0.ivars().session.borrow().visible()
                        || windows[1].1.palette_visible();
                    windows[0].0.pump_resident_launcher(&windows[0].1, management_open);
                }
                if let Some(keyboard) = keyboard_owner.as_mut() {
                    keyboard.pump();
                }
                for (current, _) in &windows {
                    current.ivars().surface.record.finish_pending();
                    for r in &current.ivars().settings.records {r.finish_pending();}
                }
            },
            move || {
                revoke_and_hide(&[&fail_windows[0], &fail_windows[1]]);
                let retired = recovery_keyboard
                    .borrow_mut()
                    .as_mut()
                    .is_none_or(|keyboard| keyboard.stop());
                if fail_connection.stopped() && retired {
                    stop_application(&fail_app);
                }
            },
        )?;
        let signal = source.signal();
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> =
            std::sync::Arc::new(move || signal.wake());
        connection.attach_wake(wake.clone());
        management_connection.attach_wake(wake.clone());
        if let Some(keyboard) = keyboard_wake {
            keyboard.attach_wake(wake.clone());
        }
        services_client.attach_wake(wake.clone());
        controller.ivars().menu_bar.start(&controller, wake.clone(), hidden, services_client.background.clone());
        crate::native_rows::start(wake.clone(),hidden);
        let _icon_cleanup=crate::native_rows::Cleanup;
        background.borrow_mut().start(wake);
        let worker_connection = connection.clone();
        let worker = std::thread::Builder::new()
            .name("ruycast-runtime".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    ruycast_native::runtime::run_with_services(
                        paths,
                        tx,
                        rx,
                        Some(worker_connection.clone()),
                        hidden,
                        Some(services_client),
                    )
                }))
                .unwrap_or_else(|_| Err("Rust runtime worker failed.".into()));
                worker_connection.finish(result);
            })
            .map_err(|e| e.to_string())?;
        if !hidden {
            controller.schedule_resident_launcher();
        }
        app.run();
        crate::native_rows::stop();
        // Never wait for a wire acknowledgement or join workers in a callback.
        // The normal exit wakes this loop only after runtime teardown finishes.
        if !connection.stopped() {
            connection.request_stop();
        }
        worker
            .join()
            .map_err(|_| "Rust runtime worker failed.".to_string())?;
        if source.failed()
            || [&*controller, &*management].iter().any(|c| {
                c.ivars().failed.get()
                    || c.ivars().panel.ivars().failed.get()
                    || c.ivars().table.ivars().get()
            })
        {
            return Err("Native run-loop callback failed.".into());
        }
        connection
            .take_outcome()
            .unwrap_or_else(|| Err("Missing runtime outcome.".into()))
    })
}
#[cfg(not(feature = "test-tools"))]
fn native_probe(
    _controller: &Controller,
    _connection: &std::sync::Arc<ruycast_native::connected::Connection>,
    _request: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({"ok":false,"error":"Native test tools are disabled."})
}
/// Revoke all data-only authority before any AppKit/native cleanup can reenter
/// or block. This also runs after a failed primary source callback.
fn revoke_and_hide(owners: &[&Controller]) {
    for owner in owners {
        let client = owner.ivars().keyboard.borrow().as_ref().cloned();
        let connection = match &*owner.ivars().session.borrow() {
            Model::Live { connection, .. } => Some(connection.clone()),
            _ => None,
        };
        if let Some(client) = client.filter(|c| c.running()) {
            client.stop();
        }
        if let Some(connection) = connection.filter(|c| !c.stop_requested()) {
            connection.request_stop();
        }
    }
    for owner in owners {
        let state = owner.ivars();
        state.menu_bar.stop();
        state.inline_autosave_allowed.set(false);
        owner.cancel_resident_preparation();
        let autosave = state.inline_autosave.borrow_mut().take();
        let timers = std::mem::take(&mut *state.timers.borrow_mut());
        drop(autosave);
        drop(timers);
        state.session.borrow_mut().set_visible(false);
        state.panel.orderOut(None); // Native override also releases recorder lease.
        state.surface.stop();
    }
}
fn stop_application(app: &NSApplication) {
    app.stop(None);
    if let Some(event)=NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,NSPoint::new(0.,0.),NSEventModifierFlags::empty(),0.,0,None,0,0,0){app.postEvent_atStart(&event,true);}
}
