//! Main-thread dashboard. Controls keep a weak owner and a route-specific token;
//! ordinary data refreshes preserve control identities, focus and scroll.
use crate::native::Controller;
use objc2::rc::{Retained, Weak};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use crate::native_settings::Groups;
use ruycast_native::analytics_dashboard::{Operation, Point, Surface};
use ruycast_native::components::{self as ui, rect};
use ruycast_native::insights::{assumption_text, percent, nothing_recorded, saved_text, uses_text, week_text, Share};
use ruycast_native::launcher_layout::EMPTY;
use ruycast_native::theme::{size::{self, CHART, METER}, space, Type};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

/// Room for the numbers next to a share, for one label below a chart, and
/// for one column of numbers.
const VALUE: f64 = 130.;
const LABEL: f64 = 64.;
const COLUMN: f64 = 88.;
/// The top of a chart: an even, round number at or above the highest bar.
fn round_scale(highest: i64) -> i64 {
    if highest <= 1 {
        return 1;
    }
    let unit = 10i64.pow((highest as f64).log10().floor() as u32);
    [2, 4, 6, 8, 10, 20].into_iter().map(|n| if unit == 1 { n } else { n * unit / 2 }).find(|top| *top >= highest).unwrap_or(10 * unit)
}
fn nothing(s: &Surface) -> bool {
    s.uses == 0 && s.trend.iter().all(|day| day.uses.unwrap_or(0) == 0)
}
#[cfg(feature = "test-tools")]
fn descendants(view: &NSView) -> Vec<Retained<NSView>> {
    view.subviews().iter().flat_map(|child| std::iter::once(child.clone()).chain(descendants(&child))).collect()
}
struct Binding {
    owner: Weak<Controller>,
    token: u64,
    operation: Option<Operation>,
}
#[derive(Clone, Copy)]
enum Look {
    Button(ui::Emphasis),
    Switch,
}
struct ButtonState {
    binding: RefCell<Option<Binding>>,
    look: Look,
}
define_class!(
    #[unsafe(super=ui::FocusButton)] #[thread_kind=MainThreadOnly] #[ivars=ButtonState]
    struct DashboardButton;
    impl DashboardButton {
        #[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){
            match self.ivars().look {Look::Switch=>ui::draw_switch(self),Look::Button(emphasis)=>ui::draw_button(self,emphasis,"")}
        }
        #[unsafe(method(invoke:))]
        fn invoke(&self,_:Option<&objc2_foundation::NSObject>) {
            let bound=self.ivars().binding.borrow().as_ref().map(|b|(b.owner.clone(),b.token,b.operation.clone()));
            if let Some((owner,token,operation))=bound {
                if let Some(owner)=owner.load() {
                    if let Some(mut operation)=operation {
                        if let (Operation::Enabled{expected,value},Look::Switch)=(&mut operation,self.ivars().look) {
                            *value=self.state()==NSControlStateValueOn;
                            // The saved value stays in view until a new one arrives.
                            self.setState(if *expected{NSControlStateValueOn}else{NSControlStateValueOff});
                        }
                        owner.dashboard_control(token,operation);
                    } else { owner.dashboard_export_dialog(token); }
                }
            }
        }
    }
);
struct PopupState {
    owner: RefCell<Option<Weak<Controller>>>,
    token: Cell<u64>,
    expected: Cell<i64>,
}
define_class!(
    #[unsafe(super=ui::FocusPopup)] #[thread_kind=MainThreadOnly] #[ivars=PopupState]
    struct RetentionPopup;
    impl RetentionPopup {
        #[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){ui::draw_popup(self);}
        #[unsafe(method(invoke:))]
        fn invoke(&self,_:Option<&objc2_foundation::NSObject>) {
            let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if let (Some(owner),Some(item))=(owner,self.selectedItem()) {
                self.selectItemWithTag(self.ivars().expected.get() as isize);
                owner.dashboard_control(self.ivars().token.get(),Operation::Retention{expected:self.ivars().expected.get(),value:item.tag() as i64});
            }
        }
    }
);
/// A control by its meaning, because the control itself may be replaced.
#[derive(Clone, PartialEq)]
enum FocusKey {
    Button(usize),
    Retention,
    Suggestion(Operation),
}
#[derive(Clone)]
struct Controls {
    /// Refresh, on or off, export, reset, confirm the reset and cancel it.
    buttons: Vec<Retained<DashboardButton>>,
    suggestions: Vec<(Operation, Retained<DashboardButton>)>,
    retention: Retained<RetentionPopup>,
    token: u64,
    confirmation: Option<u64>,
}
impl Controls {
    fn cleanup(&self) {
        for b in self.buttons.iter().chain(self.suggestions.iter().map(|(_, b)| b)) {
            b.ivars().binding.borrow_mut().take();
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
            b.removeFromSuperview();
        }
        self.retention.ivars().owner.borrow_mut().take();
        unsafe {
            self.retention.setTarget(None);
            self.retention.setAction(None);
        }
        self.retention.removeFromSuperview();
    }
}
pub struct Dashboard {
    pub scroll: Retained<NSScrollView>,
    document: Retained<ui::Shape>,
    controls: RefCell<Option<Controls>>,
    content: RefCell<Vec<Retained<NSView>>>,
    bars: RefCell<Vec<Retained<ui::Shape>>>,
    current: RefCell<Option<Arc<Surface>>>,
    /// Where the keyboard was before the controls were turned off.
    restore_focus: RefCell<Option<FocusKey>>,
    dialog: RefCell<Option<Retained<NSSavePanel>>>,
    dialog_serial: Cell<u64>,
    dialog_token: Cell<u64>,
    fixture_dialog: Cell<bool>,
    /// Where "Errors This Week" is, and the last request to show it.
    errors: Cell<f64>,
    errors_asked: Cell<u64>,
    width: Cell<f64>,
    palette: Cell<ruycast_native::settings_surface::Palette>,
    #[cfg(feature = "test-tools")]
    stale: RefCell<Option<Retained<DashboardButton>>>,
}
impl Dashboard {
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> Self {
        let (scroll, document) = crate::native_settings::page(main, parent, width, height);
        Self {
            scroll,
            document,
            controls: RefCell::new(None),
            content: RefCell::new(vec![]),
            bars: RefCell::new(vec![]),
            current: RefCell::new(None),
            restore_focus: RefCell::new(None),
            dialog: RefCell::new(None),
            dialog_serial: Cell::new(0),
            dialog_token: Cell::new(0),
            fixture_dialog: Cell::new(false),
            errors: Cell::new(0.),
            errors_asked: Cell::new(0),
            width: Cell::new(width),
            palette: Cell::new(crate::native_settings::palette(parent, false)),
            #[cfg(feature = "test-tools")]
            stale: RefCell::new(None),
        }
    }
    fn button(
        &self,
        owner: &Controller,
        token: u64,
        title: &str,
        operation: Option<Operation>,
        look: Look,
    ) -> Retained<DashboardButton> {
        let b: Retained<DashboardButton> = unsafe {
            let b = DashboardButton::alloc(owner.mtm()).set_ivars(ButtonState {
                binding: RefCell::new(Some(Binding {
                    owner: Weak::new(owner),
                    token,
                    operation,
                })),
                look,
            });
            let width = if matches!(look, Look::Switch) { size::SWITCH } else { ui::button_width(title, "") };
            msg_send![super(b),initWithFrame:rect(0.,0.,width,size::CONTROL)]
        };
        b.setBordered(false);
        b.setFocusRingType(NSFocusRingType::None);
        b.setAccessibilityElement(true);
        b.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        b.setTitle(&NSString::from_str(title));
        b.setAccessibilityLabel(Some(&NSString::from_str(title)));
        unsafe {
            b.setTarget(Some(&b));
            b.setAction(Some(sel!(invoke:)));
        }
        b
    }
    fn controls(&self, owner: &Controller, s: &Surface) -> Controls {
        if let Some(c) = self
            .controls
            .borrow()
            .as_ref()
            .filter(|c| c.token == s.token && c.confirmation == s.confirmation_token)
            .cloned()
        {
            return c;
        }
        let old = self.controls.borrow_mut().take();
        if let Some(c) = old {
            c.cleanup();
        }
        let normal = Look::Button(ui::Emphasis::Normal);
        let confirmation = s.confirmation_token.unwrap_or(0);
        let buttons = vec![
            self.button(owner, s.token, "Refresh", Some(Operation::Refresh), normal),
            self.button(owner, s.token, "Collect Statistics", Some(Operation::Enabled { expected: s.enabled, value: !s.enabled }), Look::Switch),
            self.button(owner, s.token, "Export Diagnostics…", None, normal),
            self.button(owner, s.token, "Reset Analytics…", Some(Operation::ConfirmReset), normal),
            self.button(owner, s.token, "Reset Analytics", Some(Operation::Reset { confirmation }), Look::Button(ui::Emphasis::Destructive)),
            self.button(owner, s.token, "Cancel", Some(Operation::CancelReset { confirmation }), normal),
        ];
        buttons[1].setButtonType(NSButtonType::Switch);
        buttons[1].setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
        let retention: Retained<RetentionPopup> = unsafe {
            let p = RetentionPopup::alloc(owner.mtm()).set_ivars(PopupState {
                owner: RefCell::new(Some(Weak::new(owner))),
                token: Cell::new(s.token),
                expected: Cell::new(s.retention_days),
            });
            msg_send![super(p),initWithFrame:rect(0.,0.,130.,size::CONTROL),pullsDown:false]
        };
        retention.setBordered(false);
        retention.setFocusRingType(NSFocusRingType::None);
        retention.setAccessibilityElement(true);
        retention.setAccessibilityRole(Some(unsafe { NSAccessibilityPopUpButtonRole }));
        retention.setAccessibilityLabel(Some(&NSString::from_str("Keep Recent Activity")));
        unsafe {
            retention.setTarget(Some(&retention));
            retention.setAction(Some(sel!(invoke:)));
        }
        let c = Controls {
            buttons,
            suggestions: vec![],
            retention,
            token: s.token,
            confirmation: s.confirmation_token,
        };
        *self.controls.borrow_mut() = Some(c.clone());
        c
    }
    /// The buttons of the suggestions. One that is still offered stays, and
    /// with it the keyboard focus.
    fn suggestions(&self, owner: &Controller, s: &Surface) -> Vec<Retained<DashboardButton>> {
        if nothing(s) {
            let (operation, title) = if s.enabled { (Operation::OpenLauncher, "Open Launcher") } else { (Operation::Enabled { expected: false, value: true }, "Turn On Statistics") };
            return self.offer(owner, s, vec![(operation, title, title.into())]);
        }
        let mut wanted: Vec<_> = s.insights.shortcut_suggestions.iter().map(|row| (Operation::Shortcut { id: row.id.clone() }, "Record Hotkey…", format!("Record Hotkey… for {}", row.name))).collect();
        if s.insights.unused_commands > 0 {
            wanted.push((Operation::ShowUnused, "Show Commands", "Show Commands that were never used".into()));
        }
        self.offer(owner, s, wanted)
    }
    fn offer(&self, owner: &Controller, s: &Surface, wanted: Vec<(Operation, &str, String)>) -> Vec<Retained<DashboardButton>> {
        let emphasis = if nothing(s) { ui::Emphasis::Primary } else { ui::Emphasis::Normal };
        let old = self.controls.borrow_mut().as_mut().map(|c| std::mem::take(&mut c.suggestions)).unwrap_or_default();
        let (kept, retired): (Vec<_>, Vec<_>) = old.into_iter().partition(|(operation, _)| wanted.iter().any(|(next, ..)| next == operation));
        for (_, button) in retired {
            button.ivars().binding.borrow_mut().take();
            button.removeFromSuperview();
        }
        let next: Vec<_> = wanted
            .into_iter()
            .map(|(operation, title, label)| {
                let button = kept.iter().find(|(old, _)| *old == operation).map(|(_, button)| button.clone())
                    .unwrap_or_else(|| self.button(owner, s.token, title, Some(operation.clone()), Look::Button(emphasis)));
                button.setAccessibilityLabel(Some(&NSString::from_str(&label)));
                button.setEnabled(!s.busy && !s.confirming_reset);
                (operation, button)
            })
            .collect();
        let buttons = next.iter().map(|(_, button)| button.clone()).collect();
        if let Some(c) = self.controls.borrow_mut().as_mut() {
            c.suggestions = next;
        }
        buttons
    }
    /// Bars on one scale from zero, with the last one always labelled. The
    /// days before `recent` are lighter.
    fn chart(&self, main: MainThreadMarker, points: &[Point], recent: usize, width: f64) -> Retained<ui::Shape> {
        let line = Type::Caption.line();
        let highest = points.iter().filter_map(|p| p.uses).max().unwrap_or(0);
        let top = round_scale(highest);
        let root = ui::Shape::group(main, rect(0., 0., width, CHART + line + space::XL + space::S));
        let scale = ui::text(main, &top.to_string(), Type::Caption, ui::Role::Muted);
        let labels = scale.frame().size.width.ceil() + space::S;
        let (left, right, floor) = (space::L + labels, width - space::L, space::M + line / 2. + CHART);
        for value in if top > 1 { vec![0, top / 2, top] } else { vec![0, top] } {
            let y = floor - CHART * value as f64 / top as f64;
            root.addSubview(&ui::divider(main, left, y, right - left));
            let label = ui::text(main, &value.to_string(), Type::Caption, ui::Role::Muted);
            let own = label.frame().size;
            label.setFrameOrigin(NSPoint::new(left - space::S - own.width, y - line / 2.));
            label.setAccessibilityElement(false);
            root.addSubview(&label);
        }
        let step = (right - left) / points.len().max(1) as f64;
        let bar_width = (step * 0.7).clamp(1.5, space::XL).min(step);
        for (i, p) in points.iter().enumerate() {
            let height = p.uses.map_or(0., |uses| (CHART * uses as f64 / top as f64).max(if uses > 0 { 2. } else { 0. }));
            let x = left + i as f64 * step + (step - bar_width) / 2.;
            // An empty day still is an element that VoiceOver can read.
            let role = if i + recent >= points.len() { ui::Role::Ink } else { ui::Role::Quiet };
            let bar = ui::Shape::new(main, rect(x, floor - height.max(1.), bar_width, height.max(1.)), ui::Paint { fill: (height > 0.).then_some(role), line: None, radius: (bar_width / 4.).min(space::XS / 2.) });
            bar.setAccessibilityElement(true);
            bar.setAccessibilityRole(Some(unsafe { NSAccessibilityValueIndicatorRole }));
            bar.setAccessibilityLabel(Some(&NSString::from_str(&p.accessibility)));
            let value = p.uses.map(uses_text).unwrap_or_else(|| "Not recorded".into());
            unsafe {
                bar.setAccessibilityValue(Some(&NSString::from_str(&value)));
            }
            bar.setToolTip(Some(&NSString::from_str(&format!("{}: {value}", p.accessibility))));
            root.addSubview(&bar);
            self.bars.borrow_mut().push(bar);
        }
        // From the last bar back, so that now is always on the axis.
        let every = (LABEL / step).ceil().max(1.) as usize;
        for (i, p) in points.iter().enumerate().rev().step_by(every) {
            let label = ui::text(main, &p.label, Type::Caption, ui::Role::Muted);
            let own = label.frame().size.width;
            let middle = left + (i as f64 + 0.5) * step;
            let x = (middle - own / 2.).min(right - own);
            if x < left - space::XS {
                break;
            }
            label.setFrameOrigin(NSPoint::new(x.round(), floor + space::XS));
            label.setAccessibilityElement(false);
            root.addSubview(&label);
        }
        root
    }
    /// One large number with a sentence about it.
    fn figure(main: MainThreadMarker, value: &str, about: &str, control: Option<&NSView>, width: f64) -> Retained<ui::Shape> {
        let taken = control.map_or(0., |view| view.frame().size.width + space::L);
        let number = ui::text(main, value, Type::Figure, ui::Role::Ink);
        let more = ui::paragraph(main, about, Type::Secondary, ui::Role::Muted, width - 2. * space::L);
        let own = number.frame().size;
        let height = space::M + own.height + space::XS + more.frame().size.height + space::M;
        let root = ui::Shape::group(main, rect(0., 0., width, height));
        number.setFrame(rect(space::L, space::M, own.width.ceil().min(width - 2. * space::L - taken), own.height));
        more.setFrameOrigin(NSPoint::new(space::L, space::M + own.height + space::XS));
        root.addSubview(&number);
        root.addSubview(&more);
        if let Some(control) = control {
            let line = space::M + number.firstBaselineOffsetFromTop();
            let y = ui::control_baseline(control).map_or(space::L, |own| line - own);
            control.setFrameOrigin(NSPoint::new(width - space::L - control.frame().size.width, y));
            root.addSubview(control);
        }
        root
    }
    /// A name, its part of the whole as a bar, and the numbers.
    fn share(main: MainThreadMarker, row: &Share, width: f64) -> Retained<ui::Shape> {
        let root = ui::Shape::group(main, rect(0., 0., width, size::ROW));
        let name_width = (width * 0.36).round();
        let name = ui::text(main, &row.name, Type::Body, ui::Role::Ink);
        name.setFrameSize(NSSize::new(name_width.min(name.frame().size.width.ceil()), name.frame().size.height));
        ui::center(&name, space::L, size::ROW);
        root.addSubview(&name);
        let value = ui::text(main, &format!("{} · {}", uses_text(row.uses), percent(row.share)), Type::Secondary, ui::Role::Muted);
        let value_width = value.frame().size.width.ceil();
        ui::center(&value, width - space::L - value_width, size::ROW);
        root.addSubview(&value);
        let (x, room) = (space::L + name_width + space::M, width - name_width - 2. * space::L - 2. * space::M - VALUE);
        let paint = |role| ui::Paint { fill: Some(role), line: None, radius: METER / 2. };
        let track = ui::Shape::new(main, rect(x, (size::ROW - METER) / 2., room.max(0.), METER), paint(ui::Role::Fill));
        track.addSubview(&ui::Shape::new(main, rect(0., 0., (room * row.share.clamp(0., 1.)).max(METER), METER), paint(ui::Role::Ink)));
        track.setAccessibilityElement(false);
        root.addSubview(&track);
        root
    }
    /// Text columns: the first takes the room that the others leave.
    fn cells(main: MainThreadMarker, cells: &[&str], role: Type, width: f64) -> Retained<ui::Shape> {
        let root = ui::Shape::group(main, rect(0., 0., width, size::ROW));
        let others = cells.len().saturating_sub(1) as f64 * COLUMN;
        for (index, value) in cells.iter().enumerate() {
            let tone = if index == 0 && role != Type::Caption { ui::Role::Ink } else { ui::Role::Muted };
            let label = ui::text(main, value, role, tone);
            let own = label.frame().size;
            let room = if index == 0 { width - 2. * space::L - others } else { COLUMN - space::S };
            let shown = own.width.ceil().min(room);
            label.setFrameSize(NSSize::new(shown, own.height));
            let x = if index == 0 { space::L } else { width - space::L - (cells.len() - 1 - index) as f64 * COLUMN - shown };
            ui::center(&label, x, size::ROW);
            root.addSubview(&label);
        }
        root
    }
    pub fn apply(&self, owner: &Controller, surface: Option<Arc<Surface>>) {
        let bounds = unsafe { self.scroll.superview() }
            .map(|v| v.bounds())
            .unwrap_or(self.scroll.frame());
        let message = surface.as_ref().map_or("", |s| s.storage_error.as_deref().unwrap_or(&s.message));
        let frame = crate::native_settings::page_frame(bounds.size, message);
        let changed_size = self.width.replace(bounds.size.width) != bounds.size.width
            || self.scroll.frame() != frame;
        self.scroll.setFrame(frame);
        self.scroll.setHidden(surface.is_none());
        let Some(s) = surface else {
            self.retire_dialog();
            self.restore_focus.borrow_mut().take();
            self.current.borrow_mut().take();
            let old = self.controls.borrow_mut().take();
            if let Some(c) = old {
                c.cleanup();
            }
            return;
        };
        let graphite = owner.management_graphite();
        let colors = crate::native_settings::palette(&self.document, graphite);
        let colors_changed = self.palette.replace(colors) != colors;
        let old = self.current.borrow().clone();
        if old.as_ref().is_some_and(|v| v.token != s.token) {
            self.retire_dialog();
            self.restore_focus.borrow_mut().take();
        }
        if !changed_size && !colors_changed && old.as_ref().is_some_and(|v| **v == *s) {
            return;
        }
        let focus = self.focus_key().or_else(|| self.restore_focus.borrow_mut().take());
        let controls = self.controls(owner, &s);
        let suggestions = self.suggestions(owner, &s);
        self.bars.borrow_mut().clear();
        for v in self.content.take() {
            v.removeFromSuperview();
        }
        let main = owner.mtm();
        let width = self.width.get();
        let mut scroll = self.scroll.contentView().bounds().origin;
        let mut page = Groups::new(main, &self.document, width);
        self.overview(main, &s, &controls, &suggestions, &mut page);
        self.technical(main, &s, &controls, &mut page);
        if self.errors_asked.replace(s.errors_asked) != s.errors_asked && !s.week_errors.is_empty() {
            scroll.y = self.errors.get();
        }
        let visible = self.scroll.contentSize().height;
        let height = page.y.max(visible);
        self.content.replace(page.views);
        self.document.setFrame(rect(0., 0., width, height));
        self.scroll.contentView().scrollToPoint(NSPoint::new(scroll.x, scroll.y.min((height - visible).max(0.))));
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
        for (i, b) in controls.buttons.iter().enumerate() {
            b.setEnabled((!s.busy && (!s.confirming_reset || i == 4 || i == 5)) || i == 5);
        }
        unsafe {
            controls.buttons[1].setAccessibilityValue(Some(
                &objc2_foundation::NSNumber::numberWithBool(s.enabled),
            ));
        }
        controls.buttons[1].setState(if s.enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        if let Some(binding) = controls.buttons[1].ivars().binding.borrow_mut().as_mut() {
            binding.operation = Some(Operation::Enabled {
                expected: s.enabled,
                value: !s.enabled,
            });
        }
        let mut values = vec![7, 30, 90];
        if !values.contains(&s.retention_days) {
            values.insert(0, s.retention_days);
        }
        let old_values: Vec<_> = controls
            .retention
            .itemArray()
            .iter()
            .map(|i| i.tag() as i64)
            .collect();
        if old_values != values {
            controls.retention.removeAllItems();
            for value in &values {
                controls
                    .retention
                    .addItemWithTitle(&NSString::from_str(&format!("{value} days")));
                if let Some(item) = controls.retention.lastItem() {
                    item.setTag(*value as isize);
                }
            }
        }
        controls.retention.selectItemAtIndex(
            values
                .iter()
                .position(|n| *n == s.retention_days)
                .unwrap_or(0) as isize,
        );
        controls.retention.ivars().expected.set(s.retention_days);
        controls
            .retention
            .setEnabled(!s.busy && !s.confirming_reset);
        if s.busy {
            *self.restore_focus.borrow_mut() = focus;
        } else if let (Some(key), Some(window)) = (focus, self.scroll.window()) {
            // A finished or cancelled reset goes back to where it started.
            let key = match key {
                FocusKey::Button(4 | 5) if !s.confirming_reset => FocusKey::Button(3),
                FocusKey::Button(3) if s.confirming_reset => FocusKey::Button(5),
                key => key,
            };
            if let Some(view) = self.focus_view(&key).filter(|view| !view.isHidden()) {
                window.makeFirstResponder(Some(&view));
            }
        }
        if s.confirming_reset
            && old
                .as_ref()
                .is_none_or(|v| v.confirmation_token != s.confirmation_token)
        {
            if let Some(w) = self.scroll.window() {
                w.makeFirstResponder(Some(&controls.buttons[5]));
            }
        }
        *self.current.borrow_mut() = Some(s);
    }
    /// For the user: the week, what is used, how, and what could be quicker.
    fn overview(&self, main: MainThreadMarker, s: &Surface, controls: &Controls, suggestions: &[Retained<DashboardButton>], page: &mut Groups<'_>) {
        let width = page.width;
        page.heading("Last 7 Days");
        if nothing(s) {
            let refresh = &controls.buttons[0];
            let (title, hint) = if s.enabled {
                ("Nothing to show yet", "Open something with Ruycast, and this page shows what you use most and the time it saves.")
            } else {
                ("Statistics are off", "Turn them on to see what you use most and the time it saves. They stay on this Mac.")
            };
            let empty = ui::empty_state(main, "chart.bar", title, hint, suggestions.first().map(|button| &****button), rect(0., 0., width, EMPTY));
            refresh.setFrameOrigin(NSPoint::new(width - space::L - refresh.frame().size.width, space::L));
            empty.addSubview(refresh);
            page.card(&[empty]);
            return;
        }
        let mut about = week_text(&s.insights.week);
        if s.trend.iter().rev().skip(7).any(|day| day.uses.unwrap_or(0) > 0) {
            about.push_str(" The highlighted bars are these 7 days.");
        }
        page.card(&[
            Self::figure(main, &uses_text(s.insights.week.uses), &about, Some(&controls.buttons[0]), width),
            self.chart(main, &s.trend, 7, width),
        ]);
        let since = |title: &str| format!("{title} Since {}", s.started);
        if !s.insights.top_commands.is_empty() {
            page.heading(&since("Most Used"));
            let rows: Vec<_> = s.insights.top_commands.iter().map(|row| Self::share(main, row, width)).collect();
            page.card(&rows);
        }
        if !s.insights.started_with.is_empty() {
            page.heading("How You Start Commands");
            let rows: Vec<_> = s.insights.started_with.iter().map(|row| Self::share(main, row, width)).collect();
            page.card(&rows);
        }
        if s.insights.seconds_saved > 0 {
            page.heading(&since("Time Saved"));
            page.card(&[Self::figure(main, &saved_text(s.insights.seconds_saved), &assumption_text(), None, width)]);
        }
        let mut rows: Vec<_> = s
            .insights
            .shortcut_suggestions
            .iter()
            .zip(suggestions)
            .map(|(row, button)| page.row(&format!("Give {} a hotkey", row.name), &format!("You opened it {} times by searching.", row.launches), Some(button)))
            .collect();
        if let (true, Some(button)) = (s.insights.unused_commands > 0, suggestions.last()) {
            let count = s.insights.unused_commands;
            let (title, help) = if count == 1 { ("1 command was never used".into(), "Turn it off to keep search short.") } else { (format!("{count} commands were never used"), "Turn off what you do not need to keep search short.") };
            rows.push(page.row(&title, help, Some(button)));
        }
        if !rows.is_empty() {
            page.heading("Suggestions");
            page.card(&rows);
        }
    }
    /// For finding out what is wrong, and the choices about the data itself.
    fn technical(&self, main: MainThreadMarker, s: &Surface, controls: &Controls, page: &mut Groups<'_>) {
        let width = page.width;
        page.y += space::S;
        page.add(&ui::divider(main, 0., 0., width), space::XL);
        page.add(&ui::text(main, "Technical Details", Type::Title, ui::Role::Ink), space::L);
        if s.hourly_uses > 0 {
            page.heading("Last 24 Hours");
            let mut info = format!("{} in total, this hour included.", uses_text(s.hourly_uses));
            if let Some(date) = &s.recording_since {
                info.push_str(&format!(" Recording since {date}."));
            }
            page.card(&[self.chart(main, &s.hours, s.hours.len(), width), page.row(&info, "", None)]);
        }
        if !s.commands.is_empty() {
            page.heading("Commands");
            let mut rows = vec![Self::cells(main, &["Name", "Uses", "Failed", "p95"], Type::Caption, width)];
            rows.extend(s.commands.iter().map(|row| Self::cells(main, &[&row.name, &row.uses.to_string(), &row.failures.to_string(), &row.p95], Type::Body, width)));
            if s.omitted_commands > 0 {
                rows.push(page.row(&format!("Additional commands: {} uses", s.omitted_commands), "", None));
            }
            page.card(&rows);
        }
        if !s.timings.is_empty() {
            page.heading("Timings");
            let mut rows: Vec<_> = s.timings.iter().map(|(name, value)| page.row(name, "", Some(&ui::text(main, &format!("{value} p95"), Type::Body, ui::Role::Muted)))).collect();
            rows.push(page.row("About p95", "95 of 100 are at least this fast. Uses the latest 32 per command and 256 per measurement.", None));
            page.card(&rows);
        }
        if !s.week_errors.is_empty() {
            self.errors.set(page.y - space::L);
            page.heading("Errors This Week");
            let rows: Vec<_> = s.week_errors.iter().map(|row| {
                let count = ui::text(main, &format!("{} of {} runs failed", row.failures, row.runs), Type::Secondary, ui::Role::Muted);
                page.row(&row.name, &row.last_error, Some(&count))
            }).collect();
            page.card(&rows);
        }
        if !s.errors.is_empty() {
            page.heading("Recent Errors");
            let rows: Vec<_> = s.errors.iter().map(|row| {
                let date = ui::text(main, &row.date, Type::Secondary, ui::Role::Muted);
                page.row(&row.name, &row.reason, Some(&date))
            }).collect();
            page.card(&rows);
        }
        let empty = nothing_recorded(&[
            ("uses in the last 24 hours", s.hourly_uses == 0),
            ("commands", s.commands.is_empty()),
            ("timings", s.timings.is_empty()),
            ("errors this week", s.week_errors.is_empty()),
            ("recent errors", s.errors.is_empty()),
        ]);
        if let Some(text) = empty {
            page.add(&ui::paragraph(main, &text, Type::Secondary, ui::Role::Muted, width), space::XL);
        }
        page.heading("Data on This Mac");
        let mut rows = vec![
            page.row("Collect Statistics", "Counts, times and error codes. No text you type and no clipboard contents.", Some(&controls.buttons[1])),
            page.row("Keep Recent Activity", "Days, hours and errors. The totals stay until you reset them.", Some(&controls.retention)),
            page.row("Export", "Totals and timings without the names of your commands.", Some(&controls.buttons[2])),
        ];
        for i in [4, 5] {
            controls.buttons[i].setHidden(!s.confirming_reset);
        }
        controls.buttons[3].setHidden(s.confirming_reset);
        if s.confirming_reset {
            let both = ui::Shape::group(main, rect(0., 0., 0., size::CONTROL));
            let mut x = 0.;
            for i in [5, 4] {
                let button = &controls.buttons[i];
                button.setFrameOrigin(NSPoint::new(x, 0.));
                both.addSubview(button);
                x += button.frame().size.width + space::S;
            }
            both.setFrameSize(NSSize::new(x - space::S, size::CONTROL));
            rows.push(page.row("Reset Analytics?", "Deletes analytics only. Commands and clipboard history are kept.", Some(&both)));
        } else {
            rows.push(page.row("Reset", "Starts the statistics again from zero.", Some(&controls.buttons[3])));
        }
        if s.prior_successes > 0 {
            rows.push(page.row(&format!("Includes {} earlier successful uses. Earlier failures and timings are unknown.", s.prior_successes), "", None));
        }
        page.card(&rows);
    }
    fn focus_key(&self) -> Option<FocusKey> {
        let first = self.scroll.window()?.firstResponder()?.downcast::<NSView>().ok()?;
        let controls = self.controls.borrow();
        let c = controls.as_ref()?;
        let same = |view: &NSView| std::ptr::eq(view, &*first);
        if same(&c.retention) {
            return Some(FocusKey::Retention);
        }
        c.buttons.iter().position(|b| same(b)).map(FocusKey::Button)
            .or_else(|| c.suggestions.iter().find(|(_, b)| same(b)).map(|(operation, _)| FocusKey::Suggestion(operation.clone())))
    }
    fn focus_view(&self, key: &FocusKey) -> Option<Retained<NSView>> {
        let controls = self.controls.borrow();
        let c = controls.as_ref()?;
        let view = |b: &Retained<DashboardButton>| b.clone().into_super().into_super().into_super().into_super();
        match key {
            FocusKey::Retention => Some(c.retention.clone().into_super().into_super().into_super().into_super().into_super()),
            FocusKey::Button(index) => c.buttons.get(*index).map(view),
            FocusKey::Suggestion(operation) => c.suggestions.iter().find(|(own, _)| own == operation).map(|(_, b)| view(b)),
        }
    }
    /// Every control in the order of the page; only two while it asks about
    /// the reset.
    pub fn order(&self) -> Vec<Retained<NSView>> {
        let confirming = self.confirming();
        let controls = self.controls.borrow().clone();
        let Some(c) = controls else { return vec![] };
        let keys: Vec<_> = if confirming {
            [5, 4].map(FocusKey::Button).into()
        } else {
            std::iter::once(FocusKey::Button(0)).chain(c.suggestions.iter().map(|(operation, _)| FocusKey::Suggestion(operation.clone())))
                .chain([FocusKey::Button(1), FocusKey::Retention, FocusKey::Button(2), FocusKey::Button(3)]).collect()
        };
        keys.iter().filter_map(|key| self.focus_view(key)).collect()
    }
    pub fn text_values(&self) -> Vec<String> {
        let controls = self.controls.borrow().clone();
        let mut values = crate::native_rows::texts(&self.document);
        if let Some(c) = controls {
            values.extend(
                c.buttons
                    .iter()
                    .filter(|b| !b.isHidden())
                    .map(|b| b.title().to_string()),
            );
            values.extend(
                c.retention
                    .itemArray()
                    .iter()
                    .map(|i| i.title().to_string()),
            );
        }
        values
    }
    pub fn accessibility_values(&self) -> Vec<String> {
        let bars = self.bars.borrow().clone();
        let controls = self.controls.borrow().clone();
        let mut values = crate::native_rows::texts(&self.document);
        for b in bars {
            if let Some(s) = b.accessibilityLabel() {
                values.push(s.to_string());
            }
            if let Some(s) = b
                .accessibilityValue()
                .and_then(|s| s.downcast::<NSString>().ok())
            {
                values.push(s.to_string());
            }
        }
        if let Some(c) = controls {
            for b in c.buttons.iter().chain(c.suggestions.iter().map(|(_, b)| b)) {
                if !b.isHidden() {
                    if let Some(s) = NSAccessibility::accessibilityLabel(&***b) {
                        values.push(s.to_string());
                    }
                }
            }
            if let Some(s) = NSAccessibility::accessibilityLabel(&**c.retention) {
                values.push(s.to_string());
            }
        }
        values
    }
    pub fn token(&self) -> Option<u64> {
        self.current.borrow().as_ref().map(|s| s.token)
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self) -> serde_json::Value {
        let controls = self.controls.borrow().clone();
        let current = self.current.borrow().clone();
        let text = |view: &NSView| view.downcast_ref::<NSTextField>().map(|f| (f.stringValue().to_string(), f.convertRect_toView(f.bounds(), Some(&self.document))));
        let fields = descendants(&self.document).iter().filter_map(|view| text(view)).map(|(text, frame)| serde_json::json!({"text":text,"x":frame.origin.x,"y":frame.origin.y,"width":frame.size.width,"height":frame.size.height})).collect::<Vec<_>>();
        serde_json::json!({"layout":crate::native_settings::page_layout(&self.document),"surface":current.as_deref(),"visible":!self.scroll.isHidden(),"scrollY":self.scroll.contentView().bounds().origin.y,"documentHeight":self.document.frame().size.height,"width":self.width.get(),"focused":self.focused(),"dialogOpen":self.dialog_open(),"fixtureDialog":self.fixture_dialog.get(),"dialogSerial":self.dialog_token.get(),"buttons":controls.as_ref().map(|c|c.buttons.iter().map(|b|serde_json::json!({"title":b.title().to_string(),"enabled":b.isEnabled(),"hidden":b.isHidden(),"role":NSAccessibility::accessibilityRole(&***b).map(|r|r.to_string()),"axValue":NSAccessibility::accessibilityValue(&***b).map(|v|{let s:Retained<NSString>=unsafe{msg_send![&*v,description]};s.to_string()}),"value":b.state()})).collect::<Vec<_>>()),"fields":fields,"suggestions":controls.as_ref().map(|c|c.suggestions.iter().map(|(_,b)|NSAccessibility::accessibilityLabel(&***b).map(|l|l.to_string())).collect::<Vec<_>>()),"bars":self.bars.borrow().iter().map(|b|serde_json::json!({"role":NSAccessibility::accessibilityRole(&***b).map(|r|r.to_string()),"label":NSAccessibility::accessibilityLabel(&***b).map(|r|r.to_string()),"value":NSAccessibility::accessibilityValue(&***b).map(|r|{let s:Retained<NSString>=unsafe{msg_send![&*r,description]};s.to_string()})})).collect::<Vec<_>>(),"text":self.text_values(),"accessibility":self.accessibility_values()})
    }
    #[cfg(feature = "test-tools")]
    pub fn focus(&self, index: usize) -> bool {
        let b = self
            .controls
            .borrow()
            .as_ref()
            .and_then(|c| c.buttons.get(index))
            .cloned();
        if let Some(b) = b {
            self.scroll
                .window()
                .is_some_and(|w| w.makeFirstResponder(Some(&*b)))
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn focused(&self) -> Option<String> {
        self.scroll
            .window()
            .and_then(|w| w.firstResponder())
            .and_then(|r| r.downcast::<NSButton>().ok())
            .map(|b| b.title().to_string())
    }
    pub fn advance_focus(&self, reverse: bool) {
        if let Some(w) = self.scroll.window() {
            let current = w.firstResponder().and_then(|r| r.downcast::<NSView>().ok());
            let next = current.and_then(|v| unsafe {
                if reverse {
                    v.previousKeyView()
                } else {
                    v.nextKeyView()
                }
            });
            if let Some(next) = next {
                w.makeFirstResponder(Some(&*next));
            } else {
                let first = self
                    .controls
                    .borrow()
                    .as_ref()
                    .and_then(|c| c.buttons.get(if self.confirming() { 5 } else { 0 }))
                    .cloned();
                if let Some(first) = first {
                    w.makeFirstResponder(Some(&*first));
                }
            }
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn click(&self, index: usize) -> bool {
        if self.dialog_open() {
            return false;
        }
        let button = self
            .controls
            .borrow()
            .as_ref()
            .and_then(|c| c.buttons.get(index))
            .cloned();
        if let Some(b) = button.filter(|b| b.isEnabled() && !b.isHidden()) {
            unsafe {
                b.performClick(None);
            }
            true
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn click_suggestion(&self, index: usize) -> bool {
        let button = self.controls.borrow().as_ref().and_then(|c| c.suggestions.get(index)).map(|(_, b)| b.clone());
        button.filter(|b| b.isEnabled()).map(|b| unsafe { b.performClick(None) }).is_some()
    }
    #[cfg(feature = "test-tools")]
    pub fn retention(&self, value: i64) -> bool {
        if self.dialog_open() {
            return false;
        }
        let control = self.controls.borrow().as_ref().map(|c| c.retention.clone());
        if let Some(p) = control.filter(|p| p.isEnabled()) {
            if !p.selectItemWithTag(value as isize) {
                return false;
            }
            unsafe {
                let _: () = msg_send![&*p,invoke:Option::<&objc2_foundation::NSObject>::None];
            }
            true
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn retain_control(&self, index: usize) {
        let b = self
            .controls
            .borrow()
            .as_ref()
            .and_then(|c| c.buttons.get(index))
            .cloned();
        *self.stale.borrow_mut() = b;
    }
    #[cfg(feature = "test-tools")]
    pub fn click_stale(&self) -> bool {
        let b = self.stale.borrow().clone();
        if let Some(b) = b {
            unsafe {
                let _: () = msg_send![&*b,invoke:Option::<&objc2_foundation::NSObject>::None];
            }
            true
        } else {
            false
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn complete_fixture(
        &self,
        owner: &Controller,
        serial: u64,
        token: u64,
        accepted: bool,
        path: Option<std::path::PathBuf>,
    ) -> bool {
        if !self.fixture_dialog.get() || !self.finish_dialog(serial) {
            return false;
        }
        if accepted {
            owner.dashboard_control(
                token,
                path.map(Operation::Export)
                    .unwrap_or(Operation::ExportPathUnavailable),
            );
        }
        true
    }
    #[cfg(feature = "test-tools")]
    pub fn scroll_to(&self, y: f64) {
        self.scroll.contentView().scrollToPoint(NSPoint::new(0., y));
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
    }
    #[cfg(feature = "test-tools")]
    pub fn snapshot(&self, path: &std::path::Path) -> Result<(), String> {
        self.document.layoutSubtreeIfNeeded();
        let bitmap = self
            .document
            .bitmapImageRepForCachingDisplayInRect(self.document.bounds())
            .ok_or("Dashboard render allocation failed")?;
        self.document
            .cacheDisplayInRect_toBitmapImageRep(self.document.bounds(), &bitmap);
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        }
        .ok_or("Dashboard PNG unavailable")?;
        std::fs::write(path, unsafe { data.as_bytes_unchecked() }).map_err(|e| e.to_string())
    }
    pub fn confirmation_token(&self) -> Option<u64> {
        self.current
            .borrow()
            .as_ref()
            .and_then(|s| s.confirmation_token)
    }
    pub fn confirming(&self) -> bool {
        self.current
            .borrow()
            .as_ref()
            .is_some_and(|s| s.confirming_reset)
    }
    pub fn dialog_open(&self) -> bool {
        self.dialog_token.get() != 0
    }
    pub fn retire_dialog(&self) {
        self.dialog_token.set(0);
        self.fixture_dialog.set(false);
        let old = self.dialog.borrow_mut().take();
        if let Some(panel) = old {
            unsafe {
                panel.cancel(None);
            }
        }
    }
    pub fn cleanup(&self) {
        self.retire_dialog();
        let old = self.controls.borrow_mut().take();
        if let Some(c) = old {
            c.cleanup();
        }
        self.current.borrow_mut().take();
    }
    pub fn begin_export(&self, owner: &Controller, token: u64, window: &NSWindow, hidden: bool) {
        if !owner.dashboard_live(token)
            || self.token() != Some(token)
            || self.dialog_open()
            || self.current.borrow().as_ref().is_some_and(|s| s.busy)
        {
            return;
        }
        let Some(serial) = self.dialog_serial.get().checked_add(1) else {
            return;
        };
        self.dialog_serial.set(serial);
        self.dialog_token.set(serial);
        if hidden {
            self.fixture_dialog.set(true);
            return;
        }
        // No NSSavePanel construction at all in hidden fixture mode: native save
        // panels may display remote/XPC UI even when their parent is offscreen.
        if !owner.dashboard_live(token) {
            self.retire_dialog();
            return;
        }
        let panel = NSSavePanel::savePanel(owner.mtm());
        panel.setNameFieldStringValue(&NSString::from_str("ruycast-diagnostics.json"));
        if let Some(json) = objc2_uniform_type_identifiers::UTType::typeWithIdentifier(
            &NSString::from_str("public.json"),
        ) {
            panel.setAllowedContentTypes(&NSArray::from_slice(&[&*json]));
        }
        if !owner.dashboard_live(token)
            || self.dialog_token.get() != serial
            || self.token() != Some(token)
        {
            self.retire_dialog();
            return;
        }
        *self.dialog.borrow_mut() = Some(panel.clone());
        let weak = Weak::new(owner);
        let receive = panel.clone();
        let block = block2::RcBlock::new(move |response: NSModalResponse| {
            if let Some(owner) = weak.load() {
                owner.dashboard_export_completed(
                    serial,
                    token,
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
        self.fixture_dialog.set(false);
        let old = self.dialog.borrow_mut().take();
        drop(old);
        true
    }
}
