//! General and Advanced share the existing management window and recorder lease.
use crate::{native::Controller, native_surface::RecordButton};
use objc2::rc::{Retained, Weak};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize, NSString};
use objc2::Message;
use ruycast_native::components::{self as ui, rect};
use ruycast_native::settings_surface::Surface;
use ruycast_native::theme::{size, space, Type};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};
pub(crate) fn palette(view: &NSView, graphite: bool) -> ruycast_native::settings_surface::Palette {
    ruycast_native::settings_surface::Palette::new(
        view.effectiveAppearance()
            .name()
            .to_string()
            .to_lowercase()
            .contains("dark"),
        graphite,
    )
}
#[path = "native_welcome.rs"]
mod welcome;
struct Binding {
    owner: Weak<Controller>,
    revision: u64,
    epoch: u64,
    dismissal: u64,
    key: String,
    value: serde_json::Value,
}
impl Binding {
    fn new(owner: &Controller, s: &Surface, key: &str, value: serde_json::Value) -> Self {
        Self { owner: Weak::new(owner), revision: s.revision, epoch: s.epoch, dismissal: s.dismissal, key: key.into(), value }
    }
}
struct ButtonState {
    binding: RefCell<Option<Binding>>,
    toggle: bool,
    emphasis: Cell<ui::Emphasis>,
    keys: Cell<&'static str>,
}
define_class!(
    #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly] #[ivars=ButtonState]
    struct SettingButton;
    impl SettingButton {
        #[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){if self.ivars().toggle{ui::draw_switch(self)}else{ui::draw_button(self,self.ivars().emphasis.get(),self.ivars().keys.get())}}
        #[unsafe(method(invoke:))] fn invoke(&self,_:Option<&NSObject>){
            // The saved value stays in view until the page shows a new one.
            if self.ivars().toggle{self.setState(if self.state()==NSControlStateValueOn{NSControlStateValueOff}else{NSControlStateValueOn});}
            let b=self.ivars().binding.borrow().as_ref().map(|b|(b.owner.clone(),b.revision,b.epoch,b.dismissal,b.key.clone(),b.value.clone()));
            if let Some((owner,revision,epoch,dismissal,key,value))=b {if let Some(owner)=owner.load(){owner.settings_control_bound(revision,epoch,dismissal,&key,value);}}
        }
    }
);
struct ChoiceState {
    binding: RefCell<Option<Binding>>,
    shown: usize,
}
define_class!(
    /// One of a few values; the binding's value is the list of them.
    #[unsafe(super=ui::FocusPopup)] #[thread_kind=MainThreadOnly] #[ivars=ChoiceState]
    struct ChoicePopup;
    impl ChoicePopup {
        #[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){ui::draw_popup(self);}
        #[unsafe(method(invoke:))] fn invoke(&self,_:Option<&NSObject>){
            let index=self.indexOfSelectedItem() as usize;
            // The saved value stays in view until the page shows a new one.
            self.selectItemAtIndex(self.ivars().shown as isize);
            let b=self.ivars().binding.borrow().as_ref().map(|b|(b.owner.clone(),b.revision,b.epoch,b.dismissal,b.key.clone(),b.value.get(index).cloned()));
            if let Some((owner,revision,epoch,dismissal,key,Some(value)))=b {if let Some(owner)=owner.load(){owner.settings_control_bound(revision,epoch,dismissal,&key,value);}}
        }
    }
);
/// The area of a settings page: below the tab bar, above the bar at the bottom.
/// The bar is only there when it has something to say.
pub(crate) fn page_frame(window: NSSize, message: &str) -> NSRect {
    page_frame_beside(window, message, 0.)
}
/// The same with this much room taken right of the message.
fn page_frame_beside(window: NSSize, message: &str, beside: f64) -> NSRect {
    let bar = if message.is_empty() { 0. } else { bar_height(message, window.width - beside) };
    rect(0., bar, window.width, (window.height - size::TAB_BAR - bar).max(1.))
}
/// Tall enough for all of a message.
pub(crate) fn bar_height(message: &str, width: f64) -> f64 {
    ui::message_height(message, width - 2. * space::GUTTER)
}
/// The column that every page shares.
pub(crate) fn column(width: f64) -> f64 {
    (width - 2. * space::GUTTER).clamp(1., size::PAGE_WIDTH)
}
/// A hidden scrolling page with an empty document.
pub(crate) fn page(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> (Retained<NSScrollView>, Retained<ui::Shape>) {
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(main), page_frame(NSSize::new(width, height), ""));
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDrawsBackground(true);
    scroll.setBackgroundColor(&ui::color(ui::Role::Window));
    scroll.setHidden(true);
    let document = ui::Shape::new(main, rect(0., 0., width, height), ui::Paint { fill: Some(ui::Role::Window), line: None, radius: 0. });
    scroll.setDocumentView(Some(&document));
    parent.addSubview(&scroll);
    (scroll, document)
}
/// Puts groups of rows below each other in the page's column.
pub(crate) struct Groups<'a> {
    main: MainThreadMarker,
    document: &'a ui::Shape,
    pub width: f64,
    pub y: f64,
    pub views: Vec<Retained<NSView>>,
}
impl<'a> Groups<'a> {
    pub fn new(main: MainThreadMarker, document: &'a ui::Shape, window: f64) -> Self {
        Self { main, document, width: column(window), y: space::XL, views: vec![] }
    }
    pub fn add(&mut self, view: &NSView, gap: f64) {
        view.setFrameOrigin(NSPoint::new(space::GUTTER, self.y));
        self.document.addSubview(view);
        self.views.push(view.retain());
        self.y += view.frame().size.height + gap;
    }
    pub fn heading(&mut self, title: &str) {
        self.add(&ui::group_heading(self.main, title), space::S);
    }
    pub fn row(&self, title: &str, help: &str, control: Option<&NSView>) -> Retained<ui::Shape> {
        ui::form_row(self.main, title, help, control, self.width)
    }
    pub fn card(&mut self, rows: &[Retained<ui::Shape>]) {
        self.add(&ui::card(self.main, rows, 0., 0., self.width), space::XL);
    }
}
const MOVE_UP: &str = "Move Up ";
const RECORDER: f64 = 190.;
const POPUP: f64 = 130.;
pub struct Settings {
    pub scroll: Retained<NSScrollView>,
    document: Retained<ui::Shape>,
    current: RefCell<Option<Arc<Surface>>>,
    /// What could not be shown while a hotkey was recorded.
    held: RefCell<Option<Arc<Surface>>>,
    buttons: RefCell<Vec<Retained<SettingButton>>>,
    popups: RefCell<Vec<Retained<ChoicePopup>>>,
    views: RefCell<Vec<Retained<NSView>>>,
    pub records: [Retained<RecordButton>; 2],
    selected: Cell<Option<usize>>,
    serial: Cell<u64>,
    dialog: RefCell<Option<Retained<NSOpenPanel>>>,
    dialog_serial: Cell<u64>,
    dialog_token: Cell<u64>,
    fixture: Cell<bool>,
    /// The open dialog asks for the script folder, not the configuration.
    for_scripts: Cell<bool>,
    #[cfg(feature = "test-tools")]
    stale: RefCell<Option<Retained<SettingButton>>>,
    observed_permissions: Cell<(bool, bool)>,
    opened: RefCell<Vec<String>>,
    /// Where the keyboard was before the controls were turned off.
    restore_focus: RefCell<Option<String>>,
    width: Cell<f64>,
    palette: Cell<ruycast_native::settings_surface::Palette>,
    welcome: welcome::Welcome,
}
impl Settings {
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> Self {
        let (scroll, document) = page(main, parent, width, height);
        let records = [RecordButton::settings(main), RecordButton::settings(main)];
        Self {
            scroll,
            document,
            current: RefCell::new(None),
            held: RefCell::new(None),
            buttons: RefCell::new(vec![]),
            popups: RefCell::new(vec![]),
            views: RefCell::new(vec![]),
            records,
            selected: Cell::new(None),
            serial: Cell::new(1),
            dialog: RefCell::new(None),
            dialog_serial: Cell::new(0),
            dialog_token: Cell::new(0),
            fixture: Cell::new(false),
            for_scripts: Cell::new(false),
            #[cfg(feature = "test-tools")]
            stale: RefCell::new(None),
            observed_permissions: Cell::new((false, false)),
            opened: RefCell::new(vec![]),
            restore_focus: RefCell::default(),
            width: Cell::new(width),
            palette: Cell::new(palette(parent, false)),
            welcome: Default::default(),
        }
    }
    fn clear(&self) {
        self.stop_recording();
        self.retire_dialog();
        for b in self.buttons.take() {
            b.ivars().binding.borrow_mut().take();
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
            b.removeFromSuperview();
        }
        for p in self.popups.take() {
            p.ivars().binding.borrow_mut().take();
            unsafe {
                p.setTarget(None);
                p.setAction(None);
            }
            p.removeFromSuperview();
        }
        for r in &self.records {
            r.removeFromSuperview();
        }
        self.clear_welcome();
        for view in self.views.take() {
            view.removeFromSuperview();
        }
    }
    pub fn cleanup(&self) {
        self.clear();
        self.current.borrow_mut().take();
        self.held.take();
        for r in &self.records {
            r.cleanup_settings();
        }
    }
    fn control(&self, owner: &Controller, s: &Surface, key: &str, label: &str, value: serde_json::Value, on: Option<bool>) -> Retained<SettingButton> {
        let b = SettingButton::alloc(owner.mtm()).set_ivars(ButtonState {
            binding: RefCell::new(Some(Binding::new(owner, s, key, value))),
            toggle: on.is_some(),
            emphasis: Cell::new(ui::Emphasis::Normal),
            keys: Cell::new(""),
        });
        let b: Retained<SettingButton> = unsafe { msg_send![super(b),initWithFrame:rect(0.,0.,size::SWITCH,size::CONTROL)] };
        b.setBordered(false);
        b.setFocusRingType(NSFocusRingType::None);
        b.setAccessibilityElement(true);
        b.setAccessibilityRole(Some(unsafe { if on.is_some() { NSAccessibilityCheckBoxRole } else { NSAccessibilityButtonRole } }));
        b.setTitle(&NSString::from_str(if on.is_some() { "" } else { label }));
        b.setAccessibilityLabel(Some(&NSString::from_str(label)));
        b.setEnabled(!s.busy);
        if let Some(value) = on {
            b.setButtonType(NSButtonType::Switch);
            unsafe {
                b.setAccessibilityValue(Some(&objc2_foundation::NSNumber::numberWithBool(value)));
            }
            b.setState(if value { NSControlStateValueOn } else { NSControlStateValueOff });
        } else {
            b.setFrameSize(NSSize::new(ui::button_width(label, ""), size::CONTROL));
        }
        unsafe {
            b.setTarget(Some(&*b));
            b.setAction(Some(sel!(invoke:)));
        }
        self.buttons.borrow_mut().push(b.clone());
        b
    }
    fn action(&self, owner: &Controller, s: &Surface, key: &str, title: &str) -> Retained<SettingButton> {
        self.control(owner, s, key, title, serde_json::Value::Null, None)
    }
    fn toggle(&self, owner: &Controller, s: &Surface, key: &str, label: &str, default: bool) -> Retained<SettingButton> {
        let on = s.configuration[key].as_bool().unwrap_or(default);
        self.control(owner, s, key, label, serde_json::json!(!on), Some(on))
    }
    /// Without a chosen value it is a menu, whose first title is its name.
    #[allow(clippy::too_many_arguments)] // The values and their titles, and which one is chosen.
    fn choice(&self, owner: &Controller, s: &Surface, key: &str, label: &str, values: Vec<serde_json::Value>, titles: &[String], chosen: Option<usize>) -> Retained<ChoicePopup> {
        let p = ChoicePopup::alloc(owner.mtm()).set_ivars(ChoiceState { binding: RefCell::new(Some(Binding::new(owner, s, key, values.into()))), shown: chosen.unwrap_or(0) });
        let p: Retained<ChoicePopup> = unsafe { msg_send![super(p),initWithFrame:rect(0.,0.,POPUP,size::CONTROL), pullsDown:chosen.is_none()] };
        p.setBordered(false);
        p.setFocusRingType(NSFocusRingType::None);
        for title in titles {
            p.addItemWithTitle(&NSString::from_str(title));
        }
        if let Some(chosen) = chosen {
            p.selectItemAtIndex(chosen as isize);
        }
        p.setAccessibilityElement(true);
        p.setAccessibilityRole(Some(unsafe { NSAccessibilityPopUpButtonRole }));
        p.setAccessibilityLabel(Some(&NSString::from_str(label)));
        p.setEnabled(!s.busy);
        unsafe {
            p.setTarget(Some(&*p));
            p.setAction(Some(sel!(invoke:)));
        }
        self.popups.borrow_mut().push(p.clone());
        p
    }
    fn recorder_row(&self, owner: &Controller, s: &Surface, page: &Groups<'_>, index: usize) -> Retained<ui::Shape> {
        let (label, help, key) = [
            ("Open Launcher", "Press it again to close the launcher.", "launcherHotkey"),
            ("Clipboard History", "Search and paste what you copied before.", "clipboardHotkey"),
        ][index];
        let r = &self.records[index];
        r.bind_settings(owner);
        r.setFrameSize(NSSize::new(RECORDER, size::CONTROL));
        r.setEnabled(!s.busy);
        r.configure(s.configuration[key].as_str().map(str::to_owned));
        r.ivars().separate.set(separate(s));
        unsafe {
            r.setTag(index as isize);
            r.setTarget(Some(owner));
            r.setAction(Some(sel!(recordSetting:)));
        }
        page.row(label, help, Some(r))
    }
    fn general(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>, permission: (bool, bool)) {
        // Tests know the first four and the theme by their order.
        let hyper = self.toggle(owner, s, "hyperKeyEnabled", "Caps Lock as Hyper", false);
        let sides = self.toggle(owner, s, "separateCommandKeys", "Separate Left and Right Command", true);
        let menu = self.toggle(owner, s, "menuBarVisible", "Menu Bar Icon", true);
        let expansion = self.toggle(owner, s, "snippetExpansionEnabled", "Expand Snippets While Typing", false);
        let calculator = self.toggle(owner, s, "calculator", "Answers While You Type", true);
        let themes = ["System", "Light", "Dark", "Graphite"].map(str::to_owned);
        let values: Vec<_> = themes.iter().map(|title| serde_json::json!(title.to_lowercase())).collect();
        let chosen = values.iter().position(|value| *value == s.configuration["theme"]).unwrap_or(0);
        let theme = self.choice(owner, s, "theme", "Theme", values, &themes, Some(chosen));
        let mut missing = vec![];
        // These explicit actions are safe even when permission is already granted.
        if !permission.0 {
            let allow = self.action(owner, s, "accessibility", "Allow Accessibility…");
            missing.push(page.row("Accessibility", "Needed to move windows, paste and expand snippets.", Some(&allow)));
        }
        if !permission.1 && (s.configuration["hyperKeyEnabled"] == true || s.configuration["snippetExpansionEnabled"] == true || separate(s)) {
            let allow = self.action(owner, s, "input-monitoring", "Allow Input Monitoring…");
            missing.push(page.row("Input Monitoring", "Needed for the keyboard features you turned on.", Some(&allow)));
        }
        if !missing.is_empty() {
            page.heading("Permissions to Allow");
            page.card(&missing);
        }
        page.heading("Hotkeys");
        page.card(&[self.recorder_row(owner, s, page, 0), self.recorder_row(owner, s, page, 1)]);
        page.heading("Keyboard");
        let mut keyboard = vec![];
        if let Some(paused) = &s.paused {
            keyboard.push(page.row(ruycast_native::keyboard_state::SECURE_INPUT, paused, None));
        }
        let notice = self.toggle(owner, s, "pausedShortcutsNotice", "Paused Shortcuts Notice", true);
        keyboard.extend([
            page.row("Caps Lock as Hyper", "Hold Caps Lock instead of Control, Option, Shift and Command together.", Some(&hyper)),
            page.row(
                "Separate Left and Right Command",
                if separate(s) {
                    "Record L⌘ or R⌘ hotkeys to launch apps independently."
                } else {
                    "L⌘ and R⌘ hotkeys are paused. New hotkeys use either Command key."
                },
                Some(&sides),
            ),
            page.row("Expand Snippets While Typing", "Type the keyword of a snippet in any app to insert its text.", Some(&expansion)),
            page.row("Paused Shortcuts Notice", "Says which app it is when another app keeps these shortcuts paused.", Some(&notice)),
        ]);
        page.card(&keyboard);
        let home = self.toggle(owner, s, "showSuggestions", "Favorites and Suggestions", true);
        self.search(owner, s, page, &home, &calculator);
        page.heading("Appearance");
        page.card(&[page.row("Theme", "", Some(&theme)), page.row("Menu Bar Icon", "", Some(&menu))]);
        page.heading("More Commands");
        let rows: Vec<_> = rustcast_core::builtins::switches()
            .map(|item| {
                let on = ruycast_native::optional_commands::enabled(item, &s.configuration);
                let value = serde_json::json!({"target":item.target,"enabled":!on});
                page.row(item.title, item.help.unwrap_or_default(), Some(&self.control(owner, s, "optionalCommand", item.title, value, Some(on))))
            })
            .collect();
        page.card(&rows);
    }
    fn search(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>, home: &SettingButton, calculator: &SettingButton) {
        use ruycast_native::fallback::WEB_SEARCH;
        page.heading("Search");
        page.card(&[
            page.row("Favorites and Suggestions", "Shown before you type. Without it the launcher opens as a search field only.", Some(home)),
            page.row("Answers While You Type", "Sums, units, dates and time zones, worked out on this Mac.", Some(calculator)),
        ]);
        page.heading("When Nothing Matches");
        page.add(
            &ui::paragraph(owner.mtm(), "Offer these commands with the text you typed, in this order. Nothing is sent until you press Return.", Type::Secondary, ui::Role::Muted, page.width),
            space::S,
        );
        let (chosen, rest) = &s.fallbacks;
        let mut rows = vec![];
        for choice in chosen {
            let on = self.control(owner, s, "fallbacks", &choice.title, serde_json::json!(choice.toggled), Some(true));
            let both = ui::Shape::group(owner.mtm(), rect(0., 0., size::SWITCH, size::CONTROL));
            if let Some(raised) = &choice.raised {
                let up = self.control(owner, s, "fallbacks", "Move Up", serde_json::json!(raised), None);
                up.setAccessibilityLabel(Some(&NSString::from_str(&format!("{MOVE_UP}{}", choice.title))));
                let width = up.frame().size.width + space::M;
                both.setFrameSize(NSSize::new(width + size::SWITCH, size::CONTROL));
                on.setFrameOrigin(NSPoint::new(width, 0.));
                both.addSubview(&up);
            }
            both.addSubview(&on);
            rows.push(page.row(&choice.title, "", Some(&both)));
        }
        // The shipped web search always has its switch; the rest is in a menu.
        if let Some(web) = rest.iter().find(|choice| choice.id == WEB_SEARCH) {
            rows.push(page.row(&web.title, "", Some(&self.control(owner, s, "fallbacks", &web.title, serde_json::json!(web.toggled), Some(false)))));
        }
        let more: Vec<_> = rest.iter().filter(|choice| choice.id != WEB_SEARCH).collect();
        if !more.is_empty() {
            let titles: Vec<_> = std::iter::once("Add Command".to_owned()).chain(more.iter().map(|choice| choice.title.clone())).collect();
            let values = std::iter::once(serde_json::Value::Null).chain(more.iter().map(|choice| serde_json::json!(choice.toggled))).collect();
            let add = self.choice(owner, s, "fallbacks", "Add Command", values, &titles, None);
            rows.push(page.row("Another Command", "A quicklink or script that takes one text, or Search Files.", Some(&add)));
        }
        if !rows.is_empty() {
            page.card(&rows);
        }
    }
    fn advanced(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>) {
        let open = self.action(owner, s, "open-config", "Open Configuration…");
        let choose = self.action(owner, s, "choose-folder", "Choose Folder…");
        let reload = self.action(owner, s, "reload", "Reload Configuration");
        let access = self.action(owner, s, "accessibility", "Open System Settings…");
        page.heading("Configuration");
        page.card(&[
            page.row("Configuration File", "Every setting and command, as a text file.", Some(&open)),
            page.row("Configuration Folder", &s.directory, Some(&choose)),
            page.row("Reload", "Changes to the file are also picked up by themselves.", Some(&reload)),
        ]);
        let [folder, standard] = s.script_folders().map(|folder| folder.display().to_string());
        let [open, choose] = [("open-scripts", "Open Script Folder"), ("choose-scripts", "Choose Script Folder…")].map(|(key, title)| self.action(owner, s, key, title));
        page.heading("Scripts");
        let mut rows = vec![
            page.row("Script Folder", &folder, Some(&choose)),
            page.row("Show in Finder", "Every executable file in it is a command.", Some(&open)),
        ];
        if folder != standard {
            let reset = self.action(owner, s, "scriptFolder", "Use Default");
            rows.push(page.row("Default Folder", &standard, Some(&reset)));
        }
        page.card(&rows);
        page.heading("Permissions");
        page.card(&[page.row("Accessibility", "Needed to move windows, paste and expand snippets.", Some(&access))]);
        page.heading("Command Log");
        let mut days = vec![30, 60, 90];
        if !days.contains(&s.failure_days) {
            days.insert(0, s.failure_days);
        }
        let titles: Vec<_> = days.iter().map(|days| format!("{days} days")).collect();
        let chosen = days.iter().position(|days| *days == s.failure_days).unwrap_or(0);
        let keep = self.choice(owner, s, "failure-days", "Keep Failures", days.iter().map(|days| serde_json::json!(days)).collect(), &titles, Some(chosen));
        let weekly = self.toggle(owner, s, "weeklyErrors", "Weekly Notice", true);
        let mut rows = vec![
            page.row("Keep Failures", "How long the log on this Mac remembers what went wrong.", Some(&keep)),
            page.row("Weekly Notice", "Once a week, a short notice when commands failed. It says nothing in a week without failures.", Some(&weekly)),
        ];
        if s.configuration["weeklyErrors"] != false {
            let text = self.toggle(owner, s, "weeklyErrorText", "Error Text in Notice", false);
            rows.push(page.row("Error Text in Notice", "Adds the last error, which can contain names of files and folders.", Some(&text)));
        }
        page.card(&rows);
        page.heading("About");
        let guide = self.action(owner, s, "guide-open", "Open Guide");
        let version = ui::text(owner.mtm(), &format!("Ruycast {}", rustcast_core::product_version::CURRENT), Type::Body, ui::Role::Muted);
        page.card(&[page.row("Version", "", Some(&version)), page.row("Welcome Guide", "Hotkey, permissions and clipboard history, step by step.", Some(&guide))]);
    }
    fn recording(&self) -> bool {
        self.records.iter().any(|record| record.active())
    }
    /// Shows what had to wait for the end of a recording.
    pub fn after_recording(&self, owner: &Controller) {
        if self.held.borrow().is_some() && !self.recording() {
            let held = self.held.take();
            self.apply(owner, held);
        }
    }
    pub fn apply(&self, owner: &Controller, s: Option<Arc<Surface>>) {
        self.held.take();
        let size = unsafe { self.scroll.superview() }
            .map(|v| v.bounds().size)
            .unwrap_or(NSSize::new(760., 490.));
        let mut frame = page_frame_beside(size, s.as_ref().map_or("", |s| &s.message), if s.as_ref().is_some_and(|s| s.offer.is_some()) { crate::native_library::offer_room() } else { 0. });
        if s.as_ref().is_some_and(|s| s.guide.is_some()) {
            frame.origin.y += welcome::BAR;
            frame.size.height = (frame.size.height - welcome::BAR).max(1.);
        }
        self.scroll.setFrame(frame);
        self.place_bar();
        self.scroll.setHidden(s.is_none());
        let Some(s) = s else {
            if self.current.borrow().is_some() {
                self.clear();
                self.current.borrow_mut().take();
            }
            return;
        };
        self.watch(owner, &s);
        let colors = palette(&self.document, owner.management_graphite());
        let colors_changed = self.palette.replace(colors) != colors;
        let permission = self.allowed(owner.settings_hidden());
        let permission_before = self.observed_permissions.replace(permission);
        let permissions_changed = permission_before != permission;
        let old = self.current.borrow().clone();
        if s.guide.is_some() && old.as_ref().is_some_and(|old| old.guide.is_some()) {
            self.say_allowed(permission_before, permission);
        }
        // Another app must not end the recording of a hotkey. The page says it
        // after that.
        let s = match &old {
            Some(old) if old.paused != s.paused && self.recording() => {
                let shown = Arc::new(Surface { paused: old.paused.clone(), ..(*s).clone() });
                self.held.replace(Some(s));
                shown
            }
            _ => s,
        };
        let unchanged = !permissions_changed && !colors_changed && self.width.get() == size.width;
        if unchanged && old.as_ref().is_some_and(|old| **old == *s) {
            return;
        }
        // Do not retire a preparing or active recorder for passive writer/error updates.
        let same = unchanged
            && old.as_ref().is_some_and(|v| {
                v.tab == s.tab
                    && v.revision == s.revision
                    && v.epoch == s.epoch
                    && v.dismissal == s.dismissal
                    && v.failure_days == s.failure_days
                    && v.guide == s.guide
                    && v.paused == s.paused
            });
        let focused = self.focused().or_else(|| self.restore_focus.borrow_mut().take());
        if same {
            for b in self.buttons.borrow().iter() {
                b.setEnabled(!s.busy);
            }
            for r in &self.records {
                r.setEnabled(!s.busy);
            }
            for p in self.popups.borrow().iter() {
                p.setEnabled(!s.busy);
            }
            self.focus(focused, s.busy);
            *self.current.borrow_mut() = Some(s);
            return;
        }
        let step = |s: &Surface| s.guide.as_ref().map(|guide| guide.step);
        let same_tab = old.as_ref().is_some_and(|v| v.tab == s.tab && step(v) == step(&s));
        let position = self.scroll.contentView().bounds().origin;
        let focused = focused.filter(|_| same_tab);
        self.clear();
        self.width.set(size.width);
        self.serial
            .set(self.serial.get().checked_add(1).unwrap_or(0));
        let mut page = Groups::new(owner.mtm(), &self.document, size.width);
        if s.tab == "general" {
            self.general(owner, &s, &mut page, permission);
        } else if s.tab == "welcome" {
            self.welcome(owner, &s, &mut page, permission);
        } else {
            self.advanced(owner, &s, &mut page);
        }
        let height = page.y.max(self.scroll.contentSize().height);
        self.views.replace(page.views);
        self.document.setFrame(rect(0., 0., size.width, height));
        // The button of a permission goes when it is allowed.
        let gone = focused.as_ref().is_some_and(|name| !self.controls().iter().any(|view| self.name(view) == *name));
        let next = s.guide.is_some() && (gone || !same_tab);
        let focused = if next { self.first_focus() } else { focused };
        *self.current.borrow_mut() = Some(s);
        self.focus(focused, self.current.borrow().as_ref().is_some_and(|s| s.busy));
        self.scroll
            .contentView()
            .scrollToPoint(if same_tab { position } else { NSPoint::new(0., 0.) });
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
    }
    /// Every control from top to bottom.
    pub fn controls(&self) -> Vec<Retained<NSView>> {
        let mut controls: Vec<Retained<NSView>> = self.records.iter().map(|r| r.clone().into_super().into_super().into_super().into_super()).collect();
        controls.extend(self.buttons.borrow().iter().map(|b| b.clone().into_super().into_super().into_super().into_super()));
        controls.extend(self.popups.borrow().iter().map(|p| p.clone().into_super().into_super().into_super().into_super().into_super()));
        controls.retain(|view| unsafe { view.superview() }.is_some());
        let top = |view: &NSView| view.convertRect_toView(view.bounds(), Some(&self.document)).origin.y;
        controls.sort_by(|a, b| top(a).total_cmp(&top(b)));
        controls
    }
    /// What the keyboard is on, by name, so that it is found again when rows
    /// come, go or move.
    fn focused(&self) -> Option<String> {
        let first = self.scroll.window()?.firstResponder()?.downcast::<NSView>().ok()?;
        self.controls().iter().find(|view| std::ptr::eq(&***view, &*first)).map(|view| self.name(view))
    }
    /// A setting that was changed from the keyboard keeps the keyboard, also
    /// when it cannot have it while the change is saved.
    fn focus(&self, name: Option<String>, busy: bool) {
        let (Some(name), Some(window)) = (name, self.scroll.window()) else { return };
        if busy {
            *self.restore_focus.borrow_mut() = Some(name);
            return;
        }
        let controls = self.controls();
        let find = |name: &str| controls.iter().find(|view| self.name(view) == name);
        // The first in an order cannot move up: go to its switch.
        let found = find(&name).or_else(|| find(name.strip_prefix(MOVE_UP)?));
        let there = found.is_some_and(|view| window.firstResponder().is_some_and(|first| std::ptr::eq(Retained::as_ptr(&first).cast::<NSView>(), &**view)));
        if let Some(view) = found.filter(|_| !there) {
            window.makeFirstResponder(Some(view));
        }
    }
    fn name(&self, view: &NSView) -> String {
        // A recorder is named by its shortcut, which may just have changed.
        match self.records.iter().position(|r| std::ptr::eq(&****r as &NSView, view)) {
            Some(index) => format!("recorder {index}"),
            None => view.accessibilityLabel().map(|label| label.to_string()).unwrap_or_default(),
        }
    }
    pub fn visible(&self) -> bool {
        !self.scroll.isHidden()
    }
    pub fn surface(&self) -> Option<Arc<Surface>> {
        self.current.borrow().clone()
    }
    pub fn stop_recording(&self) {
        self.selected.set(None);
        for r in &self.records {
            r.stop();
        }
    }
    pub fn record(&self, owner: &Controller, index: usize) {
        if !self.live(owner)
            || self
                .current
                .borrow()
                .as_ref()
                .is_none_or(|s| !["general", "welcome"].contains(&s.tab.as_str()) || s.busy)
            || index > 1
        {
            return;
        }
        let active = self.records[index].active();
        self.stop_recording();
        if !active {
            self.selected.set(Some(index));
            self.records[index].begin();
        }
    }
    pub fn recorder(&self) -> Option<Retained<RecordButton>> {
        self.selected.get().map(|i| self.records[i].clone())
    }
    pub fn recording_token(&self) -> Option<u64> {
        self.selected
            .get()
            .filter(|_| self.visible())
            .map(|_| self.serial.get())
            .filter(|s| *s != 0)
    }
    pub fn recorded(&self, value: Option<String>) -> Option<(u64, String, serde_json::Value)> {
        let index = self.selected.take()?;
        let s = self.surface()?;
        self.records[index].stop();
        value.map(|v| {
            (
                s.revision,
                if index == 0 {
                    "launcherHotkey"
                } else {
                    "clipboardHotkey"
                }
                .into(),
                serde_json::json!(v),
            )
        })
    }
    pub fn open(&self, owner: &Controller, key: &str, s: &Surface, hidden: bool) -> String {
        if !owner.settings_live(s) {
            return String::new();
        }
        let target = match key {
            "open-config" => s.path.clone(),
            "open-scripts" => s.script_folders()[0].display().to_string(),
            "keyboard-settings" => "x-apple.systempreferences:com.apple.Keyboard-Settings.extension?Shortcuts".into(),
            "accessibility" | "ask-accessibility" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
                    .into()
            }
            "input-monitoring" | "ask-input-monitoring" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent".into()
            }
            _ => return String::new(),
        };
        if self.ask(key, hidden) {
            return String::new();
        }
        self.opened.borrow_mut().push(target.clone());
        if hidden {
            return String::new();
        }
        let url = if ["open-config", "open-scripts"].contains(&key) {
            Some(objc2_foundation::NSURL::fileURLWithPath(
                &NSString::from_str(&target),
            ))
        } else {
            objc2_foundation::NSURL::URLWithString(&NSString::from_str(&target))
        };
        if url.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url)) {
            String::new()
        } else if key == "open-scripts" {
            "This folder does not exist yet. Make it in Finder, or choose another one.".into()
        } else {
            "macOS could not open the selected settings item.".into()
        }
    }
    /// The privacy pane of macOS, from a list that needs it.
    pub fn open_accessibility(&self, hidden: bool) -> String {
        self.open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility", hidden)
    }
    pub fn open_spotlight(&self, hidden: bool) -> String {
        self.open_url("x-apple.systempreferences:com.apple.Spotlight-Settings.extension", hidden)
    }
    fn open_url(&self, target: &str, hidden: bool) -> String {
        self.opened.borrow_mut().push(target.into());
        let url = objc2_foundation::NSURL::URLWithString(&NSString::from_str(target));
        if hidden || url.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url)) {
            String::new()
        } else {
            "macOS could not open the selected settings item.".into()
        }
    }
    pub fn live(&self, owner: &Controller) -> bool {
        self.surface().is_some_and(|s| owner.settings_live(&s))
    }
    pub fn dialog_open(&self) -> bool {
        self.dialog_token.get() != 0
    }
    pub fn retire_dialog(&self) {
        self.dialog_token.set(0);
        self.fixture.set(false);
        let old = self.dialog.take();
        if let Some(p) = old {
            unsafe {
                p.cancel(None);
            }
        }
    }
    /// What a chosen folder changes.
    pub fn folder_chosen(&self, path: String) -> ruycast_native::settings_surface::Operation {
        use ruycast_native::settings_surface::Operation;
        if self.for_scripts.get() {
            Operation::Set { key: "scriptFolder".into(), value: path.into() }
        } else {
            Operation::Directory(path)
        }
    }
    pub fn choose(&self, owner: &Controller, key: &str, hidden: bool, window: &NSWindow) {
        if !self.live(owner) || self.dialog_open() {
            return;
        }
        self.for_scripts.set(key == "choose-scripts");
        let Some(serial) = self.dialog_serial.get().checked_add(1) else {
            return;
        };
        self.dialog_serial.set(serial);
        self.dialog_token.set(serial);
        if hidden {
            self.fixture.set(true);
            return;
        }
        if !self.live(owner) {
            self.retire_dialog();
            return;
        }
        let panel = NSOpenPanel::openPanel(owner.mtm());
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setCanCreateDirectories(true);
        panel.setPrompt(Some(&NSString::from_str("Use Folder")));
        if !self.live(owner) || self.dialog_token.get() != serial {
            self.retire_dialog();
            return;
        }
        *self.dialog.borrow_mut() = Some(panel.clone());
        let weak = Weak::new(owner);
        let receive = panel.clone();
        let block = block2::RcBlock::new(move |response: NSModalResponse| {
            if let Some(owner) = weak.load() {
                owner.settings_folder_completed(
                    serial,
                    response == NSModalResponseOK,
                    Some(&receive),
                );
            }
        });
        panel.beginSheetModalForWindow_completionHandler(window, &block);
    }
    pub fn finish_dialog(&self, serial: u64) -> bool {
        if serial == 0 || self.dialog_token.get() != serial {
            return false;
        }
        self.dialog_token.set(0);
        self.fixture.set(false);
        self.dialog.take();
        true
    }
    pub fn text_values(&self) -> Vec<String> {
        let mut text = crate::native_rows::texts(&self.document);
        text.extend(self.bar_text());
        text.extend(self.buttons.borrow().iter().map(|b| {
            NSAccessibility::accessibilityLabel(&***b)
                .map(|s| s.to_string())
                .unwrap_or_default()
        }));
        for p in self.popups.borrow().iter() {
            text.extend(NSAccessibility::accessibilityLabel(&***p).map(|label| label.to_string()));
            text.extend(p.titleOfSelectedItem().map(|title| title.to_string()));
        }
        for r in &self.records {
            if unsafe { r.superview() }.is_some() {
                text.push(r.title().to_string());
            }
        }
        text
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self) -> serde_json::Value {
        serde_json::json!({"surface":self.surface().as_deref(),"layout":page_layout(&self.document),"barLayout":self.bar_layout(),"announced":ruycast_native::form_parts::ANNOUNCED.with(|last|last.borrow().clone()),"text":self.text_values(),"visible":self.visible(),"opened":*self.opened.borrow(),"focused":self.focused(),"dialogOpen":self.dialog_open(),"dialogSerial":self.dialog_token.get(),"fixtureDialog":self.fixture.get(),"recording":self.records.iter().map(|r|r.recording()).collect::<Vec<_>>(),"preparing":self.records.iter().map(|r|r.preparing()).collect::<Vec<_>>(),"buttons":self.buttons.borrow().iter().map(|b|serde_json::json!({"label":NSAccessibility::accessibilityLabel(&***b).map(|s|s.to_string()),"role":NSAccessibility::accessibilityRole(&***b).map(|s|s.to_string()),"enabled":b.isEnabled(),"value":b.state()})).collect::<Vec<_>>()})
    }
    #[cfg(feature = "test-tools")]
    pub fn retain(&self, index: usize) {
        *self.stale.borrow_mut() = self.buttons.borrow().get(index).cloned();
    }
    #[cfg(feature = "test-tools")]
    pub fn stale(&self) {
        if let Some(b) = self.stale.borrow().clone() {
            unsafe {
                let _: () = msg_send![&*b,invoke:Option::<&NSObject>::None];
            }
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn click(&self, index: usize) -> bool {
        if self.dialog_open() {
            return false;
        }
        let b = self.buttons.borrow().get(index).cloned();
        if let Some(b) = b.filter(|b| b.isEnabled()) {
            unsafe {
                b.performClick(None);
            }
            true
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn theme(&self, index: isize) -> bool {
        let p = self.popups.borrow().first().cloned();
        if let Some(p) = p.filter(|p| p.isEnabled()) {
            p.selectItemAtIndex(index);
            unsafe {
                let _: () = msg_send![&*p,invoke:Option::<&NSObject>::None];
            }
            true
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn focus_on(&self, name: &str) -> bool {
        self.focus(Some(name.into()), false);
        self.focused().as_deref() == Some(name)
    }
    #[cfg(feature = "test-tools")]
    pub fn choose_from(&self, label: &str, index: isize) -> bool {
        let named = |p: &&Retained<ChoicePopup>| NSAccessibility::accessibilityLabel(&****p).is_some_and(|own| own.to_string() == label);
        let popup = self.popups.borrow().iter().find(named).cloned();
        popup.map(|p| { p.selectItemAtIndex(index); unsafe { let _: () = msg_send![&*p,invoke:Option::<&NSObject>::None]; } }).is_some()
    }
    #[cfg(feature = "test-tools")]
    pub fn snapshot(&self, path: &std::path::Path) -> Result<(), String> {
        let bitmap = self
            .document
            .bitmapImageRepForCachingDisplayInRect(self.document.bounds())
            .ok_or("Settings render unavailable")?;
        self.document
            .cacheDisplayInRect_toBitmapImageRep(self.document.bounds(), &bitmap);
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        }
        .ok_or("Settings PNG unavailable")?;
        std::fs::write(path, unsafe { data.as_bytes_unchecked() }).map_err(|e| e.to_string())
    }
}

/// Everything on a page, also below the fold, for `layout_rules`.
#[cfg(feature = "test-tools")]
pub(crate) fn page_layout(document: &NSView) -> serde_json::Value {
    let c = palette(document, false).background;
    ruycast_native::layout_parts::read(document, Some(c))
}
fn separate(s: &Surface) -> bool {
    s.configuration["separateCommandKeys"].as_bool().unwrap_or(true)
}
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn CGPreflightListenEventAccess() -> bool;
}
fn permissions(hidden: bool) -> (bool, bool) {
    if hidden {
        (false, false)
    } else {
        unsafe { (AXIsProcessTrusted() != 0, CGPreflightListenEventAccess()) }
    }
}
