//! Layout rules for hidden UI fixtures. Tests state relations between the
//! controls of a window, so a new radius, height or font size passes as long
//! as the window stays usable. The launcher, the snippet form and the notice
//! report their controls through `layout_parts`.
use serde_json::Value;

/// Rounding room for frames that AppKit aligns to whole pixels.
const TOLERANCE: f64 = 1.;
/// The smallest control a pointer can reliably hit, in points.
pub const MIN_TARGET: f64 = 20.;
/// WCAG minimum for large text and user-interface parts.
pub const MIN_CONTRAST: f64 = 3.;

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

/// Every broken rule in a probe's `window` and `parts`.
pub fn violations(layout: &Value) -> Vec<String> {
    let mut broken = vec![];
    let window = Frame::of(&layout["window"]);
    let parts = layout["parts"].as_array().expect("a layout probe lists its parts");
    let name = |part: &Value| format!("{} {}", part["kind"].as_str().unwrap_or("?"), part["name"]);
    for (index, part) in parts.iter().enumerate() {
        let (part_name, ink) = (name(part), Frame::of(&part["ink"]));
        if !ink.inside(window) {
            broken.push(format!("{part_name} leaves the window: {ink:?}"));
        }
        if part["clipped"] == true {
            broken.push(format!("{part_name} is clipped"));
        }
        if matches!(part["kind"].as_str(), Some("button" | "input")) {
            let target = Frame::of(&part["frame"]);
            if target.width < MIN_TARGET || target.height < MIN_TARGET {
                broken.push(format!("{part_name} is too small to hit: {target:?}"));
            }
        }
        if part["contrast"].as_f64().is_some_and(|ratio| ratio < MIN_CONTRAST) {
            broken.push(format!("{part_name} is hard to read: contrast {}", part["contrast"]));
        }
        for other in &parts[index + 1..] {
            // A container of its own, such as an open menu, may cover the rest.
            if part["layer"] == other["layer"] && ink.overlaps(Frame::of(&other["ink"])) {
                broken.push(format!("{part_name} overlaps {}", name(other)));
            }
        }
    }
    broken
}
#[track_caller]
pub fn check(layout: &Value) {
    let broken = violations(layout);
    assert!(broken.is_empty(), "{}\n{layout}", broken.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn part(kind: &str, name: &str, frame: [f64; 4]) -> Value {
        json!({"kind":kind,"name":name,"frame":frame,"ink":frame,"clipped":false,"contrast":7.})
    }
    fn layout(parts: Vec<Value>) -> Value {
        json!({"window":[0.,0.,400.,200.],"parts":parts})
    }
    #[test]
    fn a_usable_window_passes_at_any_size() {
        for scale in [1., 1.3] {
            let search = part("input", "Search", [20., 150. * scale, 300., 30. * scale]);
            let action = part("button", "Open", [320., 10., 60., 24. * scale]);
            let layout = json!({"window":[0.,0.,400.,200. * scale],"parts":[search, action]});
            assert_eq!(violations(&layout), Vec::<String>::new());
        }
    }
    #[test]
    fn every_broken_rule_is_named() {
        let mut faint = part("text", "Faint", [10., 100., 80., 20.]);
        faint["contrast"] = json!(1.5);
        let mut cut = part("text", "Cut", [10., 60., 80., 20.]);
        cut["clipped"] = json!(true);
        for (parts, expected) in [
            (vec![part("text", "Out", [390., 10., 40., 20.])], "leaves the window"),
            (vec![part("text", "A", [10., 10., 40., 20.]), part("text", "B", [30., 15., 40., 20.])], "overlaps"),
            (vec![part("button", "Tiny", [10., 10., 12., 12.])], "too small"),
            (vec![faint], "hard to read"),
            (vec![cut], "clipped"),
        ] {
            let broken = violations(&layout(parts));
            assert!(broken.len() == 1 && broken[0].contains(expected), "{broken:?}");
        }
    }
    #[test]
    fn an_open_menu_may_cover_the_list_but_not_itself() {
        let on = |layer: u32, name: &str, frame| {
            let mut part = part("button", name, frame);
            part["layer"] = json!(layer);
            part
        };
        let list = on(0, "List", [0., 0., 300., 150.]);
        let open = on(1, "Open", [20., 20., 100., 24.]);
        assert!(violations(&layout(vec![list.clone(), open.clone()])).is_empty());
        let clash = on(1, "Copy", [20., 30., 100., 24.]);
        assert_eq!(violations(&layout(vec![list, open, clash])).len(), 1);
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
