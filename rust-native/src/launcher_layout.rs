//! How tall the launcher is and where its parts go, from its content alone.
//! Frames are `[x, y, width, height]` from the bottom left, as AppKit's.
use crate::presentation::SCREEN_MARGIN;
use crate::theme::{size, space, Type};

/// Above and below the rows.
const LIST_INSET: f64 = space::XS;
/// Room for an empty list: its symbol, title, two lines about it and a button.
pub const EMPTY: f64 = Type::Figure.line() + space::M + Type::Heading.line() + space::XS + 2. * Type::Body.line() + space::L + size::CONTROL + 2. * space::L;
/// The part between the search row and the action bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Middle {
    Nothing,
    /// All rows together.
    Rows(f64),
    Empty,
    /// A small form, whose title takes the search row.
    Form(f64),
    /// A full editor, or text that scrolls: as tall as the launcher gets.
    Full,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Content {
    pub middle: Middle,
    pub bar: bool,
    /// The actions menu above the bar.
    pub menu: Option<f64>,
}
pub fn height(content: Content) -> f64 {
    let bar = if content.bar { size::ACTION_BAR } else { 0. };
    let middle = match content.middle {
        Middle::Nothing => 0.,
        Middle::Rows(rows) => rows + 2. * LIST_INSET + size::HAIRLINE,
        Middle::Empty => EMPTY,
        Middle::Form(form) => form + size::ACTION_BAR,
        Middle::Full => size::LAUNCHER_HEIGHT,
    };
    let list = size::SEARCH_BAR + middle + bar;
    let menu = content.menu.map_or(0., |menu| size::SEARCH_BAR + menu + size::ACTION_BAR + 2. * space::S);
    list.max(menu).min(size::LAUNCHER_HEIGHT).round()
}
/// The tallest actions menu between the search row and the bar.
pub fn menu_room(height: f64) -> f64 {
    (height - size::SEARCH_BAR - size::ACTION_BAR - 2. * space::S).max(3. * size::MENU_ROW)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    pub back: [f64; 4],
    pub search: [f64; 4],
    /// The line below the search row.
    pub line: [f64; 4],
    pub list: [f64; 4],
    pub bar: [f64; 4],
    pub message: [f64; 4],
}
/// `back` is the width of the scope name before the search field, `after` that
/// of a control behind it.
pub fn parts(width: f64, height: f64, back: Option<f64>, after: Option<f64>) -> Parts {
    let row = height - size::SEARCH_BAR;
    let middle = |own: f64| row + ((size::SEARCH_BAR - own) / 2.).round();
    // The shape of the scope name reaches out to where the rows start.
    let lead = back.map_or(space::GUTTER, |_| space::GUTTER - space::S);
    let start = back.map_or(space::GUTTER, |own| lead + own + space::M);
    let end = width - space::GUTTER - after.map_or(0., |own| own + space::M);
    let line = Type::Search.line();
    let bar = size::ACTION_BAR.min(row.max(0.));
    let list = (row - size::HAIRLINE - bar - 2. * LIST_INSET).max(1.);
    Parts {
        back: [lead, middle(size::CONTROL), back.unwrap_or(0.), size::CONTROL],
        // The larger letters stand on the line of the names beside them.
        search: [start, middle(line) + 1., (end - start).max(1.), line],
        line: [0., row - size::HAIRLINE, width, size::HAIRLINE],
        list: [space::S, bar + LIST_INSET, (width - 2. * space::S).max(1.), list],
        bar: [0., 0., width, size::ACTION_BAR],
        message: [0., bar, width, (row - bar).max(1.)],
    }
}
/// A new height with the search row where it is. Only a window too low on the
/// screen to show its content moves up.
pub fn resized([x, y, width, height]: [f64; 4], wanted: f64, visible: Option<[f64; 4]>) -> [f64; 4] {
    let top = y + height;
    let Some([_, bottom, _, screen]) = visible else {
        return [x, top - wanted, width, wanted];
    };
    let floor = bottom + SCREEN_MARGIN;
    let wanted = wanted.min((screen - 2. * SCREEN_MARGIN).max(1.));
    let room = top - floor;
    let enough = wanted.min(size::SEARCH_BAR + 4. * size::ROW + size::ACTION_BAR);
    if room < enough {
        [x, floor, width, wanted]
    } else {
        [x, top - wanted.min(room), width, wanted.min(room)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_rules::Frame;
    fn content(middle: Middle) -> Content {
        Content { middle, bar: true, menu: None }
    }
    #[test]
    fn the_window_grows_with_its_rows_up_to_the_maximum() {
        let compact = height(Content { bar: false, ..content(Middle::Nothing) });
        assert_eq!(compact, size::SEARCH_BAR);
        let rows = |count: f64| height(content(Middle::Rows(count * size::ROW)));
        assert_eq!(rows(2.) - rows(1.), size::ROW, "no empty space below the last row");
        assert_eq!(rows(100.), size::LAUNCHER_HEIGHT);
        assert_eq!(height(content(Middle::Full)), size::LAUNCHER_HEIGHT);
        // A message without rows adds only the bar.
        assert_eq!(height(content(Middle::Nothing)), compact + size::ACTION_BAR);
    }
    #[test]
    fn an_open_menu_makes_room_for_itself_only() {
        let one = content(Middle::Rows(size::ROW));
        let with = |menu| height(Content { menu: Some(menu), ..one });
        assert_eq!(with(20.), height(one));
        assert!(with(300.) > height(one) && menu_room(with(300.)) >= 300.);
        assert_eq!(with(9_000.), size::LAUNCHER_HEIGHT);
    }
    #[test]
    fn parts_fill_the_window_without_overlap_at_every_width() {
        for width in [480., 600., size::LAUNCHER_WIDTH] {
            for (back, after) in [(None, None), (Some(110.), None), (Some(110.), Some(120.))] {
                let height = height(content(Middle::Rows(3. * size::ROW)));
                let parts = parts(width, height, back, after);
                let window = Frame::from([0., 0., width, height]);
                let [search, list, bar] = [parts.search, parts.list, parts.bar].map(Frame::from);
                for part in [search, list, bar] {
                    assert!(part.inside(window) && part.width > 100., "{part:?}");
                }
                assert_eq!(list.height, 3. * size::ROW);
                assert!(!list.overlaps(bar) && !list.overlaps(search) && list.top() <= parts.line[1]);
                if back.is_some() {
                    let back = Frame::from(parts.back);
                    assert!(back.shares_line(search) && back.right() < search.x);
                } else {
                    assert_eq!(search.x, space::GUTTER);
                }
            }
        }
    }
    #[test]
    fn a_resize_keeps_the_search_row_and_stays_on_screen() {
        let screen = [0., 0., 1440., 900.];
        let current = [340., 600., 760., 58.];
        for wanted in [58., 200., 492.] {
            let next = Frame::from(resized(current, wanted, Some(screen)));
            assert!(next.shares_top(current.into()) && next.shares_left(current.into()));
            assert_eq!((next.width, next.height), (760., wanted));
        }
        // Near the bottom a long list is shorter, and a list that would not
        // show moves the window up.
        let shorter = Frame::from(resized([340., 300., 760., 58.], 492., Some(screen)));
        assert!(shorter.shares_top([340., 300., 760., 58.].into()) && shorter.height < 492.);
        let moved = Frame::from(resized([340., 30., 760., 58.], 200., Some(screen)));
        assert_eq!(moved.height, 200.);
        assert!(moved.inside(screen.into()) && moved.y >= SCREEN_MARGIN);
    }
}
