//! The "Insert Placeholder" popup of the snippet, quicklink and script editors.
use crate::native_snippet_editor::guard;
use objc2::rc::{Retained, Weak};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSObject, NSObjectProtocol, NSRange, NSSize, NSString};
use ruycast_native::components::{button_width, Popup};
use ruycast_native::form_parts::FormField;
use ruycast_native::theme::{size, space};
use rustcast_core::placeholder_check::{blank, Sample, SAMPLES};

pub(crate) enum Into {
    Field(Weak<NSTextField>),
    Text(Weak<NSTextView>),
    /// The argument of a script that was typed in last.
    Argument(std::rc::Rc<dyn Fn() -> Option<Retained<NSTextView>>>),
}
pub(crate) struct State {
    into: Into,
    samples: Vec<&'static Sample>,
    pub popup: Retained<Popup>,
}
const TITLE: &str = "Insert Placeholder";
define_class!(
    // SAFETY: an action target without a Drop implementation; main thread only.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    pub(crate) struct Placeholders;
    unsafe impl NSObjectProtocol for Placeholders {}
    impl Placeholders {
        #[unsafe(method(insertPlaceholder:))]
        fn insert_action(&self, _: Option<&NSObject>) {
            guard(|| {
                // The first item is the title of the popup itself.
                let index = self.ivars().popup.indexOfSelectedItem();
                if let Some(sample) = usize::try_from(index - 1).ok().and_then(|index| self.ivars().samples.get(index)) {
                    self.insert(sample.text);
                }
            });
        }
    }
);
impl Placeholders {
    pub fn new(main: MainThreadMarker, into: Into, kind: &str) -> Retained<Self> {
        let samples: Vec<_> = SAMPLES.iter().filter(|sample| sample.suits(kind)).collect();
        let titles: Vec<_> = samples.iter().map(|sample| format!("{}   {}", sample.title, sample.text)).collect();
        let titles: Vec<_> = std::iter::once(TITLE).chain(titles.iter().map(String::as_str)).collect();
        let popup = Popup::new(main, TITLE, &titles, true);
        popup.setFrameSize(NSSize::new(button_width(TITLE, "") + space::L, size::CONTROL));
        popup.setToolTip(Some(&NSString::from_str("Placeholders are filled in when the command runs.")));
        let menu = Self::alloc(main).set_ivars(State { into, samples, popup });
        let menu: Retained<Self> = unsafe { msg_send![super(menu), init] };
        // SAFETY: the editor retires this target before it goes away.
        unsafe {
            menu.ivars().popup.setTarget(Some(&menu));
            menu.ivars().popup.setAction(Some(sel!(insertPlaceholder:)));
        }
        menu
    }
    /// Where the user types now, or typed last; at the end of a text that had
    /// no cursor yet.
    fn editor(&self) -> Option<Retained<NSTextView>> {
        match &self.ivars().into {
            Into::Text(text) => {
                let text = text.load()?;
                text.window()?.makeFirstResponder(Some(&text));
                Some(text)
            }
            Into::Argument(find) => {
                let text = find()?;
                text.window()?.makeFirstResponder(Some(&text));
                Some(text)
            }
            Into::Field(field) => {
                let field = field.load().filter(|field| field.isEnabled())?;
                let open = field.currentEditor();
                let editor = open.clone().or_else(|| {
                    field.window()?.makeFirstResponder(Some(&field));
                    field.currentEditor()
                })?;
                let text = editor.downcast::<NSTextView>().ok()?;
                if open.is_none() {
                    text.setAllowsUndo(true);
                    let length = text.string().length();
                    let last = field.downcast_ref::<FormField>().and_then(FormField::last_selection);
                    text.setSelectedRange(last.filter(|range| range.end() <= length).unwrap_or(NSRange::new(length, 0)));
                }
                Some(text)
            }
        }
    }
    pub fn insert(&self, value: &str) {
        let Some(text) = self.editor().filter(|text| text.isEditable()) else { return };
        let marked: bool = unsafe { msg_send![&*text, hasMarkedText] };
        if marked {
            return;
        }
        let range = text.selectedRange();
        // One step to undo, apart from the typing around it.
        text.breakUndoCoalescing();
        // SAFETY: the range is the editor's own selection.
        unsafe { let _: () = msg_send![&*text, insertText: &*NSString::from_str(value), replacementRange: range]; }
        text.breakUndoCoalescing();
        // The samples are ASCII: a byte is one UTF-16 unit.
        if let Some(part) = blank(value) {
            text.setSelectedRange(NSRange::new(range.location + part.start, part.len()));
        }
    }
    pub fn retire(&self) {
        // SAFETY: clears the target that `new` set.
        unsafe {
            self.ivars().popup.setTarget(None);
            self.ivars().popup.setAction(None);
        }
        self.ivars().popup.removeFromSuperview();
    }
}
