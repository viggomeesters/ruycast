//! Native action and binding controls. Every callback stays on the main thread;
//! weak owners are disconnected before the controller is released.
use crate::native::{Controller, RecordMenuContext};
use objc2::rc::{Retained, Weak};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString, NSObject, NSObjectProtocol};
use ruycast_native::{
    action_menu::Item,
    actions::{EditorView, Mode},
    hotkey_conflict::{Conflict, TAKE, TAKE_KEYS},
    presentation,
    recorder::{Recorded, Recorder},
};
use ruycast_native::components::{self as ui, rect, Emphasis, Paint, PushButton, Role, Shape};
use ruycast_native::form_parts::{self as parts, FormBar};
use ruycast_native::form_rules;
use ruycast_native::theme::{radius, size, space, Type};
use std::cell::{Cell, RefCell};
use std::time::Instant;

#[derive(Clone, Default)]
pub struct SurfaceData {
    pub launcher_scope: Option<ruycast_native::session::LauncherScope>,
    pub system_scope: Option<ruycast_native::system_search::Scope>,
    pub system_busy: bool,
    pub denied: Option<ruycast_native::system_search::Denied>,
    pub file_index: ruycast_native::file_index::State,
    pub app_choices: ruycast_native::app_choice::Choices,
    pub app_choices_pending: bool,
    pub visible: bool,
    pub execution_running: bool,
    pub actions_open: bool,
    pub menu_token: u64,
    /// Every action, for the shortcuts that work without the menu.
    pub items: Vec<Item>,
    pub menu: ruycast_native::connected::Menu,
    pub title: String,
    pub editor: Option<EditorView>,
    pub separate: bool,
    pub allow_hidden: bool,
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Cell<bool>]
    pub(crate) struct SurfaceBackground;
    impl SurfaceBackground{
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            // The launcher has its own ground below the form.
            if self.identifier().is_some_and(|s|s.to_string()=="launcher-form"){return;}
            ui::color(Role::Window).setFill();NSRectFill(self.bounds());
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{true}
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent){
            if let Some(window)=self.window(){unsafe{let _:bool=msg_send![&*window,performKeyEquivalent:event];}}
        }
    }
);
define_class!(
    #[unsafe(super=NSClipView)]
    #[thread_kind=MainThreadOnly]
    pub(crate) struct InlineClip;
    impl InlineClip {
        #[unsafe(method_id(hitTest:))]
        fn hit(&self,point:NSPoint)->Option<Retained<NSView>> {
            let hit:Option<Retained<NSView>>=unsafe{msg_send![super(self),hitTest:point]};
            hit.filter(|v|v.downcast_ref::<NSControl>().is_some() || v.downcast_ref::<NSTextView>().is_some())
        }
    }
);
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    pub(crate) struct InlineDocument;
    impl InlineDocument { #[unsafe(method(isFlipped))] fn flipped(&self)->bool{true} }
);
/// A message that shows all of its lines.
pub(crate) fn wrap(notice: &NSTextField) {
    notice.setUsesSingleLineMode(false);
    notice.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    notice.setMaximumNumberOfLines(0);
}
pub(crate) struct RecordState {
    lease: RefCell<Option<ruycast_native::keyboard_service::RecorderLease>>,
    beginning: Cell<bool>,
    token: Cell<u64>,
    owner: RefCell<Option<Weak<Controller>>>,
    pub recording: Cell<bool>,
    parse: RefCell<Recorder>,
    /// Runs while the first tap of a modifier waits for a second one.
    second: RefCell<Option<crate::main_loop::Timer>>,
    pub value: RefCell<Option<String>>,
    pub separate: Cell<bool>,
    menu_generation: Cell<u64>,
    /// A hotkey that Ruycast cannot do without, so it cannot be removed.
    required: bool,
}
define_class!(
    #[unsafe(super=ruycast_native::components::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=RecordState]
    pub(crate) struct RecordButton;
    impl RecordButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{true}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){ruycast_native::components::draw_button(self,ruycast_native::components::Emphasis::Normal,"");}
        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self,_event:&NSEvent)->Option<Retained<NSMenu>>{self.context_menu()}
        #[unsafe(method(resignFirstResponder))]
        fn resign(&self)->bool{self.stop();unsafe{msg_send![super(self),resignFirstResponder]}}
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent){
            if self.preparing(){if let Some(owner)=self.owner(){owner.preparing_record_key(event);}return;}
            // Tab leaves the recorder, so that the keyboard is not held in it.
            if self.recording()&&event.keyCode()==48&&(event.modifierFlags()&(NSEventModifierFlags::Command|NSEventModifierFlags::Option|NSEventModifierFlags::Control|NSEventModifierFlags::Shift)).is_empty(){
                if !event.isARepeat(){
                    // A tap that waits for a second one counts now.
                    let waiting=self.ivars().parse.borrow_mut().waited();
                    if let (Recorded::Shortcut(_),Some(owner))=(&waiting,self.owner()){owner.guard_callback(||self.deliver(&owner,waiting));}
                    self.stop();self.leave();
                }
                return;
            }
            if self.recording(){if let Some(owner)=self.owner(){owner.guard_callback(||{let result=self.ivars().parse.borrow_mut().key(event.keyCode(),event.modifierFlags().0 as u64,event.isARepeat(),self.ivars().separate.get());self.deliver(&owner,result);});}}
            else{unsafe{let _:()=msg_send![super(self),keyDown:event];}}
        }
        #[unsafe(method(flagsChanged:))]
        fn flags(&self,event:&NSEvent){
            if self.recording(){if let Some(owner)=self.owner(){owner.guard_callback(||{let result=self.ivars().parse.borrow_mut().flags(event.keyCode(),event.modifierFlags().0 as u64,self.ivars().separate.get(),Instant::now());self.deliver(&owner,result);});}}
        }
        #[unsafe(method(performKeyEquivalent:))]
        fn equivalent(&self,event:&NSEvent)->bool{
            if self.active(){unsafe{let _:()=msg_send![self,keyDown:event];}true}else{unsafe{msg_send![super(self),performKeyEquivalent:event]}}
        }
    }
);
impl RecordButton {
    pub fn settings(main:MainThreadMarker)->Retained<Self>{
        let b=Self::alloc(main).set_ivars(RecordState{owner:RefCell::new(None),lease:RefCell::new(None),beginning:Cell::new(false),token:Cell::new(0),recording:Cell::new(false),parse:RefCell::new(Recorder::default()),second:RefCell::new(None),value:RefCell::new(None),separate:Cell::new(true),menu_generation:Cell::new(1),required:true});
        let b:Retained<Self>=unsafe{msg_send![super(b),initWithFrame:rect(0.,0.,RECORDER,size::CONTROL)]};
        b.setBordered(false);b
    }
    pub fn bind_settings(&self,owner:&Controller){self.bind_owner(owner);}
    pub fn cleanup_settings(&self){self.stop();self.clear_owner();unsafe{self.setTarget(None);self.setAction(None);}}


    /// To the next control in the form, also when macOS lets Tab skip buttons:
    /// from here Tab is the only way on.
    fn leave(&self) {
        let mut next = unsafe { self.nextKeyView() };
        for _ in 0..64 {
            let Some(view) = next else { return };
            let own: &NSView = self;
            if std::ptr::eq(&*view, own) { return; }
            if !view.isHiddenOrHasHiddenAncestor() && view.acceptsFirstResponder() {
                if let Some(window) = self.window() { window.makeFirstResponder(Some(&view)); }
                return;
            }
            next = unsafe { view.nextKeyView() };
        }
    }
    fn invalidate_menu(&self) {
        let current = self.ivars().menu_generation.get();
        self.ivars().menu_generation.set(if current == 0 { 0 } else { current.checked_add(1).unwrap_or(0) });
    }
    fn bind_owner(&self, owner: &Controller) {
        if !self.owner().is_some_and(|old| std::ptr::eq::<Controller>(&*old, owner)) {
            self.invalidate_menu();
        }
        *self.ivars().owner.borrow_mut() = Some(Weak::new(owner));
    }
    fn clear_owner(&self) {
        self.invalidate_menu();
        self.ivars().owner.borrow_mut().take();
    }
    fn menu_available(&self) -> bool {
        !self.active() && self.isEnabled() && !self.isHiddenOrHasHiddenAncestor()
            && self.window().is_some() && self.ivars().menu_generation.get() != 0
    }
    pub(crate) fn context_menu(&self) -> Option<Retained<NSMenu>> {
        let owner = self.owner()?;
        owner.guard_callback(|| {
            if !self.menu_available() { return None; }
            let expected = self.value()?;
            either_command(&expected)?;
            let context = owner.recorder_menu_context(self)?;
            let main = self.mtm();
            let target = RecordMenuTarget::alloc(main).set_ivars(RecordMenuAction {
                owner: Weak::new(&owner), record: Weak::new(self), context, expected,
                generation: self.ivars().menu_generation.get(), used: Cell::new(false),
            });
            let target: Retained<RecordMenuTarget> = unsafe { msg_send![super(target), init] };
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(main),
                    ns_string!("Use Either Command"), Some(objc2::sel!(useEitherCommand:)), ns_string!(""))
            };
            // Match the existing Edit menu: target is non-retaining, so the
            // actual item owns its action target through representedObject.
            // Menu copies retain that same one-shot owner, never a raw target.
            unsafe { item.setRepresentedObject(Some(&*target)); item.setTarget(Some(&*target)); }
            let menu = NSMenu::initWithTitle(NSMenu::alloc(main), ns_string!(""));
            menu.addItem(&item);
            Some(menu)
        }).flatten()
    }
    fn owner(&self) -> Option<Retained<Controller>> {
        self.ivars().owner.borrow().as_ref().and_then(Weak::load)
    }
    fn deliver(&self, owner: &Controller, result: Recorded) {
        match result {
            Recorded::Ignore => {}
            Recorded::Wait => self.wait_for_second(owner),
            Recorded::Cancel => {
                self.stop();
                owner.cancel_recording();
            }
            Recorded::Clear => {
                self.stop();
                owner.save_hotkey(None);
            }
            Recorded::Shortcut(key) => {
                self.stop();
                owner.save_hotkey(Some(key));
            }
        }
    }
    fn wait_for_second(&self, owner: &Controller) {
        let record = Weak::new(self);
        let timer = crate::main_loop::Timer::new_common(self.mtm(), ruycast_native::recorder::SECOND_TAP, move || {
            let Some(record) = record.load().filter(|record| record.recording()) else { return };
            let Some(owner) = record.owner() else { return };
            owner.guard_callback(|| {
                let result = record.ivars().parse.borrow_mut().waited();
                record.deliver(&owner, result);
            });
        });
        match timer {
            Ok(timer) => *self.ivars().second.borrow_mut() = Some(timer),
            // Without a timer the single tap counts at once.
            Err(_) => {
                let result = self.ivars().parse.borrow_mut().waited();
                self.deliver(owner, result);
            }
        }
    }
    /// The longest text that fits; in a row the column is narrow.
    fn listen_title(&self) {
        use ruycast_native::components::styled;
        let room = self.frame().size.width - 2. * space::S;
        let fits = |title: &&str| styled(title, Type::Body, Role::Ink).size().width.ceil() <= room;
        let title = ["Press hotkey…", "Press keys…"].into_iter().find(fits).unwrap_or("Press…");
        self.setTitle(&NSString::from_str(title));
    }
    pub fn value(&self) -> Option<String> {
        self.ivars().value.borrow().clone()
    }
    pub fn preparing(&self) -> bool {
        self.ivars().beginning.get()
    }
    pub fn active(&self) -> bool {
        self.recording() || self.preparing()
    }
    pub fn recording(&self) -> bool {
        self.ivars().recording.get()
    }
    pub fn begin(&self) {
        if self.recording() || self.ivars().beginning.get() {
            return;
        }
        let Some(owner) = self.owner() else { return };
        let Some(token) = owner.recording_owner() else {
            return;
        };
        self.invalidate_menu();
        // Acquire before makeFirstResponder: AppKit may reenter an SDK call.
        let lease = match owner.recording_lease() {
            Ok(lease) => lease,
            Err(error) => {
                owner.recording_error(token, &error);
                return;
            }
        };
        self.ivars().token.set(token);
        *self.ivars().lease.borrow_mut() = lease;
        self.ivars().beginning.set(true);
        if !self
            .window()
            .is_some_and(|w| w.makeFirstResponder(Some(self)))
        {
            self.stop();
            return;
        }
        self.setTitle(ns_string!("Preparing…"));
        self.setAccessibilityLabel(Some(ns_string!("Preparing hotkey recording")));
        self.finish_pending();
    }
    pub fn finish_pending(&self) {
        if !self.ivars().beginning.get() {
            return;
        }
        let Some(owner) = self.owner() else {
            self.stop();
            return;
        };
        let token = self.ivars().token.get();
        if owner.recording_owner() != Some(token)
            || !self.window().is_some_and(|w| {
                w.firstResponder().is_some_and(|r| {
                    std::ptr::eq(&*r as *const _ as *const (), self as *const _ as *const ())
                })
            })
        {
            self.stop();
            return;
        }
        let ready = {
            let lease = self.ivars().lease.borrow();
            lease.as_ref().map(|l| l.ready()).unwrap_or(Ok(true))
        };
        match ready {
            Ok(false) => {}
            Err(error) => {
                self.stop();
                owner.recording_error(token, &error);
            }
            Ok(true) => {
                self.ivars().beginning.set(false);
                self.ivars().recording.set(true);
                self.ivars().parse.borrow_mut().reset();
                self.listen_title();
                self.setAccessibilityLabel(Some(ns_string!("Press hotkey")));
                self.setToolTip(Some(if self.ivars().required { ns_string!("Escape to cancel") } else { ns_string!("Escape to cancel · Delete to remove the hotkey") }));
                owner.recording_changed(self);
            }
        }
    }
    pub fn stop(&self) {
        let recorded = self.recording();
        if self.active() || self.ivars().token.get() != 0 { self.invalidate_menu(); }
        self.ivars().beginning.set(false);
        self.ivars().token.set(0);
        self.ivars().recording.set(false);
        self.setToolTip(None);
        self.ivars().lease.borrow_mut().take();
        self.ivars().second.borrow_mut().take();
        self.ivars().parse.borrow_mut().reset();
        let value = self.ivars().value.borrow().clone();
        self.configure(value);
        if let Some(owner) = self.owner().filter(|_| recorded) {
            owner.recording_changed(self);
        }
    }
    pub fn configure(&self, value: Option<String>) {
        if *self.ivars().value.borrow() != value { self.invalidate_menu(); }
        *self.ivars().value.borrow_mut() = value.clone();
        if !self.recording() && !self.ivars().beginning.get() {
            let (text, label) = value
                .as_deref()
                .map(presentation::shortcut)
                .unwrap_or_else(|| ("Record Hotkey".into(), "Record Hotkey".into()));
            self.setTitle(&NSString::from_str(&text));
            self.setAccessibilityLabel(Some(&NSString::from_str(&label)));
        }
    }
}
/// Only a validated sided modifier is generalized; key/other modifiers retain
/// the existing core parser's canonical spelling and validity rules.
pub(crate) fn either_command(value: &str) -> Option<String> {
    let normalized = rustcast_core::shortcut(value).ok()?;
    let mut parts = normalized.split('+').collect::<Vec<_>>();
    let modifiers = parts.len().checked_sub(1)?;
    let side = parts[..modifiers].iter().position(|part| matches!(*part, "left-cmd" | "right-cmd"))?;
    parts[side] = "cmd";
    rustcast_core::shortcut(&parts.join("+")).ok()
}
struct RecordMenuAction {
    owner: Weak<Controller>,
    record: Weak<RecordButton>,
    context: RecordMenuContext,
    expected: String,
    generation: u64,
    used: Cell<bool>,
}
define_class!(
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=RecordMenuAction]
    struct RecordMenuTarget;
    unsafe impl NSObjectProtocol for RecordMenuTarget {}
    unsafe impl NSMenuItemValidation for RecordMenuTarget {
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self,item:&NSMenuItem)->bool { self.valid_menu_item(item) }
    }
    impl RecordMenuTarget {
        #[unsafe(method(useEitherCommand:))]
        fn invoke(&self,_sender:Option<&NSObject>) {
            let Some(owner)=self.ivars().owner.load() else{return;};
            owner.guard_callback(||{
                let Some(record)=self.bound_record(&owner) else{return;};
                if self.ivars().used.replace(true){return;}
                record.invalidate_menu();
                owner.apply_recorder_menu(&record,&self.ivars().context,&self.ivars().expected);
            });
        }
    }
);
impl RecordMenuTarget {
    fn valid_menu_item(&self, item: &NSMenuItem) -> bool {
        if item.action() != Some(objc2::sel!(useEitherCommand:)) { return false; }
        let Some(owner) = self.ivars().owner.load() else { return false; };
        owner.guard_callback(|| self.bound_record(&owner).is_some()).unwrap_or(false)
    }
    fn bound_record(&self, owner: &Controller) -> Option<Retained<RecordButton>> {
        if self.ivars().used.get() { return None; }
        let record = self.ivars().record.load()?;
        if !record.menu_available() || record.ivars().menu_generation.get() != self.ivars().generation
            || !record.owner().is_some_and(|current| std::ptr::eq::<Controller>(&*current, owner))
            || record.value().as_deref() != Some(self.ivars().expected.as_str())
            || owner.recorder_menu_context(&record).as_ref() != Some(&self.ivars().context) {
            return None;
        }
        either_command(&self.ivars().expected)?;
        Some(record)
    }
}
pub struct Surface {
    pub inline_clip: Retained<InlineClip>,
    inline_document: Retained<InlineDocument>,
    pub inline_visible: Cell<bool>,
    pub actions: crate::native_actions::Menu,
    pub form: Retained<SurfaceBackground>,
    pub actions_button: Retained<NSButton>,
    pub alias: Retained<NSTextField>,
    /// Beside the recorder, while there is a hotkey.
    pub remove: Retained<NSButton>,
    pub record: Retained<RecordButton>,
    pub save: Retained<PushButton>,
    pub cancel: Retained<PushButton>,
    pub back: Retained<NSButton>,
    pub bar: FormBar,
    /// The ground and the note of a form with one field, and of a question.
    card: Retained<Shape>,
    note: Retained<NSTextField>,
    simple: Cell<Option<Mode>>,
    /// The saved hotkey of the command in the small form.
    saved_hotkey: RefCell<Option<String>>,
    refusals: RefCell<form_rules::Refusals>,
    /// The message in the bar.
    said: RefCell<String>,
    pub heading: Retained<NSTextField>,
    pub field_label: Retained<NSTextField>,
    /// The actions button is a part of the launcher's bar.
    launcher: bool,
    pub shown_token: Cell<u64>,
    pub pending: Cell<Option<(u64, u64)>>,
    input_busy: Cell<bool>,
    saving_token: Cell<Option<u64>>,
    pub alias_initial: RefCell<String>,
    pub command: crate::native_editor::CommandFields,
    pub template: Retained<crate::native_template::Form>,
    /// The same fields when there is room for them in the search row.
    pub arguments: crate::native_arguments::Strip,
}
/// What an editor does. The name itself is in its first field.
fn edit_title(editor: &EditorView) -> String {
    match editor.command["_editScope"].as_str() {
        Some("name") => format!("Rename {}", form_rules::shown_name(&editor.title)),
        Some("autoQuit") => format!("Auto Quit for {}", form_rules::shown_name(&editor.title)),
        Some(_) => editor.title.clone(),
        None => {
            let kind = match editor.command["kind"].as_str() {
                Some("snippet") => "Snippet",
                Some("url" | "path") => "Quicklink",
                Some("script") => "Script",
                _ => "Command",
            };
            format!("{} {kind}", if editor.is_new { "New" } else { "Edit" })
        }
    }
}
/// The width of the button that records a shortcut.
const RECORDER: f64 = 200.;
/// What to know about the one field of a small form.
/// `recording` tells whether Delete removes a hotkey, while it listens.
fn simple_hint(mode: Mode, recording: Option<bool>) -> &'static str {
    match mode {
        Mode::Alias => "Other words to find it with, separated by commas.",
        Mode::Hotkey => recording.map_or(form_rules::HOTKEY_HINT, form_rules::recording_hint),
        _ => "",
    }
}
impl Surface {
    pub(crate) fn set_alias_enabled(&self, enabled: bool) {
        // Disabling NSTextField ends its shared field-editor session and loses
        // Undo. Freeze the existing editor in place until this exact save ACK.
        if let Some(editor) = self
            .alias
            .currentEditor()
            .and_then(|e| e.downcast::<NSTextView>().ok())
        {
            editor.setEditable(enabled);
        } else {
            self.alias.setEnabled(enabled);
        }
    }
    /// `bar_button` opens the actions menu in the launcher; Settings gets a
    /// button of its own.
    pub fn new(main: MainThreadMarker, view: &NSView, width: f64, bar_button: Option<Retained<NSButton>>) -> Self {
        let form: Retained<SurfaceBackground> = unsafe {
            let v = SurfaceBackground::alloc(main).set_ivars(Cell::new(false));
            msg_send![super(v),initWithFrame:rect(0.,0.,width,view.bounds().size.height)]
        };
        let launcher = bar_button.is_some();
        if launcher {
            form.setIdentifier(Some(ns_string!("launcher-form")));
        }
        let actions = crate::native_actions::Menu::new(main);
        let card = Shape::new(main, rect(0., 0., 1., 1.), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
        form.addSubview(&card);
        let back = parts::symbol_button(main, "chevron.left", "Back");
        form.addSubview(&back);
        let heading = ui::text(main, "", Type::Title, Role::Ink);
        form.addSubview(&heading);
        let field_label = parts::note(main);
        form.addSubview(&field_label);
        let note = parts::note(main);
        form.addSubview(&note);
        let alias = parts::field(main, "Aliases", "", Some("sig, signature"));
        form.addSubview(&alias);
        let record: Retained<RecordButton> = unsafe {
            let b = RecordButton::alloc(main).set_ivars(RecordState {
                owner: RefCell::new(None),
                lease: RefCell::new(None),
                beginning: Cell::new(false),
                token: Cell::new(0),
                recording: Cell::new(false),
                second: RefCell::new(None),
                parse: RefCell::new(Recorder::default()),
                value: RefCell::new(None),
                separate: Cell::new(true),
                menu_generation: Cell::new(1),
                required: false,
            });
            msg_send![super(b),initWithFrame:rect(0.,0.,RECORDER,size::CONTROL)]
        };
        record.setBordered(false);
        form.addSubview(&record);
        let remove = parts::symbol_button(main, "minus.circle", "Remove Hotkey");
        remove.setHidden(true);
        form.addSubview(&remove);
        let bar = FormBar::new(main, width);
        form.addSubview(&bar.view);
        let (save, cancel) = (bar.primary.clone(), bar.cancel.clone());
        bar.offer.label(TAKE, TAKE_KEYS);
        let body = rect(0., size::ACTION_BAR, width, view.bounds().size.height - size::SEARCH_BAR - size::ACTION_BAR);
        let template = crate::native_template::Form::new(main, &form, body);
        let arguments = crate::native_arguments::Strip::new(main);
        let command = crate::native_editor::CommandFields::new(main, &form, width);
        command.scroll.setHidden(true);
        let actions_button = bar_button.unwrap_or_else(|| {
            let button = ui::PushButton::new(main, "Actions", "⌘K", ui::Emphasis::Quiet);
            button.setFrameSize(NSSize::new(button.fitting_width(), size::CONTROL));
            view.addSubview(&button);
            button.into_super().into_super()
        });
        view.addSubview(&actions.view);
        view.addSubview(&arguments.view);
        view.addSubview(&form);
        form.setHidden(true);
        let inline_clip: Retained<InlineClip> = unsafe {
            let v = InlineClip::alloc(main).set_ivars(());
            msg_send![super(v),initWithFrame:rect(0.,0.,1.,1.)]
        };
        inline_clip.setDrawsBackground(false);
        let inline_document: Retained<InlineDocument> = unsafe {
            let v = InlineDocument::alloc(main).set_ivars(());
            msg_send![super(v),initWithFrame:rect(0.,0.,1.,1.)]
        };
        inline_clip.setDocumentView(Some(&inline_document));
        inline_clip.setHidden(true);
        inline_clip.setIdentifier(Some(ns_string!("inline-editor")));
        view.addSubview(&inline_clip);
        Self {
            inline_clip,
            inline_document,
            inline_visible: Cell::new(false),
            actions,
            launcher,
            form,
            actions_button,
            alias,
            record,
            remove,
            save,
            cancel,
            back,
            bar,
            card,
            note,
            simple: Cell::new(None),
            saved_hotkey: RefCell::default(),
            refusals: RefCell::default(),
            said: RefCell::default(),
            heading,
            field_label,
            shown_token: Cell::new(0),
            pending: Cell::new(None),
            input_busy: Cell::new(false),
            saving_token: Cell::new(None),
            alias_initial: RefCell::new(String::new()),
            command,
            template,
            arguments,
        }
    }
    pub fn theme(&self,graphite:bool){self.form.ivars().set(graphite);self.form.setNeedsDisplay(true);}
    pub fn layout(&self, width: f64, height: f64, management:bool) {
        let form_height = (height - if management { size::TAB_BAR } else { 0. }).max(1.);
        self.form.setFrame(rect(0., 0., width, form_height));
        self.place_form();
        if !self.launcher {
            // As in the launcher: its text ends at the gutter.
            let own = self.actions_button.frame().size.width;
            self.actions_button.setFrameOrigin(NSPoint::new(width - space::GUTTER + space::M - own, (size::ACTION_BAR - size::CONTROL) / 2.));
        }
    }
    /// The title on top, the bar at the bottom and the form between them.
    fn place_form(&self) {
        let NSSize { width, height } = self.form.bounds().size;
        let line = height - size::SEARCH_BAR;
        let middle = |view: &NSView| line + ((size::SEARCH_BAR - view.frame().size.height) / 2.).round();
        // The arrow itself, not its button, is on the left edge.
        let inset = (size::CONTROL - size::GLYPH) / 2.;
        self.back.setFrame(rect(space::GUTTER - inset, middle(&self.back), size::CONTROL, size::CONTROL));
        let x = space::GUTTER + size::CONTROL - inset + space::XS;
        self.heading.setFrame(rect(x, line + ((size::SEARCH_BAR - Type::Title.line()) / 2.).round(), (width - x - space::GUTTER).max(1.), Type::Title.line()));
        let bar = self.bar.view.frame().size.height;
        self.bar.layout(width, bar);
        let body = rect(0., bar, width, (line - bar).max(1.));
        self.command.layout(body);
        self.template.layout(body);
        self.place_simple(body);
    }
    /// The place of the one field of a small form.
    fn simple_field(&self) -> NSRect {
        let NSSize { width, height } = self.form.bounds().size;
        let grid = form_rules::grid(width - 2. * space::GUTTER, 0., space::L);
        rect(space::GUTTER + grid.field_x, height - size::SEARCH_BAR - space::XS - space::M - size::CONTROL, grid.field, size::CONTROL)
    }
    /// A form with one field, or a question before something is lost.
    fn place_simple(&self, body: NSRect) {
        let mode = self.simple.get().filter(|_| !self.inline_visible.get());
        self.card.setHidden(mode.is_none());
        self.note.setHidden(mode.is_none() || self.note.stringValue().is_empty());
        let Some(mode) = mode else { return };
        let column = (body.size.width - 2. * space::GUTTER).clamp(1., size::PAGE_WIDTH);
        let grid = form_rules::grid(column, 0., space::L);
        let left = space::GUTTER + space::L;
        let top = body.origin.y + body.size.height - space::XS;
        if matches!(mode, Mode::Remove | Mode::ForceQuit) {
            let width = column - 2. * space::L + 2. * form_rules::INK;
            let note = parts::note_height(&self.note, width);
            // A name of any length wraps; only an absurd one ends at the bar.
            let room = (body.size.height - note - 2. * space::L - space::XS - space::S).max(Type::Body.line());
            let name = parts::note_height(&self.field_label, width).min(room);
            let height = name + space::XS + note + 2. * space::L;
            self.card.setFrame(rect(space::GUTTER, top - height, column, height));
            self.field_label.setFrame(rect(left - form_rules::INK, top - space::L - name, width, name));
            self.note.setFrame(rect(left - form_rules::INK, top - height + space::L, width, note));
            return;
        }
        let note = if self.note.isHidden() { 0. } else { parts::note_height(&self.note, grid.field) + space::XS };
        let line = top - space::M - size::CONTROL;
        self.card.setFrame(rect(space::GUTTER, line - note - space::M, column, size::CONTROL + note + 2. * space::M));
        // This view counts up from the bottom, so the extra point goes below.
        parts::place_label(&self.field_label, left, line, grid.label);
        let field = self.simple_field();
        let x = field.origin.x;
        // Beside a removed row they stay in the clip of the list.
        if unsafe { self.alias.superview() }.is_some_and(|parent| std::ptr::eq::<NSView>(&*parent, &**self.form)) {
            self.alias.setFrame(field);
            self.record.setFrame(rect(x, line, RECORDER, size::CONTROL));
            self.remove.setFrameOrigin(NSPoint::new(x + RECORDER + space::XS, line));
        }
        self.note.setFrame(rect(x - form_rules::INK, line - note, grid.field + form_rules::INK, (note - space::XS).max(0.)));
    }
    /// The value of the one field of a small form.
    fn simple_value(&self, mode: Mode) -> String {
        if mode == Mode::Alias { self.alias.stringValue().to_string() } else { self.record.value().unwrap_or_default() }
    }
    /// The hint of a small form, or what is wrong with its field.
    fn simple_note(&self, mode: Mode) {
        let refusals = self.refusals.borrow();
        let recording = self.record.active().then(|| self.saved_hotkey.borrow().is_some());
        let (text, role) = refusals.marked().map_or((simple_hint(mode, recording), Role::Muted), |problem| (problem.text.as_str(), Role::Danger));
        parts::write_note(&self.note, text, role);
        let help = NSString::from_str(text);
        if mode == Mode::Alias { self.alias.setAccessibilityHelp(Some(&help)) } else { self.record.setAccessibilityHelp(Some(&help)) }
    }
    /// The recorder started or stopped listening.
    pub fn recording_changed(&self) {
        self.command.recording_changed();
        if self.simple.get() == Some(Mode::Hotkey) && !self.inline_visible.get() {
            self.simple_note(Mode::Hotkey);
            self.place_form();
        }
    }
    /// Shows a message in the bar of the open form. What is about one field is
    /// said at that field, and the bar only points there. `checked` is true
    /// right after this window refused to save by itself.
    pub fn feedback(&self, notice: &NSTextField, editor: Option<&EditorView>, checked: bool) {
        let Some(editor) = editor.filter(|editor| !self.form.isHidden() && !editor.inline && !editor.run_inline) else { return };
        let error = if notice.isHidden() { String::new() } else { notice.stringValue().to_string() };
        // Until the answer to this attempt is there, the last one is old.
        let waiting = !checked && (editor.saving || self.pending.get().is_some());
        let answer = (!checked).then_some((editor.token, editor.attempt));
        let shown = match editor.mode {
            Mode::Remove | Mode::ForceQuit => error,
            Mode::Input if editor.template_fields.is_none() => error,
            _ if waiting => if ["Running…", "Loading…"].contains(&error.as_str()) { error } else { String::new() },
            Mode::Input => self.template.refuse(&error, editor.attempt),
            Mode::Edit => self.command.refuse(&error, answer),
            Mode::Alias | Mode::Hotkey => {
                let new = match answer {
                    Some((token, attempt)) => self.refusals.borrow_mut().answer(token, attempt, &error, "", |_| self.simple_value(editor.mode)),
                    None => self.refusals.borrow_mut().own(&error, "", |_| self.simple_value(editor.mode)),
                };
                self.simple_note(editor.mode);
                if new {
                    parts::announce(&self.form, &self.note.stringValue().to_string());
                }
                self.refusals.borrow().summary(&error)
            }
        };
        // The field says it all, and has the keyboard.
        let shown = if shown == form_rules::MARKED && self.bar.is_full(self.form.bounds().size.width) { String::new() } else { shown };
        let mut tone = Role::Danger;
        if ["Running…", "Loading…"].contains(&shown.as_str()) {
            tone = Role::Muted;
        }
        // A message that is not told at a field is news of its own.
        if tone == Role::Danger && !shown.is_empty() && *self.said.borrow() != shown && ![form_rules::MARKED, form_rules::EMPTY].contains(&shown.as_str()) {
            parts::announce(&self.form, &shown);
        }
        *self.said.borrow_mut() = shown.clone();
        notice.setStringValue(&NSString::from_str(&shown));
        notice.setAccessibilityLabel(Some(&NSString::from_str(&shown)));
        notice.setHidden(shown.is_empty());
        notice.setFont(Some(&ui::font(Type::Secondary)));
        notice.setTextColor(Some(&ui::color(tone)));
        wrap(notice);
        let width = self.form.bounds().size.width;
        self.bar.view.setFrameSize(NSSize::new(width, self.bar.height(&shown, width)));
        self.place_form();
        notice.setFrame(self.bar.message_frame(notice, width));
    }
    /// What stands below the field of a small form.
    pub fn note_text(&self) -> Option<String> {
        (!self.note.isHidden()).then(|| self.note.stringValue().to_string())
    }
    /// The conflict that can be solved now by taking its hotkey over.
    pub fn offered(&self, editor: &EditorView) -> Option<Conflict> {
        // A full form keeps the refused save while another hotkey is chosen.
        editor.offer().filter(|conflict| editor.mode == Mode::Hotkey || self.record.value().as_ref() == Some(&conflict.key)).cloned()
    }
    /// Only a hotkey that is there can be removed. The small form and a row save
    /// at once, so there it is not beside another hotkey, that was refused.
    pub fn show_remove(&self, editor: &EditorView) {
        let value = self.record.value();
        let nothing = value.is_none() || editor.mode == Mode::Hotkey && value != editor.saved_hotkey;
        self.remove.setHidden(self.record.isHidden() || nothing);
        self.remove.setEnabled(self.record.isEnabled());
        if self.inline_visible.get() {
            self.place_inline_record();
        }
    }
    /// The recorder in a row. Its column has no room beside it, so the button
    /// ends the cell, and without the button the recorder has all of it.
    fn place_inline_record(&self) {
        let NSRect { origin, size: cell } = self.alias.frame();
        let own = if self.remove.isHidden() { 0. } else { size::CONTROL };
        self.record.setFrame(rect(origin.x, origin.y, cell.width - own, cell.height));
        self.remove.setFrameOrigin(NSPoint::new(origin.x + cell.width - size::CONTROL, origin.y));
        if self.record.recording() {
            self.record.listen_title();
        }
    }
    /// Save, and what takes a hotkey over: both are off while the form waits.
    pub fn enable_save(&self, enabled: bool) {
        self.save.setEnabled(enabled);
        self.bar.offer.setEnabled(enabled);
    }
    /// The button that takes a hotkey over, while there is one to take.
    fn show_offer(&self, editor: &EditorView) {
        let offer = [Mode::Hotkey, Mode::Edit].contains(&editor.mode).then(|| self.offered(editor)).flatten();
        self.bar.offer.setHidden(offer.is_none());
        // Without Save it is the button of the form.
        self.bar.offer.emphasize(if editor.mode == Mode::Hotkey { Emphasis::Primary } else { Emphasis::Normal });
        self.bar.offer.setAccessibilityHelp(offer.and_then(|conflict| conflict.offer).as_deref().map(NSString::from_str).as_deref());
        self.place_form();
    }
    /// After typing in the form: what was wrong may be repaired.
    pub fn edited(&self, notice: &NSTextField, editor: Option<&EditorView>) {
        self.command.edited();
        if let Some(editor) = editor {
            self.show_offer(editor);
            self.show_remove(editor);
        }
        let shown = notice.stringValue().to_string();
        let repaired = editor.is_some_and(|editor| match editor.mode {
            Mode::Alias | Mode::Hotkey if !editor.inline => {
                let repaired = self.refusals.borrow_mut().edited(|_| self.simple_value(editor.mode));
                if repaired {
                    self.simple_note(editor.mode);
                    self.place_form();
                }
                repaired
            }
            Mode::Edit => shown == form_rules::MARKED && !self.command.marked(),
            Mode::Input => shown == form_rules::EMPTY && !self.template.marked_fields(),
            _ => false,
        });
        if repaired {
            notice.setStringValue(ns_string!(""));
            notice.setHidden(true);
        }
    }
    /// Moves the focus by name or with Tab, and tells where it is and what
    /// VoiceOver says there.
    #[cfg(feature = "test-tools")]
    pub fn focus_probe(&self, panel: &NSWindow, request: &serde_json::Value) -> Result<serde_json::Value, String> {
        fn find(view: &NSView, name: &str) -> Option<Retained<NSView>> {
            view.subviews().iter().find_map(|child| {
                let own = child.accessibilityLabel().is_some_and(|label| label.to_string() == name) && child.acceptsFirstResponder() && !child.isHiddenOrHasHiddenAncestor();
                if own { Some(child) } else { find(&child, name) }
            })
        }
        if let Some(name) = request["name"].as_str() {
            let view = find(&self.form, name).ok_or_else(|| format!("No control {name} in the form"))?;
            panel.makeFirstResponder(Some(&view));
        }
        if request["nowhere"] == true {
            panel.makeFirstResponder(None);
        }
        if let Some(back) = request["back"].as_bool() {
            let text = panel.firstResponder().and_then(|first| first.downcast::<NSTextView>().ok());
            let selector = if back { objc2::sel!(insertBacktab:) } else { objc2::sel!(insertTab:) };
            match text {
                Some(text) => unsafe { let _: () = msg_send![&*text, doCommandBySelector: selector]; },
                None if back => panel.selectPreviousKeyView(None),
                None => panel.selectNextKeyView(None),
            }
        }
        let first = panel.firstResponder().ok_or("No focus")?;
        // A one-line field is edited by the shared text view of the window.
        let field = first.downcast_ref::<NSTextView>().filter(|text| text.isFieldEditor()).and_then(|text| {
            let owner: Option<Retained<objc2::runtime::AnyObject>> = unsafe { msg_send![text, delegate] };
            owner?.downcast::<NSTextField>().ok()
        });
        let view: Option<Retained<NSView>> = field.map(|field| field.into_super().into_super()).or_else(|| first.downcast::<NSView>().ok());
        let text = |value: Option<Retained<NSString>>| value.map(|value| value.to_string());
        Ok(serde_json::json!({
            "focused": view.as_ref().and_then(|view| text(view.accessibilityLabel())),
            "help": view.as_ref().and_then(|view| text(view.accessibilityHelp())),
            "announced": parts::ANNOUNCED.with(|last| last.borrow().clone()),
        }))
    }
    /// Whether Cancel or the way back has the keyboard.
    pub fn leaves(&self, panel: &NSWindow) -> bool {
        panel.firstResponder().is_some_and(|first| {
            let first = Retained::as_ptr(&first).cast::<NSView>();
            [&***self.cancel as &NSView, &**self.back as &NSView].into_iter().any(|button| std::ptr::eq(first, button))
        })
    }
    pub fn change_argument(&self, main: MainThreadMarker, remove: Option<usize>) -> Result<(), String> {
        self.command.change_argument(main, remove, &self.record, &self.remove)?;
        self.key_loop(Mode::Edit);
        Ok(())
    }
    /// From the first field to the last button, and back to the first field.
    fn key_loop(&self, mode: Mode) {
        let view = |view: &NSView| view.retain();
        let mut order = match mode {
            Mode::Alias => vec![view(&self.alias)],
            Mode::Hotkey => vec![view(&self.record), view(&self.remove)],
            Mode::Edit | Mode::Input => self.command.controls(),
            Mode::Remove | Mode::ForceQuit => vec![],
        };
        let buttons = [view(&self.bar.offer), view(&self.cancel), view(&self.save), view(&self.back)];
        order.extend(buttons);
        ruycast_native::form_parts::key_loop(&order);
    }
    pub fn position_inline(
        &self,
        editor: Option<&EditorView>,
        table: &NSTableView,
        scroll: &NSScrollView,
        parent: &NSView,
        row: Option<usize>,
    ) {
        let inline_editor = editor.is_some_and(|e| e.inline);
        let inline = inline_editor && row.is_some();
        let changed = self.inline_visible.replace(inline) != inline;
        if changed {
            self.place_form();
        }
        self.inline_clip.setHidden(!inline_editor);
        if inline_editor {
            let frame = if let Some(row) = row {
                let clip = scroll.contentView();
                self.inline_clip
                    .setFrame(clip.convertRect_toView(clip.bounds(), Some(parent)));
                self.inline_document.setFrame(rect(
                    0.,
                    0.,
                    table.frame().size.width,
                    table.frame().size.height,
                ));
                self.inline_clip.scrollToPoint(clip.bounds().origin);
                let column = table.rectOfColumn(if editor.expect("inline").mode == Mode::Alias {
                    1
                } else {
                    2
                });
                let row = table.rectOfRow(row as isize);
                rect(
                    column.origin.x + space::XS / 2.,
                    row.origin.y + (row.size.height - size::CONTROL) / 2.,
                    column.size.width - space::XS,
                    size::CONTROL,
                )
            } else {
                // Recover the same input in the ordinary form area without
                // detaching its native field editor or marked text.
                let frame = self.form.convertRect_toView(
                    self.simple_field(),
                    Some(parent),
                );
                self.inline_clip.setFrame(frame);
                self.inline_document
                    .setFrame(rect(0., 0., frame.size.width, frame.size.height));
                self.inline_clip.scrollToPoint(NSPoint::new(0., 0.));
                rect(0., 0., frame.size.width, frame.size.height)
            };
            if unsafe { self.alias.superview() }
                .is_none_or(|v| !std::ptr::eq::<NSView>(&*v, &**self.inline_document))
            {
                self.inline_document.addSubview(&self.alias);
                self.inline_document.addSubview(&self.record);
                self.inline_document.addSubview(&self.remove);
            }
            self.alias.setFrame(frame);
            self.place_inline_record();
        } else {
            // CommandFields owns both the recorder's parent and its document
            // position. Generic bindings forms use the form coordinates below.
            if editor.is_some_and(|e| e.mode == Mode::Edit) {
                return;
            }
            if unsafe { self.alias.superview() }
                .is_none_or(|v| !std::ptr::eq::<NSView>(&*v, &**self.form))
            {
                self.form.addSubview(&self.alias);
                self.form.addSubview(&self.record);
                self.form.addSubview(&self.remove);
            }
            if editor.is_some() {
                self.place_form();
            }
        }
    }
    pub fn bind(&self, owner: &Controller) {
        self.command.bind(owner);
        self.template.bind(owner);
        self.arguments.bind(owner);
        self.record.bind_owner(owner);
        self.actions.bind(owner);
        for (b, selector) in [
            (&*self.actions_button, objc2::sel!(toggleActions:)),
            (&**self.cancel as &NSButton, objc2::sel!(cancelEditor:)),
            (&*self.back, objc2::sel!(cancelEditor:)),
            (&**self.save as &NSButton, objc2::sel!(saveEditor:)),
            (&**self.bar.offer as &NSButton, objc2::sel!(takeHotkey:)),
            (&*self.record, objc2::sel!(recordShortcut:)),
            (&*self.remove, objc2::sel!(removeHotkey:)),
        ] {
            unsafe {
                b.setTarget(Some(owner));
                b.setAction(Some(selector));
            }
        }
    }
    pub fn cleanup(&self) {
        self.actions.cleanup();
        self.command.cleanup();
        self.template.cleanup();
        self.arguments.cleanup();
        self.stop();
        self.record.clear_owner();
        for b in [&*self.actions_button, &**self.cancel as &NSButton, &*self.back, &**self.save as &NSButton, &**self.bar.offer as &NSButton, &*self.record, &*self.remove] {
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
        }
        unsafe {
            self.alias.setDelegate(None);
        }
    }
    pub fn stop(&self) {
        self.record.stop();
    }
    pub fn apply(&self, data: &SurfaceData, panel: &NSWindow) {
        let run_inline = data.editor.as_ref().is_some_and(|e| e.run_inline);
        if data
            .editor
            .as_ref()
            .is_none_or(|e| e.template_fields.is_none() || e.run_inline)
        {
            if self
                .template
                .preserves(data.editor.as_ref().and_then(|e| e.suspended_input_token))
            {
                self.template.hide();
            } else {
                self.template.retire();
            }
        }
        // Kept while an editor for the same command is open.
        let arguments = data.editor.as_ref().filter(|editor| data.visible && editor.run_inline && editor.template_fields.is_some());
        if arguments.is_none() {
            let expands = data.editor.as_ref().map(|editor| editor.token);
            let waits = data.editor.as_ref().and_then(|editor| editor.suspended_input_token);
            if self.arguments.keeps(waits) || self.arguments.keeps(expands) {
                self.arguments.hide();
            } else {
                self.arguments.retire();
            }
        }
        if !self.launcher {
            self.actions_button.setHidden(data.editor.is_some() && !run_inline);
        }
        self.actions_button
            .setEnabled(!run_inline || (!data.execution_running && self.pending.get().is_none()));
        let menu_open = data.actions_open && data.visible && (data.editor.is_none() || run_inline);
        if let Some(owner) = self.record.owner().filter(|_| menu_open) {
            let height = panel.contentView().map_or(0., |view| view.bounds().size.height);
            let (bottom, room) = if self.launcher {
                (size::ACTION_BAR + space::S, ruycast_native::launcher_layout::menu_room(height))
            } else {
                (52., height - 52. - space::S)
            };
            self.actions.apply(&owner, data, bottom, room);
        } else {
            self.actions.close();
        }
        if let Some(editor) = data.editor.as_ref().filter(|_| data.visible) {
            self.form.setHidden(self.inline_visible.get());
            let acknowledged = self
                .pending
                .get()
                .is_some_and(|(token, attempt)| token == editor.token && editor.attempt >= attempt);
            if acknowledged
                || self
                    .pending
                    .get()
                    .is_some_and(|(token, _)| token != editor.token)
            {
                self.pending.set(None);
            }
            let pending = self.pending.get().is_some() || editor.saving;
            let save_finished = self
                .saving_token
                .replace(editor.saving.then_some(editor.token))
                == Some(editor.token)
                && !editor.saving;
            if let Some(fields) = &editor.template_fields {
                let enabled = !(pending || data.execution_running);
                if editor.run_inline {
                    self.arguments.show(editor.token, editor.resumed_input_from, fields, enabled && !data.actions_open);
                } else {
                    let typed = self.arguments.values_for(editor.token);
                    self.template.show(editor.token, fields.clone(), typed, enabled);
                }
            }
            if editor.run_inline {
                self.actions_button
                    .setEnabled(!data.execution_running && !pending);
                self.form.setHidden(true);
                self.command.scroll.setHidden(true);
                self.record.stop();
                return;
            }

            let input_finished = self
                .input_busy
                .replace(editor.mode == Mode::Input && data.execution_running)
                && !data.execution_running;
            self.command
                .set_enabled(!(pending || editor.mode == Mode::Input && data.execution_running));
            self.command.scroll.setHidden(
                editor.template_fields.is_some()
                    || ![Mode::Edit, Mode::Input].contains(&editor.mode),
            );
            let simple = Some(editor.mode).filter(|mode| ![Mode::Edit, Mode::Input].contains(mode));
            self.field_label.setHidden(simple.is_none() || self.inline_visible.get());
            self.set_alias_enabled(!pending);
            self.record.setEnabled(!pending);
            self.enable_save(
                !(pending
                    || editor.mode == Mode::Input && (data.execution_running || editor.task_date.as_ref().is_some_and(|d|!d.is_valid()))
                    || self.template.choice_open()
                    || self.command.app_list.is_open()),
            );
            let title = match editor.mode {
                Mode::Remove => "Remove this command?".into(),
                Mode::ForceQuit => "Force quit this process?".into(),
                Mode::Hotkey => format!("Hotkey for {}", form_rules::shown_name(&editor.title)),
                Mode::Alias => format!("Aliases for {}", form_rules::shown_name(&editor.title)),
                Mode::Edit => edit_title(editor),
                Mode::Input => form_rules::shown_name(&editor.title),
            };
            self.heading.setStringValue(&NSString::from_str(&title));
            self.heading.setAccessibilityLabel(Some(&NSString::from_str(&title)));
            self.heading.setToolTip(Some(&NSString::from_str(&title)));
            let asks = matches!(editor.mode, Mode::Remove | Mode::ForceQuit);
            let field = match editor.mode {
                Mode::Alias => "Aliases".to_owned(),
                Mode::Hotkey => "Hotkey".to_owned(),
                Mode::Remove | Mode::ForceQuit => form_rules::question(editor).0,
                Mode::Edit | Mode::Input => String::new(),
            };
            parts::write_note(&self.field_label, &field, if asks { Role::Ink } else { Role::Muted });
            self.field_label.setFont(Some(&ui::font(if asks { Type::BodyStrong } else { Type::Body })));
            if asks {
                parts::write_note(&self.note, form_rules::question(editor).1, Role::Muted);
                self.note.setHidden(false);
            }
            self.alias
                .setAccessibilityLabel(Some(&NSString::from_str(&format!(
                    "Aliases for {}",
                    form_rules::shown_name(&editor.title)
                ))));
            self.alias.setHidden(editor.mode != Mode::Alias);
            self.record
                .setHidden(![Mode::Hotkey, Mode::Edit].contains(&editor.mode));
            let (action, keys, emphasis) = match editor.mode {
                Mode::Input if editor.command["captureInput"] == true => ("Save", "↵", Emphasis::Primary),
                Mode::Input => ("Run", "⌘↵", Emphasis::Primary),
                Mode::Remove => ("Remove", "⌘↵", Emphasis::Destructive),
                Mode::ForceQuit => ("Force Quit", "⌘↵", Emphasis::Destructive),
                _ => ("Save", "⌘↵", Emphasis::Primary),
            };
            self.save.setHidden(editor.mode == Mode::Hotkey);
            if self.save.title().to_string() != action || self.save.keys() != keys {
                self.save.label(action, keys);
            }
            self.save.emphasize(emphasis);
            self.saved_hotkey.borrow_mut().clone_from(&editor.saved_hotkey);
            if self.simple.replace(simple) != simple {
                *self.refusals.borrow_mut() = Default::default();
                if !asks {
                    parts::write_note(&self.note, simple.map_or("", |mode| simple_hint(mode, Some(editor.saved_hotkey.is_some()))), Role::Muted);
                }
            }
            self.place_form();
            self.record.ivars().separate.set(data.separate);
            if self.shown_token.replace(editor.token) != editor.token {
                if let Some(manager) = panel.undoManager() {
                    manager.removeAllActions();
                }
                self.pending.set(None);
                self.record.stop();
                *self.alias_initial.borrow_mut() = editor.aliases.clone();
                self.alias
                    .setStringValue(&NSString::from_str(&editor.aliases));
                self.record.configure(editor.hotkey.clone());
                // The full editor sets its own help on the shared recorder.
                self.record.setAccessibilityHelp(None);
                if editor.template_fields.is_some() {
                    self.command.clear();
                    self.template.focus(0);
                } else if editor.mode == Mode::Input {
                    self.command.load_input(
                        self.form.mtm(),
                        if editor.task_date.is_some() { "Date" } else { editor.command["inputPrompt"].as_str().unwrap_or("Input") },
                        editor.command["input"].as_str().unwrap_or(""),
                        editor.command["captureInput"]==true,
                    );
                    panel.makeFirstResponder(Some(&self.command.text));
                } else if editor.mode == Mode::Edit {
                    self.command
                        .load(self.form.mtm(), &editor.command, &self.record, &self.remove);
                    // A small editor (Rename, Auto Quit) has no binding fields:
                    // keep the recorder and alias field from an earlier form out.
                    if editor.command.get("_editScope").is_some() {
                        self.record.removeFromSuperview();
                        self.remove.removeFromSuperview();
                        self.alias.removeFromSuperview();
                    }
                    if let Some(field) = self.command.fields.borrow().first() {
                        panel.makeFirstResponder(Some(&field.input));
                    } else if editor.command["_editScope"] == "text" {
                        panel.makeFirstResponder(Some(&self.command.text));
                    }
                } else if !editor.inline {
                    self.form.addSubview(&self.record);
                    self.form.addSubview(&self.remove);
                    self.place_form();
                }
                if !editor.inline && editor.template_fields.is_none() {
                    self.key_loop(editor.mode);
                }
                if editor.mode == Mode::Alias {
                    panel.makeFirstResponder(Some(&self.alias));
                } else if editor.mode == Mode::Hotkey && (panel.isKeyWindow() || data.allow_hidden)
                {
                    self.record.begin();
                } else if [Mode::Remove, Mode::ForceQuit].contains(&editor.mode) {
                    // Return does what the ring says: here the button that asks.
                    panel.makeFirstResponder(Some(&self.save));
                }
            } else if [Mode::Edit, Mode::Input].contains(&editor.mode)
                && !pending
                && (acknowledged || save_finished || (editor.mode == Mode::Input && input_finished))
            {
                if editor.template_fields.is_some() {
                    self.template.restore_focus();
                } else if editor.mode == Mode::Input {
                    panel.makeFirstResponder(Some(&self.command.text));
                } else if ruycast_native::hotkey_conflict::is_refusal(&editor.error) && !self.record.isHiddenOrHasHiddenAncestor() {
                    // The field that is wrong, and not Save again.
                    panel.makeFirstResponder(Some(&self.record));
                } else {
                    self.command.restore_focus(panel);
                }
            } else if !self.record.recording() && editor.mode != Mode::Edit {
                self.record.configure(editor.hotkey.clone());
                // Tab goes from a refused hotkey to what can be done about it.
                if !pending && (acknowledged || save_finished) && editor.mode == Mode::Hotkey && !editor.error.is_empty() && !self.record.active() && (panel.isKeyWindow() || data.allow_hidden) {
                    panel.makeFirstResponder(Some(&self.record));
                }
                if !pending
                    && (acknowledged || save_finished)
                    && editor.mode == Mode::Alias
                    && (panel.isKeyWindow() || data.allow_hidden)
                {
                    if self.alias.currentEditor().is_none() {
                        panel.makeFirstResponder(Some(&self.alias));
                    }
                    if let Some(text) = self
                        .alias
                        .currentEditor()
                        .and_then(|e| e.downcast::<NSTextView>().ok())
                        .filter(|_| !editor.error.is_empty())
                    {
                        text.setSelectedRange(objc2_foundation::NSRange::new(
                            0,
                            text.string().length(),
                        ));
                    }
                }
            }
            self.command
                .update_apps(data.app_choices.clone(), data.app_choices_pending);
            self.command.update_date_preview(editor.task_date.as_ref());
            self.show_offer(editor);
            self.show_remove(editor);
        } else {
            self.form.setHidden(true);
            self.simple.set(None);
            if self.shown_token.get() != 0 {
                self.command.clear();
                self.alias.setStringValue(ns_string!(""));
                self.alias_initial.borrow_mut().clear();
                if let Some(manager) = panel.undoManager() {
                    manager.removeAllActions();
                }
            }
            self.command.scroll.setHidden(true);
            self.shown_token.set(0);
            self.input_busy.set(false);
            self.saving_token.set(None);
            self.pending.set(None);
            self.record.stop();
        }
    }
}

#[cfg(test)]
mod record_menu_tests {
    use super::either_command;
    #[test]
    fn either_command_preserves_key_and_other_modifiers() {
        assert_eq!(either_command("right-cmd+a").as_deref(),Some("cmd+a"));
        assert_eq!(either_command("alt+left-cmd+space").as_deref(),Some("alt+cmd+space"));
        assert_eq!(either_command("SHIFT+RIGHT-CMD+a").as_deref(),Some("cmd+shift+a"));
    }
    #[test]
    fn either_command_rejects_unsided_invalid_or_combined_shortcuts() {
        for value in ["cmd+a","ctrl+right","a","left-cmd+right-cmd+a","cmd+left-cmd+a","right-cmd+right-cmd+a",""] {
            assert!(either_command(value).is_none(),"{value}");
        }
    }
}
