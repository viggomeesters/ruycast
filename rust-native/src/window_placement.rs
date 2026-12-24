//! Window geometry and verified placement, independent of the AX transport.
//! The transport must bind one original process/object identity and revalidate
//! it before each operation. A write status alone never proves placement.
use rustcast_core::Frame;

pub const CONSTRAINED: &str =
    "The app constrained or did not finish applying the window size or position. Try again.";
type Result<T> = std::result::Result<T, String>;
const SETTLE: [Option<f64>; 5] = [None, Some(0.02), Some(0.04), Some(0.08), Some(0.16)];
/// Later attempts follow a frame that already settled once, so wait less.
const RETRY_SETTLE: usize = 3;

pub fn valid(frame: Frame) -> bool {
    [frame.x, frame.y, frame.width, frame.height]
        .iter()
        .all(|v| v.is_finite())
        && frame.width > 0.
        && frame.height > 0.
}
pub fn matches(actual: Frame, target: Frame) -> bool {
    valid(actual)
        && valid(target)
        && (actual.x - target.x).abs() < 8.
        && (actual.y - target.y).abs() < 8.
        && (actual.width - target.width).abs() < 8.
        && (actual.height - target.height).abs() < 8.
}
pub trait Transport {
    /// Includes deadline, cancellation, trust, original process start identity
    /// and original AX window membership checks. Never substitute another item.
    fn check(&mut self) -> Result<()>;
    fn read(&mut self) -> Result<Frame>;
    fn resize(&mut self, frame: Frame) -> Result<()>;
    fn position(&mut self, frame: Frame) -> Result<()>;
    fn pause(&mut self, seconds: f64) -> Result<()>;
}
pub fn apply(target: Frame, io: &mut impl Transport) -> Result<Frame> {
    if !valid(target) {
        return Err("Cannot apply an invalid window frame.".into());
    }
    let mut settled: Option<Frame> = None;
    for attempt in 0..3 {
        // Shrink before crossing displays, then resize again at the new origin:
        // macOS can clamp a taller window at its original position.
        io.check()?;
        io.resize(target)?;
        io.check()?;
        io.position(target)?;
        io.check()?;
        io.resize(target)?;
        // Some apps report AX writes before updating their frame, and some
        // animate the change. Give the frame up to about 300 ms to settle
        // before another write can reset it.
        let settle = if attempt == 0 { &SETTLE[..] } else { &SETTLE[..RETRY_SETTLE] };
        let (mut previous, mut last) = (None, None);
        for &delay in settle {
            if let Some(seconds) = delay {
                io.pause(seconds)?;
            }
            io.check()?;
            let actual = io.read()?;
            io.check()?;
            if matches(actual, target) {
                return Ok(actual);
            }
            (previous, last) = (last, Some(actual));
        }
        // The window is where it should be, but the app keeps its own minimum
        // or maximum size: the frame stopped moving and writing it again
        // changed nothing. Accept that instead of failing the move.
        if let (Some(previous), Some(last)) = (previous, last) {
            if placed_at(last, target) && same(previous, last) {
                // Only after the last attempt: some apps apply a size late.
                if attempt == 2 && settled.is_some_and(|before| same(before, last)) {
                    return Ok(last);
                }
                settled = Some(last);
            } else {
                settled = None;
            }
        }
    }
    Err(CONSTRAINED.into())
}
/// The frame moved back so that a window larger than asked for ends at the
/// screen edge, when the target did too. Nothing when it already fits.
pub fn pulled_in(actual: Frame, target: Frame, screen: Frame) -> Option<Frame> {
    let axis = |at: f64, size: f64, end: f64, low: f64, high: f64| {
        let over = (at + size) - high;
        if (end - high).abs() < 1. && over >= 8. { (at - over).max(low) } else { at }
    };
    let moved = Frame {
        x: axis(actual.x, actual.width, target.x + target.width, screen.x, screen.x + screen.width),
        y: axis(actual.y, actual.height, target.y + target.height, screen.y, screen.y + screen.height),
        ..actual
    };
    (moved != actual).then_some(moved)
}
/// Waits for a position that was just written, and returns the real frame.
pub fn settled(target: Frame, io: &mut impl Transport) -> Result<Frame> {
    let mut last = target;
    for delay in SETTLE {
        if let Some(seconds) = delay {
            io.pause(seconds)?;
        }
        last = io.read()?;
        if placed_at(last, target) {
            break;
        }
    }
    Ok(last)
}
fn placed_at(actual: Frame, target: Frame) -> bool {
    valid(actual) && (actual.x - target.x).abs() < 8. && (actual.y - target.y).abs() < 8.
}
fn same(a: Frame, b: Frame) -> bool {
    [a.x - b.x, a.y - b.y, a.width - b.width, a.height - b.height]
        .iter()
        .all(|d| d.abs() < 1.)
}
pub fn screen_index(window: Frame, screens: &[Frame]) -> Result<usize> {
    if !valid(window) || screens.is_empty() || screens.iter().any(|f| !valid(*f)) {
        return Err("No valid screen available.".into());
    }
    let mut best = 0;
    let mut best_area = -1.;
    for (index, screen) in screens.iter().enumerate() {
        let width = (window.x + window.width).min(screen.x + screen.width) - window.x.max(screen.x);
        let height =
            (window.y + window.height).min(screen.y + screen.height) - window.y.max(screen.y);
        let area = width.max(0.) * height.max(0.);
        if area > best_area {
            best = index;
            best_area = area;
        }
    }
    Ok(best)
}
pub fn destination(window: Frame, screens: &[Frame], layout: &str) -> Result<Frame> {
    let index = screen_index(window, screens)?;
    if matches!(layout, "next-screen" | "previous-screen") {
        if screens.len() < 2 {
            return Err("Only one screen is connected.".into());
        }
        let next = (index
            + if layout == "next-screen" {
                1
            } else {
                screens.len() - 1
            })
            % screens.len();
        let (a, b) = (screens[index], screens[next]);
        let width = window.width.min(b.width);
        let height = window.height.min(b.height);
        Ok(Frame {
            x: (b.x + (window.x - a.x) / a.width * b.width)
                .max(b.x)
                .min(b.x + b.width - width),
            y: (b.y + (window.y - a.y) / a.height * b.height)
                .max(b.y)
                .min(b.y + b.height - height),
            width,
            height,
        })
    } else if layout == "center" {
        let screen = screens[index];
        let (width, height) = (window.width.min(screen.width), window.height.min(screen.height));
        Ok(Frame {
            x: screen.x + (screen.width - width) / 2.,
            y: screen.y + (screen.height - height) / 2.,
            width,
            height,
        })
    } else {
        rustcast_core::layout(screens[index], layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            x,
            y,
            width,
            height,
        }
    }
    struct Io {
        calls: Vec<&'static str>,
        result: Frame,
        checks: usize,
        revoke_at: usize,
        reads_before_match: usize,
        settle_after_write_ms: u64,
        remaining_settle_ms: u64,
    }
    impl Transport for Io {
        fn check(&mut self) -> Result<()> {
            self.checks += 1;
            if self.checks == self.revoke_at {
                Err("owned identity expired".into())
            } else {
                Ok(())
            }
        }
        fn read(&mut self) -> Result<Frame> {
            self.calls.push("read");
            if self.reads_before_match > 0 {
                self.reads_before_match -= 1;
                Ok(frame(0., 0., 200., 100.))
            } else if self.remaining_settle_ms > 0 {
                Ok(frame(0., 0., 200., 100.))
            } else {
                Ok(self.result)
            }
        }
        fn resize(&mut self, _: Frame) -> Result<()> {
            self.calls.push("resize");
            self.remaining_settle_ms = self.settle_after_write_ms;
            Ok(())
        }
        fn position(&mut self, _: Frame) -> Result<()> {
            self.calls.push("position");
            self.remaining_settle_ms = self.settle_after_write_ms;
            Ok(())
        }
        fn pause(&mut self, seconds: f64) -> Result<()> {
            assert!(SETTLE.contains(&Some(seconds)));
            self.calls.push("pause");
            self.remaining_settle_ms = self.remaining_settle_ms.saturating_sub((seconds * 1000.) as u64);
            Ok(())
        }
    }
    fn io(reads: usize) -> Io {
        Io {
            calls: vec![],
            result: frame(20., 30., 800., 700.),
            checks: 0,
            revoke_at: usize::MAX,
            reads_before_match: reads,
            settle_after_write_ms: 0,
            remaining_settle_ms: 0,
        }
    }
    #[test]
    fn applies_resize_position_resize_and_verifies_actual_geometry_with_bounded_retries() {
        let mut io = io(2);
        let result = apply(io.result, &mut io).unwrap();
        assert!(matches(result, io.result));
        assert_eq!(
            io.calls,
            [
                "resize", "position", "resize", "read", "pause", "read", "pause", "read"
            ]
        );
        let mut constrained = self::io(11);
        assert_eq!(
            apply(constrained.result, &mut constrained).unwrap_err(),
            CONSTRAINED
        );
        assert_eq!(
            constrained.calls.iter().filter(|c| **c == "read").count(),
            5 + RETRY_SETTLE * 2
        );
    }
    #[test]
    fn a_size_the_app_keeps_is_accepted_once_the_window_is_in_place() {
        struct Clamped {
            calls: Vec<&'static str>,
            current: Frame,
        }
        impl Transport for Clamped {
            fn check(&mut self) -> Result<()> {
                Ok(())
            }
            fn read(&mut self) -> Result<Frame> {
                self.calls.push("read");
                Ok(self.current)
            }
            fn resize(&mut self, target: Frame) -> Result<()> {
                // A minimum width of 900 points.
                self.current.width = target.width.max(900.);
                self.current.height = target.height;
                Ok(())
            }
            fn position(&mut self, target: Frame) -> Result<()> {
                self.calls.push("position");
                self.current.x = target.x;
                self.current.y = target.y;
                Ok(())
            }
            fn pause(&mut self, seconds: f64) -> Result<()> {
                assert!(SETTLE.contains(&Some(seconds)));
                Ok(())
            }
        }
        let target = frame(0., 0., 720., 900.);
        let mut io = Clamped {
            calls: vec![],
            current: frame(300., 200., 1000., 600.),
        };
        let placed = apply(target, &mut io).unwrap();
        assert_eq!((placed.x, placed.y, placed.width, placed.height), (0., 0., 900., 900.));
        // Accepted only after every write sequence changed nothing.
        assert_eq!(io.calls.iter().filter(|c| **c == "position").count(), 3);
    }
    #[test]
    fn an_animated_resize_of_about_250_ms_settles_without_another_write() {
        let mut io = io(0);
        io.settle_after_write_ms = 250;
        assert!(matches(apply(io.result, &mut io).unwrap(), io.result));
        // One write sequence; the reads wait for the animation to finish.
        assert_eq!(io.calls.iter().filter(|c| **c == "position").count(), 1);
    }
    #[test]
    fn asynchronous_geometry_settles_before_the_next_write() {
        let mut io = io(0);
        io.settle_after_write_ms = 60;
        assert!(matches(apply(io.result, &mut io).unwrap(), io.result));
        assert_eq!(io.calls.iter().filter(|c| **c == "resize").count(), 2);
        assert_eq!(io.calls.iter().filter(|c| **c == "position").count(), 1);
        assert_eq!(io.calls.iter().filter(|c| **c == "read").count(), 3);
    }

    #[test]
    fn original_window_placement_clamping_transient_failure_and_hard_error() {
        #[derive(Clone, Copy)]
        enum ResizeMode {
            ClampAtOldPosition,
            DelayUntilWrite(usize),
            NeverApply,
            Refuse,
        }
        struct DynamicIo {
            current: Frame,
            writes: usize,
            mode: ResizeMode,
        }
        impl Transport for DynamicIo {
            fn check(&mut self) -> Result<()> {
                Ok(())
            }
            fn read(&mut self) -> Result<Frame> {
                Ok(self.current)
            }
            fn resize(&mut self, target: Frame) -> Result<()> {
                self.writes += 1;
                match self.mode {
                    ResizeMode::Refuse => Err("Not resizable".into()),
                    ResizeMode::DelayUntilWrite(until) if self.writes <= until => Ok(()),
                    ResizeMode::NeverApply => Ok(()),
                    ResizeMode::ClampAtOldPosition if self.current.y > 0. => {
                        self.current.width = target.width;
                        self.current.height = target.height.min(1400. - self.current.y);
                        Ok(())
                    }
                    _ => {
                        self.current.width = target.width;
                        self.current.height = target.height;
                        Ok(())
                    }
                }
            }
            fn position(&mut self, target: Frame) -> Result<()> {
                self.current.x = target.x;
                self.current.y = target.y;
                Ok(())
            }
            fn pause(&mut self, seconds: f64) -> Result<()> {
                assert!(SETTLE.contains(&Some(seconds)));
                Ok(())
            }
        }
        let target = frame(1720., 0., 1720., 1400.);
        let exact = |actual: Frame| {
            assert_eq!(
                (actual.x, actual.y, actual.width, actual.height),
                (target.x, target.y, target.width, target.height)
            );
        };

        let mut clamped = DynamicIo {
            current: frame(100., 400., 900., 600.),
            writes: 0,
            mode: ResizeMode::ClampAtOldPosition,
        };
        exact(apply(target, &mut clamped).unwrap());
        assert!(clamped.writes >= 2);

        let mut delayed = DynamicIo {
            current: frame(0., 0., 500., 500.),
            writes: 0,
            mode: ResizeMode::DelayUntilWrite(2),
        };
        exact(apply(target, &mut delayed).unwrap());
        assert_eq!(delayed.writes, 4);

        // A window in place whose app keeps its size counts as moved.
        let mut fixed = DynamicIo {
            current: frame(0., 0., 800., 600.),
            writes: 0,
            mode: ResizeMode::NeverApply,
        };
        let placed = apply(target, &mut fixed).unwrap();
        assert_eq!((placed.x, placed.y, placed.width, placed.height), (target.x, target.y, 800., 600.));
        assert_eq!(fixed.writes, 6);

        let mut refused = DynamicIo {
            current: frame(0., 0., 800., 600.),
            writes: 0,
            mode: ResizeMode::Refuse,
        };
        assert_eq!(apply(target, &mut refused).unwrap_err(), "Not resizable");
        assert_eq!(refused.writes, 1);
    }
    #[test]
    fn revoked_identity_stops_before_next_native_effect() {
        for (at, expected) in [
            (1, vec![]),
            (2, vec!["resize"]),
            (3, vec!["resize", "position"]),
            (4, vec!["resize", "position", "resize"]),
            (5, vec!["resize", "position", "resize", "read"]),
            (6, vec!["resize", "position", "resize", "read", "pause"]),
        ] {
            let mut io = io(1);
            io.revoke_at = at;
            assert!(apply(io.result, &mut io).is_err());
            assert_eq!(io.calls, expected);
        }
    }
    #[test]
    fn an_oversized_window_ends_at_the_edge_it_was_sent_to() {
        let screen = frame(100., 50., 1200., 900.);
        let right = frame(900., 50., 400., 900.);
        assert_eq!(pulled_in(frame(900., 50., 700., 900.), right, screen), Some(frame(600., 50., 700., 900.)));
        let bottom = frame(100., 650., 1200., 300.);
        assert_eq!(pulled_in(frame(100., 650., 1200., 500.), bottom, screen), Some(frame(100., 450., 1200., 500.)));
        // Wider than the screen: the near edge stays visible.
        assert_eq!(pulled_in(frame(900., 50., 1500., 900.), right, screen).unwrap().x, 100.);
        assert_eq!(pulled_in(right, right, screen), None);
        let left = frame(100., 50., 400., 900.);
        assert_eq!(pulled_in(frame(100., 50., 700., 900.), left, screen), None);
    }
    #[test]
    fn overlap_and_screen_transfer_keep_relative_position_and_clamp_size() {
        let screens = [frame(0., 0., 1000., 800.), frame(1000., -200., 500., 600.)];
        let window = frame(400., 200., 900., 700.);
        assert_eq!(screen_index(window, &screens).unwrap(), 0);
        let next = destination(window, &screens, "next-screen").unwrap();
        assert!(matches(next, frame(1000., -200., 500., 600.)));
        let previous =
            destination(frame(1100., -100., 200., 300.), &screens, "previous-screen").unwrap();
        assert!(matches(previous, frame(200., 800. / 6., 200., 300.)));
        // Center keeps the size, on the display the window is on.
        let centered = destination(frame(1100., -100., 200., 300.), &screens, "center").unwrap();
        assert!(matches(centered, frame(1150., -50., 200., 300.)));
        assert!(matches(destination(window, &screens, "center").unwrap(), frame(50., 50., 900., 700.)));
        assert!(destination(window, &screens[..1], "next-screen")
            .unwrap_err()
            .contains("Only one"));
    }
    #[test]
    fn placement_tolerance_is_strict_and_nonfinite_or_zero_geometry_is_rejected() {
        let target = frame(0., 0., 100., 100.);
        assert!(matches(frame(7.9, 7.9, 107.9, 107.9), target));
        assert!(!matches(frame(8., 0., 100., 100.), target));
        assert!(!matches(frame(f64::NAN, 0., 100., 100.), target));
        assert!(destination(target, &[frame(0., 0., 0., 800.)], "left-half").is_err());
        let mut io = io(0);
        assert!(apply(frame(0., 0., f64::INFINITY, 100.), &mut io).is_err());
        assert!(io.calls.is_empty());
    }
}
