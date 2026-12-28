//! The page of a form: cards of labelled lines that keep their controls when
//! the window, a note or a folded part changes their place.
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSSize};
use ruycast_native::components::{rect, Paint, Role, Shape};
use ruycast_native::form_parts as parts;
use ruycast_native::form_rules::{grid, INK, LINE};
use ruycast_native::theme::{radius, size, space, Type};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Place {
    /// One line high, as wide as the fields.
    Field,
    /// One line high, with a width of its own.
    Own,
    /// A box of this height in the column of the fields.
    Box(f64),
    /// Below its label, over the whole width; `None` takes the room that the
    /// window has left.
    Wide(Option<f64>),
    /// The line that folds everything after it.
    Fold,
}
pub(crate) struct Line {
    pub key: &'static str,
    pub place: Place,
    pub label: Option<Retained<NSTextField>>,
    pub control: Retained<NSView>,
    /// A smaller control right after one with a width of its own.
    pub after: Option<Retained<NSView>>,
    /// Smaller controls that end at the right edge of the line.
    pub beside: Vec<Retained<NSView>>,
    pub hint: String,
    card: usize,
    /// What VoiceOver says about the control when nothing is wrong.
    help: RefCell<Option<Retained<objc2_foundation::NSString>>>,
    note: RefCell<Option<Retained<NSTextField>>>,
    status: RefCell<Option<(String, Role)>>,
}
impl Line {
    pub fn new(main: MainThreadMarker, key: &'static str, title: &str, control: &NSView, place: Place) -> Self {
        Self {
            key,
            place,
            label: (!title.is_empty()).then(|| parts::label(main, title)),
            control: control.retain(),
            after: None,
            beside: vec![],
            hint: String::new(),
            card: 0,
            help: RefCell::new(None),
            note: RefCell::new(None),
            status: RefCell::new(None),
        }
    }
    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = hint.into();
        self
    }
    fn views(&self) -> Vec<Retained<NSView>> {
        let mut views: Vec<Retained<NSView>> = self.label.iter().map(|label| label.clone().into_super().into_super()).collect();
        views.push(self.control.clone());
        views.extend(self.after.iter().cloned());
        views.extend(self.beside.iter().cloned());
        views.extend(self.note.borrow().iter().map(|note| note.clone().into_super().into_super()));
        views
    }
}
/// The text in a box, or the control itself.
fn inside(view: &Retained<NSView>) -> Retained<NSView> {
    view.downcast_ref::<NSScrollView>().and_then(|scroll| scroll.documentView()).unwrap_or_else(|| view.clone())
}
pub(crate) struct Page {
    pub scroll: Retained<NSScrollView>,
    pub document: Retained<Shape>,
    cards: RefCell<Vec<Retained<Shape>>>,
    lines: RefCell<Vec<Line>>,
    open: Cell<bool>,
    #[cfg(feature = "test-tools")]
    pub arranged: Cell<u64>,
}
impl Page {
    pub fn new(main: MainThreadMarker, parent: &NSView) -> Self {
        let scroll = NSScrollView::new(main);
        parts::dress_scroll(&scroll);
        let document = Shape::group(main, rect(0., 0., 1., 1.));
        scroll.setDocumentView(Some(&document));
        parent.addSubview(&scroll);
        Self {
            scroll,
            document,
            cards: RefCell::new(vec![]),
            lines: RefCell::new(vec![]),
            open: Cell::new(true),
            #[cfg(feature = "test-tools")]
            arranged: Cell::new(0),
        }
    }
    pub fn clear(&self) {
        for view in self.document.subviews().to_vec() {
            view.removeFromSuperview();
        }
        self.cards.borrow_mut().clear();
        self.lines.borrow_mut().clear();
        self.open.set(true);
    }
    /// The next lines belong together, on a card of their own.
    pub fn card(&self) {
        let card = Shape::new(self.document.mtm(), rect(0., 0., 1., 1.), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
        self.document.addSubview(&card);
        self.cards.borrow_mut().push(card);
    }
    pub fn add(&self, mut line: Line) {
        line.card = self.cards.borrow().len().saturating_sub(1);
        *line.help.borrow_mut() = inside(&line.control).accessibilityHelp();
        for view in line.views() {
            self.document.addSubview(&view);
        }
        self.lines.borrow_mut().push(line);
    }
    /// Shows or hides everything after the fold.
    pub fn unfold(&self, open: bool) {
        self.open.set(open);
        self.arrange();
    }
    pub fn folds(&self, key: &str) -> bool {
        let lines = self.lines.borrow();
        let fold = lines.iter().position(|line| line.place == Place::Fold);
        !self.open.get() && fold.is_some_and(|fold| lines[fold..].iter().any(|line| line.key == key))
    }
    /// Says something below a line instead of its hint; `None` brings the hint
    /// back. True when the page has to be arranged again.
    pub fn say(&self, key: &str, status: Option<(String, Role)>) -> bool {
        let lines = self.lines.borrow();
        let Some(line) = lines.iter().find(|line| line.key == key).filter(|line| *line.status.borrow() != status) else { return false };
        *line.status.borrow_mut() = status;
        true
    }
    pub fn note(&self, key: &str) -> Option<String> {
        let lines = self.lines.borrow();
        let line = lines.iter().find(|line| line.key == key)?;
        let note = line.note.borrow();
        note.as_ref().filter(|note| !note.isHidden()).map(|note| note.stringValue().to_string())
    }
    /// What takes the keyboard in a line.
    pub fn control(&self, key: &str) -> Option<Retained<NSView>> {
        self.lines.borrow().iter().find(|line| line.key == key).map(|line| inside(&line.control))
    }
    /// Scrolls to a line together with what is said below it.
    pub fn reveal(&self, key: &str) {
        let lines = self.lines.borrow();
        let Some(line) = lines.iter().find(|line| line.key == key) else { return };
        let mut frame = line.control.frame();
        if let Some(note) = line.note.borrow().as_ref().filter(|note| !note.isHidden()) {
            frame.size.height = note.frame().origin.y + note.frame().size.height - frame.origin.y;
        }
        drop(lines);
        self.document.scrollRectToVisible(rect(frame.origin.x, frame.origin.y - space::L, frame.size.width, frame.size.height + 2. * space::L));
    }
    /// Puts everything in its place. It never replaces a control, so typing,
    /// composition and undo go on.
    pub fn arrange(&self) {
        #[cfg(feature = "test-tools")]
        self.arranged.set(self.arranged.get() + 1);
        let main = self.document.mtm();
        // A scroller that is always there stands in the gutter.
        let window = self.scroll.frame().size;
        let column = (window.width - 2. * space::GUTTER).clamp(1., size::PAGE_WIDTH);
        let (lines, cards) = (self.lines.borrow(), self.cards.borrow());
        let own = |label: &NSTextField| label.sizeThatFits(NSSize::new(10_000., 10_000.));
        let longest = lines
            .iter()
            .filter(|line| !matches!(line.place, Place::Wide(_) | Place::Fold))
            .filter_map(|line| line.label.as_ref().map(|label| own(label).width))
            .fold(0., f64::max);
        let grid = grid(column, longest, space::L);
        let (left, inner) = (space::GUTTER + space::L, column - 2. * space::L);
        let (mut y, mut shown, mut folded) = (space::XS, true, false);
        let mut card: Option<(usize, f64)> = None;
        let close = |card: &mut Option<(usize, f64)>, y: &mut f64| {
            if let Some((index, top)) = card.take() {
                *y += space::M - space::S;
                cards[index].setFrame(rect(space::GUTTER, top, column, *y - top));
                *y += space::L;
            }
        };
        for line in lines.iter() {
            // Only a fold hides here; the link editor hides the text itself.
            for view in line.views().iter().filter(|_| folded) {
                view.setHidden(!shown);
            }
            if line.place == Place::Fold {
                close(&mut card, &mut y);
                line.control.setFrame(rect(space::GUTTER, y, line.control.frame().size.width, size::CONTROL));
                y += LINE;
                (shown, folded) = (self.open.get(), true);
                continue;
            }
            if !cards.is_empty() && card.is_none_or(|(index, _)| index != line.card) {
                close(&mut card, &mut y);
                if folded {
                    cards[line.card].setHidden(!shown);
                }
                if shown {
                    card = Some((line.card, y));
                    y += space::M;
                }
            }
            if !shown {
                continue;
            }
            let mut right = left + inner;
            for view in line.beside.iter().rev() {
                let own = view.frame().size;
                right -= own.width;
                view.setFrame(rect(right, y + ((size::CONTROL - own.height) / 2.).round(), own.width, own.height));
                right -= space::S;
            }
            let end = if line.beside.is_empty() { right } else { right.max(left) };
            if let Some(label) = &line.label {
                parts::place_label(label, left, y, if matches!(line.place, Place::Wide(_)) { end - left } else { grid.label });
            }
            let field = space::GUTTER + grid.field_x;
            let (x, width) = match line.place {
                Place::Wide(height) => {
                    y += size::CONTROL + space::XS;
                    let height = height.unwrap_or_else(|| {
                        let quiet = line.hint.is_empty() && line.status.borrow().is_none();
                        let note = if quiet { 0. } else { space::XS + 2. * Type::Secondary.line() };
                        (window.height - y - note - space::M - space::L).max(4. * LINE)
                    });
                    line.control.setFrame(rect(left, y, inner, height));
                    y += height;
                    (left, inner)
                }
                Place::Own => {
                    let own = line.control.frame().size.width.min(grid.field);
                    line.control.setFrame(rect(field, y, own, size::CONTROL));
                    if let Some(after) = &line.after {
                        after.setFrameOrigin(NSPoint::new(field + own + space::XS, y));
                    }
                    y += size::CONTROL;
                    (field, grid.field)
                }
                Place::Field | Place::Box(_) | Place::Fold => {
                    let height = if let Place::Box(height) = line.place { height } else { size::CONTROL };
                    let width = (end - field).min(grid.field).max(1.);
                    line.control.setFrame(rect(field, y, width, height));
                    y += height;
                    (field, width)
                }
            };
            if let Some(text) = line.control.downcast_ref::<NSScrollView>().and_then(|scroll| Some((scroll.contentSize().width, scroll.documentView()?))) {
                text.1.setFrameSize(NSSize::new(text.0.max(1.), text.1.frame().size.height));
            }
            y += self.annotate(main, line, x, y, width) + space::S;
        }
        close(&mut card, &mut y);
        self.document.setFrameSize(NSSize::new(self.scroll.contentSize().width.max(1.), y));
        let clip = self.scroll.contentView();
        let last = (y - clip.bounds().size.height).max(0.);
        if clip.bounds().origin.y > last {
            clip.scrollToPoint(NSPoint::new(0., last));
        }
        self.scroll.reflectScrolledClipView(&clip);
    }
    fn annotate(&self, main: MainThreadMarker, line: &Line, x: f64, y: f64, width: f64) -> f64 {
        let status = line.status.borrow();
        let (value, role) = status.as_ref().map_or((line.hint.as_str(), Role::Muted), |(value, role)| (value.as_str(), *role));
        // The note stands apart from its control, so the control says it too.
        let help = line.help.borrow().clone();
        let wrong = (role == Role::Danger).then(|| {
            let usual = help.as_ref().map(|help| help.to_string()).unwrap_or_default();
            objc2_foundation::NSString::from_str(format!("{value} {usual}").trim_end())
        });
        inside(&line.control).setAccessibilityHelp(wrong.or(help).as_deref());
        if value.is_empty() {
            if let Some(note) = line.note.borrow().as_ref() {
                note.setHidden(true);
            }
            return 0.;
        }
        let mut note = line.note.borrow_mut();
        let note = note.get_or_insert_with(|| {
            let note = parts::note(main);
            self.document.addSubview(&note);
            note
        });
        note.setHidden(false);
        parts::write_note(note, value, role);
        let height = parts::note_height(note, width + INK);
        note.setFrame(rect(x - INK, y + space::XS, width + INK, height));
        space::XS + height
    }
    /// Every control in the order of the page.
    pub fn controls(&self) -> Vec<Retained<NSView>> {
        let mut controls = vec![];
        for line in self.lines.borrow().iter() {
            // A control above a wide box comes before it.
            let (first, last): (Vec<_>, Vec<_>) = if matches!(line.place, Place::Wide(_)) { (line.beside.iter().collect(), vec![]) } else { (vec![], line.beside.iter().collect()) };
            controls.extend(first.into_iter().chain([&line.control]).chain(&line.after).chain(last).map(inside));
        }
        controls
    }
}
