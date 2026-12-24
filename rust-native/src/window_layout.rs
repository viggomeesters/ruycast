//! A bounded, verified window-layout owner shared by native and CLI commands.
//! Original AX handles/process start identities are retained for Restore.
use crate::{
    system_search::{Element, Identity, Platform, Ticket, CANCELLED, EXPIRED, NOT_RESPONDING, UNAVAILABLE},
    window_placement::{self, Transport},
};
use rustcast_core::Frame;

type Result<T> = std::result::Result<T, String>;
struct Saved {
    identity: Identity,
    window: Element,
    frame: Frame,
}
#[derive(Default)]
pub struct Manager {
    /// Presses of the same hotkey that the next move stands for.
    presses: usize,
    saved: Vec<Saved>,
    cycle: crate::window_cycle::Cycle,
}
impl Manager {
    pub fn pressed(&mut self, presses: usize) -> &mut Self {
        self.presses = presses;
        self
    }
    pub fn move_window(
        &mut self,
        layout: &str,
        identity: Identity,
        screens: &[Frame],
        platform: &dyn Platform,
        ticket: &Ticket,
    ) -> Result<Frame> {
        // A hotkey move has no list to refresh, so say what helps instead.
        self.place(layout, identity, screens, platform, ticket)
            .map_err(|error| {
                let expired = error == CANCELLED && std::time::Instant::now() >= ticket.deadline;
                if error == NOT_RESPONDING || expired {
                    SLOW.to_string()
                } else if error == UNAVAILABLE {
                    GONE.to_string()
                } else {
                    error
                }
            })
    }
    fn place(
        &mut self,
        layout: &str,
        identity: Identity,
        screens: &[Frame],
        platform: &dyn Platform,
        ticket: &Ticket,
    ) -> Result<Frame> {
        ticket.check()?;
        if !platform.trusted() {
            return Err("Allow Ruycast in System Settings → Privacy & Security → Accessibility, then retry.".into());
        }
        if identity.uid != unsafe { libc::getuid() }
            || identity.pid <= 1
            || identity.pid == unsafe { libc::getpid() }
            || platform.identity(identity.pid) != Some(identity)
        {
            return Err("Select a window first.".into());
        }
        let app = platform.application(identity.pid, ticket)?;
        let window = retry_busy(ticket, || platform.element(app, "AXFocusedWindow", ticket))?
            .ok_or("Select a window first.")?;
        let mut io = Placement {
            platform,
            identity,
            app,
            window,
            ticket,
        };
        io.check()?;
        let old = io.read()?;
        let existing = self
            .saved
            .iter()
            .position(|entry| entry.identity == identity && platform.same(entry.window, window));
        let presses = std::mem::replace(&mut self.presses, 1).max(1);
        // A first press takes the same path and the same reads as before.
        let step = window_placement::screen_index(old, screens).ok().and_then(|index| {
            let same = |last| platform.same(last, window);
            self.cycle.next(layout, identity, same, old, screens[index], (presses, std::time::Instant::now()))
        });
        let target = if let Some(step) = &step {
            step.target
        } else if layout == "restore" {
            existing
                .map(|index| self.saved[index].frame)
                .ok_or("No saved frame for this window yet.")?
        } else {
            let turns = if layout.ends_with("-screen") { presses } else { 1 };
            (0..turns).try_fold(old, |frame, _| window_placement::destination(frame, screens, layout))?
        };
        if layout != "restore" && existing.is_none() {
            if self.saved.len() > 500 {
                self.saved.clear();
            }
            self.saved.push(Saved {
                identity,
                window,
                frame: old,
            });
        }
        let mut placed = window_placement::apply(target, &mut io);
        if let Ok(actual) = placed {
            // An app with a minimum size would stick out past the far edge.
            let screen = window_placement::screen_index(target, screens).map(|index| screens[index]);
            if let Some(inside) = screen.ok().and_then(|screen| window_placement::pulled_in(actual, target, screen)) {
                placed = io.position(inside).and_then(|_| window_placement::settled(inside, &mut io));
            }
        }
        let done = placed.as_ref().ok().copied();
        self.cycle.placed(step.zip(done), identity, window, std::time::Instant::now());
        let actual = placed?;
        if layout == "restore" {
            self.saved.retain(|entry| {
                !(entry.identity == identity && platform.same(entry.window, window))
            });
        }
        Ok(actual)
    }
}
struct Placement<'a> {
    platform: &'a dyn Platform,
    identity: Identity,
    app: Element,
    window: Element,
    ticket: &'a Ticket,
}
/// Shown when a hotkey move runs out of time on a busy app.
const SLOW: &str = "The app did not respond in time. Try again.";
/// Shown when the window closed or the app quit during a hotkey move.
const GONE: &str = "The window is no longer available.";
/// Pauses before retrying an Accessibility read that a busy app did not answer.
/// The ticket deadline still bounds the whole move.
const CHECK_BACKOFFS: [f64; 3] = [0.02, 0.04, 0.08];
/// Repeats an Accessibility request that a busy app did not answer in time.
fn retry_busy<T>(ticket: &Ticket, mut request: impl FnMut() -> Result<T>) -> Result<T> {
    let mut backoffs = CHECK_BACKOFFS.into_iter();
    loop {
        match request() {
            Err(error) if error == NOT_RESPONDING => {
                let Some(pause) = backoffs.next() else {
                    return Err(error);
                };
                std::thread::sleep(std::time::Duration::from_secs_f64(
                    pause.min(ticket.remaining()?),
                ));
            }
            result => return result,
        }
    }
}
impl Transport for Placement<'_> {
    fn check(&mut self) -> Result<()> {
        let ticket = self.ticket;
        retry_busy(ticket, || self.check_once())
    }
    fn read(&mut self) -> Result<Frame> {
        self.check()?;
        self.platform.frame(self.window, self.ticket)
    }
    fn resize(&mut self, frame: Frame) -> Result<()> {
        self.check()?;
        self.platform.resize(self.window, frame, self.ticket)
    }
    fn position(&mut self, frame: Frame) -> Result<()> {
        self.check()?;
        self.platform.position(self.window, frame, self.ticket)
    }
    fn pause(&mut self, seconds: f64) -> Result<()> {
        // apply() checks the window right before and after every pause.
        std::thread::sleep(std::time::Duration::from_secs_f64(
            seconds.min(self.ticket.remaining()?),
        ));
        Ok(())
    }
}
impl Placement<'_> {
    fn check_once(&mut self) -> Result<()> {
        self.ticket.check()?;
        if !self.platform.trusted()
            || self.platform.identity(self.identity.pid) != Some(self.identity)
            || self.platform.pid(self.app) != Some(self.identity.pid)
            || self.platform.pid(self.window) != Some(self.identity.pid)
            || self
                .platform
                .string(self.window, "AXRole", self.ticket)?
                .as_deref()
                != Some("AXWindow")
            || !self
                .platform
                .elements(self.app, "AXWindows", 50, false, self.ticket)?
                .iter()
                .any(|node| self.platform.same(*node, self.window))
            || !self
                .platform
                .element(self.app, "AXFocusedWindow", self.ticket)?
                .is_some_and(|node| self.platform.same(node, self.window))
        {
            return Err(EXPIRED.into());
        }
        self.ticket.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_search::fixture::Fixture;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    #[test]
    fn actual_fixture_transport_moves_restores_and_rejects_stale_identity_or_membership() {
        let fixture = Fixture::default();
        let identity = fixture.previous().unwrap().identity;
        let ticket = Ticket {
            deadline: Instant::now() + Duration::from_secs(2),
            live: Arc::new(|| true),
        };
        let screens = [Frame {
            x: 0.,
            y: 0.,
            width: 1000.,
            height: 800.,
        }];
        let old = fixture.frame(Element(2), &ticket).unwrap();
        let mut manager = Manager::default();
        let placed = manager
            .move_window("left-half", identity, &screens, &fixture, &ticket)
            .unwrap();
        assert!(window_placement::matches(
            placed,
            Frame {
                x: 0.,
                y: 0.,
                width: 500.,
                height: 800.
            }
        ));
        let restored = manager
            .move_window("restore", identity, &screens, &fixture, &ticket)
            .unwrap();
        assert!(window_placement::matches(old, restored));
        assert!(manager
            .move_window("restore", identity, &screens, &fixture, &ticket)
            .is_err());
        let half = |width: f64| Frame { x: 0., y: 0., width, height: 800. };
        for width in [500., 1000. / 3., 2000. / 3., 500.] {
            let placed = manager.move_window("left-half", identity, &screens, &fixture, &ticket).unwrap();
            assert!(window_placement::matches(placed, half(width)), "{width}");
        }
        // An app that keeps 600 points of width stays on the screen, and the
        // next press still counts as a repeat of this one.
        fixture.minimum_width.store(600, std::sync::atomic::Ordering::SeqCst);
        for (press, x, width) in [("right-half", 400., 600.), ("right-half", 400., 600.), ("right-half", 1000. / 3., 2000. / 3.), ("last-third", 400., 600.)] {
            let placed = manager.move_window(press, identity, &screens, &fixture, &ticket).unwrap();
            assert!(window_placement::matches(placed, Frame { x, width, ..half(0.) }), "{press} {placed:?}");
            assert!(window_placement::matches(placed, fixture.frame(Element(2), &ticket).unwrap()));
        }
        fixture.minimum_width.store(0, std::sync::atomic::Ordering::SeqCst);
        // Restore still returns to the frame from before the first press.
        let restored = manager.move_window("restore", identity, &screens, &fixture, &ticket).unwrap();
        assert!(window_placement::matches(old, restored));
        let before = fixture.effects.lock().unwrap().len();
        fixture.edit(Element(1), |n| {
            n.lists.insert("AXWindows".into(), vec![]);
        });
        assert!(manager
            .move_window("maximize", identity, &screens, &fixture, &ticket)
            .is_err());
        assert_eq!(fixture.effects.lock().unwrap().len(), before);
        fixture.edit(Element(1), |n| {
            n.lists.insert("AXWindows".into(), vec![Element(2), Element(3)]);
        });
        fixture.busy_strings.store(2, std::sync::atomic::Ordering::SeqCst);
        assert!(manager
            .move_window("right-half", identity, &screens, &fixture, &ticket)
            .is_ok());
        fixture.busy_strings.store(usize::MAX, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            manager
                .move_window("left-half", identity, &screens, &fixture, &ticket)
                .unwrap_err(),
            SLOW
        );
        fixture.busy_strings.store(0, std::sync::atomic::Ordering::SeqCst);
        let mut stale = identity;
        stale.seconds += 1;
        assert!(manager
            .move_window("maximize", stale, &screens, &fixture, &ticket)
            .is_err());
    }
}
