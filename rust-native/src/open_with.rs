//! The apps that macOS offers for a link, file or folder. LaunchServices may
//! be slow, so it is asked on a thread of its own.
use rustcast_core::Command;
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
}
/// What to ask macOS about: which apps fit depends on the scheme of a link,
/// so its placeholders are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Link(String),
    File(String),
}
pub fn target(command: &Command) -> Option<Target> {
    if !crate::action_menu::openable(command) {
        return None;
    }
    if command.kind == "path" {
        return Some(Target::File(command.target.clone()));
    }
    let (scheme, _) = command.target.split_once(':')?;
    let known = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    known.then(|| Target::Link(format!("{}://example.invalid/", scheme.to_ascii_lowercase())))
}
/// The app to show first, then the others by name, each app once.
pub fn ordered(apps: Vec<App>, first: Option<&str>) -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    let mut apps: Vec<_> = apps.into_iter().filter(|app| !app.id.is_empty() && seen.insert(app.id.to_lowercase())).collect();
    let is_first = |app: &App| first.is_some_and(|id| id.eq_ignore_ascii_case(&app.id));
    apps.sort_by_cached_key(|app| (!is_first(app), app.name.to_lowercase(), app.id.clone()));
    apps
}
type Found = (Vec<App>, Option<String>);
/// The apps for one command, once macOS has answered.
#[derive(Default)]
pub struct Lookup {
    command: Option<Command>,
    answer: Option<Receiver<Found>>,
    pub apps: Vec<App>,
    /// The app that opens the target now, when macOS knows one.
    pub current: Option<String>,
}
impl Lookup {
    pub fn pending(&self) -> bool {
        self.answer.is_some()
    }
    /// Asks again for each opened submenu: apps come and go.
    pub fn start(&mut self, command: &Command, fixture: Option<Vec<App>>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
        let target = target(command).ok_or("This item cannot be opened with another app.")?;
        let (send, answer) = sync_channel(1);
        self.apps.clear();
        self.current = None;
        self.command = Some(command.clone());
        self.answer = Some(answer);
        std::thread::Builder::new()
            .name("ruycast-open-with".into())
            .spawn(move || {
                let _ = send.send(fixture.map_or_else(|| find(&target), |apps| (apps, None)));
                wake();
            })
            .map(drop)
            .map_err(|_| "Could not look up apps. Try again.".into())
    }
    /// Takes over the answer. True when the menu changed.
    pub fn poll(&mut self) -> bool {
        let Some(answer) = &self.answer else { return false };
        let (apps, default) = match answer.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (vec![], None),
        };
        self.answer = None;
        let chosen = self.command.as_ref().and_then(|command| command.application_id.clone());
        self.current = chosen.or(default);
        self.apps = ordered(apps, self.current.as_deref());
        true
    }
    pub fn is_for(&self, command: &Command) -> bool {
        self.command.as_ref().is_some_and(|own| {
            own.id == command.id && own.target == command.target && own.application_id == command.application_id
        })
    }
    pub fn offers(&self, id: &str) -> bool {
        self.apps.iter().any(|app| app.id == id)
    }
}
fn find(target: &Target) -> Found {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSString, NSURL};
    objc2::rc::autoreleasepool(|_| {
        let url = match target {
            Target::Link(link) => NSURL::URLWithString(&NSString::from_str(link)),
            Target::File(path) => Some(NSURL::fileURLWithPath(&NSString::from_str(path).stringByExpandingTildeInPath())),
        };
        let Some(url) = url else { return (vec![], None) };
        let workspace = NSWorkspace::sharedWorkspace();
        let app = |url: &NSURL| {
            let bundle = NSBundle::bundleWithURL(url)?;
            let id = bundle.bundleIdentifier()?.to_string();
            let name = ["CFBundleDisplayName", "CFBundleName"]
                .iter()
                .find_map(|key| bundle.objectForInfoDictionaryKey(&NSString::from_str(key))?.downcast::<NSString>().ok())
                .map(|name| name.to_string())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| Some(url.lastPathComponent()?.to_string().trim_end_matches(".app").to_owned()))?;
            Some(App { id, name })
        };
        let apps = workspace.URLsForApplicationsToOpenURL(&url).iter().filter_map(|url| app(&url)).collect();
        let default = workspace.URLForApplicationToOpenURL(&url).and_then(|url| app(&url)).map(|app| app.id);
        (apps, default)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(kind: &str, target: &str) -> Command {
        serde_json::from_value(serde_json::json!({"id":"own","title":"Own","kind":kind,"target":target,"aliases":[]})).unwrap()
    }
    fn app(id: &str, name: &str) -> App {
        App { id: id.into(), name: name.into() }
    }
    #[test]
    fn a_link_is_known_by_its_scheme_and_keeps_its_text_private() {
        let link = target(&command("url", "HTTPS://example.test/{query}?token=private")).unwrap();
        assert_eq!(link, Target::Link("https://example.invalid/".into()));
        assert_eq!(target(&command("url", "things:///add?title={title}")), Some(Target::Link("things://example.invalid/".into())));
        assert_eq!(target(&command("path", "~/Notes")), Some(Target::File("~/Notes".into())));
        for (kind, value) in [("url", "{address}"), ("url", "{a}:b"), ("script", "/usr/bin/true")] {
            assert_eq!(target(&command(kind, value)), None, "{value}");
        }
    }
    #[test]
    fn the_current_app_is_first_and_each_app_is_listed_once() {
        let found = vec![app("dev.z", "Zed"), app("dev.b", "beta"), app("DEV.B", "beta"), app("dev.a", "Alpha"), app("", "Broken")];
        let ids = |first| ordered(found.clone(), first).into_iter().map(|app| app.id).collect::<Vec<_>>();
        assert_eq!(ids(Some("dev.z")), ["dev.z", "dev.a", "dev.b"]);
        assert_eq!(ids(None), ["dev.a", "dev.b", "dev.z"]);
    }
    #[test]
    fn an_app_saved_on_the_link_wins_from_the_system_default() {
        let (wake, woken) = sync_channel(1);
        let mut lookup = Lookup::default();
        let own = Command { application_id: Some("dev.b".into()), ..command("url", "https://example.test/") };
        let apps = vec![app("dev.a", "Alpha"), app("dev.b", "Beta")];
        lookup.start(&own, Some(apps), Arc::new(move || { let _ = wake.send(()); })).unwrap();
        assert!(lookup.pending());
        woken.recv().unwrap();
        assert!(lookup.poll() && !lookup.pending() && !lookup.poll());
        assert_eq!(lookup.apps[0].id, "dev.b");
        assert!(lookup.is_for(&own) && !lookup.is_for(&command("url", "https://example.test/")));
        assert!(lookup.offers("dev.a") && !lookup.offers("dev.c"));
    }
}
