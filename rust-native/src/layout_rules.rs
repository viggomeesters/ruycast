//! Layout rules for hidden UI fixtures. Tests state relations between the
//! controls of a window, so a new radius, height or font size passes as long
//! as the window stays usable. The launcher, the snippet form and the notice
//! report their controls through `layout_parts`.
use serde_json::Value;

/// Rounding room for frames that AppKit aligns to whole pixels.
const TOLERANCE: f64 = 1.;
/// The smallest control a pointer can reliably hit, in points.
pub const MIN_TARGET: f64 = 20.;
/// Views that may cover the rest of a window, by their AppKit identifier.
pub const OVERLAYS: [&str; 3] = ["actions-menu", "submenu", "inline-editor"];
/// Shortened text must still show a few letters.
const MIN_TEXT: f64 = 30.;
/// What docs/DESIGN.md promises for every text: the WCAG minimum, or the
/// enhanced one with Increase Contrast. It is measured for labels. Buttons draw
/// their own title in the colors that `theme.rs` tests against every surface,
/// disabled ones included. Decoration, such as an icon beside its title or a
/// divider, is no text and is not measured. What lies around an open menu is
/// in its shadow and cannot be used until it closes, so it is measured then.
pub const fn min_contrast(more: bool) -> f64 {
    if more { 7. } else { 4.5 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl From<[f64; 4]> for Frame {
    fn from([x, y, width, height]: [f64; 4]) -> Self {
        Self { x, y, width, height }
    }
}
impl Frame {
    /// Reads `[x, y, width, height]` from a probe response.
    #[track_caller]
    pub fn of(value: &Value) -> Self {
        serde_json::from_value::<[f64; 4]>(value.clone())
            .unwrap_or_else(|error| panic!("not a frame: {value}: {error}"))
            .into()
    }
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn top(&self) -> f64 {
        self.y + self.height
    }
    pub fn center_x(&self) -> f64 {
        self.x + self.width / 2.
    }
    pub fn middle(&self) -> f64 {
        self.y + self.height / 2.
    }
    pub fn inside(&self, outer: Frame) -> bool {
        self.x >= outer.x - TOLERANCE
            && self.y >= outer.y - TOLERANCE
            && self.right() <= outer.right() + TOLERANCE
            && self.top() <= outer.top() + TOLERANCE
    }
    /// This frame with `margin` taken off every side.
    pub fn inset(&self, margin: f64) -> Self {
        Self { x: self.x + margin, y: self.y + margin, width: self.width - 2. * margin, height: self.height - 2. * margin }
    }
    pub fn overlaps(&self, other: Frame) -> bool {
        self.right().min(other.right()) - self.x.max(other.x) > TOLERANCE
            && self.top().min(other.top()) - self.y.max(other.y) > TOLERANCE
    }
    pub fn shares_left(&self, other: Frame) -> bool {
        (self.x - other.x).abs() <= TOLERANCE
    }
    pub fn shares_center(&self, other: Frame) -> bool {
        (self.center_x() - other.center_x()).abs() <= TOLERANCE
    }
    pub fn shares_top(&self, other: Frame) -> bool {
        (self.top() - other.top()).abs() <= TOLERANCE
    }
    /// Whether two controls sit on one line: each middle lies in the other.
    pub fn shares_line(&self, other: Frame) -> bool {
        let holds = |a: &Frame, b: &Frame| b.middle() > a.y && b.middle() < a.top();
        holds(self, &other) && holds(&other, self)
    }
}

/// WCAG contrast ratio of two sRGB colors, from 1 to 21.
pub fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let luminance = |color: [f64; 3]| {
        let [r, g, b] = color.map(|v| {
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Less than one pixel on a Mac without Retina.
const HALF: f64 = 0.5;
/// Whether two controls are on one line and their texts still stand on
/// different baselines: in a row of a list, a label beside its field, the
/// arguments in the search row, a setting beside its button, and the bar at the
/// bottom. What is centered beside two lines is on neither, and a text of more
/// lines stands beside nothing.
fn uneven(a: &Value, b: &Value) -> bool {
    let stands = |part: &Value| part["baseline"].as_f64();
    let Some((one, other)) = stands(a).zip(stands(b)) else { return false };
    let single = |part: &Value| part["lines"].as_u64().is_none_or(|lines| lines == 1);
    a["row"] == b["row"] && (!a["row"].is_null() || a["within"] == b["within"] && a["overlay"] == b["overlay"] && single(a) && single(b))
        && Frame::of(&a["ink"]).shares_line(Frame::of(&b["ink"]))
        && (one - other).abs() > HALF
}
/// Every broken rule in a probe's `window` and `parts`. `expected` names what
/// the screen must show, so an empty or unread window never passes.
pub fn violations(layout: &Value, expected: &[&str]) -> Vec<String> {
    let mut broken = vec![];
    let window = Frame::of(&layout["window"]);
    let need = min_contrast(layout["moreContrast"] == true);
    let parts = layout["parts"].as_array().expect("a layout probe lists its parts");
    let menu = |part: &Value| ["actions-menu", "submenu"].iter().any(|menu| part["overlay"] == *menu);
    let open = parts.iter().any(menu);
    if parts.is_empty() {
        broken.push("the window shows nothing".into());
    }
    for wanted in expected {
        if !parts.iter().any(|part| part["name"].as_str().is_some_and(|name| name.contains(wanted))) {
            broken.push(format!("{wanted:?} is not on the screen"));
        }
    }
    let name = |part: &Value| format!("{} {}", part["kind"].as_str().unwrap_or("?"), part["name"]);
    for (index, part) in parts.iter().enumerate() {
        let (part_name, ink) = (name(part), Frame::of(&part["ink"]));
        if !ink.inside(window) {
            broken.push(format!("{part_name} leaves the window: {ink:?}"));
        }
        if part["clipped"] == true {
            broken.push(format!("{part_name} is clipped"));
        }
        if part["shortened"] == true && ink.width < MIN_TEXT {
            broken.push(format!("{part_name} has no room: {ink:?}"));
        }
        match part["kind"].as_str() {
            Some("button" | "input") => {
                let target = Frame::of(&part["frame"]);
                if target.width < MIN_TARGET || target.height < MIN_TARGET {
                    broken.push(format!("{part_name} is too small to hit: {target:?}"));
                }
            }
            Some("text") => match part["contrast"].as_f64() {
                None => broken.push(format!("{part_name} has no measured contrast")),
                // The picture has whole color steps, so a hair below is rounding.
                Some(ratio) if ratio < need - 0.05 && (!open || menu(part)) => {
                    broken.push(format!("{part_name} is hard to read: contrast {ratio:.2}, not {need}, for {}", part["colors"]));
                }
                Some(_) => {}
            },
            _ => {}
        }
        for other in &parts[index + 1..] {
            // An open menu covers what lies under it, a scroll area holds its rows.
            let covers = part["overlay"] != other["overlay"];
            let holds = |area: &Value, part: &Value| {
                area["kind"] == "area" && part["within"].as_array().is_some_and(|within| within.contains(&area["area"]))
            };
            if !covers && !holds(part, other) && !holds(other, part) && ink.overlaps(Frame::of(&other["ink"])) {
                broken.push(format!("{part_name} overlaps {}", name(other)));
            }
            if uneven(part, other) {
                broken.push(format!("{part_name} is not on the baseline of {}: {} and {}", name(other), part["baseline"], other["baseline"]));
            }
        }
    }
    broken
}
#[track_caller]
pub fn check(layout: &Value, expected: &[&str]) {
    let broken = violations(layout, expected);
    assert!(broken.is_empty(), "{}\n{layout}", broken.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn part(kind: &str, name: &str, frame: [f64; 4]) -> Value {
        json!({"kind":kind,"name":name,"frame":frame,"ink":frame,"clipped":false,"contrast":7.,"overlay":null,"within":[]})
    }
    fn with(mut part: Value, key: &str, value: Value) -> Value {
        part[key] = value;
        part
    }
    fn broken(parts: Vec<Value>, expected: &[&str]) -> Vec<String> {
        violations(&json!({"window":[0.,0.,400.,200.],"parts":parts}), expected)
    }
    #[test]
    fn a_usable_window_passes_at_any_size() {
        for scale in [1., 1.3] {
            let search = part("input", "Search", [20., 150. * scale, 300., 30. * scale]);
            let action = part("button", "Open", [320., 10., 60., 24. * scale]);
            let layout = json!({"window":[0.,0.,400.,200. * scale],"parts":[search, action]});
            assert_eq!(violations(&layout, &["Search", "Open"]), Vec::<String>::new());
        }
    }
    #[test]
    fn every_broken_rule_is_named() {
        let at = [10., 100., 80., 20.];
        for (parts, expected) in [
            (vec![part("text", "Out", [390., 10., 40., 20.])], "leaves the window"),
            (vec![part("text", "A", [10., 10., 40., 20.]), part("text", "B", [30., 15., 40., 20.])], "overlaps"),
            (vec![part("button", "Tiny", [10., 10., 12., 12.])], "too small"),
            (vec![with(part("text", "Faint", at), "contrast", json!(4.2))], "hard to read"),
            (vec![with(part("text", "Unmeasured", at), "contrast", json!(null))], "no measured contrast"),
            (vec![with(part("text", "Cut", at), "clipped", json!(true))], "clipped"),
            (vec![with(part("text", "Dots", [10., 10., 12., 20.]), "shortened", json!(true))], "no room"),
        ] {
            let broken = broken(parts, &[]);
            assert!(broken.len() == 1 && broken[0].contains(expected), "{broken:?}");
        }
        assert!(broken(vec![with(part("text", "Long…", at), "shortened", json!(true))], &[]).is_empty());
    }
    #[test]
    fn only_what_an_open_menu_shades_may_be_faint() {
        let faint = |overlay| with(with(part("text", "Hint", [10., 100., 80., 20.]), "contrast", json!(4.)), "overlay", overlay);
        let menu = with(part("text", "Open", [200., 100., 80., 20.]), "overlay", json!("actions-menu"));
        assert!(broken(vec![faint(Value::Null), menu.clone()], &[]).is_empty());
        assert_eq!(broken(vec![faint(json!("actions-menu")), menu], &[]).len(), 1);
        assert_eq!(broken(vec![faint(Value::Null)], &[]).len(), 1);
    }
    #[test]
    fn increase_contrast_asks_for_more() {
        let text = with(part("text", "Hint", [10., 100., 80., 20.]), "contrast", json!(5.));
        for (more, wrong) in [(false, 0), (true, 1)] {
            let layout = json!({"window":[0.,0.,400.,200.],"moreContrast":more,"parts":[text]});
            assert_eq!(violations(&layout, &[]).len(), wrong);
        }
    }
    #[test]
    fn an_empty_window_or_a_missing_part_fails() {
        assert_eq!(broken(vec![], &[]).len(), 1);
        let search = part("input", "Search commands", [20., 150., 300., 30.]);
        assert!(broken(vec![search.clone()], &["Search"]).is_empty());
        assert!(broken(vec![search], &["Search", "Actions"])[0].contains("Actions"));
    }
    #[test]
    fn only_a_named_overlay_may_cover_the_rest() {
        let list = part("button", "List", [0., 0., 300., 150.]);
        let open = part("button", "Open", [20., 20., 100., 24.]);
        assert_eq!(broken(vec![list.clone(), open.clone()], &[]).len(), 1, "another container is no excuse");
        for overlay in OVERLAYS {
            let inside = |part| with(part, "overlay", json!(overlay));
            assert!(broken(vec![list.clone(), inside(open.clone())], &[]).is_empty());
            let clash = part("button", "Copy", [20., 30., 100., 24.]);
            assert_eq!(broken(vec![inside(open.clone()), inside(clash)], &[]).len(), 1);
        }
    }
    #[test]
    fn a_scroll_area_holds_its_own_rows_only() {
        let area = with(with(part("area", "Results", [0., 40., 400., 100.]), "area", json!(1)), "within", json!([1]));
        let row = with(part("text", "Row", [20., 60., 100., 20.]), "within", json!([1]));
        assert!(broken(vec![area.clone(), row.clone()], &["Row"]).is_empty());
        let bar = part("button", "Bar", [20., 60., 100., 24.]);
        assert_eq!(broken(vec![area, row, bar], &[]).len(), 2, "the bar covers the area and the row");
    }
    #[test]
    fn title_subtitle_and_accessories_of_a_row_share_a_baseline() {
        let text = |name, x, y, row: [usize; 2], stands: f64| with(with(part("text", name, [x, y, 80., 16.]), "row", json!(row)), "baseline", json!(stands));
        let title = text("Title", 10., 100., [1, 0], 104.);
        for (other, wrong) in [
            (text("Subtitle", 100., 100., [1, 0], 104.), 0),
            (text("Rounded", 100., 100., [1, 0], 104.4), 0),
            (text("Subtitle", 100., 102., [1, 0], 106.), 1),
            (text("Tag", 300., 101., [1, 0], 105.), 1),
            (text("Another list", 100., 102., [2, 0], 106.), 0),
            (text("Second line", 10., 84., [1, 0], 88.), 0),
            (text("Beside both lines", 300., 92., [1, 0], 96.), 0),
        ] {
            let broken = broken(vec![title.clone(), other], &[]);
            assert!(broken.len() == wrong && broken.iter().all(|text| text.contains("baseline")), "{broken:?}");
        }
    }
    #[test]
    fn a_label_a_field_and_a_button_on_one_line_share_a_baseline() {
        let on = |kind, name, x, y, stands: f64| with(with(part(kind, name, [x, y, 80., 24.]), "baseline", json!(stands)), "row", Value::Null);
        let label = on("text", "Name", 10., 100., 108.);
        for (other, wrong) in [
            (on("input", "Name field", 100., 100., 108.), 0),
            (on("input", "Name field", 100., 100., 109.), 1),
            (on("button", "Choose…", 200., 101., 109.), 1),
            (with(on("text", "Two lines of help", 200., 101., 109.), "lines", json!(2)), 0),
            (with(on("button", "In a menu", 200., 101., 109.), "overlay", json!("submenu")), 0),
            (with(on("button", "In a list", 200., 101., 109.), "within", json!([1])), 0),
            (on("button", "Next line", 10., 60., 68.), 0),
        ] {
            assert_eq!(broken(vec![label.clone(), other], &[]).len(), wrong);
        }
    }
    #[test]
    fn relations_and_contrast_have_known_answers() {
        let field = Frame::from([24., 100., 200., 40.]);
        assert!(field.shares_left(Frame::from([24., 10., 90., 20.])));
        assert!(field.shares_line(Frame::from([240., 108., 60., 24.])));
        assert!(!field.shares_line(Frame::from([240., 50., 60., 24.])));
        assert!(!field.overlaps(Frame::from([24., 140., 200., 40.])), "touching edges do not overlap");
        assert!((contrast([1.; 3], [0.; 3]) - 21.).abs() < 0.01);
        assert!((contrast([0.5; 3], [0.5; 3]) - 1.).abs() < 0.01);
    }
}
