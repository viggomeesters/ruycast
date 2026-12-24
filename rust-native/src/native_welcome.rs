//! The guide for a first start: one page for each step, with the ways on at
//! the bottom. Every step can be passed, and nothing asks without a click.
use super::*;
use ruycast_native::first_run::{Guide, STEPS};

/// How often the state of a permission or a hotkey is looked at again.
const LOOK: f64 = 1.;
pub(super) const BAR: f64 = size::CONTROL + 2. * space::M;
const CONTINUE: &str = "Continue";
const ASK: [&str; 2] = ["ask-accessibility", "ask-input-monitoring"];

#[derive(Default)]
pub(super) struct Welcome {
    bar: RefCell<Option<Retained<ui::Shape>>>,
    timer: RefCell<Option<crate::main_loop::Timer>>,
    /// macOS shows its own question once; after that only its settings help.
    asked: Cell<[bool; 2]>,
    #[cfg(feature = "test-tools")]
    allowed: Cell<Option<(bool, bool)>>,
}
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const objc2_foundation::NSDictionary<NSString, objc2_foundation::NSNumber>) -> u8;
    fn CGRequestListenEventAccess() -> bool;
}
/// Lets macOS ask, which also puts Ruycast in its list.
fn ask(which: usize) {
    if which == 0 {
        let options = objc2_foundation::NSDictionary::from_slices(
            &[objc2_foundation::ns_string!("AXTrustedCheckOptionPrompt")],
            &[&*objc2_foundation::NSNumber::numberWithBool(true)],
        );
        // SAFETY: the documented option, in a dictionary that lives through the call.
        unsafe { AXIsProcessTrustedWithOptions(&*options) };
    } else {
        unsafe { CGRequestListenEventAccess() };
    }
}
fn kept(clipboard: &serde_json::Value) -> String {
    let (items, days) = (clipboard["limit"].as_u64().unwrap_or(200), clipboard["retentionDays"].as_u64().unwrap_or(30));
    format!("The last {items} texts, images and files you copy, for {days} days. They stay in a file on this Mac. What password managers mark as secret is not kept.")
}
impl Settings {
    fn guide_step(&self, owner: &Controller, s: &Surface, title: &str, to: Option<usize>, emphasis: ui::Emphasis) -> Retained<SettingButton> {
        let (key, value) = to.map_or(("guide-done", serde_json::Value::Null), |step| ("guide-step", serde_json::json!(step)));
        let button = self.control(owner, s, key, title, value, None);
        button.ivars().emphasis.set(emphasis);
        if emphasis == ui::Emphasis::Primary {
            button.ivars().keys.set("↵");
            button.setFrameSize(NSSize::new(ui::button_width(title, "↵"), size::CONTROL));
        }
        button
    }
    pub(super) fn welcome(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>, permission: (bool, bool)) {
        let main = owner.mtm();
        let guide = s.guide.clone().unwrap_or_default();
        let (title, about) = [
            ("Choose Your Hotkey", "Press it in any app to open Ruycast, type a few letters and press Return."),
            ("Allow What You Want to Use", "Search and copying work without these, and you can allow each one later."),
            ("Clipboard History", "Find what you copied before and paste it again."),
            ("Try It", "Open the launcher, type the name of an app and press Return. What you use most recently is there before you type."),
        ][guide.step.min(STEPS - 1)];
        page.add(&ui::text(main, if guide.step == 0 { "Welcome to Ruycast" } else { title }, Type::Title, ui::Role::Ink), space::XS);
        if guide.step == 0 {
            page.add(&ui::paragraph(main, "Four short steps. Skip any of them, or all.", Type::Body, ui::Role::Muted, page.width), space::XL);
            page.heading(title);
        }
        page.add(&ui::paragraph(main, about, Type::Body, ui::Role::Muted, page.width), space::L);
        match guide.step {
            0 => self.hotkey_step(owner, s, page, &guide),
            1 => self.permission_step(owner, s, page, permission),
            2 => {
                let clipboard = &s.configuration["clipboard"];
                let on = clipboard["enabled"] == true;
                let mut value = clipboard.clone();
                value["enabled"] = serde_json::json!(!on);
                let keep = self.control(owner, s, "clipboard", "Keep Clipboard History", value, Some(on));
                page.card(&[page.row("Keep Clipboard History", &kept(clipboard), Some(&keep))]);
                if guide.holds && on {
                    let when = "It is on, but has not started: nothing you copied until now is kept. It starts when you continue, or skip the guide.";
                    page.add(&ui::paragraph(main, when, Type::Secondary, ui::Role::Muted, page.width), space::XL);
                }
            }
            _ => {
                let (keys, spoken) = ruycast_native::presentation::shortcut(s.configuration["launcherHotkey"].as_str().unwrap_or_default());
                let open = self.action(owner, s, "guide-launcher", "Open Launcher");
                page.card(&[
                    page.row("Your Hotkey", "Press it now, or in any other app.", Some(&ui::key_caps(main, &keys, &spoken))),
                    page.row("Launcher", "Press ⌘K on a result to see everything you can do with it.", Some(&open)),
                ]);
                page.add(&ui::paragraph(main, "To see this guide again, go to Settings → Advanced or run ruycast welcome.", Type::Secondary, ui::Role::Muted, page.width), space::XL);
            }
        }
        self.guide_bar(owner, s, guide.step);
    }
    fn hotkey_step(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>, guide: &Guide) {
        let mut rows = vec![self.recorder_row(owner, s, page, 0)];
        if let Some(other) = &guide.taken_by {
            let keys = ruycast_native::presentation::shortcut(s.configuration["launcherHotkey"].as_str().unwrap_or_default()).0;
            let open = self.action(owner, s, "keyboard-settings", "Keyboard Settings…");
            rows.push(page.row(&format!("macOS also uses {keys}"), &format!("It is for {other}. Record another hotkey, or turn that one off in Keyboard Shortcuts."), Some(&open)));
        }
        page.card(&rows);
    }
    fn permission_step(&self, owner: &Controller, s: &Surface, page: &mut Groups<'_>, permission: (bool, bool)) {
        let main = owner.mtm();
        let row = |allowed: bool, key: &str, name: &str, why: &str| {
            let state = ui::text(main, "Allowed", Type::Body, ui::Role::Success);
            let ask = (!allowed).then(|| self.action(owner, s, key, &format!("Allow {name}…")));
            page.row(name, why, Some(ask.as_deref().map_or(&*state as &NSView, |button| button)))
        };
        let safari = ui::text(main, "Asked later", Type::Body, ui::Role::Muted);
        let rows = [
            row(permission.0, ASK[0], "Accessibility", "To paste into other apps, move windows and expand snippets."),
            row(permission.1, ASK[1], "Input Monitoring", "For Caps Lock as Hyper, separate Command keys and snippets that expand while you type."),
            page.row("Safari", "To find and open its tabs. macOS asks for this when the launcher opens while Safari runs.", Some(&safari)),
        ];
        page.card(&rows);
        page.add(&ui::paragraph(main, "macOS may ask you to reopen Ruycast. The guide then goes on here.", Type::Secondary, ui::Role::Muted, page.width), space::XL);
    }
    fn guide_bar(&self, owner: &Controller, s: &Surface, step: usize) {
        let main = owner.mtm();
        let Some(parent) = (unsafe { self.scroll.superview() }) else { return };
        let below = self.scroll.frame();
        let width = below.size.width;
        let bar = ui::Shape::group(main, rect(0., below.origin.y - BAR, width, BAR));
        bar.addSubview(&ui::divider(main, 0., 0., width));
        let count = ui::text(main, &format!("Step {} of {STEPS}", step + 1), Type::Secondary, ui::Role::Muted);
        ui::center(&count, space::GUTTER, BAR);
        bar.addSubview(&count);
        let last = step + 1 >= STEPS;
        let mut buttons = vec![];
        if step > 0 {
            buttons.push(self.guide_step(owner, s, "Back", Some(step - 1), ui::Emphasis::Quiet));
        }
        if !last {
            buttons.push(self.guide_step(owner, s, "Skip Guide", None, ui::Emphasis::Quiet));
        }
        buttons.push(self.guide_step(owner, s, if last { "Done" } else { CONTINUE }, (!last).then_some(step + 1), ui::Emphasis::Primary));
        let mut right = width - space::GUTTER;
        for button in buttons.iter().rev() {
            right -= button.frame().size.width;
            ui::center(button, right, BAR);
            bar.addSubview(button);
            right -= space::S;
        }
        parent.addSubview(&bar);
        *self.welcome.bar.borrow_mut() = Some(bar);
    }
    /// Right below the page, also when a message takes room.
    pub(super) fn place_bar(&self) {
        if let Some(bar) = &*self.welcome.bar.borrow() {
            bar.setFrameOrigin(NSPoint::new(0., self.scroll.frame().origin.y - BAR));
        }
    }
    pub(super) fn clear_welcome(&self) {
        if let Some(bar) = self.welcome.bar.take() {
            bar.removeFromSuperview();
        }
    }
    /// Return is for what has the keyboard, and goes on when nothing has it.
    pub fn guide_return(&self) {
        let button = self.scroll.window().and_then(|window| window.firstResponder()).and_then(|first| first.downcast::<NSButton>().ok());
        let next = || self.buttons.borrow().last().map(|button| button.clone().into_super().into_super());
        if let Some(button) = button.or_else(next).filter(|button| button.isEnabled()) {
            // SAFETY: a live button of this window, on the main thread.
            unsafe { button.performClick(None) };
        }
    }
    /// The window opened, and gives the keyboard to the way on.
    pub fn focus_guide(&self) {
        self.focus(self.first_focus(), self.current.borrow().as_ref().is_some_and(|s| s.busy));
    }
    pub(super) fn first_focus(&self) -> Option<String> {
        self.buttons.borrow().last().map(|button| self.name(button))
    }
    /// Looks again while the page shows something that System Settings changes.
    pub(super) fn watch(&self, owner: &Controller, s: &Surface) {
        let looks = s.guide.as_ref().is_some_and(|guide| guide.step < 2) && !owner.settings_hidden();
        if !looks {
            self.stop_watching();
        } else if self.welcome.timer.borrow().is_none() {
            self.look_later(owner);
        }
    }
    pub fn stop_watching(&self) {
        self.welcome.timer.take();
    }
    pub fn look_later(&self, owner: &Controller) {
        let looks = self.current.borrow().as_ref().and_then(|s| s.guide.as_ref()).is_some_and(|guide| guide.step < 2);
        if !looks || owner.settings_hidden() {
            return;
        }
        let weak = Weak::new(owner);
        let timer = crate::main_loop::Timer::new_default(owner.mtm(), LOOK, move || {
            if let Some(owner) = weak.load() {
                owner.look_at_guide();
            }
        });
        *self.welcome.timer.borrow_mut() = timer.ok().map(|timer| timer.tolerant(LOOK));
    }
    pub fn permission_changed(&self, hidden: bool) -> bool {
        self.allowed(hidden) != self.observed_permissions.get()
    }
    /// Whether macOS gave the hotkey away, or took it, since the page was made.
    pub fn hotkey_changed(&self, s: &Surface, hidden: bool) -> bool {
        let Some(guide) = s.guide.as_ref().filter(|guide| guide.step == 0 && !hidden) else { return false };
        let hotkey = s.configuration["launcherHotkey"].as_str().unwrap_or_default();
        ruycast_native::system_hotkeys::Table::read().used_by(hotkey) != guide.taken_by.as_deref()
    }
    /// VoiceOver hears what the user allowed in another app.
    pub(super) fn say_allowed(&self, before: (bool, bool), now: (bool, bool)) {
        for (name, granted) in [("Accessibility", now.0 && !before.0), ("Input Monitoring", now.1 && !before.1)] {
            if granted {
                ruycast_native::form_parts::announce(&self.scroll, &format!("{name} is allowed."));
            }
        }
    }
    /// The first click lets macOS ask, the next ones open its settings.
    pub(super) fn ask(&self, key: &str, hidden: bool) -> bool {
        let Some(which) = ASK.iter().position(|own| *own == key) else { return false };
        let mut asked = self.welcome.asked.get();
        if std::mem::replace(&mut asked[which], true) {
            return false;
        }
        self.welcome.asked.set(asked);
        self.opened.borrow_mut().push(key.into());
        if !hidden {
            ask(which);
        }
        true
    }
    pub(super) fn allowed(&self, hidden: bool) -> (bool, bool) {
        #[cfg(feature = "test-tools")]
        if let Some(allowed) = self.welcome.allowed.get().filter(|_| hidden) {
            return allowed;
        }
        permissions(hidden)
    }
    #[cfg(feature = "test-tools")]
    pub fn set_allowed(&self, accessibility: bool, input: bool) {
        self.welcome.allowed.set(Some((accessibility, input)));
    }
    #[cfg(feature = "test-tools")]
    pub(super) fn bar_layout(&self) -> serde_json::Value {
        self.welcome.bar.borrow().as_ref().map(|bar| page_layout(bar)).unwrap_or_default()
    }
    pub(super) fn bar_text(&self) -> Vec<String> {
        self.welcome.bar.borrow().as_ref().map(|bar| crate::native_rows::texts(bar)).unwrap_or_default()
    }
}
