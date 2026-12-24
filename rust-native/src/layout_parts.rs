//! Reads the visible controls of a hidden fixture window for `layout_rules`.
use crate::layout_rules::{Frame, OVERLAYS};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use serde_json::{json, Value};
use std::cell::Cell;

fn list(rect: NSRect) -> [f64; 4] {
    [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
}

/// The window as it draws itself, to measure what text really stands on.
struct Canvas {
    image: Option<Retained<NSBitmapImageRep>>,
    size: NSSize,
    flipped: bool,
    /// Shows through where the window draws nothing, such as a blurred ground.
    ground: [f64; 3],
}
impl Canvas {
    fn new(root: &NSView, ground: Option<[f64; 3]>) -> Self {
        let bounds = root.bounds();
        // In sRGB, as the theme.
        let image = root.bitmapImageRepForCachingDisplayInRect(bounds).and_then(|image| image.bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace()));
        if let Some(image) = &image {
            root.cacheDisplayInRect_toBitmapImageRep(bounds, image);
        }
        let window = || resolve(root, &NSColor::windowBackgroundColor()).map(|[r, g, b, _]| [r, g, b]);
        Self { image, size: bounds.size, flipped: root.isFlipped(), ground: ground.or_else(window).unwrap_or([1.; 3]) }
    }
    /// The most common color in `frame`: letters cover less than their ground.
    fn behind(&self, frame: Frame) -> Option<[f64; 3]> {
        let image = self.image.as_ref()?;
        let scale = image.pixelsWide() as f64 / self.size.width;
        let mut seen: Vec<([u8; 3], u32)> = vec![];
        const COLUMNS: usize = 24;
        const LINES: usize = 7;
        for index in 0..COLUMNS * LINES {
            let (column, line) = (index % COLUMNS, index / COLUMNS);
            let x = frame.x + frame.width * (column as f64 + 0.5) / COLUMNS as f64;
            let y = frame.y + frame.height * (line as f64 + 0.5) / LINES as f64;
            let from_top = if self.flipped { y } else { self.size.height - y };
            let Some(color) = image.colorAtX_y((x * scale) as isize, (from_top * scale) as isize) else { continue };
            // AppKit labels these sRGB numbers as another color space, so a
            // conversion would make dark colors lighter than they are.
            let shown = over([color.redComponent(), color.greenComponent(), color.blueComponent(), color.alphaComponent()], self.ground);
            let shown = shown.map(|channel| (channel * 255.).round() as u8);
            match seen.iter_mut().find(|(known, _)| *known == shown) {
                Some((_, count)) => *count += 1,
                None => seen.push((shown, 1)),
            }
        }
        seen.into_iter().max_by_key(|(_, count)| *count).map(|(color, _)| color.map(|channel| f64::from(channel) / 255.))
    }
}
fn over([r, g, b, alpha]: [f64; 4], below: [f64; 3]) -> [f64; 3] {
    let color = [r, g, b];
    std::array::from_fn(|i| color[i] * alpha + below[i] * (1. - alpha))
}
/// `color` in the appearance of `view`.
fn resolve(view: &NSView, color: &NSColor) -> Option<[f64; 4]> {
    let resolved = Cell::new(None);
    view.effectiveAppearance().performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
        resolved.set(color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).map(|color| {
            [color.redComponent(), color.greenComponent(), color.blueComponent(), color.alphaComponent()]
        }));
    }));
    resolved.get()
}

/// `window` and `parts` of `root`: every visible text, field, button and
/// scroll area, and what is fully in view inside those areas, list rows
/// included. `ink` is the space the text really takes inside `frame`;
/// `within` names the scroll areas around a part, `row` its place in a list,
/// `baseline` the height on which its first line stands, and `overlay` the open menu or
/// editor it belongs to. `ground` is what shows through the window itself.
pub fn read(root: &NSView, ground: Option<[f64; 3]>) -> Value {
    let mut reader = Reader { root, canvas: Canvas::new(root, ground), parts: vec![], areas: 0 };
    reader.children(root, &Place::default());
    json!({"window":list(root.bounds()),"moreContrast":crate::components::more_contrast(),"parts":reader.parts})
}
#[derive(Clone, Default)]
struct Place {
    overlay: Option<&'static str>,
    within: Vec<usize>,
    viewport: Option<Frame>,
    /// The list and the row in it.
    row: Option<[usize; 2]>,
}
struct Reader<'a> {
    root: &'a NSView,
    canvas: Canvas,
    parts: Vec<Value>,
    areas: usize,
}
impl Reader<'_> {
    fn children(&mut self, view: &NSView, place: &Place) {
        for child in view.subviews().iter() {
            self.view(&child, place);
        }
    }
    /// How much of a view is left when the views around it are faded.
    fn opacity(&self, view: &NSView) -> f64 {
        let mut alpha = view.alphaValue();
        let mut above = unsafe { view.superview() };
        while let Some(next) = above.filter(|next| !std::ptr::eq(&**next, self.root)) {
            alpha *= next.alphaValue();
            above = unsafe { next.superview() };
        }
        alpha
    }
    fn frame(&self, view: &NSView, rect: NSRect) -> Frame {
        list(self.root.convertRect_fromView(rect, Some(view))).into()
    }
    fn view(&mut self, view: &NSView, place: &Place) {
        if view.isHidden() || view.alphaValue() == 0. {
            return;
        }
        let mut place = place.clone();
        if let Some(name) = view.identifier() {
            let name = name.to_string();
            place.overlay = OVERLAYS.iter().find(|known| **known == name).copied().or(place.overlay);
        }
        let frame = self.frame(view, view.bounds());
        let label = || view.accessibilityLabel().map(|label| label.to_string()).unwrap_or_default();
        if let Some(scroll) = view.downcast_ref::<NSScrollView>() {
            self.area(scroll, frame, label(), &place);
        } else if let Some(button) = view.downcast_ref::<NSButton>() {
            let title = button.title().to_string();
            let name = if title.is_empty() { label() } else { title };
            self.add("button", name, frame, frame, &place, json!({"baseline":self.stands(view)}));
        } else if let Some(field) = view.downcast_ref::<NSTextField>() {
            let text = field.stringValue().to_string();
            if field.isEditable() {
                self.add("input", label(), frame, frame, &place, json!({"baseline":self.stands(view)}));
            } else if !text.is_empty() {
                let (ink, fit) = ink(field);
                let ink = self.frame(view, ink);
                // Below its first line a text has nothing to stand beside.
                let one = field.font().is_none_or(|font| ink.height < 1.6 * (font.ascender() - font.descender()));
                let mut more = json!({"clipped":fit == Fit::Cut,"shortened":fit == Fit::Shortened,"baseline":self.stands(view),"lines":if one { 1 } else { 2 }});
                self.contrast(&mut more, view, field.textColor(), ink);
                self.add("text", text, frame, ink, &place, more);
            }
        } else {
            self.children(view, &place);
        }
    }
    fn stands(&self, view: &NSView) -> Option<f64> {
        let own = crate::components::control_baseline(view)?;
        // A text field and a button measure from their top, whichever way up.
        let top = if view.isFlipped() { own } else { view.bounds().size.height - own };
        Some(self.root.convertPoint_fromView(NSPoint::new(0., top), Some(view)).y)
    }
    fn contrast(&self, part: &mut Value, view: &NSView, color: Option<Retained<NSColor>>, ink: Frame) {
        let measured = color.and_then(|color| {
            let behind = self.canvas.behind(ink)?;
            let mut color = resolve(view, &color)?;
            color[3] *= self.opacity(view);
            let shown = over(color, behind);
            Some((crate::layout_rules::contrast(shown, behind), [shown, behind].map(|color| color.map(|channel| (channel * 255.).round()))))
        });
        part["contrast"] = json!(measured.map(|(ratio, _)| ratio));
        part["colors"] = json!(measured.map(|(_, colors)| colors));
    }
    fn area(&mut self, scroll: &NSScrollView, frame: Frame, name: String, place: &Place) {
        let Some(document) = scroll.documentView() else { return };
        let table = document.downcast_ref::<NSTableView>();
        // A list without rows shows nothing, so its frame bothers no one.
        if table.is_some_and(|table| table.numberOfRows() == 0) {
            return;
        }
        // A text box on a page may be scrolled out of view with its row.
        if place.viewport.is_some_and(|viewport| !frame.inside(viewport)) {
            return;
        }
        self.areas += 1;
        let clip = scroll.contentView();
        let mut inside = place.clone();
        inside.within.push(self.areas);
        inside.viewport = Some(self.frame(&clip, clip.bounds()));
        self.add("area", name, frame, frame, &inside, json!({"area":self.areas}));
        if let (Some(text), Some(ink)) = (document.downcast_ref::<NSTextView>(), inside.viewport) {
            // What does not fit scrolls, so it is never cut off.
            let words = text.string().to_string();
            if text.isEditable() {
                self.add("input", text.accessibilityLabel().map(|label| label.to_string()).unwrap_or_default(), ink, ink, &inside, json!({}));
            } else if !words.is_empty() {
                let mut more = json!({});
                self.contrast(&mut more, text, text.textColor(), ink);
                self.add("text", words, ink, ink, &inside, more);
            }
            return;
        }
        let Some(table) = table else { return self.view(&document, &inside) };
        let rows = table.rowsInRect(table.visibleRect());
        for row in rows.location..(rows.location + rows.length).min(table.numberOfRows() as usize) {
            inside.row = Some([self.areas, row]);
            for column in 0..table.numberOfColumns() {
                if let Some(cell) = table.viewAtColumn_row_makeIfNecessary(column, row as isize, true) {
                    self.view(&cell, &inside);
                }
            }
        }
    }
    /// Adds a part, unless it is scrolled partly out of its area.
    fn add(&mut self, kind: &str, name: String, frame: Frame, ink: Frame, place: &Place, more: Value) {
        if kind != "area" && place.viewport.is_some_and(|viewport| !frame.inside(viewport)) {
            return;
        }
        let flat = |frame: Frame| [frame.x, frame.y, frame.width, frame.height];
        let mut part = json!({"kind":kind,"name":name,"frame":flat(frame),"ink":flat(ink),"overlay":place.overlay,"within":place.within,"row":place.row});
        part.as_object_mut().expect("A part is an object").extend(more.as_object().expect("Details are an object").clone());
        self.parts.push(part);
    }
}
#[derive(PartialEq)]
enum Fit {
    Whole,
    /// Ends in an ellipsis, as a long title should.
    Shortened,
    Cut,
}
/// Where a label draws its text, and whether the text fits.
fn ink(field: &NSTextField) -> (NSRect, Fit) {
    let bounds = field.bounds();
    let Some(cell): Option<Retained<NSCell>> = field.cell() else {
        return (bounds, Fit::Whole);
    };
    let room = NSSize::new(if cell.wraps() { bounds.size.width } else { 100_000. }, 100_000.);
    let need = cell.cellSizeForBounds(NSRect::new(NSPoint::new(0., 0.), room));
    let ends_in_ellipsis = cell.truncatesLastVisibleLine() || matches!(
        cell.lineBreakMode(),
        NSLineBreakMode::ByTruncatingTail | NSLineBreakMode::ByTruncatingMiddle | NSLineBreakMode::ByTruncatingHead
    );
    let fit = if need.height > bounds.size.height + 1. && !(cell.wraps() && ends_in_ellipsis) {
        Fit::Cut
    } else if need.width > bounds.size.width + 1. || need.height > bounds.size.height + 1. {
        if ends_in_ellipsis { Fit::Shortened } else { Fit::Cut }
    } else {
        Fit::Whole
    };
    let width = need.width.min(bounds.size.width);
    let x = match field.alignment() {
        NSTextAlignment::Right => bounds.size.width - width,
        NSTextAlignment::Center => (bounds.size.width - width) / 2.,
        _ => 0.,
    };
    let origin = NSPoint::new(bounds.origin.x + x, bounds.origin.y);
    (NSRect::new(origin, NSSize::new(width, bounds.size.height)), fit)
}
