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
    /// Fill of fields, secondary buttons and key caps.
    pub fill: Rgba,
    /// The selected row, and a pressed control.
    pub selected: Rgba,
    pub line: Rgba,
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
        let ink = Rgba::solid(base.ink);
        let strong = look.more_contrast;
        let pick = |normal: f64, contrast: f64| if strong { contrast } else { normal };
        if look.dark {
            Self {
                window: Rgba::solid(base.background),
                raised: if look.graphite { Rgba(0.20, 0.20, 0.20, 1.) } else { Rgba(0.145, 0.170, 0.235, 1.) },
                ink,
                muted: match (strong, look.graphite) {
                    (true, _) => Rgba(0.84, 0.86, 0.90, 1.),
                    (false, true) => Rgba(0.75, 0.75, 0.76, 1.),
                    (false, false) => Rgba::solid(base.muted),
                },
                fill: ink.alpha(pick(0.085, 0.12)),
                selected: ink.alpha(pick(0.12, 0.16)),
                line: ink.alpha(pick(0.12, 0.45)),
                accent: Rgba::solid(base.accent),
                on_accent: Rgba(0.13, 0.09, 0.04, 1.),
                success: Rgba(0.50, 0.85, 0.65, 1.),
                danger: Rgba(1.00, 0.59, 0.56, 1.),
            }
        } else {
            Self {
                window: Rgba::solid(base.background),
                raised: Rgba(1., 1., 0.99, 1.),
                ink,
                muted: if strong { Rgba(0.24, 0.26, 0.31, 1.) } else { Rgba(0.37, 0.39, 0.44, 1.) },
                fill: ink.alpha(pick(0.065, 0.10)),
                selected: ink.alpha(pick(0.095, 0.15)),
                line: ink.alpha(pick(0.14, 0.55)),
                accent: Rgba::solid(base.accent),
                on_accent: Rgba(1., 1., 1., 1.),
                success: Rgba(0.06, 0.42, 0.24, 1.),
                danger: Rgba(0.70, 0.13, 0.11, 1.),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let need = if look.more_contrast { 7. } else { 4.5 };
            for ground in [c.window, c.raised] {
                for surface in [ground, c.fill.over(ground), c.selected.over(ground)] {
                    for (name, text) in [("ink", c.ink), ("muted", c.muted)] {
                        let ratio = text.contrast(surface);
                        let need = if name == "muted" && surface != ground { 4.5 } else { need };
                        assert!(ratio >= need, "{name} {ratio:.2} < {need} {look:?}");
                    }
                }
                for (name, text) in [("success", c.success), ("danger", c.danger)] {
                    assert!(text.contrast(ground) >= 4.5, "{name} {:.2} {look:?}", text.contrast(ground));
                }
                assert!(c.accent.contrast(ground) >= 3., "accent {look:?}");
            }
            assert!(c.on_accent.contrast(c.accent) >= 4.5, "button text {look:?}");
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
    /// Screens that still carry their own numbers. Lower these when a screen
    /// moves to the components; they never go up.
    const OWN_FONT_SIZES: usize = 4;
    const OWN_CORNERS: usize = 1;
    #[test]
    fn screens_do_not_gain_their_own_sizes() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut fonts, mut corners) = (0, 0);
        for entry in std::fs::read_dir(source).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.starts_with("native") || !name.ends_with(".rs") {
                continue;
            }
            let text: String = std::fs::read_to_string(&path).unwrap().chars().filter(|c| !c.is_whitespace()).collect();
            let literal = |call: &str| text.match_indices(call).filter(|(at, _)| text[at + call.len()..].starts_with(|c: char| c.is_ascii_digit())).count();
            fonts += literal("FontOfSize(") + literal("FontOfSize_weight(");
            corners += text.matches("xRadius_yRadius(").count();
        }
        assert!(fonts <= OWN_FONT_SIZES, "{fonts} font sizes outside theme.rs, at most {OWN_FONT_SIZES}");
        assert!(corners <= OWN_CORNERS, "{corners} corners outside components.rs, at most {OWN_CORNERS}");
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
