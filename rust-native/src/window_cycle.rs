//! Pressing a half again soon steps its size through 1/2, 1/3 and 2/3.
use crate::{system_search::{Element, Identity}, window_placement::matches};
use rustcast_core::Frame;
use std::time::{Duration, Instant};

/// Time after a move in which the same half counts as pressed again.
const WINDOW: Duration = Duration::from_secs(4);
const SIZES: [f64; 3] = [1. / 2., 1. / 3., 2. / 3.];

#[derive(Clone, Copy)]
struct Last {
    identity: Identity,
    window: Element,
    side: Side,
    step: usize,
    screen: Frame,
    /// Where the window really ended up, which an app may have adjusted.
    placed: Frame,
    at: Instant,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Top,
    Bottom,
}
#[derive(Default)]
pub struct Cycle(Option<Last>);
/// The size a press asks for.
pub struct Step {
    side: Side,
    step: usize,
    screen: Frame,
    pub target: Frame,
}

fn side(layout: &str) -> Option<Side> {
    Some(match layout {
        "left-half" => Side::Left,
        "right-half" => Side::Right,
        "top-half" => Side::Top,
        "bottom-half" => Side::Bottom,
        _ => return None,
    })
}
fn frame(screen: Frame, side: Side, size: f64) -> Frame {
    let full = Frame { x: 0., y: 0., width: 1., height: 1. };
    let part = match side {
        Side::Left => Frame { width: size, ..full },
        Side::Right => Frame { x: 1. - size, width: size, ..full },
        Side::Top => Frame { height: size, ..full },
        Side::Bottom => Frame { y: 1. - size, height: size, ..full },
    };
    rustcast_core::within(screen, part)
}
impl Cycle {
    /// Nothing for a layout without sizes. `current` is the window's frame now:
    /// once it was moved in another way, the next press starts at a half again.
    /// `presses` counts quick repeats that are handled in one move.
    pub fn next(
        &self,
        layout: &str,
        identity: Identity,
        same: impl Fn(Element) -> bool,
        current: Frame,
        screen: Frame,
        (presses, now): (usize, Instant),
    ) -> Option<Step> {
        let side = side(layout)?;
        let repeated = self.0.as_ref().filter(|last| {
            last.side == side
                && last.identity == identity
                && now.saturating_duration_since(last.at) < WINDOW
                && matches(current, last.placed)
                && same(last.window)
        });
        // A constrained window can overlap another display more; stay here.
        let (step, screen) = repeated.map_or((presses.max(1) - 1, screen), |last| (last.step + presses.max(1), last.screen));
        let step = step % SIZES.len();
        Some(Step { side, step, screen, target: frame(screen, side, SIZES[step]) })
    }
    /// Remembers a finished move, or forgets the cycle after anything else.
    pub fn placed(&mut self, done: Option<(Step, Frame)>, identity: Identity, window: Element, at: Instant) {
        self.0 = done.map(|(Step { side, step, screen, .. }, placed)| Last { identity, window, side, step, screen, placed, at });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const APP: Identity = Identity { pid: 7, uid: 1, seconds: 1, micros: 1 };
    const SCREEN: Frame = Frame { x: 100., y: 50., width: 1200., height: 900. };
    fn f(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame { x, y, width, height }
    }
    struct Desk {
        cycle: Cycle,
        current: Frame,
        now: Instant,
    }
    impl Desk {
        fn press(&mut self, layout: &str, window: Element, after: f64) -> Frame {
            self.now += Duration::from_secs_f64(after);
            let step = self.cycle.next(layout, APP, |w| w == window, self.current, SCREEN, (1, self.now));
            let target = step.as_ref().unwrap().target;
            self.cycle.placed(step.map(|s| (s, target)), APP, window, self.now);
            self.current = target;
            target
        }
    }
    fn desk() -> Desk {
        Desk { cycle: Cycle::default(), current: f(200., 200., 500., 400.), now: Instant::now() }
    }
    #[test]
    fn a_repeated_half_steps_through_its_sizes_and_wraps() {
        let mut desk = desk();
        let one = Element(1);
        assert_eq!(desk.press("right-half", one, 0.), f(700., 50., 600., 900.));
        assert!(matches(desk.press("right-half", one, 1.), f(900., 50., 400., 900.)));
        assert!(matches(desk.press("right-half", one, 1.), f(500., 50., 800., 900.)));
        assert_eq!(desk.press("right-half", one, 1.), f(700., 50., 600., 900.));
        assert_eq!(desk.press("left-half", one, 1.), f(100., 50., 600., 900.));
        assert!(matches(desk.press("left-half", one, 1.), f(100., 50., 400., 900.)));
        assert_eq!(desk.press("bottom-half", one, 1.), f(100., 500., 1200., 450.));
        assert!(matches(desk.press("bottom-half", one, 1.), f(100., 650., 1200., 300.)));
    }
    #[test]
    fn presses_that_came_during_a_move_count_in_the_next_one() {
        let mut desk = desk();
        let step = |desk: &Desk, presses| {
            desk.cycle.next("left-half", APP, |_| true, desk.current, SCREEN, (presses, desk.now)).unwrap().target.width
        };
        assert!((step(&desk, 1) - 600.).abs() < 1. && (step(&desk, 2) - 400.).abs() < 1.);
        desk.press("left-half", Element(1), 0.);
        assert!((step(&desk, 2) - 800.).abs() < 1.);
    }
    #[test]
    fn waiting_moving_or_another_window_starts_at_a_half_again() {
        let half = f(100., 50., 600., 900.);
        let mut desk = desk();
        desk.press("left-half", Element(1), 0.);
        assert_eq!(desk.press("left-half", Element(1), 4.), half);
        assert_eq!(desk.press("left-half", Element(2), 1.), half);
        desk.current.x += 40.;
        assert_eq!(desk.press("left-half", Element(2), 1.), half);
        assert!(desk.cycle.next("maximize", APP, |_| true, half, SCREEN, (1, desk.now)).is_none());
    }
}
