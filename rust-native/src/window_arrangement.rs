//! Saves where windows are and puts them back, on one or more displays.
//! Frames are kept as fractions of a display's usable area, so an arrangement
//! still fits after a change of resolution.
use crate::{
    displays::Display,
    system_search::{Application, Element, Identity, Platform, Ticket, EXPIRED},
    window_placement::{self, Transport},
};
use rustcast_core::{ArrangedWindow, Frame};

type Result<T> = std::result::Result<T, String>;
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(20);
/// One window that does not follow must not hold up the others.
const WINDOW_BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);
const MAX_WINDOWS: usize = 50;
const PERMISSION: &str =
    "Allow Ruycast in System Settings → Privacy & Security → Accessibility, then retry.";

struct Open {
    app: Application,
    root: Element,
    window: Element,
    title: String,
    frame: Frame,
}
/// Standard windows on screen: no dialogs or panels, not minimized, not full
/// screen and not Ruycast's own. An app or
/// window that cannot be read is left out, so one busy app does not stop all.
fn open_windows(platform: &dyn Platform, ticket: &Ticket) -> Result<Vec<Open>> {
    ticket.check()?;
    if !platform.trusted() {
        return Err(PERMISSION.into());
    }
    let mut open = vec![];
    for app in platform.applications(ticket)? {
        if app.bundle_identifier.is_none() || app.identity.pid == std::process::id() as i32 {
            continue;
        }
        ticket.check()?;
        let Ok(root) = platform.application(app.identity.pid, ticket) else { continue };
        let Ok(windows) = platform.elements(root, "AXWindows", MAX_WINDOWS, true, ticket) else { continue };
        for window in windows {
            let read = || -> Result<Option<(String, Frame)>> {
                let role = platform.string(window, "AXRole", ticket)?;
                let standard = platform.string(window, "AXSubrole", ticket)?.as_deref() == Some("AXStandardWindow");
                let away = platform.boolean(window, "AXMinimized", ticket)? == Some(true)
                    || platform.boolean(window, "AXFullScreen", ticket)? == Some(true);
                if role.as_deref() != Some("AXWindow") || !standard || away {
                    return Ok(None);
                }
                let title = platform.string(window, "AXTitle", ticket)?.unwrap_or_default();
                Ok(Some((title, platform.frame(window, ticket)?)))
            };
            if let Ok(Some((title, frame))) = read() {
                open.push(Open { app: app.clone(), root, window, title, frame });
            }
        }
    }
    ticket.check()?;
    Ok(open)
}

pub fn capture(platform: &dyn Platform, displays: &[Display], ticket: &Ticket) -> Result<Vec<ArrangedWindow>> {
    let screens: Vec<_> = displays.iter().map(|d| d.area).collect();
    let mut saved = vec![];
    for open in open_windows(platform, ticket)?.into_iter().take(MAX_WINDOWS) {
        let display = window_placement::screen_index(open.frame, &screens)?;
        saved.push(ArrangedWindow {
            app: open.app.bundle_identifier.unwrap_or_default(),
            title: open.title,
            frame: relative(open.frame, screens[display]),
            display,
            display_id: displays[display].id.clone(),
        });
    }
    if saved.is_empty() {
        return Err("No open windows to save.".into());
    }
    Ok(saved)
}
fn relative(frame: Frame, screen: Frame) -> Frame {
    // Four decimals keep the file readable and are well within a pixel.
    let part = |value: f64, size: f64, low: f64| ((value / size).clamp(low, 2.) * 10_000.).round() / 10_000.;
    Frame {
        x: part(frame.x - screen.x, screen.width, -1.),
        y: part(frame.y - screen.y, screen.height, -1.),
        width: part(frame.width, screen.width, 0.0001),
        height: part(frame.height, screen.height, 0.0001),
    }
}
/// The display with the saved identity, else the one with its number, else
/// the main one.
fn target(saved: &ArrangedWindow, displays: &[Display]) -> Option<Frame> {
    let known = displays.iter().find(|d| d.id.is_some() && d.id == saved.display_id);
    let display = known.or(displays.get(saved.display)).or(displays.first())?;
    Some(rustcast_core::within(display.area, saved.frame))
}
/// The open window for each saved one: the same title first, then a title
/// that contains the other. A window under another title is only taken when
/// it is the app's one window left, for the one saved window left.
fn assign(saved: &[ArrangedWindow], open: &[(&str, &str)]) -> Vec<Option<usize>> {
    let mut found = vec![None; saved.len()];
    let mut taken = vec![false; open.len()];
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let matches = |exact: bool, a: &str, b: &str| {
        if exact { a == b } else { !a.is_empty() && !b.is_empty() && (a.contains(b) || b.contains(a)) }
    };
    for exact in [true, false] {
        for (saved, slot) in saved.iter().zip(&mut found).filter(|(_, slot)| slot.is_none()) {
            *slot = open.iter().enumerate().position(|(index, (app, title))| {
                !taken[index]
                    && app.eq_ignore_ascii_case(&saved.app)
                    && matches(exact, &saved.title.to_lowercase(), &title.to_lowercase())
            });
            if let Some(index) = *slot {
                taken[index] = true;
            }
        }
    }
    for index in 0..saved.len() {
        let app = &saved[index].app;
        let alone = (0..saved.len()).filter(|&i| found[i].is_none() && same(&saved[i].app, app)).count() == 1;
        let mut left = (0..open.len()).filter(|&i| !taken[i] && same(open[i].0, app));
        if let (true, None, Some(only), None) = (alone, found[index], left.next(), left.next()) {
            found[index] = Some(only);
            taken[only] = true;
        }
    }
    found
}
/// Moves every window it can find. Says which ones stayed behind, if any.
pub fn restore(saved: &[ArrangedWindow], platform: &dyn Platform, displays: &[Display], ticket: &Ticket) -> Result<()> {
    if displays.is_empty() {
        return Err("No valid screen available.".into());
    }
    let whole = ticket;
    let open = open_windows(platform, ticket)?;
    let names: Vec<_> = open
        .iter()
        .map(|o| (o.app.bundle_identifier.as_deref().unwrap_or_default(), o.title.as_str()))
        .collect();
    let (mut missing, mut failed) = (0, vec![]);
    for (saved, found) in saved.iter().zip(assign(saved, &names)) {
        let (Some(open), Some(target)) = (found.map(|index| &open[index]), target(saved, displays)) else {
            missing += 1;
            continue;
        };
        if window_placement::matches(open.frame, target) {
            continue;
        }
        let limit = std::time::Instant::now() + WINDOW_BUDGET;
        let ticket = &Ticket { deadline: ticket.deadline.min(limit), live: ticket.live.clone() };
        let mut io = Placement { platform, identity: open.app.identity, root: open.root, window: open.window, ticket };
        if window_placement::apply(target, &mut io).is_err() {
            whole.check()?;
            failed.push(open.app.name.as_str());
        }
    }
    failed.dedup();
    match (missing, failed.is_empty()) {
        (0, true) => Ok(()),
        (n, true) if n == saved.len() => Err("None of the saved windows is open.".into()),
        (1, true) => Err("Restored, except for 1 window that is not open.".into()),
        (n, true) => Err(format!("Restored, except for {n} windows that are not open.")),
        _ => Err(format!("Restored, but windows of {} could not be moved.", failed.join(", "))),
    }
}
struct Placement<'a> {
    platform: &'a dyn Platform,
    identity: Identity,
    root: Element,
    window: Element,
    ticket: &'a Ticket,
}
impl Transport for Placement<'_> {
    /// The process and its window must still be the ones that were read.
    fn check(&mut self) -> Result<()> {
        self.ticket.check()?;
        let own = self.platform.identity(self.identity.pid) == Some(self.identity)
            && self
                .platform
                .elements(self.root, "AXWindows", MAX_WINDOWS, false, self.ticket)?
                .iter()
                .any(|window| self.platform.same(*window, self.window));
        if own { Ok(()) } else { Err(EXPIRED.into()) }
    }
    fn read(&mut self) -> Result<Frame> {
        self.platform.frame(self.window, self.ticket)
    }
    fn resize(&mut self, frame: Frame) -> Result<()> {
        self.platform.resize(self.window, frame, self.ticket)
    }
    fn position(&mut self, frame: Frame) -> Result<()> {
        self.platform.position(self.window, frame, self.ticket)
    }
    fn pause(&mut self, seconds: f64) -> Result<()> {
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds.min(self.ticket.remaining()?)));
        Ok(())
    }
}

/// Adds the arrangement as a command, or replaces the one with this title.
pub fn save(store: &mut crate::profile::ConfigStore, name: &str, windows: &[ArrangedWindow]) -> Result<Option<String>> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("Enter a name of at most 100 characters.".into());
    }
    store.reload_limited(Some(32_000_000))?;
    let mut value: serde_json::Value = serde_json::from_slice(store.snapshot()).map_err(|e| e.to_string())?;
    let commands = value["commands"].as_array_mut().ok_or("Invalid command configuration.")?;
    let known = commands.iter_mut().find(|c| {
        c["target"] == rustcast_core::ARRANGEMENT
            && c["title"].as_str().is_some_and(|title| title.eq_ignore_ascii_case(name))
    });
    if let Some(command) = known {
        command["windows"] = serde_json::json!(windows);
    } else {
        let slug = name
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let taken = |id: &str| {
            commands.iter().any(|c| {
                let same = |v: &serde_json::Value| v.as_str().is_some_and(|v| v.to_lowercase() == id);
                same(&c["id"]) || c["aliases"].as_array().is_some_and(|a| a.iter().any(same))
            })
        };
        let base = format!("arrangement.{}", if slug.is_empty() { "windows" } else { &slug });
        let id = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|id| !taken(id))
            .ok_or("Could not choose a command ID.")?;
        commands.push(serde_json::json!({
            "id": id, "title": name, "kind": "window", "target": rustcast_core::ARRANGEMENT, "windows": windows
        }));
    }
    store.save(&value).map(|receipt| receipt.warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_search::fixture::Fixture;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    fn f(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame { x, y, width, height }
    }
    fn saved(app: &str, title: &str, display: usize) -> ArrangedWindow {
        ArrangedWindow { app: app.into(), title: title.into(), frame: f(0., 0., 0.5, 1.), display, display_id: None }
    }
    fn ticket() -> Ticket {
        Ticket { deadline: Instant::now() + Duration::from_secs(5), live: Arc::new(|| true) }
    }
    fn displays() -> Vec<Display> {
        vec![
            Display { area: f(0., 25., 1000., 800.), id: Some("main".into()) },
            Display { area: f(-2000., 0., 2000., 1000.), id: Some("second".into()) },
        ]
    }
    fn standard(fixture: &Fixture) {
        fixture.edit(Element(2), |n| {
            n.strings.insert("AXSubrole".into(), "AXStandardWindow".into());
        });
    }

    #[test]
    fn frames_survive_the_round_trip_on_every_display_and_a_missing_one() {
        for (display, frame) in [(0, f(250., 225., 500., 400.)), (1, f(-1500., 100., 1000., 900.))] {
            let part = relative(frame, displays()[display].area);
            let window = ArrangedWindow { frame: part, ..saved("a", "", display) };
            assert!(window_placement::matches(target(&window, &displays()).unwrap(), frame));
        }
        // The second display is gone: the same share of the main one.
        assert_eq!(target(&saved("a", "", 1), &displays()[..1]), Some(f(0., 25., 500., 800.)));
        // The displays changed places: the identity counts, not the number.
        let moved = ArrangedWindow { display_id: Some("main".into()), ..saved("a", "", 1) };
        assert_eq!(target(&moved, &displays()), Some(f(0., 25., 500., 800.)));
        let unknown = ArrangedWindow { display_id: Some("sold".into()), ..saved("a", "", 1) };
        assert_eq!(target(&unknown, &displays()), Some(f(-2000., 0., 1000., 1000.)));
    }
    #[test]
    fn windows_of_one_app_are_told_apart_by_title() {
        let windows = [saved("app.a", "Notes", 0), saved("app.a", "Mail", 0), saved("app.a", "Old", 0), saved("app.b", "", 0)];
        let open = [("app.a", "Something new"), ("APP.A", "Mail — 3 unread"), ("app.a", "notes")];
        assert_eq!(assign(&windows, &open), [Some(2), Some(1), Some(0), None]);
        // Two saved or two open windows left: guessing would swap them.
        let two = [saved("app.a", "One", 0), saved("app.a", "Two", 0)];
        assert_eq!(assign(&two, &[("app.a", "Other")]), [None, None]);
        assert_eq!(assign(&two[..1], &[("app.a", "Other"), ("app.a", "More")]), [None]);
    }
    #[test]
    fn captures_visible_windows_and_puts_them_back_without_focus() {
        let fixture = Fixture::default();
        // A dialog or a full-screen window has no place to go back to.
        assert!(capture(&fixture, &displays(), &ticket()).is_err());
        standard(&fixture);
        fixture.edit(Element(2), |n| {
            n.bools.insert("AXFullScreen".into(), true);
        });
        assert!(capture(&fixture, &displays(), &ticket()).is_err());
        fixture.edit(Element(2), |n| {
            n.bools.insert("AXFullScreen".into(), false);
        });
        let windows = capture(&fixture, &displays(), &ticket()).unwrap();
        assert_eq!(windows[0].display_id.as_deref(), Some("main"));
        // The second fixture window is minimized.
        assert_eq!(windows.len(), 1);
        assert_eq!((windows[0].app.as_str(), windows[0].title.as_str()), ("invalid.ruycast.owned", "Owned Project"));
        let before = fixture.frame(Element(2), &ticket()).unwrap();
        fixture.edit(Element(2), |n| n.frame = Some(f(500., 300., 300., 200.)));
        fixture.edit(Element(1), |n| {
            n.elements.remove("AXFocusedWindow");
        });
        restore(&windows, &fixture, &displays(), &ticket()).unwrap();
        assert!(window_placement::matches(fixture.frame(Element(2), &ticket()).unwrap(), before));
        let two = [windows[0].clone(), saved("app.closed", "", 0)];
        assert!(restore(&two, &fixture, &displays(), &ticket()).unwrap_err().contains("1 window that is not open"));
        fixture.trusted.store(false, std::sync::atomic::Ordering::Release);
        assert_eq!(capture(&fixture, &displays(), &ticket()).unwrap_err(), PERMISSION);
    }
}
