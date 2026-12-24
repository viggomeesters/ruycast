//! Up to three values in the search row, after the name of the command that
//! asks for them: text, a password, or one of a few options. The values stay
//! here until they are run; the runtime only learns them then.
use crate::native::Controller;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSString};
use ruycast_native::components::{rect, FocusButton, Shape};
use ruycast_native::form_parts as parts;
use ruycast_native::template_form::Fields;
use ruycast_native::templates::Field;
use ruycast_native::theme::{size, space};
use std::cell::{Cell, RefCell};

/// What stands for a password wherever values are read.
const HIDDEN: &str = "••••";

struct ChoiceState {
    index: usize,
    title: String,
    options: Vec<String>,
    value: RefCell<String>,
    keys: Weak<Keys>,
}
define_class!(
    // SAFETY: a button that draws itself and answers a few keys; no Drop.
    #[unsafe(super = FocusButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ChoiceState]
    struct Choice;
    impl Choice {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { parts::draw_choice(self, None, &self.ivars().title); }
        #[unsafe(method(keyDown:))]
        fn key(&self, event: &NSEvent) {
            let state = self.ivars();
            let Some(keys) = state.keys.load() else { return };
            let back = event.modifierFlags().contains(NSEventModifierFlags::Shift);
            match event.keyCode() {
                48 => keys.step(state.index, back),
                36 | 76 => if !event.isARepeat() { keys.run() },
                53 => keys.cancel(),
                49 => self.open(),
                125 => self.turn(1),
                126 => self.turn(-1),
                _ => self.jump(&event.charactersIgnoringModifiers().map(|text| text.to_string()).unwrap_or_default()),
            }
        }
        #[unsafe(method(openChoices:))]
        fn open_action(&self, _: Option<&NSObject>) { self.open(); }
        #[unsafe(method(chooseOption:))]
        fn choose_action(&self, item: &NSMenuItem) {
            if let Some(value) = usize::try_from(item.tag()).ok().and_then(|index| self.ivars().options.get(index)) {
                self.choose(value.clone());
            }
        }
    }
);
impl Choice {
    fn new(main: MainThreadMarker, fields: &Fields, index: usize, keys: &Keys) -> Retained<Self> {
        let field = &fields.0[index];
        // The same text can be written in more than one way.
        let default = NSString::from_str(&field.default_value).precomposedStringWithCanonicalMapping().to_string();
        let value = fields.option_index(index, &default).and_then(|at| field.options.get(at)).cloned().unwrap_or_default();
        let options = field.options.clone();
        let state = ChoiceState { index, title: field.title(), options, value: RefCell::new(String::new()), keys: Weak::from(keys) };
        let button = Self::alloc(main).set_ivars(state);
        let button: Retained<Self> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., 80., size::CONTROL)] };
        button.setBordered(false);
        button.setFocusRingType(NSFocusRingType::None);
        button.setAccessibilityRole(Some(unsafe { NSAccessibilityPopUpButtonRole }));
        button.setAccessibilityLabel(Some(&NSString::from_str(&button.ivars().title)));
        unsafe {
            button.setTarget(Some(&button));
            button.setAction(Some(sel!(openChoices:)));
        }
        button.show(value);
        button
    }
    fn show(&self, value: String) {
        self.setTitle(&NSString::from_str(&value));
        unsafe { self.setAccessibilityValue(Some(&NSString::from_str(&value))) };
        *self.ivars().value.borrow_mut() = value;
        NSView::setNeedsDisplay(self, true);
    }
    fn choose(&self, value: String) {
        if !self.isEnabled() {
            return;
        }
        self.show(value);
        unsafe { NSAccessibilityPostNotification(self, NSAccessibilityValueChangedNotification) };
        if let Some(keys) = self.ivars().keys.load() {
            keys.edited();
        }
    }
    fn at(&self) -> Option<usize> {
        let value = self.ivars().value.borrow();
        self.ivars().options.iter().position(|option| option == &*value)
    }
    fn turn(&self, by: isize) {
        let options = &self.ivars().options;
        let next = self.at().map_or(0, |at| at.saturating_add_signed(by).min(options.len().saturating_sub(1)));
        if let Some(value) = options.get(next) {
            self.choose(value.clone());
        }
    }
    /// The next option that starts with what was typed.
    fn jump(&self, typed: &str) {
        let typed = rustcast_core::normalized(typed);
        if typed.is_empty() {
            return;
        }
        let options = &self.ivars().options;
        let from = self.at().map_or(0, |at| at + 1);
        let found = (from..options.len()).chain(0..from.min(options.len())).find(|&index| rustcast_core::normalized(&options[index]).starts_with(&typed));
        if let Some(index) = found {
            self.choose(options[index].clone());
        }
    }
    fn open(&self) {
        let shown = self.ivars().keys.load().and_then(|keys| keys.owner()).is_some_and(|owner| !owner.settings_hidden());
        if !self.isEnabled() || !shown {
            return;
        }
        let main = self.mtm();
        let menu = NSMenu::new(main);
        menu.setAutoenablesItems(false);
        for (index, option) in self.ivars().options.iter().enumerate() {
            let title = if option.is_empty() { parts::NONE } else { option };
            let item = NSMenuItem::new(main);
            item.setTitle(&NSString::from_str(title));
            item.setTag(index as isize);
            unsafe {
                item.setTarget(Some(self));
                item.setAction(Some(sel!(chooseOption:)));
            }
            if self.at() == Some(index) {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        let current = self.at().and_then(|index| menu.itemAtIndex(index as isize));
        menu.popUpMenuPositioningItem_atLocation_inView(current.as_deref(), NSPoint::new(0., 0.), Some(self));
    }
}
enum Slot {
    Text(Retained<NSTextField>),
    Choice(Retained<Choice>),
}
impl Slot {
    fn view(&self) -> &NSView {
        match self {
            Self::Text(field) => field,
            Self::Choice(button) => button,
        }
    }
    fn value(&self) -> String {
        match self {
            Self::Text(field) => {
                // Takes over what is being typed; a password editor does not tell it.
                field.validateEditing();
                field.stringValue().to_string()
            }
            Self::Choice(button) => button.ivars().value.borrow().clone(),
        }
    }
    fn control(&self) -> &NSControl {
        match self {
            Self::Text(field) => field,
            Self::Choice(button) => button,
        }
    }
}
#[derive(Default)]
struct KeysState {
    owner: RefCell<Option<Weak<Controller>>>,
    slots: RefCell<Vec<Slot>>,
    focus: Cell<usize>,
}
define_class!(
    // SAFETY: a delegate without a Drop implementation; main thread only.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = KeysState]
    struct Keys;
    unsafe impl NSObjectProtocol for Keys {}
    unsafe impl NSControlTextEditingDelegate for Keys {
        #[unsafe(method(controlTextDidBeginEditing:))]
        fn began(&self, note: &NSNotification) {
            let field = note.object().and_then(|object| object.downcast::<NSTextField>().ok());
            if let Some(field) = &field {
                self.ivars().focus.set(field.tag() as usize);
            }
            let secret = field.as_ref().is_some_and(|field| field.downcast_ref::<NSSecureTextField>().is_some());
            if let Some(text) = field.and_then(|field| field.currentEditor()).and_then(|editor| editor.downcast::<NSTextView>().ok()) {
                // A password does not stay behind in the undo list.
                text.setAllowsUndo(!secret);
            }
        }
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, _: &NSNotification) { self.edited(); }
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, control: &NSControl, text: &NSTextView, selector: Sel) -> bool { self.handle(control, text, selector) }
    }
    unsafe impl NSTextFieldDelegate for Keys {}
);
impl Keys {
    fn handle(&self, control: &NSControl, text: &NSTextView, selector: Sel) -> bool {
        let marked: bool = unsafe { msg_send![text, hasMarkedText] };
        if marked {
            return false;
        }
        if selector == sel!(insertNewline:) {
            if !self.owner().is_some_and(|owner| owner.repeats()) {
                self.run();
            }
        } else if selector == sel!(insertTab:) || selector == sel!(insertBacktab:) {
            self.step(control.tag() as usize, selector == sel!(insertBacktab:));
        } else if selector == sel!(cancelOperation:) {
            self.cancel();
        } else {
            // There is no list to move in.
            return selector == sel!(moveDown:) || selector == sel!(moveUp:);
        }
        true
    }
    fn owner(&self) -> Option<Retained<Controller>> {
        self.ivars().owner.borrow().as_ref().and_then(Weak::load)
    }
    fn run(&self) {
        if let Some(owner) = self.owner() {
            owner.run_arguments();
        }
    }
    fn cancel(&self) {
        if let Some(owner) = self.owner() {
            owner.cancel_editor();
        }
    }
    fn edited(&self) {
        if let Some(owner) = self.owner() {
            owner.arguments_edited();
        }
    }
    /// To the next or previous field; the last one leads back to the first.
    fn step(&self, from: usize, back: bool) {
        let count = self.ivars().slots.borrow().len().max(1);
        self.focus(if back { (from + count - 1) % count } else { (from + 1) % count });
    }
    fn focus(&self, index: usize) {
        let control = {
            let slots = self.ivars().slots.borrow();
            let Some(slot) = slots.get(index) else { return };
            slot.view().retain_view()
        };
        self.ivars().focus.set(index);
        if let Some(window) = control.window() {
            window.makeFirstResponder(Some(&control));
        }
    }
}
trait RetainView {
    fn retain_view(&self) -> Retained<NSView>;
}
impl RetainView for NSView {
    fn retain_view(&self) -> Retained<NSView> {
        objc2::Message::retain(self)
    }
}

pub struct Strip {
    pub view: Retained<Shape>,
    keys: Retained<Keys>,
    shown: RefCell<Option<(u64, Fields)>>,
}
impl Strip {
    pub fn new(main: MainThreadMarker) -> Self {
        let view = Shape::group(main, rect(0., 0., size::LAUNCHER_WIDTH, size::CONTROL));
        view.setHidden(true);
        let keys = Keys::alloc(main).set_ivars(KeysState::default());
        let keys = unsafe { msg_send![super(keys), init] };
        Self { view, keys, shown: RefCell::new(None) }
    }
    pub fn bind(&self, owner: &Controller) {
        *self.keys.ivars().owner.borrow_mut() = Some(Weak::from(owner));
    }
    pub fn cleanup(&self) {
        self.retire();
        self.keys.ivars().owner.borrow_mut().take();
    }
    pub fn visible(&self) -> bool {
        !self.view.isHidden()
    }
    /// `resumed` is the token under which these fields were shown before
    /// another editor took their place.
    pub fn show(&self, token: u64, resumed: Option<u64>, fields: &Fields, enabled: bool) {
        let known = self.shown.borrow().as_ref().map(|(token, _)| *token);
        let fresh = known != Some(token);
        if fresh {
            if known.is_none() || known != resumed {
                self.build(fields, |_| None);
            } else if let Some((_, before)) = self.shown.take().filter(|(_, before)| before != fields) {
                // The command was changed: only what still fits stays filled in.
                let values = self.values();
                self.build(fields, |field| before.0.iter().zip(&values).find(|(old, _)| old.same_question(field)).map(|(_, value)| value.clone()));
            }
            *self.shown.borrow_mut() = Some((token, fields.clone()));
        }
        let again = self.view.isHidden();
        self.view.setHidden(false);
        let was = self.enable(enabled);
        if enabled && (fresh || again || !was) {
            self.focus(if fresh { self.missing().unwrap_or(0) } else { self.keys.ivars().focus.get() });
        }
    }
    /// Keeps the values for when the fields come back.
    pub fn hide(&self) {
        self.view.setHidden(true);
    }
    pub fn retire(&self) {
        self.hide();
        self.shown.borrow_mut().take();
        for slot in self.keys.ivars().slots.borrow_mut().drain(..) {
            if let Slot::Text(field) = &slot {
                unsafe { field.setDelegate(None) };
                field.setStringValue(ns_string!(""));
            }
            slot.view().removeFromSuperview();
        }
        self.keys.ivars().focus.set(0);
    }
    /// `filled` can give a field another value than its default.
    fn build(&self, fields: &Fields, filled: impl Fn(&Field) -> Option<String>) {
        self.retire();
        let main = self.view.mtm();
        for (index, field) in fields.0.iter().enumerate() {
            let value = filled(field);
            let slot = if field.options.is_empty() || field.secret {
                let title = field.title();
                let text = if field.secret { parts::secret_field(main, &title) } else { parts::field(main, &title, &field.default_value, Some(&title)) };
                if field.secret {
                    text.setStringValue(&NSString::from_str(&field.default_value));
                }
                if let Some(value) = &value {
                    text.setStringValue(&NSString::from_str(value));
                }
                text.setTag(index as isize);
                text.setToolTip(Some(&NSString::from_str(&field.title())));
                unsafe { text.setDelegate(Some(ProtocolObject::from_ref(&*self.keys))) };
                Slot::Text(text)
            } else {
                let choice = Choice::new(main, fields, index, &self.keys);
                if let Some(value) = value.filter(|value| field.options.contains(value)) {
                    choice.show(value);
                }
                Slot::Choice(choice)
            };
            self.view.addSubview(slot.view());
            self.keys.ivars().slots.borrow_mut().push(slot);
        }
        self.layout();
    }
    pub fn place(&self, frame: NSRect) {
        if self.view.frame() != frame {
            self.view.setFrame(frame);
            self.layout();
        }
    }
    fn layout(&self) {
        let slots = self.keys.ivars().slots.borrow();
        let count = slots.len().max(1) as f64;
        let width = ((self.view.frame().size.width - (count - 1.) * space::S) / count).floor().max(1.);
        for (index, slot) in slots.iter().enumerate() {
            slot.view().setFrame(rect(index as f64 * (width + space::S), 0., width, size::CONTROL));
        }
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.enable(enabled);
    }
    fn enable(&self, enabled: bool) -> bool {
        let slots = self.keys.ivars().slots.borrow();
        let before = slots.iter().all(|slot| slot.control().isEnabled());
        for slot in slots.iter().filter(|_| !enabled) {
            // A field that is switched off drops what was being typed.
            slot.value();
        }
        for slot in slots.iter() {
            if slot.control().isEnabled() != enabled {
                slot.control().setEnabled(enabled);
            }
        }
        before
    }
    pub fn focus(&self, index: usize) {
        self.keys.focus(index);
    }
    fn values(&self) -> Vec<String> {
        self.keys.ivars().slots.borrow().iter().map(Slot::value).collect()
    }
    pub fn missing(&self) -> Option<usize> {
        let shown = self.shown.borrow();
        shown.as_ref()?.1.missing(self.values().iter().map(String::as_str))
    }
    /// The name of a field, for the message that it is missing.
    pub fn name(&self, index: usize) -> Option<String> {
        self.shown.borrow().as_ref().and_then(|(_, fields)| Some(fields.0.get(index)?.label.clone()))
    }
    pub fn capture(&self) -> Vec<(String, String)> {
        let shown = self.shown.borrow();
        let Some((_, fields)) = shown.as_ref() else { return vec![] };
        fields.0.iter().map(|field| field.id.clone()).zip(self.values()).collect()
    }
    /// The values for the full form, when it shows the same fields.
    pub fn values_for(&self, token: u64) -> Option<Vec<String>> {
        let same = self.shown.borrow().as_ref().is_some_and(|(shown, _)| *shown == token);
        same.then(|| self.values())
    }
    pub fn keeps(&self, token: Option<u64>) -> bool {
        token.is_some() && self.shown.borrow().as_ref().map(|(shown, _)| *shown) == token
    }
    /// What can be read: the names and values, but no password.
    pub fn text(&self) -> Vec<String> {
        if !self.visible() {
            return vec![];
        }
        let shown = self.shown.borrow();
        let Some((_, fields)) = shown.as_ref() else { return vec![] };
        fields.0.iter().zip(self.values()).flat_map(|(field, value)| {
            let value = if field.secret && !value.is_empty() { HIDDEN.into() } else { value };
            [field.title(), value]
        }).collect()
    }
    #[cfg(feature = "test-tools")]
    fn undo(&self) -> Option<bool> {
        let slots = self.keys.ivars().slots.borrow();
        let Slot::Text(field) = slots.get(self.keys.ivars().focus.get())? else { return None };
        Some(field.currentEditor()?.downcast::<NSTextView>().ok()?.allowsUndo())
    }
    #[cfg(feature = "test-tools")]
    pub fn inspect(&self) -> serde_json::Value {
        let shown = self.shown.borrow();
        let secure = self.keys.ivars().slots.borrow().iter().map(|slot| match slot {
            Slot::Text(field) => field.downcast_ref::<NSSecureTextField>().is_some(),
            Slot::Choice(_) => false,
        }).collect::<Vec<_>>();
        serde_json::json!({
            "visible":self.visible(),"token":shown.as_ref().map(|(token,_)|*token),"names":shown.as_ref().map(|(_,fields)|fields.0.iter().map(|field|field.title()).collect::<Vec<_>>()),
            "values":self.values(),"secure":secure,"focus":self.keys.ivars().focus.get(),"undo":self.undo(),"enabled":self.keys.ivars().slots.borrow().iter().all(|slot|slot.control().isEnabled()),
        })
    }
    #[cfg(feature = "test-tools")]
    pub fn type_text(&self, index: usize, value: &str) -> Result<(), String> {
        self.focus(index);
        let field = match self.keys.ivars().slots.borrow().get(index) {
            Some(Slot::Text(field)) => field.clone(),
            _ => return Err("Not a text field".into()),
        };
        let editor = field.currentEditor().and_then(|editor| editor.downcast::<NSTextView>().ok()).ok_or("The field is not edited")?;
        let all = objc2_foundation::NSRange::new(0, editor.string().length());
        unsafe { let _: () = msg_send![&*editor, insertText: &*NSString::from_str(value), replacementRange: all]; }
        Ok(())
    }
}
/// The room of the fields in the search row, level with the scope name.
pub fn frame([x, _, width, _]: [f64; 4], [_, y, _, height]: [f64; 4]) -> NSRect {
    rect(x, y, width, height)
}
