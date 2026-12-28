//! Native selected-command form. Executable/snippet payload is copied only for
//! the explicitly opened editor; the search rows remain metadata-only.
use crate::native::Controller;
use crate::native_form::{Line, Page, Place};
use crate::native_placeholder::{Into, Placeholders};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};
use ruycast_native::components::{self as ui, rect, Role};
use ruycast_native::form_parts as parts;
use ruycast_native::form_rules::{self, LINE};
use ruycast_native::theme::{size, space, Type};
use rustcast_core::placeholder_check::{check, check_arguments, Check};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
pub(crate) struct AppButtonState {
    pub owner: RefCell<Option<Weak<Controller>>>,
    pub token: Cell<u64>,
    icon: RefCell<Option<Retained<NSImage>>>,
}
define_class!(
    #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly] #[ivars=AppButtonState]
    pub(crate) struct AppButton;
    impl AppButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{self.isEnabled()}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){let icon=self.ivars().icon.borrow().clone();parts::draw_choice(self,icon.as_deref(),"Choose…");}
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent){let _lease=self.retain();let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);if let Some(owner)=owner{owner.app_button_key(self,event);}}
    }
);

struct AdvancedState {
    active: Cell<bool>,
    expanded: Cell<bool>,
    page: std::rc::Weak<Page>,
}
define_class!(
    #[unsafe(super=ui::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=AdvancedState]
    struct AdvancedButton;
    impl AdvancedButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { self.isEnabled() }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { parts::draw_fold(self); }
        #[unsafe(method(toggleAdvanced:))]
        fn toggle(&self, _: Option<&objc2_foundation::NSObject>) {
            let _retained = self.retain();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if self.ivars().active.get() && self.isEnabled() {
                    self.expand(!self.ivars().expanded.get());
                }
            }));
            if let Err(payload) = result { std::mem::forget(payload); }
        }
    }
);
impl AdvancedButton {
    fn expand(&self, expanded: bool) {
        let state = self.ivars();
        let was_expanded = state.expanded.replace(expanded);
        if was_expanded && !expanded {
            if let Some(window) = self.window() {
                window.makeFirstResponder(Some(self));
            }
        }
        self.setState(if expanded {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        if let Some(page) = state.page.upgrade() {
            page.unfold(expanded);
        }
    }
    fn retire(&self) {
        self.ivars().active.set(false);
        unsafe {
            self.setTarget(None);
            self.setAction(None);
        }
    }
}
pub(crate) struct TextState {
    owner: RefCell<Option<Weak<Controller>>>,
    capture: Cell<bool>,
    /// Tab goes to the next control; Option-Tab still types a tab.
    leaves: Cell<bool>,
    ruler: RefCell<Option<Weak<NSRulerView>>>,
    /// For the argument of a script: its place, and where the last one is kept.
    place: RefCell<Option<(usize, Rc<Cell<usize>>)>>,
}
define_class!(
    #[unsafe(super=NSTextView)]
    #[thread_kind=MainThreadOnly]
    #[ivars=TextState]
    pub(crate) struct CommandText;
    impl CommandText{
        #[unsafe(method(didChangeText))]
        fn changed(&self){
            let outcome=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
                unsafe{let _:()=msg_send![super(self),didChangeText];}
                if let Some(ruler)=self.ivars().ruler.borrow().as_ref().and_then(Weak::load){ruler.setNeedsDisplay(true);}
                let owner = self.ivars().owner.borrow().as_ref().and_then(Weak::load);
                if let Some(owner) = owner { owner.date_input_changed(self); }
            }));
            if let Err(payload)=outcome{std::mem::forget(payload);}
        }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self)->bool{let accepted:bool=unsafe{msg_send![super(self),becomeFirstResponder]};if accepted{parts::text_focus_changed(self,true);if let Some((index,last))=self.ivars().place.borrow().as_ref(){last.set(*index);}}accepted}
        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self)->bool{let accepted:bool=unsafe{msg_send![super(self),resignFirstResponder]};if accepted{parts::text_focus_changed(self,false);}accepted}
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent){
            if self.ivars().capture.get()&&[36,76].contains(&event.keyCode()) {
                let marked:bool=unsafe{msg_send![self,hasMarkedText]};
                let modifiers=event.modifierFlags()&(NSEventModifierFlags::Command|NSEventModifierFlags::Control|NSEventModifierFlags::Option|NSEventModifierFlags::Shift);
                if !marked {
                    if modifiers==NSEventModifierFlags::Shift {unsafe{let _:()=msg_send![super(self),insertNewline:None::<&objc2_foundation::NSObject>];}return;}
                    if modifiers.is_empty()||modifiers==NSEventModifierFlags::Command {let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);if let Some(owner)=owner{owner.save_editor();return;}}
                }
            }
            unsafe{let _:()=msg_send![super(self),keyDown:event];}
        }
        #[unsafe(method(doCommandBySelector:))]
        fn command(&self,selector:Sel){
            let marked:bool=unsafe{msg_send![self,hasMarkedText]};
            if selector==objc2::sel!(cancelOperation:) && !marked {
                let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
                if let Some(owner)=owner{owner.cancel_editor();return;}
            }
            if self.ivars().leaves.get() && !marked {
                if let Some(window)=self.window(){
                    if selector==objc2::sel!(insertTab:){window.selectKeyViewFollowingView(self);return;}
                    if selector==objc2::sel!(insertBacktab:){window.selectKeyViewPrecedingView(self);return;}
                }
            }
            unsafe{let _:()=msg_send![super(self),doCommandBySelector:selector];}
        }
    }
);
pub struct Field {
    pub key: &'static str,
    pub input: Retained<NSTextField>,
}
pub struct CommandFields {
    page: Rc<Page>,
    placeholders: RefCell<Option<Retained<Placeholders>>>,
    refusals: RefCell<form_rules::Refusals>,
    advanced: RefCell<Option<Retained<AdvancedButton>>>,
    #[cfg(feature = "test-tools")]
    retained_advanced: RefCell<Option<Retained<AdvancedButton>>>,
    #[cfg(feature = "test-tools")]
    retained_snippet: RefCell<Vec<Retained<NSButton>>>,
    snippet: RefCell<Option<crate::native_snippet_editor::SnippetEditor>>,
    #[cfg(feature = "test-tools")]
    retained_app: RefCell<Option<Retained<AppButton>>>,
    pub application: RefCell<Option<Retained<AppButton>>>,
    pub app_list: Retained<crate::native_choice::Widget>,
    app_value: RefCell<String>,
    app_changed: Cell<bool>,
    app_choices: RefCell<ruycast_native::app_choice::Choices>,
    app_pending: Cell<bool>,
    edit_enabled: Cell<bool>,
    pub scroll: Retained<NSScrollView>,
    document: Retained<ui::Shape>,
    pub fields: RefCell<Vec<Field>>,
    pub text: Retained<CommandText>,
    text_scroll: Retained<NSScrollView>,
    pub output: Retained<NSPopUpButton>,
    pub enabled: Retained<NSButton>,
    pub auto_quit: Retained<NSButton>,
    pub auto_quit_risk: Retained<NSButton>,
    pub arguments: Rc<RefCell<Vec<Retained<CommandText>>>>,
    last_argument: Rc<Cell<usize>>,
    pub add_argument: Retained<NSButton>,
    pub remove_arguments: RefCell<Vec<Retained<NSButton>>>,
    base: RefCell<Value>,
    size: Cell<NSSize>,
    record: RefCell<Option<Weak<crate::native_surface::RecordButton>>>,
    /// A fixture reads no icons of installed apps.
    hidden: Cell<bool>,
    owner: RefCell<Option<Weak<Controller>>>,
    /// What had the keyboard when saving began.
    focus: RefCell<Option<Weak<NSView>>>,
}
/// The width of the button that records a shortcut.
const RECORDER: f64 = 200.;
/// The height of a box for several lines of text.
const ARGUMENT: f64 = LINE + space::L;
const TEXT_BOX: f64 = 10. * Type::Mono.line() + 2. * space::S;
/// Short explanation of an editor field: shown as a tool tip on hover and
/// exposed as accessibility help, so VoiceOver reads it with the field.
pub(crate) fn field_help(kind: &str, key: &str) -> Option<&'static str> {
    Some(match (kind, key) {
        (_, "title") => "The name shown in search results.",
        ("snippet", "target") => "The text Ruycast pastes. Placeholders such as {clipboard}, {cursor}, {date} and {argument name=\"Name\"} are filled in when the snippet runs. Tab types a tab; press Control-Tab to go to the next field.",
        ("url", "target") => "The web address to open. {query} or {argument name=\"Name\"} asks for a value first.",
        ("path", "target") => "The folder or file to open: a full path or one starting with ~/.",
        ("app", "target") => "The bundle identifier of the application to open, for example com.apple.Safari.",
        ("script", "target") => "The executable to run: a full path or one starting with ~/.",
        (_, "snippetOutput") => "How the text is pasted: as plain text, or formatted for Teams or Mail (HTML). Formatted modes turn Markdown links like [Guide](https://example.com) into links.",
        (_, "label") => "The name of this text in Text History. A masked text is only found by its name.",
        (_, "keyword") => "Type this in most apps to insert the snippet, for example ;sig. Case-sensitive, no spaces, at most 64 characters. Requires snippet expansion in Settings.",
        (_, "aliases") => "Extra search terms, separated by commas. An exact alias ranks this command first.",
        (_, "hotkey") => "A key combination that runs this command from any app. Click, then press the keys. Escape cancels; Delete removes the hotkey.",
        (_, "applicationID") => "The application that opens this item. Leave it unset to use the macOS default.",
        (_, "autoQuitMinutes") => "With Auto Quit on, quit the application after it has been in the background this many minutes without detected activity.",
        (_, "inputPrompt") => "When set, Ruycast asks for text before running this command and uses this as the label. Scripts receive the text as {input}. Leave empty to run without asking.",
        (_, "arguments") => "Each argument is passed to the script as one value, without shell expansion. {argument name=\"Name\"} asks for a value; {input}, {uuid}, {clipboard} and {selection} work as a whole argument. A password goes to the standard input of the script. Other braces are left as they are. Option-Tab types a tab.",
        (_, "timeout") => "Stop the script after this many seconds: 0.1 to 300, 30 when empty.",
        _ => return None,
    })
}
/// Example text shown in an empty field.
pub(crate) fn field_example(kind: &str, key: &str) -> Option<&'static str> {
    match (kind, key) {
        ("snippet", "keyword") => Some(";sig"),
        ("snippet", "aliases") => Some("sig, signature"),
        _ => None,
    }
}
/// The one thing to know while filling in a field, shown below it.
fn field_hint(kind: &str, key: &str) -> &'static str {
    match (kind, key) {
        ("snippet", "target") => "Placeholders such as {clipboard} are filled in when the snippet runs.",
        ("url", "target") => "{query} asks for a value first.",
        ("path" | "script", "target") => "A full path, or one that starts with ~/.",
        (_, "label") => "The title in Text History, and found by searching. Leave it empty to remove it.",
        (_, "keyword") => "Type it in most apps to insert the text.",
        (_, "aliases") => "Other words to find it with, separated by commas.",
        (_, "hotkey") => form_rules::HOTKEY_HINT,
        (_, "inputPrompt") => "Asks for text before running and passes it as {input}.",
        (_, "arguments") => "One value per box, without shell expansion. {argument name=\"Name\"} asks for a value.",
        (_, "timeout") => "0.1 to 300; 30 when empty.",
        _ => "",
    }
}
/// Whether the form shows this field for this kind. Snippets and quicklinks
/// ask for values through their own placeholders, so an input prompt would
/// have no effect there; a saved value is kept untouched.
pub(crate) fn shows_field(kind: &str, key: &str) -> bool {
    !(key == "inputPrompt" && matches!(kind, "snippet" | "url"))
}
/// Sets (or clears) accessibility help without a tool tip, for views that are
/// reused across forms or that show their own tool tip.
fn set_help(view: &NSView, help: Option<&str>) {
    view.setAccessibilityHelp(help.map(NSString::from_str).as_deref());
}
/// Explains a field: its heading gets a tool tip, the control a tool tip and
/// accessibility help (read once by VoiceOver, on the control).
fn explain(heading: &NSView, control: Option<&NSView>, help: Option<&str>) {
    let Some(help) = help else { return };
    let help = NSString::from_str(help);
    heading.setToolTip(Some(&help));
    if let Some(control) = control {
        control.setToolTip(Some(&help));
        control.setAccessibilityHelp(Some(&help));
    }
}
fn text_area(
    main: MainThreadMarker,
    width: f64,
    height: f64,
) -> (Retained<NSScrollView>, Retained<CommandText>) {
    let scroll = parts::area(main, rect(0., 0., width, height));
    let text: Retained<CommandText> = unsafe {
        let text = CommandText::alloc(main).set_ivars(TextState {
            owner: RefCell::new(None),
            capture: Cell::new(false),
            leaves: Cell::new(false),
            ruler: RefCell::new(None),
            place: RefCell::new(None),
        });
        msg_send![super(text),initWithFrame:rect(0.,0.,width,height)]
    };
    text.setRichText(false);
    text.setAllowsUndo(true);
    parts::dress_text(&text, Type::Body);
    text.setHorizontallyResizable(false);
    text.setVerticallyResizable(true);
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&text));
    (scroll, text)
}
impl CommandFields {
    pub fn link_open(&self) -> bool {
        self.snippet.borrow().as_ref().is_some_and(|s| s.is_open())
    }
    pub fn finish_link(&self, save: bool) -> bool {
        self.snippet
            .borrow()
            .as_ref()
            .is_some_and(|snippet| snippet.finish_link(save))
    }
    #[cfg(feature = "test-tools")]
    pub fn snippet_probe(&self, value: &Value) -> Result<Value, String> {
        if value["command"] == "placeholder" {
            let menu = self.placeholders.borrow().clone().ok_or("Placeholders unavailable")?;
            menu.insert(value["text"].as_str().ok_or("Missing placeholder")?);
            let editor = self.scroll.window().and_then(|window| window.firstResponder()).and_then(|first| first.downcast::<NSTextView>().ok());
            let chosen = editor.map(|text| text.string().substringWithRange(text.selectedRange()).to_string());
            let script = self.kind() == "script";
            let text = if script { self.arguments.borrow().get(self.last_argument.get()).map(|text| text.string().to_string()).unwrap_or_default() } else { self.current("target") };
            return Ok(json!({"chosen":chosen,"text":text,"note":self.page.note(if script { "arguments" } else { "target" })}));
        }
        if value["command"] == "stale" {
            for button in self.retained_snippet.borrow().iter() {
                unsafe {
                    button.performClick(None);
                }
            }
            return Ok(
                json!({"targetsRetired":self.retained_snippet.borrow().iter().all(|button|button.target().is_none()),"source":self.text.string().to_string()}),
            );
        }
        if value["command"] == "retain" {
            *self.retained_snippet.borrow_mut() = self
                .snippet
                .borrow()
                .as_ref()
                .ok_or("Snippet editor unavailable")?
                .retain_buttons();
            return Ok(json!({"count":self.retained_snippet.borrow().len()}));
        }
        self.snippet
            .borrow()
            .as_ref()
            .ok_or("Snippet editor unavailable")?
            .probe(value)
    }
    #[cfg(feature = "test-tools")]
    pub fn geometry(&self, request: &Value) -> Value {
        match request["advanced"].as_str() {
            Some("toggle") => {
                if let Some(button) = self.advanced.borrow().as_ref() {
                    unsafe {
                        button.performClick(None);
                    }
                }
            }
            Some("retain") => {
                *self.retained_advanced.borrow_mut() = self.advanced.borrow().clone();
            }
            Some("stale") => {
                if let Some(button) = self.retained_advanced.borrow().as_ref() {
                    unsafe {
                        button.performClick(None);
                    }
                }
            }
            _ => {}
        }
        let frame = |view: &NSView| {
            let f = view.frame();
            json!([f.origin.x, f.origin.y, f.size.width, f.size.height])
        };
        let arguments=self.arguments.borrow().iter().map(|t|json!({"identity":format!("{:p}",&**t),"undo":t.undoManager().is_some_and(|u|u.canUndo()),"selection":[t.selectedRange().location,t.selectedRange().length]})).collect::<Vec<_>>();
        json!({"announced":parts::ANNOUNCED.with(|last|last.borrow().clone()),"arguments":arguments,"advanced":self.advanced.borrow().as_ref().map(|b| b.ivars().expanded.get()),"staleAdvancedRetired":self.retained_advanced.borrow().as_ref().is_some_and(|b|b.target().is_none()),"scroll":frame(&self.scroll),"document":frame(&self.document),"fields":self.document.subviews().iter().map(|v|json!({"frame":frame(&v),"hidden":v.isHidden(),"identity":format!("{:p}",&*v),"label":v.accessibilityLabel().map(|s|s.to_string()),"toolTip":v.toolTip().map(|s|s.to_string()),"help":v.accessibilityHelp().map(|s|s.to_string()),"placeholder":v.downcast_ref::<NSTextField>().and_then(|t|t.placeholderAttributedString().map(|s|s.string()).or_else(||t.placeholderString())).map(|s|s.to_string()),"text":v.downcast_ref::<NSTextField>().map(|t|t.stringValue().to_string())})).collect::<Vec<_>>(),"textIdentity":format!("{:p}",&*self.text),"textHelp":self.text.accessibilityHelp().map(|s|s.to_string()),"outputHelp":self.output.accessibilityHelp().map(|s|s.to_string()),"marked":self.has_marked_text(),"undo":self.text.undoManager().is_some_and(|u|u.canUndo())})
    }
    /// Reflow attached controls only: resizing must not replace an active field
    /// editor, marked-text composition, undo manager, or callback identity.
    pub fn layout(&self, frame: NSRect) {
        self.scroll.setFrame(frame);
        self.app_list.set_frame(frame);
        if self.size.replace(frame.size) != frame.size {
            self.arrange();
        }
    }
    fn arrange(&self) {
        self.page.arrange();
        if let Some(snippet) = self.snippet.borrow().as_ref() {
            snippet.layout();
        }
    }
    /// The current value of a field, for what is said about it.
    fn current(&self, key: &str) -> String {
        if key == "hotkey" {
            return self.record.borrow().as_ref().and_then(|record| record.load()).and_then(|record| record.value()).unwrap_or_default();
        }
        let field = self.fields.borrow().iter().find(|field| field.key == key).map(|field| field.input.stringValue());
        field.unwrap_or_else(|| self.text.string()).to_string()
    }
    fn kind(&self) -> String {
        self.base.borrow()["kind"].as_str().unwrap_or("").to_owned()
    }
    /// Says at the field itself why saving was refused, and returns what is
    /// left for the bar. `answer` is the form and the attempt it is about;
    /// nothing for a check that this window did itself.
    pub fn refuse(&self, error: &str, answer: Option<(u64, u64)>) -> String {
        let (kind, before) = (self.kind(), self.marked());
        let new = {
            let mut refusals = self.refusals.borrow_mut();
            match answer {
                Some((token, attempt)) => refusals.answer(token, attempt, error, &kind, |key| self.current(key)),
                None => refusals.own(error, &kind, |key| self.current(key)),
            }
        };
        let field = self.refusals.borrow().marked().map(|problem| (problem.field, problem.text.clone()));
        if let Some((key, text)) = field.filter(|_| new) {
            if self.page.folds(key) {
                if let Some(button) = self.advanced.borrow().as_ref() {
                    button.expand(true);
                }
            }
            self.annotate();
            self.focus_if_lost(key);
            self.page.reveal(key);
            parts::announce(&self.scroll, &text);
        } else if before != self.marked() {
            self.annotate();
        }
        self.refusals.borrow().summary(error)
    }
    /// Follows the typing: checks the placeholders, and stops marking a field
    /// that is being repaired.
    pub fn edited(&self) {
        let repaired = self.refusals.borrow_mut().edited(|key| self.current(key));
        if repaired || self.placeholders.borrow().is_some() {
            self.annotate();
        }
    }
    /// Whether a field is marked as the reason that saving was refused.
    pub fn marked(&self) -> bool {
        self.refusals.borrow().marked().is_some()
    }
    fn annotate(&self) {
        /// Checking follows every key; longer text is checked when it runs.
        const CHECKED: usize = 1 << 16;
        let kind = self.kind();
        let mut changed = false;
        let marked = self.refusals.borrow().marked().map(|problem| (problem.field, problem.text.clone()));
        let said = |check| match check {
            Check::Problem(problem) => Some((problem, Role::Danger)),
            Check::Asks(asked) if asked.is_empty() => None,
            Check::Asks(asked) => Some((format!("Asks for {}.", asked.join(", ")), Role::Muted)),
        };
        let recorder = self.record.borrow().as_ref().and_then(|record| record.load()).filter(|record| record.recording());
        for key in ["title", "target", "keyword", "aliases", "hotkey", "timeout", "autoQuitMinutes", "arguments"] {
            let status = match &marked {
                _ if key == "hotkey" && recorder.is_some() => recorder.as_ref().map(|record| (form_rules::recording_hint(record.value().is_some()).to_owned(), Role::Muted)),
                Some((field, text)) if *field == key => Some((text.clone(), Role::Danger)),
                _ if key == "arguments" && kind == "script" => {
                    let arguments: Vec<_> = self.arguments.borrow().iter().map(|text| text.string().to_string()).collect();
                    (arguments.iter().map(String::len).sum::<usize>() <= CHECKED).then(|| said(check_arguments(arguments.iter().map(String::as_str)))).flatten()
                }
                _ if key == "target" && kind != "script" && self.placeholders.borrow().is_some() => match self.current(key) {
                    text if text.len() > CHECKED => None,
                    text => said(check(&text, &kind)),
                },
                _ => None,
            };
            changed |= self.page.say(key, status);
        }
        if changed {
            self.arrange();
        }
    }
    /// The recorder of this page started or stopped listening.
    pub fn recording_changed(&self) {
        if self.page.control("hotkey").is_some() {
            self.annotate();
        }
    }
    /// Every control of the page, from top to bottom.
    pub fn controls(&self) -> Vec<Retained<NSView>> {
        self.page.controls()
    }
    #[cfg(feature = "test-tools")]
    pub fn app_read(&self) -> Value {
        let button = self.application.borrow();
        json!({"value":&*self.app_value.borrow(),"token":button.as_ref().map(|b|b.ivars().token.get()),"title":button.as_ref().map(|b|b.title().to_string()),"enabled":button.as_ref().is_some_and(|b|b.isEnabled()),"expanded":button.as_ref().is_some_and(|b|b.isAccessibilityExpanded()),"axValue":button.as_ref().and_then(|b|b.accessibilityValue()).and_then(|v|v.downcast::<NSString>().ok()).map(|v|v.to_string()),"fieldAXHidden":self.scroll.isAccessibilityHidden(),"pending":self.app_pending.get(),"available":self.app_choices.borrow().0.len(),"list":self.app_list.inspect()})
    }
    #[cfg(feature = "test-tools")]
    pub fn app_probe(&self, action: &str, index: usize) -> Result<(), String> {
        match action {
            "open" => {
                let b = self
                    .application
                    .borrow()
                    .clone()
                    .ok_or("App picker unavailable")?;
                unsafe {
                    b.performClick(None);
                }
            }
            "focus" => self.focus_app(),
            "select" => {
                if !self.app_list.select(index) {
                    return Err("App choice unavailable".into());
                }
            }
            "click" => self.app_list.click(index)?,
            "retain" => {
                self.app_list.retain();
                *self.retained_app.borrow_mut() = self.application.borrow().clone();
            }
            "stale" => self.app_list.stale(index),
            "stale-button" => {
                let b = self
                    .retained_app
                    .borrow()
                    .clone()
                    .ok_or("No old app button")?;
                let owner = self
                    .owner
                    .borrow()
                    .as_ref()
                    .and_then(Weak::load)
                    .ok_or("No app owner")?;
                unsafe {
                    let _: () = msg_send![&*owner,openAppChoice:&*b];
                }
            }
            _ => return Err("Unknown app picker action".into()),
        }
        Ok(())
    }
    fn has_marked_text(&self) -> bool {
        self.scroll
            .window()
            .and_then(|w| w.firstResponder())
            .and_then(|r| r.downcast::<NSTextView>().ok())
            .is_some_and(|t| unsafe { msg_send![&*t, hasMarkedText] })
    }
    fn retire_app(&self) {
        self.app_list.dismiss(false);
        let old = self.application.borrow_mut().take();
        if let Some(b) = old {
            b.ivars().token.set(0);
            *b.ivars().owner.borrow_mut() = None;
            b.setEnabled(false);
            b.setTitle(ns_string!(""));
            b.ivars().icon.borrow_mut().take();
            unsafe {
                b.setTarget(None);
                b.setAction(None);
                b.setAccessibilityValue(None);
            }
        }
        self.app_value.borrow_mut().clear();
        self.app_changed.set(false);
    }
    fn display_app(&self) {
        let button = self.application.borrow().clone();
        let Some(button) = button else {
            return;
        };
        let id = self.app_value.borrow().clone();
        let title = if self.app_pending.get() {
            "Loading apps…".to_string()
        } else if id.is_empty() {
            "Default app".to_string()
        } else {
            let c = self.app_choices.borrow();
            c.index(&id)
                .and_then(|i| c.0.get(i))
                .map(|e| e.label.clone())
                .unwrap_or_else(|| id.clone())
        };
        button.setTitle(&NSString::from_str(&title));
        *button.ivars().icon.borrow_mut() = crate::native_rows::app_icon(&id, self.hidden.get());
        unsafe {
            button.setAccessibilityValue(Some(&NSString::from_str(&id)));
        }
        button.setEnabled(
            self.edit_enabled.get() && !self.app_pending.get() && !self.app_list.is_open(),
        );
    }
    /// Shows the icons that a worker has read in the meantime.
    pub fn icons_changed(&self) {
        if self.application.borrow().is_some() {
            self.app_list.icons_changed();
            self.display_app();
        }
    }
    pub fn update_apps(&self, choices: ruycast_native::app_choice::Choices, pending: bool) {
        if *self.app_choices.borrow() != choices || self.app_pending.get() != pending {
            *self.app_choices.borrow_mut() = choices;
            self.app_pending.set(pending);
            self.display_app();
        }
    }
    pub fn app_valid(&self, token: u64) -> bool {
        self.edit_enabled.get()
            && self
                .application
                .borrow()
                .as_ref()
                .is_some_and(|b| b.ivars().token.get() == token)
    }
    pub fn open_app(&self, token: u64) {
        if !self.app_valid(token) || self.app_pending.get() || self.has_marked_text() {
            return;
        }
        let Some(button) = self.application.borrow().clone() else { return };
        parts::bring_into_view(&button);
        let choices = self.app_choices.borrow().clone();
        let id = self.app_value.borrow().clone();
        if self.app_list.open_apps(token, choices, &id, &button, self.hidden.get()) {
            self.scroll.setAccessibilityHidden(true);
            self.controls_enabled(false);
            if let Some(b) = self.application.borrow().as_ref() {
                b.setAccessibilityExpanded(true);
            }
        }
    }
    pub fn close_app(&self, restore: bool) {
        self.scroll.setAccessibilityHidden(false);
        self.controls_enabled(self.edit_enabled.get());
        if let Some(b) = self.application.borrow().as_ref() {
            b.setAccessibilityExpanded(false);
        }
        if restore {
            self.focus_app();
        }
    }
    pub fn commit_app(&self, value: String) {
        self.app_changed.set(true);
        *self.app_value.borrow_mut() = value;
        self.display_app();
        self.focus_app();
    }
    pub fn focus_app(&self) {
        let button = self.application.borrow().clone();
        if let Some(b) = button {
            self.document.scrollRectToVisible(b.frame());
            if let Some(w) = b.window() {
                w.makeFirstResponder(Some(&b));
            }
        }
    }
    pub fn tab_app(&self, back: bool) {
        self.focus_app();
        if let Some(w) = self.scroll.window() {
            if back {
                w.selectPreviousKeyView(None);
            } else {
                w.selectNextKeyView(None);
            }
        }
    }
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64) -> Self {
        let page = Rc::new(Page::new(main, parent));
        let (scroll, document) = (page.scroll.clone(), page.document.clone());
        scroll.setFrame(rect(0., 0., width, 1.));
        let (text_scroll, text) = text_area(main, width, TEXT_BOX);
        let output = ui::Popup::new(main, "Output", &["Plain text", "Teams", "Mail (HTML)"], false);
        output.setFrameSize(NSSize::new(RECORDER, size::CONTROL));
        let output = output.into_super().into_super();
        let enabled = NSButton::new(main);
        enabled.setButtonType(NSButtonType::Switch);
        enabled.setTitle(ns_string!("Enabled"));
        enabled.setAccessibilityLabel(Some(ns_string!("Enabled")));
        let auto_quit = parts::toggle(main, "Auto Quit");
        let auto_quit_risk = NSButton::new(main);
        auto_quit_risk.setButtonType(NSButtonType::Switch);
        auto_quit_risk.setTitle(ns_string!("Allow quitting when activity is unknown"));
        auto_quit_risk.setAccessibilityLabel(Some(ns_string!("Allow quitting when activity is unknown")));
        let add_argument = ui::PushButton::new(main, "Add Argument", "", ui::Emphasis::Normal);
        add_argument.setFrameSize(NSSize::new(add_argument.fitting_width(), size::CONTROL));
        let add_argument = add_argument.into_super().into_super();
        Self {
            page,
            placeholders: RefCell::new(None),
            refusals: RefCell::default(),
            record: RefCell::new(None),
            hidden: Cell::new(false),
            advanced: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            retained_advanced: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            retained_snippet: RefCell::new(vec![]),
            snippet: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            retained_app: RefCell::new(None),
            application: RefCell::new(None),
            app_list: crate::native_choice::Widget::new(
                main,
                parent,
                rect(0., 0., width, 1.),
            ),
            app_value: RefCell::new(String::new()),
            app_changed: Cell::new(false),
            app_choices: RefCell::new(Default::default()),
            app_pending: Cell::new(true),
            edit_enabled: Cell::new(true),
            scroll,
            document,
            fields: RefCell::new(vec![]),
            text,
            text_scroll,
            output,
            enabled,
            auto_quit,
            auto_quit_risk,
            arguments: Default::default(),
            last_argument: Default::default(),
            add_argument,
            remove_arguments: RefCell::new(vec![]),
            base: RefCell::new(Value::Null),
            size: Cell::new(NSSize::new(0., 0.)),
            owner: RefCell::new(None),
            focus: RefCell::new(None),
        }
    }
    /// Saving disables the page, and a disabled control loses the keyboard.
    pub fn remember_focus(&self, panel: &NSWindow) {
        let first = panel.firstResponder();
        // A one-line field is edited by the shared text view of the window.
        let field = first.as_ref().and_then(|first| first.downcast_ref::<NSTextView>()).filter(|text| text.isFieldEditor()).and_then(|text| {
            let owner: Option<Retained<objc2::runtime::AnyObject>> = unsafe { msg_send![text, delegate] };
            owner?.downcast::<NSView>().ok()
        });
        let view = field.or_else(|| first?.downcast::<NSView>().ok());
        *self.focus.borrow_mut() = view.map(|view| Weak::new(&*view));
    }
    pub fn restore_focus(&self, panel: &NSWindow) {
        let view = self.focus.borrow().as_ref().and_then(Weak::load);
        if let Some(view) = view.filter(|view| view.window().as_deref() == Some(panel) && !view.isHiddenOrHasHiddenAncestor()) {
            panel.makeFirstResponder(Some(&view));
        }
    }
    /// Gives the keyboard to a line, unless something in the window has it.
    fn focus_if_lost(&self, key: &str) {
        let Some(window) = self.scroll.window() else { return };
        let lost = window.firstResponder().is_none_or(|first| std::ptr::eq(Retained::as_ptr(&first).cast::<NSWindow>(), &*window));
        if let Some(control) = self.page.control(key).filter(|_| lost) {
            window.makeFirstResponder(Some(&control));
        }
    }
    fn clear_undo(&self) {
        if let Some(manager) = self.scroll.window().and_then(|w| w.undoManager()) {
            manager.removeAllActions();
        }
        if let Some(manager) = self.text.undoManager() {
            manager.removeAllActions();
        }
    }
    pub fn clear(&self) {
        self.snippet.borrow_mut().take();
        self.text.ivars().ruler.borrow_mut().take();
        self.retire_app();
        self.clear_undo();
        self.detach_fields();
        self.page.clear();
        self.fields.borrow_mut().clear();
        self.arguments.borrow_mut().clear();
        self.remove_arguments.borrow_mut().clear();
        self.text.setString(ns_string!(""));
        *self.base.borrow_mut() = Value::Null;
        *self.refusals.borrow_mut() = Default::default();
        self.focus.borrow_mut().take();
    }
    pub fn bind(&self, owner: &Controller) {
        self.app_list.bind_editor(owner);
        *self.owner.borrow_mut() = Some(Weak::new(owner));
        *self.text.ivars().owner.borrow_mut() = Some(Weak::new(owner));
        self.bind_buttons();
    }
    fn bind_buttons(&self) {
        if let Some(owner) = self.owner.borrow().as_ref().and_then(Weak::load) {
            unsafe {
                self.add_argument.setTarget(Some(&owner));
                self.add_argument.setAction(Some(objc2::sel!(addArgument:)));
            }
            for b in self.remove_arguments.borrow().iter() {
                unsafe {
                    b.setTarget(Some(&owner));
                    b.setAction(Some(objc2::sel!(removeArgument:)));
                }
            }
        }
    }
    fn detach_fields(&self) {
        if let Some(button) = self.advanced.borrow_mut().take() {
            button.retire();
        }
        if let Some(menu) = self.placeholders.borrow_mut().take() {
            menu.retire();
        }
        self.snippet.borrow_mut().take();
        self.text.ivars().ruler.borrow_mut().take();
        *self.text.ivars().owner.borrow_mut() = None;
        for text in self.arguments.borrow().iter() {
            *text.ivars().owner.borrow_mut() = None;
        }
        for f in self.fields.borrow().iter() {
            unsafe {
                f.input.setDelegate(None);
            }
        }
        for b in self.remove_arguments.borrow().iter() {
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
        }
    }
    pub fn cleanup(&self) {
        self.retire_app();
        self.app_list.cleanup();
        *self.text.ivars().owner.borrow_mut() = None;
        for t in self.arguments.borrow().iter() {
            *t.ivars().owner.borrow_mut() = None;
        }
        self.detach_fields();
        unsafe {
            self.add_argument.setTarget(None);
            self.add_argument.setAction(None);
        }
        *self.owner.borrow_mut() = None;
    }
    pub fn change_argument(
        &self,
        main: MainThreadMarker,
        remove: Option<usize>,
        record: &crate::native_surface::RecordButton,
        remove_hotkey: &NSView,
    ) -> Result<(), String> {
        let mut value = self.value(record.value())?;
        let args = value["arguments"]
            .as_array_mut()
            .ok_or("Arguments are unavailable")?;
        if let Some(index) = remove {
            if index >= args.len() {
                return Err("Argument changed. Try again.".into());
            }
            args.remove(index);
        } else {
            args.push(json!(""));
        }
        let place = self.scroll.contentView().bounds().origin;
        self.load(main, &value, record, remove_hotkey);
        // The page is built again: go on where the change was made.
        let next = {
            let arguments = self.arguments.borrow();
            arguments.get(remove.unwrap_or(usize::MAX).min(arguments.len().saturating_sub(1))).cloned()
        };
        if remove.is_some() {
            let clip = self.scroll.contentView();
            let bounds = NSRect::new(place, clip.bounds().size);
            clip.scrollToPoint(clip.constrainBoundsRect(bounds).origin);
            self.scroll.reflectScrolledClipView(&clip);
        }
        if let Some(window) = self.scroll.window() {
            window.makeFirstResponder(Some(next.as_deref().map_or(&**self.add_argument as &NSResponder, |text| text)));
        }
        Ok(())
    }
    fn field(&self, main: MainThreadMarker, key: &'static str, title: &str, value: &str) {
        let kind = self.base.borrow()["kind"].as_str().unwrap_or("").to_string();
        let input = parts::field(main, title, value, field_example(&kind, key));
        if let Some(owner) = self.owner.borrow().as_ref().and_then(Weak::load) {
            unsafe {
                input.setDelegate(Some(ProtocolObject::from_ref(&*owner)));
            }
        }
        let wide = kind == "url" && key == "target";
        let mut line = Line::new(main, key, title, &input, if wide { Place::Wide(Some(size::CONTROL)) } else { Place::Field }).hint(field_hint(&kind, key));
        if let Some(heading) = &line.label {
            explain(heading, Some(&input), field_help(&kind, key));
        }
        if wide {
            let menu = Placeholders::new(main, Into::Field(Weak::new(&*input)), &kind);
            line.beside.push(menu.ivars().popup.clone().into_super().into_super().into_super().into_super().into_super());
            *self.placeholders.borrow_mut() = Some(menu);
        }
        self.page.add(line);
        self.fields.borrow_mut().push(Field { key, input });
    }
    /// A control with its name, and its help on both.
    fn line(&self, main: MainThreadMarker, key: &'static str, title: &str, control: &NSView, place: Place) -> Line {
        let kind = self.base.borrow()["kind"].as_str().unwrap_or("").to_string();
        let line = Line::new(main, key, title, control, place).hint(field_hint(&kind, key));
        if let Some(heading) = &line.label {
            explain(heading, None, field_help(&kind, key));
        }
        line
    }
    pub fn load_input(&self, main: MainThreadMarker, label_text: &str, value: &str, capture: bool) {
        self.clear();
        *self.text.ivars().owner.borrow_mut() = self.owner.borrow().as_ref().cloned();
        *self.base.borrow_mut() = json!({"kind":"input"});
        self.text.ivars().capture.set(capture);
        self.text.setString(&NSString::from_str(value));
        self.text
            .setAccessibilityLabel(Some(&NSString::from_str(label_text)));
        set_help(&self.text, None);
        self.page.card();
        self.page.add(Line::new(main, "input", label_text, &self.text_scroll, Place::Wide(None)).hint(if capture { "⇧↵ New line" } else { "" }));
        self.arrange();
        self.scroll
            .contentView()
            .scrollToPoint(NSPoint::new(0., 0.));
    }
    pub fn update_date_preview(&self, preview: Option<&ruycast_native::task_date::TaskDate>) {
        let status = preview.map(|preview| (preview.label.clone(), if preview.is_valid() || preview.input.is_empty() { Role::Ink } else { Role::Danger }));
        if self.page.say("input", status) {
            self.arrange();
        }
    }
    pub fn load(&self, main: MainThreadMarker, command: &Value, record: &crate::native_surface::RecordButton, remove_hotkey: &NSView) {
        let advanced_expanded = self.base.borrow()["id"] == command["id"]
            && self
                .advanced
                .borrow()
                .as_ref()
                .is_some_and(|b| b.ivars().expanded.get());
        self.text.ivars().capture.set(false);
        self.retire_app();
        self.clear_undo();
        self.detach_fields();
        self.page.clear();
        self.fields.borrow_mut().clear();
        self.arguments.borrow_mut().clear();
        self.remove_arguments.borrow_mut().clear();
        *self.base.borrow_mut() = command.clone();
        *self.text.ivars().owner.borrow_mut() = self.owner.borrow().as_ref().cloned();
        let kind = command["kind"].as_str().unwrap_or("");
        set_help(&self.text, None);
        *self.record.borrow_mut() = Some(Weak::new(record));
        // Applications open small editors for one part at a time; an
        // application's bundle is its identity and is never edited here.
        self.enabled.setState(if command["enabled"] == false {
            NSControlStateValueOff
        } else {
            NSControlStateValueOn
        });
        let string = |key: &str| command[key].as_str().unwrap_or("").to_owned();
        let scope = command["_editScope"].as_str().map(str::to_owned);
        let full = scope.is_none();
        self.page.card();
        if full || scope.as_deref() == Some("name") {
            // Invisible marks from an app's display name are not shown,
            // and so a rename saves the title without them (#2034).
            let title = if kind == "app" { rustcast_core::clean_title(&string("title")) } else { string("title") };
            self.field(main, "title", "Name", &title);
        }
        if scope.as_deref() == Some("label") {
            self.field(main, "label", "Name", &string("label"));
        }
        if scope.as_deref() == Some("text") {
            self.text.setString(&NSString::from_str(&string("target")));
            self.text.setAccessibilityLabel(Some(ns_string!("Text")));
            self.page.add(Line::new(main, "target", "Text", &self.text_scroll, Place::Wide(None)));
        }
        if full && kind == "snippet" {
            self.snippet_lines(main, command);
        } else if full && kind != "script" && kind != "app" {
            let title = match kind {
                "url" => "Website",
                "path" => "Folder",
                _ => "Action",
            };
            self.field(main, "target", title, &string("target"));
        }
        if kind == "app" && (full || scope.as_deref() == Some("autoQuit")) {
            self.auto_quit.setState(if command["_autoQuit"]["enabled"] == true {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            // Turning Auto Quit on is the consent: the note right under it says
            // what Ruycast cannot see. A separate, required second checkbox
            // read as optional and blocked saving without a visible reason.
            self.auto_quit_risk.removeFromSuperview();
            self.page.add(
                Line::new(main, "autoQuit", "Auto Quit", &self.auto_quit, Place::Own)
                    .hint("Ruycast cannot see recordings or helper audio, so it may quit during one."),
            );
            let minutes = command["_autoQuit"]["minutes"].as_u64().unwrap_or(30);
            self.field(main, "autoQuitMinutes", "Quit after (minutes)", &minutes.to_string());
        }
        if full {
            if ["url", "path"].contains(&kind) {
                self.open_with_line(main, command);
            }
            if shows_field(kind, "inputPrompt") {
                self.field(main, "inputPrompt", "Input prompt", &string("inputPrompt"));
            }
            self.page.card();
            if kind == "snippet" {
                self.field(main, "keyword", "Keyword", &string("keyword"));
            }
            let aliases: Vec<_> = command["aliases"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            self.field(main, "aliases", "Aliases", &aliases.join(", "));
            // The record button owns its tool tip while recording; it gets the
            // help as accessibility help only.
            set_help(record, field_help(kind, "hotkey"));
            record.setFrameSize(NSSize::new(RECORDER, size::CONTROL));
            let mut line = self.line(main, "hotkey", "Hotkey", record, Place::Own);
            line.after = Some(remove_hotkey.retain());
            self.page.add(line);
        }
        if full && kind == "script" {
            self.script_lines(main, command, advanced_expanded);
        }
        self.bind_buttons();
        self.arrange();
        self.annotate();
        self.scroll
            .contentView()
            .scrollToPoint(NSPoint::new(0., 0.));
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
    }
    fn snippet_lines(&self, main: MainThreadMarker, command: &Value) {
        self.text.setString(&NSString::from_str(command["target"].as_str().unwrap_or("")));
        set_help(&self.text, field_help("snippet", "target"));
        let mut line = self.line(main, "target", "Text", &self.text_scroll, Place::Wide(Some(TEXT_BOX)));
        let owner = self.owner.borrow().as_ref().cloned();
        let snippet = crate::native_snippet_editor::SnippetEditor::new(
            main,
            &self.document,
            &self.text,
            &self.text_scroll,
            line.label.as_ref().expect("the text has a heading"),
            Rc::new(move || {
                if let Some(owner) = owner.as_ref().and_then(Weak::load) {
                    owner.snippet_link_changed();
                }
            }),
        );
        let menu = Placeholders::new(main, Into::Text(Weak::new(&**self.text)), "snippet");
        line.beside = vec![snippet.open_button(), menu.ivars().popup.clone().into_super().into_super().into_super().into_super().into_super()];
        self.page.add(line);
        *self.text.ivars().ruler.borrow_mut() = Some(snippet.ruler());
        *self.snippet.borrow_mut() = Some(snippet);
        *self.placeholders.borrow_mut() = Some(menu);
        self.output.selectItemAtIndex(match command["snippetOutput"].as_str() {
            Some("teams") => 1,
            Some("html") => 2,
            _ => 0,
        });
        set_help(&self.output, field_help("snippet", "snippetOutput"));
        self.output.setToolTip(field_help("snippet", "snippetOutput").map(NSString::from_str).as_deref());
        self.page.add(self.line(main, "snippetOutput", "Output", &self.output, Place::Own));
    }
    fn open_with_line(&self, main: MainThreadMarker, command: &Value) {
        *self.app_value.borrow_mut() = command["applicationID"].as_str().unwrap_or("").to_string();
        let owner = self.owner.borrow().as_ref().and_then(Weak::load);
        let token = owner.as_ref().and_then(|o| o.current_app_editor_token()).unwrap_or(0);
        self.hidden.set(owner.as_ref().is_none_or(|owner| owner.hidden_fixture()));
        let b = AppButton::alloc(main).set_ivars(AppButtonState {
            owner: RefCell::new(owner.as_ref().map(|o| Weak::new(&**o))),
            token: Cell::new(token),
            icon: RefCell::new(None),
        });
        let b: Retained<AppButton> = unsafe { msg_send![super(b),initWithFrame:rect(0.,0.,1.,size::CONTROL)] };
        b.setBordered(false);
        b.setFocusRingType(NSFocusRingType::None);
        b.setAccessibilityLabel(Some(ns_string!("Open with")));
        unsafe {
            b.setTarget(owner.as_deref().map(|o| &***o));
            b.setAction(Some(objc2::sel!(openAppChoice:)));
        }
        let line = Line::new(main, "applicationID", "Open with", &b, Place::Field);
        if let Some(heading) = &line.label {
            explain(heading, Some(&b), field_help("url", "applicationID"));
        }
        self.page.add(line);
        *self.application.borrow_mut() = Some(b);
        self.display_app();
    }
    fn script_lines(&self, main: MainThreadMarker, command: &Value, open: bool) {
        let button = AdvancedButton::alloc(main).set_ivars(AdvancedState {
            active: Cell::new(true),
            expanded: Cell::new(false),
            page: Rc::downgrade(&self.page),
        });
        let button: Retained<AdvancedButton> =
            unsafe { msg_send![super(button), initWithFrame: rect(0., 0., parts::fold_width("Advanced"), size::CONTROL)] };
        button.setButtonType(NSButtonType::OnOff);
        button.setBordered(false);
        button.setFocusRingType(NSFocusRingType::None);
        button.setTitle(ns_string!("Advanced"));
        button.setFont(Some(&ui::font(Type::Heading)));
        button.setAccessibilityLabel(Some(ns_string!("Advanced")));
        unsafe {
            button.setAccessibilityRole(Some(NSAccessibilityDisclosureTriangleRole));
            button.setTarget(Some(&button));
            button.setAction(Some(objc2::sel!(toggleAdvanced:)));
        }
        self.page.add(Line::new(main, "advanced", "", &button, Place::Fold));
        self.page.card();
        self.field(main, "target", "Target", command["target"].as_str().unwrap_or(""));
        for (i, arg) in command["arguments"].as_array().into_iter().flatten().enumerate() {
            let (scroll, text) = text_area(main, size::FORM_WIDTH, ARGUMENT);
            text.setString(&NSString::from_str(arg.as_str().unwrap_or("")));
            text.setAccessibilityLabel(Some(&NSString::from_str(&format!("Argument {}", i + 1))));
            set_help(&text, field_help("script", "arguments"));
            *text.ivars().owner.borrow_mut() = self.owner.borrow().as_ref().cloned();
            text.ivars().leaves.set(true);
            *text.ivars().place.borrow_mut() = Some((i, self.last_argument.clone()));
            self.arguments.borrow_mut().push(text);
            let remove = parts::symbol_button(main, "minus.circle", &format!("Remove argument {}", i + 1));
            remove.setTag(i as isize);
            let mut line = Line::new(main, "argument", if i == 0 { "Arguments" } else { "" }, &scroll, Place::Box(ARGUMENT));
            line.beside = vec![remove.clone().into_super().into_super()];
            if let Some(heading) = &line.label {
                explain(heading, None, field_help("script", "arguments"));
            }
            self.page.add(line);
            self.remove_arguments.borrow_mut().push(remove);
        }
        let title = if self.arguments.borrow().is_empty() { "Arguments" } else { "" };
        let mut line = self.line(main, "arguments", title, &self.add_argument, Place::Own);
        if !self.arguments.borrow().is_empty() {
            let (boxes, last) = (Rc::downgrade(&self.arguments), self.last_argument.clone());
            last.set(self.arguments.borrow().len() - 1);
            let find = Rc::new(move || {
                let boxes = boxes.upgrade()?;
                let text = boxes.borrow().get(last.get())?.clone();
                Some(text.into_super())
            });
            let menu = Placeholders::new(main, Into::Argument(find), "script");
            line.beside.push(menu.ivars().popup.clone().into_super().into_super().into_super().into_super().into_super());
            *self.placeholders.borrow_mut() = Some(menu);
        }
        self.page.add(line);
        let timeout = command["timeout"].as_f64().map(|n| n.to_string()).unwrap_or_default();
        self.field(main, "timeout", "Timeout in seconds", &timeout);
        button.expand(open);
        *self.advanced.borrow_mut() = Some(button);
    }
    pub fn value(&self, hotkey: Option<String>) -> Result<Value, String> {
        if self
            .snippet
            .borrow()
            .as_ref()
            .is_some_and(|snippet| snippet.is_open())
        {
            return Err("Finish or cancel link editing before saving the snippet.".into());
        }
        let mut value = self.base.borrow().clone();
        if self.application.borrow().is_some() && self.app_changed.get() {
            let id = self.app_value.borrow();
            if id.is_empty() {
                value
                    .as_object_mut()
                    .ok_or("Editor unavailable")?
                    .remove("applicationID");
            } else {
                value["applicationID"] = json!(&*id);
            }
        }
        for field in self.fields.borrow().iter() {
            let text = field.input.stringValue().to_string();
            match field.key {
                "autoQuitMinutes" => {
                    let minutes = text.trim().parse::<u32>()
                        .ok()
                        .filter(|minutes| *minutes > 0)
                        .ok_or("Auto Quit minutes must be a positive whole number (1–4294967295).")?;
                    value["_autoQuit"]["minutes"] = json!(minutes);
                    let on = self.auto_quit.state() == NSControlStateValueOn;
                    value["_autoQuit"]["enabled"] = json!(on);
                    // Enabling is the consent (see the note under the box).
                    // Turning it off keeps an earlier consent as it was.
                    if on {
                        value["_autoQuit"]["allowUnverifiedActivity"] = json!(true);
                    }
                }
                "aliases" => {
                    let original = value["aliases"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    if text == original {
                        continue;
                    }
                    value["aliases"] = json!(text
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>())
                }
                "timeout" => {
                    if text.trim().is_empty() {
                        value.as_object_mut().unwrap().remove("timeout");
                    } else {
                        let n = text
                            .trim()
                            .parse::<f64>()
                            .map_err(|_| "Timeout must be a number of seconds.")?;
                        if !n.is_finite() {
                            return Err("Timeout must be a finite number of seconds.".into());
                        }
                        value["timeout"] = json!(n);
                    }
                }
                "keyword" | "applicationID" | "inputPrompt" => {
                    if value[field.key].as_str() == Some(text.as_str()) {
                        continue;
                    }
                    if text.is_empty() {
                        value.as_object_mut().unwrap().remove(field.key);
                    } else {
                        value[field.key] = json!(text);
                    }
                }
                "title" if value["kind"] == "app" => {
                    // Keep the stored title when only invisible marks differ.
                    let stored = value["title"].as_str().unwrap_or("");
                    if rustcast_core::clean_title(stored) != text {
                        value["title"] = json!(rustcast_core::clean_title(&text));
                    }
                }
                _ => value[field.key] = json!(text),
            }
        }
        if value["kind"] == "snippet" {
            value["target"] = json!(self.text.string().to_string());
            let index = self.output.indexOfSelectedItem();
            if index == 0 {
                if value["snippetOutput"].as_str() != Some("plain") {
                    value.as_object_mut().unwrap().remove("snippetOutput");
                }
            } else {
                value["snippetOutput"] = json!(if index == 1 { "teams" } else { "html" });
            }
        }
        if value["kind"] == "script" {
            value["arguments"] = json!(self
                .arguments
                .borrow()
                .iter()
                .map(|t| t.string().to_string())
                .collect::<Vec<_>>());
        }
        if let Some(hotkey) = hotkey {
            value["hotkey"] = json!(hotkey);
        } else {
            value.as_object_mut().unwrap().remove("hotkey");
        }
        // Preserve absent default Enabled unless the checkbox actually changes.
        let enabled = self.enabled.state() == NSControlStateValueOn;
        if enabled != (value["enabled"] != false) {
            value["enabled"] = json!(enabled);
        }
        Ok(value)
    }
    pub fn set_enabled(&self, enabled: bool) {
        if !enabled {
            self.app_list.dismiss(false);
        }
        self.edit_enabled.set(enabled);
        self.controls_enabled(enabled && !self.app_list.is_open());
    }
    fn controls_enabled(&self, enabled: bool) {
        let owner_enabled = enabled;
        if let Some(snippet) = self.snippet.borrow().as_ref() {
            snippet.enabled(enabled);
        }
        let enabled = enabled && !self.link_open();
        if let Some(menu) = self.placeholders.borrow().as_ref() {
            menu.ivars().popup.setEnabled(enabled);
            menu.ivars().popup.setHidden(self.link_open());
        }
        if let Some(b) = self.application.borrow().as_ref() {
            b.setEnabled(enabled && !self.app_pending.get());
        }
        for f in self.fields.borrow().iter() {
            f.input.setEnabled(enabled);
        }
        // The hidden source view remains the native undo/edit engine for the
        // link form. Visible parent inputs are locked independently below.
        self.text.setEditable(owner_enabled);
        self.output.setEnabled(enabled);
        self.enabled.setEnabled(enabled);
        self.auto_quit.setEnabled(enabled);
        self.auto_quit_risk.setEnabled(enabled);
        self.add_argument.setEnabled(enabled);
        if let Some(button) = self.advanced.borrow().as_ref() {
            button.setEnabled(enabled);
        }
        for t in self.arguments.borrow().iter() {
            t.setEditable(enabled);
        }
        for b in self.remove_arguments.borrow().iter() {
            b.setEnabled(enabled);
        }
    }
    pub fn accessibility_text(&self) -> Vec<String> {
        if self.app_list.is_open() {
            return self.app_list.accessibility_text();
        }
        let mut result = vec![];
        if let Some(b) = self.application.borrow().as_ref() {
            if let Some(name) = (&**b as &NSView).accessibilityLabel() {
                result.push(name.to_string());
            }
        }
        for field in self.fields.borrow().iter() {
            if field.input.isHidden() {
                continue;
            }
            if let Some(name) = field.input.accessibilityLabel() {
                result.push(name.to_string());
            }
        }
        if self.base.borrow()["kind"] == "input" {
            if let Some(name) = self.text.accessibilityLabel() {
                result.push(name.to_string());
            }
            result.extend(self.page.note("input"));
        }
        if self.base.borrow()["kind"] == "snippet" {
            if let Some(snippet) = self.snippet.borrow().as_ref() {
                result.extend(snippet.accessibility());
            }
            for view in [&*self.text as &NSView, &*self.output as &NSView] {
                if let Some(name) = view.accessibilityLabel() {
                    result.push(name.to_string());
                }
            }
        }
        for arg in self.arguments.borrow().iter() {
            if arg.enclosingScrollView().is_some_and(|s| s.isHidden()) {
                continue;
            }
            if let Some(name) = arg.accessibilityLabel() {
                result.push(name.to_string());
            }
        }
        for button in self
            .remove_arguments
            .borrow()
            .iter()
            .map(|b| &**b)
            .chain([&*self.enabled, &*self.auto_quit, &*self.auto_quit_risk, &*self.add_argument])
        {
            if unsafe { button.superview() }.is_some() && !button.isHidden() {
                if let Some(name) = (button as &NSView).accessibilityLabel() {
                    result.push(name.to_string());
                }
            }
        }
        if self.advanced.borrow().is_some() {
            result.push("Advanced".into());
        }
        result
    }
    pub fn screen_text(&self) -> Vec<String> {
        if self.app_list.is_open() {
            return self.app_list.visible_text();
        }
        let mut result = vec![];
        let clip = self.scroll.contentView();
        let viewport = self
            .document
            .convertRect_fromView(clip.bounds(), Some(&clip));
        for child in self.document.subviews().to_vec() {
            let frame = child.frame();
            if child.isHidden()
                || frame.origin.x + frame.size.width <= viewport.origin.x
                || frame.origin.y + frame.size.height <= viewport.origin.y
                || frame.origin.x >= viewport.origin.x + viewport.size.width
                || frame.origin.y >= viewport.origin.y + viewport.size.height
            {
                continue;
            }
            if let Some(field) = child.downcast_ref::<NSTextField>() {
                result.push(field.stringValue().to_string());
            } else if let Some(popup) = child.downcast_ref::<NSPopUpButton>() {
                if let Some(title) = popup.titleOfSelectedItem() {
                    result.push(title.to_string());
                }
            } else if let Some(button) = child.downcast_ref::<NSButton>() {
                result.push(button.title().to_string());
            } else if let Some(scroll) = child.downcast_ref::<NSScrollView>() {
                if let Some(text) = scroll
                    .documentView()
                    .and_then(|v| v.downcast::<NSTextView>().ok())
                {
                    result.push(text.string().to_string());
                }
            }
        }
        result
    }
}
