//! Clipboard preferences. Host supplies revision-guarded full-settings save and
//! pause callbacks; edited values remain local until Save.
use objc2::{
    define_class, msg_send, rc::Retained, sel, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2::Message;
use objc2_foundation::{NSObject, NSPoint, NSRange, NSRect, NSSize, NSString};
use ruycast_native::components::{self as ui, rect};
use ruycast_native::theme::{radius, size, space, Type};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
/// Six lines of text in their box.
const EXCLUDED: f64 = 6. * Type::Body.line() + 2. * space::S;
const IMAGES: &str = "Find Text in Images";
const JOIN: &str = "Join Copies";
/// A new value, or what is wrong with what was typed.
type Save = Rc<dyn Fn(u64, Result<Value, String>)>;
define_class!(
 #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly]
 struct Toggle;
 impl Toggle {
  #[unsafe(method_id(accessibilityValue))]
  fn value(&self)->Retained<objc2_foundation::NSNumber>{objc2_foundation::NSNumber::numberWithBool(self.state()==NSControlStateValueOn)}
  #[unsafe(method(drawRect:))]
  fn draw(&self,_:NSRect){ui::draw_switch(self);}
 }
);
/// A number field, the setting it changes and the size of its unit.
struct Number {
    key: &'static str,
    default: i64,
    unit: i64,
    field: Retained<NSTextField>,
}
/// Setting, name, explanation, default and unit.
type NumberText = (&'static str, &'static str, &'static str, i64, i64);
const NUMBERS: [NumberText; 5] = [
    ("limit", "Saved Items", "The oldest items go first. At most 1000.", 200, 1),
    ("retentionDays", "Days to Keep", "At most 365.", 30, 1),
    ("maxTextBytes", "Largest Text (KB)", "Longer texts are not saved. At most 1000.", 100_000, 1000),
    ("maxAssetBytes", "Largest Image (MB)", "Larger images are not saved. At most 100.", 15_000_000, 1_000_000),
    ("maxTotalAssetBytes", "Space for Images (MB)", "The oldest unpinned images go first. At most 1000.", 100_000_000, 1_000_000),
];
impl Number {
    fn show(&self, value: &Value) {
        self.field.setIntegerValue((value[self.key].as_i64().unwrap_or(self.default) / self.unit) as isize);
    }
    /// Writes only a number that was changed: a value between two units, or
    /// the absence of an optional one, stays as it is.
    fn save(&self, name: &str, value: &mut Value) -> Result<(), String> {
        let shown = value[self.key].as_i64().unwrap_or(self.default) / self.unit;
        let typed = whole_number(name, &self.field.stringValue().to_string())?;
        if typed != shown {
            value[self.key] = json!(typed.saturating_mul(self.unit));
        }
        Ok(())
    }
}
/// "1.5" and "1.000" mean different things to different people: ask again.
fn whole_number(name: &str, text: &str) -> Result<i64, String> {
    let text = text.trim();
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits).ok_or_else(|| format!("{name}: type a whole number without dots or commas, such as 1000."))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_whole_numbers_are_taken() {
        assert_eq!(whole_number("Saved Items", " 250 "), Ok(250));
        for text in ["", "1.5", "1.000", "1,000", "-1", "+5", "ten", "99999999999999999999"] {
            assert!(whole_number("Saved Items", text).unwrap_err().starts_with("Saved Items: type a whole number"), "{text}");
        }
    }
}
struct Binding {
    revision: u64,
    value: Value,
    save: Save,
    numbers: Rc<[Number; 5]>,
    excluded: Retained<NSTextView>,
    enabled: Retained<Toggle>,
    images: Retained<Toggle>,
    join: Retained<Toggle>,
}
/// Absent means on, so only a change is written.
fn reads_images(value: &Value) -> bool {
    value["recognizeText"] != false
}
define_class!(
 #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly] #[ivars=RefCell<Option<Binding>>]
 struct SaveButton;
 impl SaveButton {
  #[unsafe(method(drawRect:))]
  fn draw(&self,_:NSRect){ui::draw_button(self,ui::Emphasis::Primary,"");}
  #[unsafe(method(invoke:))]
  fn invoke(&self,_:Option<&NSObject>){if let Some(b)=self.ivars().borrow().as_ref(){let mut value=b.value.clone();value["enabled"]=json!(b.enabled.state()==NSControlStateValueOn);let images=b.images.state()==NSControlStateValueOn;if images!=reads_images(&value){value["recognizeText"]=json!(images);}let join=b.join.state()==NSControlStateValueOn;if join!=(value["joinCopies"]==true){value["joinCopies"]=json!(join);}for (number,text) in b.numbers.iter().zip(NUMBERS){if let Err(error)=number.save(text.1,&mut value){(b.save)(b.revision,Err(error));return;}}value["excludedApps"]=json!(b.excluded.string().to_string().lines().map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>());(b.save)(b.revision,Ok(value));}}
 }
);
define_class!(
 #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly] #[ivars=RefCell<Option<Rc<dyn Fn()>>>]
 struct ResumeButton;
 impl ResumeButton {
  #[unsafe(method(drawRect:))]
  fn draw(&self,_:NSRect){ui::draw_button(self,ui::Emphasis::Normal,"");}
  #[unsafe(method(invoke:))]
  fn invoke(&self,_:Option<&NSObject>){let callback=self.ivars().borrow().clone();if let Some(callback)=callback{callback();}}
 }
);
pub struct Preferences {
    saved: Retained<NSTextField>,
    resume: RefCell<Retained<ResumeButton>>,
    pub root: Retained<NSScrollView>,
    document: Retained<ui::Shape>,
    views: RefCell<Vec<Retained<NSView>>>,
    excluded_box: Retained<ui::Shape>,
    message: RefCell<String>,
    enabled: Retained<Toggle>,
    images: Retained<Toggle>,
    join: Retained<Toggle>,
    numbers: Rc<[Number; 5]>,
    excluded: Retained<NSTextView>,
    save: RefCell<Retained<SaveButton>>,
    paused: Cell<bool>,
    /// The width and the pause state that the rows were made for.
    laid_out: Cell<Option<(f64, bool)>>,
    revision: RefCell<Option<u64>>,
    authority: Cell<[u64; 3]>,
    #[cfg(feature = "test-tools")]
    retained: RefCell<Option<(Retained<SaveButton>, Retained<ResumeButton>)>>,
}
fn save_button(main: MainThreadMarker) -> Retained<SaveButton> {
    let b = SaveButton::alloc(main).set_ivars(RefCell::new(None));
    let b: Retained<SaveButton> = unsafe { msg_send![super(b),initWithFrame:rect(0.,0.,ui::button_width("Save", "") + space::XL,size::CONTROL)] };
    dress(&b, "Save", "Save");
    unsafe {
        b.setTarget(Some(&*b));
        b.setAction(Some(sel!(invoke:)));
    }
    b
}
fn resume_button(main: MainThreadMarker) -> Retained<ResumeButton> {
    let b = ResumeButton::alloc(main).set_ivars(RefCell::new(None));
    let b: Retained<ResumeButton> = unsafe { msg_send![super(b),initWithFrame:rect(0.,0.,ui::button_width("Resume Recording", ""),size::CONTROL)] };
    dress(&b, "Resume Recording", "Resume Recording");
    b.setHidden(true);
    unsafe {
        b.setTarget(Some(&*b));
        b.setAction(Some(sel!(invoke:)));
    }
    b
}
fn dress(button: &NSButton, title: &str, label: &str) {
    button.setTitle(&NSString::from_str(title));
    button.setAccessibilityLabel(Some(&NSString::from_str(label)));
    button.setBordered(false);
    button.setFocusRingType(NSFocusRingType::None);
}
impl Preferences {
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> Self {
        let (page, document) = crate::native_settings::page(main, parent, width, height);
        let [enabled, images, join] = ["Clipboard History", IMAGES, JOIN].map(|title| {
            let toggle = Toggle::alloc(main).set_ivars(());
            let toggle: Retained<Toggle> =
                unsafe { msg_send![super(toggle),initWithFrame:rect(0.,0.,size::SWITCH,size::CONTROL)] };
            toggle.setButtonType(NSButtonType::Switch);
            dress(&toggle, title, title);
            toggle
        });
        let numbers = NUMBERS.map(|(key, label, _, default, unit)| {
            let field = NSTextField::new(main);
            field.setAccessibilityLabel(Some(&NSString::from_str(label)));
            ui::dress_field(main, &field);
            field.setAlignment(NSTextAlignment::Right);
            field.setFrameSize(NSSize::new(80., size::CONTROL));
            Number { key, default, unit, field }
        });
        let excluded_box = ui::Shape::new(
            main,
            rect(0., 0., 100., EXCLUDED),
            ui::Paint { fill: Some(ui::Role::Raised), line: Some(ui::Role::Line), radius: radius::MENU },
        );
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(main), rect(space::S, space::S, 100. - 2. * space::S, EXCLUDED - 2. * space::S));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let excluded = NSTextView::new(main);
        excluded.setRichText(false);
        excluded.setDrawsBackground(false);
        excluded.setFont(Some(&ui::font(Type::Body)));
        excluded.setTextColor(Some(&ui::color(ui::Role::Ink)));
        excluded.setVerticallyResizable(true);
        excluded.setHorizontallyResizable(false);
        excluded.setMaxSize(NSSize::new(10_000., 10_000_000.));
        excluded.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        excluded.setAccessibilityLabel(Some(&NSString::from_str("Excluded Apps")));
        scroll.setDocumentView(Some(&excluded));
        excluded_box.addSubview(&scroll);
        Self {
            saved: ui::text(main, "", Type::Body, ui::Role::Muted),
            resume: RefCell::new(resume_button(main)),
            root: page,
            document,
            views: RefCell::default(),
            excluded_box,
            message: RefCell::default(),
            enabled,
            images,
            join,
            numbers: Rc::new(numbers),
            excluded,
            save: RefCell::new(save_button(main)),
            paused: Cell::new(false),
            laid_out: Cell::new(None),
            revision: RefCell::new(None),
            authority: Cell::new([0; 3]),
            #[cfg(feature = "test-tools")]
            retained: RefCell::new(None),
        }
    }
    pub fn authority(&self, authority: [u64; 3]) {
        if self.authority.replace(authority) == authority {
            return;
        }
        let old_save = self.save.borrow().clone();
        let old_resume = self.resume.borrow().clone();
        old_save.ivars().borrow_mut().take();
        old_resume.ivars().borrow_mut().take();
        unsafe {
            old_save.setTarget(None);
            old_save.setAction(None);
            old_resume.setTarget(None);
            old_resume.setAction(None);
        }
        old_save.setEnabled(false);
        old_resume.setEnabled(false);
        old_save.removeFromSuperview();
        old_resume.removeFromSuperview();
        *self.save.borrow_mut() = save_button(self.root.mtm());
        *self.resume.borrow_mut() = resume_button(self.root.mtm());
        self.laid_out.set(None);
        *self.revision.borrow_mut() = None;
        self.root.contentView().scrollToPoint(NSPoint::new(0., 0.));
    }
    pub fn apply(&self, value: Option<&Value>, revision: u64, busy: bool, save: Save) {
        self.root.setHidden(value.is_none());
        let Some(value) = value else {
            self.save.borrow().ivars().borrow_mut().take();
            self.resume.borrow().ivars().borrow_mut().take();
            *self.revision.borrow_mut() = None;
            return;
        };
        for toggle in [&self.enabled, &self.images, &self.join] {
            toggle.setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
        }
        for number in self.numbers.iter() {
            number.field.setAccessibilityRole(Some(unsafe { NSAccessibilityTextFieldRole }));
        }
        self.excluded
            .setAccessibilityRole(Some(unsafe { NSAccessibilityTextAreaRole }));
        self.save
            .borrow()
            .setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        self.resume
            .borrow()
            .setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        if *self.revision.borrow() != Some(revision) {
            self.enabled
                .setState(if value["enabled"].as_bool().unwrap_or(false) {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            self.images.setState(if reads_images(value) { NSControlStateValueOn } else { NSControlStateValueOff });
            self.join.setState(if value["joinCopies"] == true { NSControlStateValueOn } else { NSControlStateValueOff });
            for number in self.numbers.iter() {
                number.show(value);
            }
            self.excluded.setString(&NSString::from_str(
                &value["excludedApps"]
                    .as_array()
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default(),
            ));
            *self.revision.borrow_mut() = Some(revision);
        }
        self.enabled.setEnabled(!busy);
        self.images.setEnabled(!busy);
        self.join.setEnabled(!busy);
        for number in self.numbers.iter() {
            number.field.setEnabled(!busy);
        }
        self.excluded.setEditable(!busy);
        self.save.borrow().setEnabled(!busy);
        *self.save.borrow().ivars().borrow_mut() = Some(Binding {
            revision,
            value: value.clone(),
            save,
            numbers: self.numbers.clone(),
            excluded: self.excluded.clone(),
            enabled: self.enabled.clone(),
            images: self.images.clone(),
            join: self.join.clone(),
        });
    }
    pub fn recording(&self, count: usize, paused: bool, resume: Option<Rc<dyn Fn()>>) {
        let text = NSString::from_str(&format!("{count} saved items"));
        self.saved.setStringValue(&text);
        self.saved.setAccessibilityLabel(Some(&text));
        self.resume.borrow().setHidden(!paused);
        self.paused.set(paused);
        *self.resume.borrow().ivars().borrow_mut() = resume;
    }
    pub fn layout(&self, message: &str) {
        *self.message.borrow_mut() = message.into();
        let window = unsafe { self.root.superview() }
            .map(|v| v.bounds().size)
            .unwrap_or(NSSize::new(680., 480.));
        self.root.setFrame(crate::native_settings::page_frame(window, message));
        let state = Some((window.width, self.paused.get()));
        self.saved.sizeToFit();
        let own = self.saved.frame();
        // The count is on the right of its row and may change under the page.
        if let Some(row) = unsafe { self.saved.superview() } {
            self.saved.setFrameOrigin(NSPoint::new(row.frame().size.width - space::L - own.size.width, own.origin.y));
        }
        if self.laid_out.replace(state) == state {
            return;
        }
        // The rows are new ones, the fields in them are not: whoever is typing
        // goes on typing, at the same place.
        let editing = self.editing();
        for view in self.views.take() {
            view.removeFromSuperview();
        }
        let main = self.root.mtm();
        let mut page = crate::native_settings::Groups::new(main, &self.document, window.width);
        page.heading("History");
        let mut rows = vec![page.row("Clipboard History", "Text, images and files you copy stay on this Mac.", Some(&self.enabled))];
        if self.paused.get() {
            rows.push(page.row("Recording Is Paused", "New copies are not saved.", Some(&**self.resume.borrow())));
        }
        rows.push(page.row(IMAGES, "Search and copy the words in a copied image. macOS reads them on this Mac.", Some(&self.images)));
        rows.push(page.row(JOIN, "Press ⌘C twice to add a copy to the one before it. Undo takes them apart. Needs Accessibility.", Some(&self.join)));
        rows.push(page.row("In the History", "", Some(&self.saved)));
        page.card(&rows);
        page.heading("Limits");
        let rows: Vec<_> = NUMBERS
            .iter()
            .zip(self.numbers.iter())
            .map(|((_, title, help, ..), number)| page.row(title, help, Some(&number.field)))
            .collect();
        page.card(&rows);
        page.heading("Excluded Apps");
        let about = ui::paragraph(main, "Nothing is saved while one of these apps is in front. Write one bundle ID on each line.", Type::Secondary, ui::Role::Muted, page.width);
        page.add(&about, space::S);
        self.excluded_box.setFrameSize(NSSize::new(page.width, EXCLUDED));
        page.add(&self.excluded_box, space::L);
        page.add(&self.save.borrow(), space::XL);
        let height = page.y.max(self.root.contentSize().height);
        self.document.setFrame(rect(0., 0., window.width, height));
        self.views.replace(page.views);
        // The box may be all empty; a click anywhere in it starts the text.
        let inside = self.excluded.enclosingScrollView().map_or(NSSize::new(0., 0.), |scroll| scroll.contentSize());
        self.excluded.setMinSize(inside);
        self.excluded.setFrameSize(NSSize::new(inside.width, self.excluded.frame().size.height.max(inside.height)));
        if let (Some((view, selection)), Some(window)) = (editing, self.root.window()) {
            window.makeFirstResponder(Some(&view));
            let text = view.downcast_ref::<NSTextField>().and_then(|field| field.currentEditor())
                .or_else(|| view.downcast_ref::<NSText>().map(|text| text.retain()));
            if let Some(text) = text {
                text.setSelectedRange(selection);
            }
        }
    }
    /// The control with the keyboard, and the selection in it.
    fn editing(&self) -> Option<(Retained<NSView>, NSRange)> {
        let first = self.root.window()?.firstResponder()?.downcast::<NSView>().ok()?;
        let nothing = NSRange::new(0, 0);
        for view in self.controls() {
            if std::ptr::eq(&*view, &*first) {
                return Some((view.clone(), view.downcast_ref::<NSText>().map_or(nothing, |text| text.selectedRange())));
            }
            if let Some(editor) = view.downcast_ref::<NSTextField>().and_then(|field| field.currentEditor()) {
                let selection = editor.selectedRange();
                view.downcast_ref::<NSTextField>()?.validateEditing();
                return Some((view, selection));
            }
        }
        None
    }
    /// Every control from top to bottom.
    pub fn controls(&self) -> Vec<Retained<NSView>> {
        let mut order: Vec<Retained<NSView>> = vec![self.enabled.clone().into_super().into_super().into_super().into_super()];
        if self.paused.get() {
            order.push(self.resume.borrow().clone().into_super().into_super().into_super().into_super());
        }
        order.push(self.images.clone().into_super().into_super().into_super().into_super());
        order.push(self.join.clone().into_super().into_super().into_super().into_super());
        order.extend(self.numbers.iter().map(|number| number.field.clone().into_super().into_super()));
        order.push(self.excluded.clone().into_super().into_super());
        order.push(self.save.borrow().clone().into_super().into_super().into_super().into_super());
        order
    }
    pub fn cleanup(&self) {
        self.save.borrow().ivars().borrow_mut().take();
        self.resume.borrow().ivars().borrow_mut().take();
        self.root.setHidden(true);
        self.revision.borrow_mut().take();
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self, action: &str, y: f64, typed: &str) -> Result<Value, String> {
        match action {
            "resume" => unsafe {
                self.resume.borrow().performClick(None);
            },
            "save" => unsafe {
                self.save.borrow().performClick(None);
            },
            "type" => {
                let field = &self.numbers[0].field;
                if let Some(window) = self.root.window() {
                    window.makeFirstResponder(Some(field));
                }
                let editor = field.currentEditor().ok_or("The field is not being edited")?;
                editor.setString(&NSString::from_str(typed));
                editor.setSelectedRange(NSRange::new(y as usize, 0));
            }
            "retain" => {
                *self.retained.borrow_mut() =
                    Some((self.save.borrow().clone(), self.resume.borrow().clone()))
            }
            "stale" => {
                let retained = self.retained.borrow();
                let (save, resume) = retained.as_ref().ok_or("No retained clipboard controls")?;
                unsafe {
                    let _: () = msg_send![&**save,invoke:None::<&NSObject>];
                    let _: () = msg_send![&**resume,invoke:None::<&NSObject>];
                }
            }
            "scroll" => {
                let clip = self.root.contentView();
                let mut r = clip.bounds();
                r.origin.y = y;
                clip.scrollToPoint(clip.constrainBoundsRect(r).origin);
                self.root.reflectScrolledClipView(&clip);
            }
            _ => (),
        }
        let frame = |view: &NSView| {
            let f = view.frame();
            json!([f.origin.x, f.origin.y, f.size.width, f.size.height])
        };
        let save = self.save.borrow();
        let resume = self.resume.borrow();
        let controls=[&*self.enabled as &NSView,&*self.numbers[0].field as &NSView,&*self.numbers[1].field as &NSView,&*self.excluded as &NSView,&**save as &NSView,&**resume as &NSView,&*self.numbers[2].field as &NSView,&*self.numbers[3].field as &NSView,&*self.numbers[4].field as &NSView,&*self.images as &NSView,&*self.join as &NSView].iter().map(|v|json!({"role":NSAccessibility::accessibilityRole(*v).map(|s|s.to_string()),"value":NSAccessibility::accessibilityValue(*v).map(|value|{let text:Retained<NSString>=unsafe{msg_send![&*value,description]};text.to_string()}),"label":v.accessibilityLabel().map(|s|s.to_string()),"hidden":v.isHidden(),"frame":frame(v)})).collect::<Vec<_>>();
        let visible = save.visibleRect();
        Ok(
            json!({"excludedFrame":frame(&self.excluded),"excludedBox":frame(&self.excluded_box),"editing":self.editing().map(|(view,range)|json!([view.accessibilityLabel().map(|l|l.to_string()),range.location,range.length])),"layout":crate::native_settings::page_layout(&self.document),"text":self.text(),"accessibility":self.accessibility(),"authority":self.authority.get(),"scrollY":self.root.contentView().bounds().origin.y,"document":frame(&self.document),"viewport":frame(&self.root),"saveFrame":frame(&save),"saveVisibleRect":[visible.origin.x,visible.origin.y,visible.size.width,visible.size.height],"saveEnabled":save.isEnabled(),"controls":controls}),
        )
    }
    #[cfg(feature = "test-tools")]
    pub fn snapshot(&self, path: &std::path::Path) -> Result<(), String> {
        let bitmap = self
            .document
            .bitmapImageRepForCachingDisplayInRect(self.document.bounds())
            .ok_or("Clipboard preferences render unavailable")?;
        self.document
            .cacheDisplayInRect_toBitmapImageRep(self.document.bounds(), &bitmap);
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        }
        .ok_or("Clipboard preferences PNG unavailable")?;
        std::fs::write(path, unsafe { data.as_bytes_unchecked() }).map_err(|e| e.to_string())
    }
    #[cfg(feature = "test-tools")]
    pub fn fixture_save(&self, value: &Value) -> bool {
        if self.root.isHidden() {
            return false;
        }
        if let Some(n) = value["limit"].as_i64() {
            self.numbers[0].field.setIntegerValue(n as isize)
        }
        if let Some(n) = value["retentionDays"].as_i64() {
            self.numbers[1].field.setIntegerValue(n as isize)
        }
        if let Some(enabled) = value["enabled"].as_bool() {
            self.enabled.setState(if enabled {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            })
        }
        if let Some(images) = value["recognizeText"].as_bool() {
            self.images.setState(if images { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        if let Some(join) = value["joinCopies"].as_bool() {
            self.join.setState(if join { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        if let Some(excluded) = value["excludedApps"].as_array() {
            self.excluded.setString(&NSString::from_str(
                &excluded
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
        unsafe {
            self.save.borrow().performClick(None);
        }
        true
    }
    pub fn accessibility(&self) -> Vec<String> {
        if self.root.isHidden() {
            return vec![];
        }
        let mut values: Vec<_> = self.numbers.iter().map(|number| number.field.stringValue().to_string()).collect();
        values.extend([
            self.excluded.string().to_string(),
            self.saved.stringValue().to_string(),
            self.message.borrow().clone(),
        ]);
        values.retain(|value| !value.is_empty());
        let fields = self.numbers.iter().map(|number| &*number.field as &NSView);
        for view in fields.chain([
            &*self.enabled as &NSView,
            &*self.images as &NSView,
            &*self.join as &NSView,
            &*self.excluded as &NSView,
            &*self.save.borrow() as &NSView,
            &*self.resume.borrow() as &NSView,
        ]) {
            if !view.isHidden() {
                if let Some(label) = view.accessibilityLabel() {
                    values.push(label.to_string());
                }
            }
        }
        values
    }
    pub fn text(&self) -> Vec<String> {
        if self.root.isHidden() {
            return vec![];
        }
        let mut values = crate::native_rows::texts(&self.document);
        values.push(self.message.borrow().clone());
        if self.paused.get() {
            values.push(self.resume.borrow().title().to_string());
        }
        values.extend([
            self.enabled.title().to_string(),
            self.excluded.string().to_string(),
            self.save.borrow().title().to_string(),
        ]);
        values.retain(|value| !value.is_empty());
        values
    }
}
