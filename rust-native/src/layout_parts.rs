//! Reads the visible controls of a hidden fixture window for `layout_rules`.
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use serde_json::{json, Value};
use std::cell::Cell;

fn list(rect: NSRect) -> [f64; 4] {
    [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
}
/// The contrast of `text` on `background` in the window's own appearance.
fn contrast(root: &NSView, text: &NSColor, background: [f64; 3]) -> Option<f64> {
    let resolved = Cell::new(None);
    root.effectiveAppearance().performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
        resolved.set(text.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).map(|color| {
            let alpha = color.alphaComponent();
            let channels = [color.redComponent(), color.greenComponent(), color.blueComponent()];
            std::array::from_fn(|i| channels[i] * alpha + background[i] * (1. - alpha))
        }));
    }));
    resolved.get().map(|color| crate::layout_rules::contrast(color, background))
}
/// `window` and `parts` of `root`: every visible text, field, button and
/// scroll area. `ink` is the space the text really takes inside `frame`, and
/// `layer` names the container view, because an open menu covers the list.
pub fn read(root: &NSView, background: Option<[f64; 3]>) -> Value {
    let mut parts = vec![];
    collect(root, root, background, &mut 0, &mut parts);
    json!({"window":list(root.bounds()),"parts":parts})
}
fn collect(root: &NSView, view: &NSView, background: Option<[f64; 3]>, layers: &mut u32, parts: &mut Vec<Value>) {
    let layer = *layers;
    *layers += 1;
    for child in view.subviews().iter() {
        if child.isHidden() || child.alphaValue() == 0. {
            continue;
        }
        let bounds = child.bounds();
        let place = |rect: NSRect| list(root.convertRect_fromView(rect, Some(&child)));
        let label = || child.accessibilityLabel().map(|label| label.to_string()).unwrap_or_default();
        if let Some(scroll) = child.downcast_ref::<NSScrollView>() {
            // A list without rows shows nothing, so its frame bothers no one.
            let empty = scroll.documentView().is_some_and(|view| {
                view.downcast_ref::<NSTableView>().is_some_and(|table| table.numberOfRows() == 0)
            });
            if empty {
                continue;
            }
            parts.push(json!({"layer":layer,"kind":"area","name":label(),"frame":place(bounds),"ink":place(bounds)}));
        } else if let Some(button) = child.downcast_ref::<NSButton>() {
            parts.push(json!({"layer":layer,"kind":"button","name":button.title().to_string(),"frame":place(bounds),"ink":place(bounds)}));
        } else if let Some(field) = child.downcast_ref::<NSTextField>() {
            let text = field.stringValue().to_string();
            if field.isEditable() {
                parts.push(json!({"layer":layer,"kind":"input","name":label(),"frame":place(bounds),"ink":place(bounds)}));
            } else if !text.is_empty() {
                let (ink, clipped) = ink(field, bounds);
                let ratio = background.and_then(|background| contrast(root, &*field.textColor()?, background));
                parts.push(json!({"layer":layer,"kind":"text","name":text,"frame":place(bounds),"ink":place(ink),"clipped":clipped,"contrast":ratio}));
            }
        } else {
            collect(root, &child, background, layers, parts);
        }
    }
}
/// Where a label draws its text, and whether the text needs more room.
fn ink(field: &NSTextField, bounds: NSRect) -> (NSRect, bool) {
    let Some(cell): Option<Retained<NSCell>> = field.cell() else {
        return (bounds, false);
    };
    let wraps = cell.wraps();
    let room = NSSize::new(if wraps { bounds.size.width } else { 100_000. }, 100_000.);
    let need = cell.cellSizeForBounds(NSRect::new(NSPoint::new(0., 0.), room));
    let clipped = need.width > bounds.size.width + 1. || need.height > bounds.size.height + 1.;
    let width = need.width.min(bounds.size.width);
    let x = match field.alignment() {
        NSTextAlignment::Right => bounds.size.width - width,
        NSTextAlignment::Center => (bounds.size.width - width) / 2.,
        _ => 0.,
    };
    let origin = NSPoint::new(bounds.origin.x + x, bounds.origin.y);
    (NSRect::new(origin, NSSize::new(width, bounds.size.height)), clipped)
}
