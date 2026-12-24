//! Every size and color of the interface. Views take them from here, so one
//! change reaches every screen. See docs/DESIGN.md.
use crate::settings_surface::Palette;

/// Text roles. macOS body text is 13 points; nothing goes below 11.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// What the user types to search.
    Search,
    /// The name of a screen or dialog.
    Title,
    /// The name of a group on a page.
    Heading,
    /// Rows, fields and buttons.
    Body,
    /// The emphasized part of a row.
    BodyStrong,
    /// Subtitles, accessories and hints.
    Secondary,
    /// Section labels and key caps: short, and strong to stay readable.
    Caption,
    /// Code, templates and script output.
    Mono,
    /// One large number.
    Figure,
}
impl Type {
    pub const ALL: [Self; 9] = [
        Self::Search,
        Self::Title,
        Self::Heading,
        Self::Body,
        Self::BodyStrong,
        Self::Secondary,
        Self::Caption,
        Self::Mono,
        Self::Figure,
    ];
    pub const fn size(self) -> f64 {
        match self {
            Self::Figure => 26.,
            Self::Search => 20.,
            Self::Title => 17.,
            Self::Heading => 14.,
            Self::Body | Self::BodyStrong => 13.,
            Self::Secondary | Self::Mono => 12.,
            Self::Caption => 11.,
        }
    }
    pub const fn strong(self) -> bool {
        matches!(
            self,
            Self::Title | Self::Heading | Self::BodyStrong | Self::Caption | Self::Figure
        )
    }
    /// The height of one line, with room for accents and descenders.
    pub const fn line(self) -> f64 {
        match self {
            Self::Figure => 32.,
            Self::Search => 26.,
            Self::Title => 22.,
            Self::Heading => 18.,
            Self::Body | Self::BodyStrong => 17.,
            Self::Secondary | Self::Mono => 16.,
            Self::Caption => 14.,
        }
    }
}

/// Distances between things. Nothing in between.
pub mod space {
    pub const XS: f64 = 4.;
    pub const S: f64 = 8.;
    pub const M: f64 = 12.;
    pub const L: f64 = 16.;
    pub const XL: f64 = 24.;
    /// From the edge of a page or launcher to its text.
    pub const GUTTER: f64 = 20.;
}
/// Corners. A shape inside another uses the outer radius minus the gap.
pub mod radius {
    pub const WINDOW: f64 = 14.;
    pub const MENU: f64 = 10.;
    pub const ROW: f64 = 8.;
    pub const CONTROL: f64 = 7.;
    pub const CAP: f64 = 5.;
}
/// Fixed heights and widths of the parts that repeat.
pub mod size {
    pub const SEARCH_BAR: f64 = 58.;
    pub const ACTION_BAR: f64 = 42.;
    pub const ROW: f64 = 40.;
    pub const ROW_TWO_LINES: f64 = 52.;
    pub const SECTION: f64 = 28.;
    pub const MENU_ROW: f64 = 32.;
    pub const CONTROL: f64 = 30.;
    pub const CAP: f64 = 20.;
    /// Every row icon sits in this square, so titles share one left edge.
    pub const ICON: f64 = 24.;
    pub const GLYPH: f64 = 14.;
    pub const HAIRLINE: f64 = 1.;
    pub const FOCUS: f64 = 2.;
    pub const LAUNCHER_WIDTH: f64 = 760.;
    pub const LAUNCHER_HEIGHT: f64 = 492.;
    pub const MENU_WIDTH: f64 = 320.;
    /// The column that every settings page shares, from the left gutter. It
    /// just fits the settings window as it opens.
    pub const PAGE_WIDTH: f64 = 720.;
    /// The tab bar on top of the settings window.
    pub const TAB_BAR: f64 = 58.;
    pub const SWITCH: f64 = 36.;
    /// The list of pages at the side of a window.
    pub const SIDE_LIST: f64 = 212.;
    /// A notice that floats above other apps.
    pub const TOAST: f64 = 380.;
    /// The bars of a chart, a line over time, and the bar of a share.
    pub const CHART: f64 = 110.;
    pub const GRAPH: f64 = 150.;
    pub const METER: f64 = 6.;
    /// Text columns stay readable on a wide window.
    pub const FORM_WIDTH: f64 = 560.;
    /// Beside a field: short labels share this width, so all fields line up.
    pub const FORM_LABEL: f64 = 96.;
    /// A form that floats above another app.
    pub const FORM_PANEL: f64 = 480.;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub f64, pub f64, pub f64, pub f64);
impl Rgba {
    const fn solid(c: [f64; 3]) -> Self {
        Self(c[0], c[1], c[2], 1.)
    }
    const fn alpha(self, alpha: f64) -> Self {
        Self(self.0, self.1, self.2, alpha)
    }
    /// This color as seen on an opaque one.
    pub fn over(self, below: Self) -> Self {
        let mix = |top: f64, under: f64| top * self.3 + under * (1. - self.3);
        Self(mix(self.0, below.0), mix(self.1, below.1), mix(self.2, below.2), 1.)
    }
    fn luminance(self) -> f64 {
        let channel = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }
    /// The WCAG contrast ratio of two opaque colors.
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

/// How solid a floating window is. A little of the desktop shows, and text
/// keeps its contrast whatever that is.
pub const GLASS: f64 = 0.96;

/// What the viewer's theme and accessibility settings ask for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub dark: bool,
    pub graphite: bool,
    pub more_contrast: bool,
    pub less_transparency: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub window: Rgba,
    /// Menus and dialogs above the window.
    pub raised: Rgba,
    pub ink: Rgba,
    pub muted: Rgba,
    /// Text in a key cap or tag, which may lie on the selected row.
    pub cap: Rgba,
    /// Fill of fields, secondary buttons and key caps.
    pub fill: Rgba,
    /// The selected row, and a pressed control.
    pub selected: Rgba,
    pub line: Rgba,
    /// A part of a chart that is not the one to look at.
    pub quiet: Rgba,
    /// Only for where the user types or acts: caret, focus, primary button.
    pub accent: Rgba,
    /// Text on the accent.
    pub on_accent: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
}
impl Colors {
    pub fn new(look: Look) -> Self {
        let base = Palette::new(look.dark, look.graphite && look.dark);
        let strong = look.more_contrast;
        let ink = if strong && look.dark { Rgba(1., 1., 1., 1.) } else { Rgba::solid(base.ink) };
        let pick = |normal: f64, contrast: f64| if strong { contrast } else { normal };
        let mut colors = if look.dark {
            Self {
                window: Rgba::solid(base.background),
                raised: match (strong, look.graphite) {
                    // Nearer to the window: the edges are clear lines then.
                    (true, true) => Rgba(0.17, 0.17, 0.17, 1.),
                    (false, true) => Rgba(0.185, 0.185, 0.185, 1.),
                    (_, false) => Rgba(0.145, 0.170, 0.235, 1.),
                },
                ink,
                muted: match (strong, look.graphite) {
                    (true, _) => Rgba(0.92, 0.93, 0.95, 1.),
                    (false, true) => Rgba(0.80, 0.80, 0.80, 1.),
                    (false, false) => Rgba(0.76, 0.78, 0.83, 1.),
                },
                cap: ink,
                fill: ink.alpha(pick(0.07, 0.09)),
                selected: ink.alpha(pick(0.10, 0.13)),
                line: ink.alpha(pick(0.12, 0.45)),
                quiet: ink.alpha(0.5),
                accent: Rgba::solid(base.accent),
                on_accent: Rgba(0.13, 0.09, 0.04, 1.),
                success: if strong { Rgba(0.74, 0.97, 0.83, 1.) } else { Rgba(0.50, 0.85, 0.65, 1.) },
                danger: if strong { Rgba(1.00, 0.88, 0.86, 1.) } else { Rgba(1.00, 0.63, 0.60, 1.) },
            }
        } else {
            Self {
                window: Rgba::solid(base.background),
                raised: Rgba(1., 1., 0.99, 1.),
                ink,
                muted: if strong { Rgba(0.24, 0.26, 0.31, 1.) } else { Rgba(0.33, 0.35, 0.40, 1.) },
                cap: ink,
                fill: ink.alpha(pick(0.055, 0.10)),
                selected: ink.alpha(pick(0.085, 0.15)),
                line: ink.alpha(pick(0.14, 0.55)),
                quiet: ink.alpha(0.53),
                accent: if strong { Rgba(0.52, 0.23, 0.05, 1.) } else { Rgba::solid(base.accent) },
                on_accent: Rgba(1., 1., 1., 1.),
                success: if strong { Rgba(0.03, 0.29, 0.16, 1.) } else { Rgba(0.06, 0.42, 0.24, 1.) },
                danger: if strong { Rgba(0.52, 0.06, 0.05, 1.) } else { Rgba(0.70, 0.13, 0.11, 1.) },
            }
        };
        if !strong {
            colors.cap = colors.muted;
        }
        colors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_rules::min_contrast;
    fn looks() -> Vec<Look> {
        let mut out = vec![];
        for dark in [false, true] {
            for graphite in [false, true] {
                for more_contrast in [false, true] {
                    out.push(Look { dark, graphite, more_contrast, less_transparency: false });
                }
            }
        }
        out
    }
    #[test]
    fn text_is_readable_on_every_surface_of_every_theme() {
        for look in looks() {
            let c = Colors::new(look);
            let need = min_contrast(look.more_contrast);
            // The desktop behind a floating window is anything from black to white.
            let glass = |ground: Rgba| [0., 1.].map(|behind| ground.alpha(GLASS).over(Rgba(behind, behind, behind, 1.)));
            let grounds = [c.window, c.raised];
            let floating = grounds.into_iter().filter(|_| !look.more_contrast).flat_map(glass);
            for ground in grounds.into_iter().chain(floating) {
                let selected = c.selected.over(ground);
                let on = [("ink", c.ink), ("muted", c.muted), ("success", c.success), ("danger", c.danger)].into_iter()
                    .flat_map(|text| [ground, c.fill.over(ground), selected].map(|surface| (text, surface)));
                for ((name, text), surface) in on.chain([(("cap", c.cap), c.fill.over(ground)), (("cap", c.cap), c.fill.over(selected))]) {
                    let ratio = text.contrast(surface);
                    assert!(ratio >= need, "{name} {ratio:.2} < {need} {look:?}");
                }
                // Never text: the caret, the focus ring and the shape of a button.
                assert!(c.accent.contrast(ground) >= 3., "accent {look:?}");
            }
            for button in [c.accent, c.selected.over(c.accent)] {
                assert!(c.on_accent.contrast(button) >= need, "button text {look:?}");
            }
        }
    }
    #[test]
    fn a_quiet_part_of_a_chart_is_seen_and_still_stands_back() {
        for look in looks() {
            let c = Colors::new(look);
            let quiet = c.quiet.over(c.raised);
            assert!(quiet.contrast(c.raised) >= 3. && c.ink.contrast(quiet) >= 2., "{look:?} {:.2} {:.2}", quiet.contrast(c.raised), c.ink.contrast(quiet));
        }
    }
    #[test]
    fn more_contrast_draws_every_edge_more_clearly() {
        for look in looks().into_iter().filter(|look| !look.more_contrast) {
            let plain = Colors::new(look);
            let clear = Colors::new(Look { more_contrast: true, ..look });
            let edge = |c: Colors| c.line.over(c.window).contrast(c.window);
            assert!(edge(clear) > edge(plain) && edge(clear) >= 3., "{look:?} {:.2}", edge(clear));
            assert!(clear.selected.3 > plain.selected.3);
        }
    }
    /// What a view decides for itself instead of taking it from this file.
    /// Lower a number when a screen moves to the tokens; they never go up.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Own {
        /// Fonts made here, and sizes handed to a helper that makes one.
        fonts: usize,
        corners: usize,
        /// Colors by number, and the ones of the system.
        colors: usize,
        /// Rows and frames with a height by number.
        heights: usize,
        /// Another `rect` or `label` beside the ones in `components.rs`.
        helpers: usize,
    }
    const OWN: Own = Own { fonts: 0, corners: 1, colors: 5, heights: 8, helpers: 0 };
    fn word(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }
    /// The arguments of every call of `name`, which may be a path. `text` has
    /// no white space.
    fn calls<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = Vec<&'a str>> + 'a {
        text.match_indices(name).filter(move |(at, _)| !text[..*at].ends_with(word) && text[at + name.len()..].starts_with('(')).map(move |(at, _)| {
            let open = &text[at + name.len() + 1..];
            let (mut depth, mut from, mut found) = (0, 0, vec![]);
            for (index, c) in open.char_indices() {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ',' if depth == 0 => {
                        found.push(&open[from..index]);
                        from = index + 1;
                    }
                    ')' | ']' | '}' if depth == 0 => {
                        found.push(&open[from..index]);
                        break;
                    }
                    ')' | ']' | '}' => depth -= 1,
                    _ => {}
                }
            }
            found
        })
    }
    /// Whether an expression has a size by number, itself or through one of
    /// `named`. Factors, halves and the least size of one point are none, nor
    /// is a number so large that it means any size.
    fn by_number(expression: &str, named: &[&str]) -> bool {
        let mut from = 0;
        for part in expression.split(|c| !word(c) && c != '.') {
            let at = expression[from..].find(part).unwrap() + from;
            from = at + part.len();
            if named.contains(&part) {
                return true;
            }
            // A whole number without a point is an index.
            let Some(Ok(number)) = part.contains('.').then(|| part.replace('_', "").parse::<f64>()) else { continue };
            let factor = expression[..at].ends_with(['*', '/']) || expression[from..].starts_with('*');
            if !factor && number > 2. && number < 1000. {
                return true;
            }
        }
        false
    }
    fn own(view: &str, all: &str) -> Own {
        let count = |name: &str| view.matches(name).count();
        let sized = |name: &str, index: usize, named: &[&str]| calls(view, name).filter(|given| given.get(index).is_some_and(|size| by_number(size, named))).count();
        // `const NAME: f64 = 24.;` hides a number as well.
        let named: Vec<&str> = view.match_indices("const").filter_map(|(at, _)| {
            let (name, value) = view[at + 5..].split_once(":f64=")?;
            (name.chars().all(word) && by_number(value.split(';').next()?, &[])).then_some(name)
        }).collect();
        // Functions that take a font size, wherever they are.
        let mut helpers: Vec<(&str, usize)> = all.match_indices("fn").filter_map(|(at, _)| {
            let name = all[at + 2..].split_once('(')?.0;
            let given = name.chars().all(word).then(|| calls(&all[at + 2..], name).next()).flatten()?;
            let own = usize::from(given.first().is_some_and(|first| first.ends_with("self")));
            given.iter().position(|one| ["size:f64", "points:f64"].contains(one)).map(|index| (name, index - own))
        }).collect();
        helpers.sort_unstable();
        helpers.dedup();
        Own {
            fonts: count("FontOfSize") + count("PointSize") + helpers.iter().map(|(name, index)| sized(name, *index, &[])).sum::<usize>(),
            corners: count("xRadius_yRadius("),
            colors: count("NSColor::") - count("NSColor::clearColor()") + count("CGColor::") + calls(view, "Rgba").count(),
            heights: sized("rect", 3, &named) + sized("NSSize::new", 1, &named) + sized("setRowHeight", 0, &named),
            helpers: ["fnrect", "fnlabel"].into_iter().flat_map(|name| calls(view, name)).filter(|given| !given[0].ends_with("self")).count(),
        }
    }
    /// The product code of a source file, without white space.
    fn code(path: &std::path::Path) -> String {
        let mut text = std::fs::read_to_string(path).unwrap();
        while let Some(at) = text.find("\n#[cfg(test)]\nmod ") {
            let end = text[at..].find("\n}\n").map_or(text.len(), |end| at + end + 3);
            text.replace_range(at..end, "\n");
        }
        text.lines().filter(|line| !line.trim_start().starts_with("//")).flat_map(str::chars).filter(|c| !c.is_whitespace()).collect()
    }
    #[test]
    fn screens_do_not_gain_their_own_sizes() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let files: Vec<(String, String)> = std::fs::read_dir(source).unwrap().map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "rs"))
            .map(|path| (path.file_stem().unwrap().to_string_lossy().into_owned(), code(&path))).collect();
        // The fixtures that press and measure hidden windows are no views.
        let view = |name: &str| (name.starts_with("native") && !name.starts_with("native_probe") && !["native_check", "native_edit"].contains(&name)) || name == "outside";
        let all: String = files.iter().map(|(_, text)| text.as_str()).collect();
        let found: Vec<(&str, Own)> = files.iter().filter(|(name, _)| view(name)).map(|(name, text)| (name.as_str(), own(text, &all))).filter(|(_, own)| *own != Own::default()).collect();
        let sum = |part: fn(&Own) -> usize| found.iter().map(|(_, own)| part(own)).sum::<usize>();
        let now = Own { fonts: sum(|own| own.fonts), corners: sum(|own| own.corners), colors: sum(|own| own.colors), heights: sum(|own| own.heights), helpers: sum(|own| own.helpers) };
        assert_eq!(now, OWN, "take new sizes and colors from theme.rs, and lower these numbers when a screen loses one: {found:#?}");
    }
    #[test]
    fn a_size_of_its_own_is_found_however_it_is_passed() {
        let own = |view: &str| own(&view.replace(' ', ""), &view.replace(' ', ""));
        let none = Own::default();
        assert_eq!(own("let a = rect(0., y, width - 2. * space::GUTTER, 3. * Type::Body.line() + 2. * space::S); label.setTextColor(Some(&ui::color(Role::Ink)));"), none);
        assert_eq!(own("panel.setBackgroundColor(Some(&NSColor::clearColor())); label.sizeThatFits(NSSize::new(w, 10_000.)); rect(24., 24., 24., 1.)"), none);
        for (view, wanted) in [
            ("fn label(text: &str, size: f64) -> A { b(NSFont::systemFontOfSize(size)) } label(\"\", 13.); label(\"\", 11.);", Own { fonts: 3, helpers: 1, ..none }),
            ("NSColor::secondaryLabelColor(); NSColor::colorWithSRGBRed_green_blue_alpha(0.7, 0.3, 0.1, 1.);", Own { colors: 2, ..none }),
            ("view.setFrame(rect(14., 81. + index as f64 * 44., 212., 35.)); view.setFrameSize(NSSize::new(own.width, height - 35.));", Own { heights: 2, ..none }),
            ("const TALL: f64 = 24.; table.setRowHeight(TALL); rect(0., 0., (a - b).max(1.), 2. * TALL);", Own { heights: 2, ..none }),
            ("path(b, 4., 4.); NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 4., 4.);", Own { corners: 1, ..none }),
            ("fn rect(x: f64) -> NSRect { a }", Own { helpers: 1, ..none }),
        ] {
            assert_eq!(own(view), wanted, "{view}");
        }
    }
    #[test]
    fn text_fits_the_rows_and_controls_that_hold_it() {
        for role in Type::ALL {
            assert!(role.size() >= 11. && role.line() >= role.size() * 1.2, "{role:?}");
        }
        assert!(Type::BodyStrong.line() + Type::Secondary.line() + 2. * space::S <= size::ROW_TWO_LINES);
        assert!(Type::Heading.line() + Type::Secondary.line() + 2. * space::S <= size::ROW_TWO_LINES);
        assert!(Type::Body.line() + 2. * space::S <= size::ROW);
        assert!(Type::Body.line() + space::S <= size::CONTROL);
        assert!(Type::Caption.line() + space::XS <= size::CAP);
        assert!(Type::Search.line() + 2. * space::M <= size::SEARCH_BAR);
        const { assert!(size::ICON + space::S <= size::MENU_ROW) };
    }
}
