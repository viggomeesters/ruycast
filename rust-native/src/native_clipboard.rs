//! Clipboard history preview within the existing palette, never a separate window.
use crate::native::Controller;
use objc2::{
    define_class, msg_send,
    rc::{Retained, Weak},
    sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{NSData, NSObject, NSPoint, NSString};
use ruycast_native::clipboard_history::Surface;
use ruycast_native::clipboard_items::{self as items, Filter};
use ruycast_native::components::{button_width, color, draw_button, facts, facts_height, font, rect, swatch, text, Emphasis, Paint, Role, Shape};
use ruycast_native::theme::{size, space, Type};
use std::cell::RefCell;

/// The first list row starts this far below the top of the list.
const TOP: f64 = space::S;
/// A color that was copied, shown large.
const SAMPLE: f64 = size::ROW + 2. * space::L;
/// The first part of a long text, more than the pane has room for.
const HEAD: usize = 4000;
/// When the rest of it follows, in seconds.
const REST: f64 = 0.3;
struct TextState {
    /// What still has to be added behind the first part.
    rest: RefCell<Option<String>>,
    owner: RefCell<Option<Weak<Controller>>>,
}
/// Keys for the text itself while it has the keyboard: ⌘A, ⌘C, and what moves
/// the caret or the selection. The launcher gets all others, as if the search
/// field had not lost the keyboard.
fn belongs_to_text(event: &NSEvent) -> bool {
    let all = NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Shift;
    let flags = event.modifierFlags() & all;
    match event.keyCode() {
        // The arrows alone choose another item.
        123..=126 => !flags.is_empty() && !flags.contains(NSEventModifierFlags::Control),
        // Page Up, Page Down, Home and End.
        115 | 116 | 119 | 121 => true,
        _ => flags == NSEventModifierFlags::Command && matches!(ruycast_native::responder_edit::shortcut(event).as_str(), "a" | "c"),
    }
}
/// Whether this is the text beside the list.
pub fn is_text(responder: &NSResponder) -> bool {
    responder.downcast_ref::<ClipboardText>().is_some()
}
/// Whether that text has the keyboard, but this key is not for it.
pub fn is_beside(responder: &NSResponder, event: &NSEvent) -> bool {
    is_text(responder) && !belongs_to_text(event)
}
define_class!(
    /// The text of an item, which opens with its first part. Whoever selects,
    /// copies or reads it gets all of it, also before the rest was due.
    #[unsafe(super = NSTextView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TextState]
    struct ClipboardText;
    impl ClipboardText {
        #[unsafe(method(becomeFirstResponder))]
        fn focused(&self) -> bool {
            self.fill();
            unsafe { msg_send![super(self), becomeFirstResponder] }
        }
        #[unsafe(method(keyDown:))]
        fn typed(&self, event: &NSEvent) {
            let owner = self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if belongs_to_text(event) || !owner.is_some_and(|owner| owner.key_to_launcher(event)) {
                unsafe { let _: () = msg_send![super(self), keyDown: event]; }
            }
        }
        #[unsafe(method(mouseDown:))]
        fn pressed(&self, event: &NSEvent) {
            self.fill();
            unsafe { let _: () = msg_send![super(self), mouseDown: event]; }
        }
        #[unsafe(method(selectAll:))]
        fn select_all(&self, sender: Option<&NSObject>) {
            self.fill();
            unsafe { let _: () = msg_send![super(self), selectAll: sender]; }
        }
        #[unsafe(method_id(accessibilityValue))]
        fn spoken(&self) -> Option<Retained<NSObject>> {
            self.fill();
            unsafe { msg_send![super(self), accessibilityValue] }
        }
        #[unsafe(method(accessibilityNumberOfCharacters))]
        fn spoken_length(&self) -> objc2_foundation::NSInteger {
            self.fill();
            unsafe { msg_send![super(self), accessibilityNumberOfCharacters] }
        }
    }
);
impl ClipboardText {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let text = Self::alloc(main).set_ivars(TextState { rest: RefCell::new(None), owner: RefCell::new(None) });
        unsafe { msg_send![super(text), init] }
    }
    /// Adds the rest behind what is there, which keeps a selection and the
    /// place where somebody reads.
    fn fill(&self) {
        let rest = self.ivars().rest.borrow_mut().take();
        let Some(rest) = rest else { return };
        let end = objc2_foundation::NSRange::new(self.string().length(), 0);
        self.replaceCharactersInRange_withString(end, &NSString::from_str(&rest));
    }
}
/// A label draws its text this far inside its frame; other text lines up.
const LABEL_INSET: f64 = 2.;
struct Binding {
    owner: Weak<Controller>,
    operation: &'static str,
    id: Option<String>,
    revision: u64,
    epoch: u64,
    dismissal: u64,
}
struct ButtonState {
    binding: RefCell<Option<Binding>>,
}
type SurfaceKey = (u64, u64, u64, Option<String>);
define_class!(
 #[unsafe(super=NSButton)] #[thread_kind=MainThreadOnly] #[ivars=ButtonState]
 struct ClipboardButton;
 impl ClipboardButton {
  #[unsafe(method(drawRect:))]
  fn draw(&self,_:objc2_foundation::NSRect){draw_button(self,Emphasis::Quiet,"");}
  #[unsafe(method(invoke:))]
  fn invoke(&self,_:Option<&NSObject>){
   if self.ivars().binding.borrow().as_ref().is_some_and(|b|b.operation=="filter"){self.choose_filter();}else{self.send(None);}
  }
  #[unsafe(method(pick:))]
  fn pick(&self,item:&NSMenuItem){
   if let Some(filter)=usize::try_from(item.tag()).ok().and_then(|at|Filter::ALL.get(at)){self.send(Some(*filter));}
  }
 }
);
impl ClipboardButton {
    fn send(&self, filter: Option<Filter>) {
        if let Some(b) = self.ivars().binding.borrow().as_ref() {
            if let Some(owner) = b.owner.load() {
                let operation = filter.map_or_else(|| b.operation.to_owned(), |filter| format!("filter:{}", filter.title()));
                owner.clipboard_control(&operation, b.id.clone(), b.revision, b.epoch, b.dismissal);
            }
        }
    }
    fn choose_filter(&self) {
        let main = self.mtm();
        let menu = NSMenu::new(main);
        let title = self.title().to_string();
        for (at, filter) in Filter::ALL.into_iter().enumerate() {
            let item = NSMenuItem::new(main);
            item.setTitle(&NSString::from_str(filter.title()));
            item.setTag(at as isize);
            item.setState(if title.starts_with(filter.title()) { NSControlStateValueOn } else { NSControlStateValueOff });
            unsafe {
                item.setTarget(Some(self));
                item.setAction(Some(sel!(pick:)));
            }
            menu.addItem(&item);
        }
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0., self.bounds().size.height + space::XS), Some(self));
    }
}
pub struct Panel {
    root: Retained<Shape>,
    line: Retained<Shape>,
    text: Retained<ClipboardText>,
    /// Adds what follows after `HEAD`.
    rest_timer: RefCell<Option<crate::main_loop::Timer>>,
    text_scroll: Retained<NSScrollView>,
    image: Retained<NSImageView>,
    swatch: RefCell<Option<Retained<NSView>>>,
    caption: Retained<NSTextField>,
    details: RefCell<Vec<(&'static str, String)>>,
    details_view: RefCell<Option<Retained<Shape>>>,
    buttons: RefCell<Vec<Retained<ClipboardButton>>>,
    key: RefCell<Option<SurfaceKey>>,
    #[cfg(feature = "test-tools")]
    retained: RefCell<Option<Retained<ClipboardButton>>>,
    width: f64,
}
impl Panel {
    pub fn refresh_source(&self, surface: &Surface, hidden: bool) {
        if surface.selected_id.is_none() || self.root.isHidden() { return; }
        let mut details = self.details.borrow().clone();
        if let Some(source) = details.iter_mut().find(|(name, _)| *name == "Source") {
            source.1 = crate::native_rows::source_name(&surface.source, hidden);
            self.show_details(details);
        }
    }
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> Self {
        let root = Shape::group(main, rect(0., 0., width, height));
        root.setHidden(true);
        parent.addSubview(&root);
        let line = Shape::new(main, rect(0., 0., size::HAIRLINE, height), Paint { fill: Some(Role::Line), line: None, radius: 0. });
        line.setAccessibilityElement(false);
        root.addSubview(&line);
        let text_scroll = NSScrollView::new(main);
        text_scroll.setHasVerticalScroller(true);
        text_scroll.setAutohidesScrollers(true);
        text_scroll.setDrawsBackground(false);
        let content = ClipboardText::new(main);
        content.setEditable(false);
        content.setSelectable(true);
        content.setDrawsBackground(false);
        content.setAccessibilityLabel(Some(&NSString::from_str("Clipboard content")));
        if let Some(container) = unsafe { content.textContainer() } {
            container.setLineFragmentPadding(0.);
            container.setWidthTracksTextView(true);
        }
        text_scroll.setDocumentView(Some(&content));
        root.addSubview(&text_scroll);
        let image = NSImageView::new(main);
        image.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        image.setAccessibilityLabel(Some(&NSString::from_str("Clipboard image")));
        root.addSubview(&image);
        let caption = text(main, "Text in this image", Type::Caption, Role::Muted);
        root.addSubview(&caption);
        Self {
            root,
            line,
            text: content,
            rest_timer: RefCell::new(None),
            text_scroll,
            image,
            swatch: RefCell::new(None),
            caption,
            details: RefCell::new(vec![]),
            details_view: RefCell::new(None),
            buttons: RefCell::new(vec![]),
            key: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            retained: RefCell::new(None),
            width,
        }
    }
    /// Rebuilds the facts below the preview, only when they changed.
    fn show_details(&self, details: Vec<(&'static str, String)>) {
        let frame = self.root.bounds().size;
        let inner = frame.width - space::L;
        let top = frame.height - facts_height(details.len());
        let current = self.details_view.borrow().as_ref().is_some_and(|view| view.frame().size.width == inner && view.frame().origin.y == top);
        if current && *self.details.borrow() == details {
            return;
        }
        if let Some(view) = self.details_view.borrow_mut().take() {
            view.removeFromSuperview();
        }
        if !details.is_empty() {
            let rows: Vec<_> = details.iter().map(|(name, value)| (*name, value.as_str())).collect();
            let view = facts(self.root.mtm(), &rows, inner);
            view.setFrameOrigin(NSPoint::new(space::L, top));
            self.root.addSubview(&view);
            *self.details_view.borrow_mut() = Some(view);
        }
        *self.details.borrow_mut() = details;
    }
    fn make_buttons(&self) {
        let Some(parent) = (unsafe { self.root.superview() }) else { return };
        for _ in 0..2 {
            let button = ClipboardButton::alloc(self.root.mtm()).set_ivars(ButtonState { binding: RefCell::new(None) });
            let button: Retained<ClipboardButton> = unsafe { msg_send![super(button),initWithFrame:rect(0.,0.,70.,size::CONTROL)] };
            button.setBordered(false);
            button.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
            unsafe {
                button.setTarget(Some(&*button));
                button.setAction(Some(sel!(invoke:)));
            }
            parent.addSubview(&button);
            self.buttons.borrow_mut().push(button);
        }
    }
    pub fn apply(
        &self,
        owner: &Controller,
        surface: Option<&Surface>,
        epoch: u64,
        dismissal: u64,
        list: &NSScrollView,
        hidden: bool,
    ) {
        let width = unsafe { self.root.superview() }.map_or(self.width, |v| v.bounds().size.width);
        let Some(s) = surface else {
            if !self.root.isHidden() {
                self.show_details(vec![]);
                self.set_text(owner, "");
                self.image.setImage(None);
            }
            self.root.setHidden(true);
            self.cleanup();
            return;
        };
        *self.text.ivars().owner.borrow_mut() = Some(Weak::new(owner));
        // An empty list explains itself, over the whole width.
        self.root.setHidden(list.isHidden());
        let key = (epoch, dismissal, s.revision, s.selected_id.clone());
        if self.key.borrow().as_ref() != Some(&key) {
            self.cleanup();
            *self.key.borrow_mut() = Some(key);
            self.make_buttons();
        }
        // Beside the list and exactly as tall, so it never takes its clicks.
        let list_width = ((width - 32.) * 0.42).round();
        list.setFrameSize(objc2_foundation::NSSize::new(list_width, list.frame().size.height));
        let beside = list.frame();
        let x = beside.origin.x + list_width + space::M;
        // The line runs from the search row to the bar.
        let height = beside.size.height + beside.origin.y - size::ACTION_BAR + space::XS;
        self.root.setFrame(rect(x, size::ACTION_BAR, width - x - space::GUTTER, height));
        self.line.setFrame(rect(0., 0., size::HAIRLINE, height));
        self.show_content(owner, s, hidden);
        self.place_buttons(owner, s, epoch, dismissal);
    }
    /// A text of one endless line is laid out as a whole before anything of it
    /// can be drawn, so the window opens with the part that can be seen.
    fn set_text(&self, owner: &Controller, shown: &str) {
        let current = self.text.string().to_string();
        let whole = match &*self.text.ivars().rest.borrow() {
            Some(rest) => shown.strip_prefix(&*current) == Some(rest.as_str()),
            None => current == shown,
        };
        if whole {
            return;
        }
        self.text.ivars().rest.borrow_mut().take();
        self.rest_timer.borrow_mut().take();
        let cut = shown.char_indices().nth(HEAD).map_or(shown.len(), |(at, _)| at);
        let weak = Weak::new(owner);
        let timer = (cut < shown.len()).then(|| {
            // Also while somebody scrolls or drags.
            crate::main_loop::Timer::new_common(self.root.mtm(), REST, move || {
                if let Some(owner) = weak.load() {
                    owner.fill_clipboard_text();
                }
            })
        });
        let (head, rest) = match timer {
            Some(Ok(timer)) => {
                *self.rest_timer.borrow_mut() = Some(timer);
                (&shown[..cut], Some(shown[cut..].to_owned()))
            }
            _ => (shown, None),
        };
        self.text.setString(&NSString::from_str(head));
        *self.text.ivars().rest.borrow_mut() = rest;
        self.text_scroll.contentView().scrollToPoint(NSPoint::new(0., 0.));
        self.text_scroll.reflectScrolledClipView(&self.text_scroll.contentView());
    }
    pub fn fill(&self) {
        self.text.fill();
    }
    fn show_content(&self, owner: &Controller, s: &Surface, hidden: bool) {
        let frame = self.root.bounds().size;
        let inner = frame.width - space::L;
        let preview = s.selected_id.as_ref().and(s.preview.as_ref());
        self.show_details(if s.selected_id.is_some() { details(s, hidden) } else { vec![] });
        let room = (frame.height - facts_height(self.details.borrow().len()) - space::M - TOP).max(0.);
        let found = s.recognized.as_deref().filter(|found| !found.is_empty() && preview.is_some() && s.kind == "image");
        let (message, content) = message(s);
        // Text in an image shares the space with the image itself.
        let above = preview.map_or(0., |image| {
            let fitting = image.height as f64 * (inner / image.width.max(1) as f64).min(1.);
            fitting.min(if found.is_some() { room * 0.55 } else { room }).round()
        });
        self.image.setHidden(preview.is_none());
        self.image.setFrame(rect(space::L, TOP, inner, above));
        self.image.setImage(preview.and_then(|p| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&p.png))).as_deref());
        self.caption.setHidden(found.is_none());
        self.caption.setFrame(rect(space::L, TOP + above + space::M, inner, Type::Caption.line()));
        let sample = (preview.is_none() && s.kind == "text" && s.selected_id.is_some()).then(|| items::color(&s.text)).flatten();
        if let Some(old) = self.swatch.borrow_mut().take() {
            old.removeFromSuperview();
        }
        let mut top = if found.is_some() { above + space::M + Type::Caption.line() + space::XS } else { 0. };
        if let Some(sample) = sample {
            let view = swatch(self.root.mtm(), sample, rect(space::L, TOP, inner, SAMPLE));
            self.root.addSubview(&view);
            *self.swatch.borrow_mut() = Some(view);
            top = SAMPLE + space::M;
        }
        self.text_scroll.setHidden(preview.is_some() && found.is_none());
        self.text_scroll.setFrame(rect(space::L + LABEL_INSET, TOP + top, inner - LABEL_INSET, (room - top).max(0.)));
        self.set_text(owner, found.unwrap_or(&message));
        self.text.setFont(Some(&font(if content && s.kind == "text" && items::looks_like_code(&s.text) { Type::Mono } else { Type::Body })));
        self.text.setTextColor(Some(&color(if content || found.is_some() { Role::Ink } else { Role::Muted })));
        self.text.setFrameSize(objc2_foundation::NSSize::new(inner - LABEL_INSET, self.text.frame().size.height));
    }
    /// The two buttons after the search field, from the right.
    fn place_buttons(&self, owner: &Controller, s: &Surface, epoch: u64, dismissal: u64) {
        let Some(window) = (unsafe { self.root.superview() }).map(|parent| parent.bounds().size) else { return };
        let row = window.height - ((size::SEARCH_BAR + size::CONTROL) / 2.).round();
        let mut right = window.width - space::GUTTER + space::M;
        for (b, (operation, title, spoken)) in self.buttons.borrow().iter().zip(controls(s)) {
            let own = button_width(&title, "");
            right -= own;
            b.setFrame(rect(right, row, own, size::CONTROL));
            right -= space::XS;
            b.setTitle(&NSString::from_str(&title));
            b.setAccessibilityLabel(Some(&NSString::from_str(&spoken)));
            *b.ivars().binding.borrow_mut() = Some(Binding {
                owner: Weak::new(owner),
                operation,
                id: s.selected_id.clone(),
                revision: s.revision,
                epoch,
                dismissal,
            });
        }
    }
    pub fn cleanup(&self) {
        for b in self.buttons.borrow_mut().drain(..) {
            b.ivars().binding.borrow_mut().take();
            b.setEnabled(false);
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
            b.removeFromSuperview();
        }
        self.key.borrow_mut().take();
    }
    /// How much text the pane holds now, without adding the rest.
    #[cfg(feature = "test-tools")]
    pub fn text_length(&self) -> usize {
        self.text.string().length()
    }
    /// Shows the first part again, reaches for the text in one way, and gives
    /// its length before and after with what a copy would hold.
    #[cfg(feature = "test-tools")]
    pub fn reach_probe(&self, owner: &Controller, way: &str) -> Result<serde_json::Value, String> {
        self.fill();
        let whole = self.text.string().to_string();
        self.text.setString(&NSString::from_str(""));
        self.set_text(owner, &whole);
        let before = self.text_length();
        let window = self.root.window().ok_or("No window")?;
        match way {
            "select-all" => {
                // What Command-A does, without the focus that already fills it.
                if !unsafe { self.text.tryToPerform_with(sel!(selectAll:), None) } {
                    return Err("Nothing was selected".into());
                }
            }
            "focus" => {
                window.makeFirstResponder(Some(&self.text));
            }
            "voiceover" => {
                self.text.accessibilityNumberOfCharacters();
            }
            "wait" => {}
            _ => return Err("Unknown way to reach the text".into()),
        }
        let after = self.text_length();
        Ok(serde_json::json!({"before":before,"after":after,"copied":self.copied()}))
    }
    /// What Copy would write now, by way of a board of our own.
    #[cfg(feature = "test-tools")]
    fn copied(&self) -> Option<String> {
        let board = NSPasteboard::pasteboardWithUniqueName();
        self.text.writeSelectionToPasteboard_types(&board, &self.text.writablePasteboardTypes());
        let copied = board.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string());
        board.clearContents();
        unsafe { let _: () = msg_send![&*board, releaseGlobally]; }
        copied
    }
    /// Gives the text the keyboard, as a click does, and tells what is selected.
    #[cfg(feature = "test-tools")]
    pub fn keyboard_probe(&self, take: bool) -> Result<serde_json::Value, String> {
        let window = self.root.window().ok_or("No window")?;
        if take && !window.makeFirstResponder(Some(&self.text)) {
            return Err("The preview does not take the keyboard".into());
        }
        let focused = window.firstResponder().is_some_and(|responder| std::ptr::eq(&*responder, &**self.text as &NSResponder));
        Ok(serde_json::json!({"focused":focused,"selected":self.copied()}))
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self, action: &str) -> Result<(), String> {
        match action {
            "retain" => *self.retained.borrow_mut() = self.buttons.borrow().first().cloned(),
            "stale" => {
                if let Some(button) = self.retained.borrow().as_ref() {
                    unsafe {
                        let _: () = msg_send![&**button,invoke:None::<&objc2_foundation::NSObject>];
                    }
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn screen_text(&self) -> Vec<String> {
        self.fill();
        let mut text = vec![];
        if !self.text_scroll.isHidden() {
            text.push(self.text.string().to_string());
        }
        if !self.caption.isHidden() {
            text.push(self.caption.stringValue().to_string());
        }
        text.extend(self.details.borrow().iter().map(|(name, value)| format!("{name}  {value}")));
        text
    }
    pub fn text(&self) -> Vec<String> {
        let mut text = if self.root.isHidden() { vec![] } else { self.screen_text() };
        text.extend(self.buttons.borrow().iter().map(|b| b.title().to_string()));
        text
    }
    pub fn accessibility(&self) -> Vec<String> {
        let mut text = if self.root.isHidden() { vec![] } else { self.screen_text() };
        let buttons = self.buttons.borrow();
        let views = buttons.iter().map(|b| (&***b) as &NSView).chain([&*self.text as &NSView, &*self.image as &NSView]);
        text.extend(views.filter(|view| !view.isHiddenOrHasHiddenAncestor()).filter_map(|view| view.accessibilityLabel()).map(|label| label.to_string()));
        text
    }
}
/// Operation, title and spoken title of the buttons after the search field.
fn controls(s: &Surface) -> [(&'static str, String, String); 2] {
    let (pause, spoken) = if s.paused { ("Resume", "Resume clipboard history") } else { ("Pause", "Pause clipboard history") };
    [
        ("pause", pause.into(), spoken.into()),
        ("filter", format!("{} ▾", s.filter.title()), format!("Show {}", s.filter.title())),
    ]
}
/// The room that these buttons take from the search field.
pub fn controls_width(s: &Surface) -> f64 {
    controls(s).iter().map(|(_, title, _)| button_width(title, "") + space::XS).sum::<f64>() - space::M
}
/// What the pane says, and whether that is the content of the item itself.
fn message(s: &Surface) -> (String, bool) {
    let note = |text: &str| (text.to_owned(), false);
    if s.searching {
        note("")
    } else if s.selected_id.is_none() {
        note("Select an item")
    } else if s.loading {
        note("Loading preview…")
    } else if let Some(error) = &s.error {
        note(error)
    } else if s.kind == "files" {
        let path = |raw: &String| {
            ruycast_native::file_actions::from_url(raw).map_or_else(|| raw.clone(), |path| path.display().to_string())
        };
        (s.files.iter().map(path).collect::<Vec<_>>().join("\n"), true)
    } else if s.kind == "image" {
        note("Image preview is unavailable")
    } else {
        (s.text.clone(), true)
    }
}
fn details(s: &Surface, hidden: bool) -> Vec<(&'static str, String)> {
    use objc2_foundation::{NSByteCountFormatter, NSByteCountFormatterCountStyle};
    use unicode_segmentation::UnicodeSegmentation;
    let kind = match s.kind.as_str() {
        "image" => "Image",
        "files" => "Files",
        _ if items::link(&s.text).is_some() => "Link",
        _ if items::color(&s.text).is_some() => "Color",
        _ => "Text",
    };
    let mut details = vec![
        ("Source", crate::native_rows::source_name(&s.source, hidden)),
        ("Type", if s.pinned { format!("{kind}, pinned") } else { kind.into() }),
    ];
    if !matches!(s.kind.as_str(), "image" | "files") {
        details.push(("Characters", s.text.graphemes(true).count().to_string()));
    }
    if s.files.len() > 1 {
        details.push(("Files", s.files.len().to_string()));
    }
    if let Some(preview) = &s.preview {
        let size = NSByteCountFormatter::stringFromByteCount_countStyle(preview.bytes.min(i64::MAX as usize) as i64, NSByteCountFormatterCountStyle::Memory);
        details.push(("Dimensions", format!("{} × {}", preview.width, preview.height)));
        details.push(("Size", size.to_string()));
    }
    details.push(("Copied", items::when(&s.date)));
    if let Some(place) = s.place {
        details.push(("Chosen", format!("{} of {}", place + 1, s.chosen)));
    }
    details
}
