//! The address and title of the tab the user is looking at, for a new
//! quicklink. It reads only the browser in front, only with the permission
//! macOS keeps for it, and never a private window that says it is one.
use super::{Application, Identity, Platform, Ticket};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub address: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    /// Safari does not tell scripts whether a window is private.
    Safari,
    Chromium,
}
pub fn browser(app: &Application) -> Option<Browser> {
    match app.bundle_identifier.as_deref()? {
        "com.apple.Safari" => Some(Browser::Safari),
        "com.google.Chrome" | "com.google.Chrome.beta" | "com.google.Chrome.dev" | "com.google.Chrome.canary" | "org.chromium.Chromium"
        | "com.brave.Browser" | "com.microsoft.edgemac" | "com.vivaldi.Vivaldi" => Some(Browser::Chromium),
        _ => None,
    }
}
/// What the browser answered about its front window.
pub struct Answer {
    /// Chromium's window mode: "normal" or "incognito".
    pub mode: Option<String>,
    pub title: String,
    pub address: String,
}
/// A page that a quicklink can open: a real link, outside private windows.
pub fn page(browser: Browser, answer: Answer) -> Option<Page> {
    if browser == Browser::Chromium && answer.mode.as_deref() != Some("normal") {
        return None;
    }
    let address = crate::clipboard_items::link_template(&answer.address).filter(|address| address.starts_with("http"))?;
    let title: String = answer.title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    Some(Page { title, address })
}
pub fn read(platform: &dyn Platform, app: &Application, ticket: &Ticket) -> Option<Page> {
    let browser = browser(app)?;
    let answer = platform.active_tab(browser, app.identity, ticket).ok()?;
    ticket.check().ok()?;
    page(browser, answer)
}
/// Chromium browsers have no permission of their own in Ruycast yet. macOS
/// asks once; the quicklink that made it ask is filled in from the clipboard.
pub fn needs_consent(platform: &dyn Platform, app: &Application) -> Option<Identity> {
    (browser(app)? == Browser::Chromium && platform.undecided(app.identity)).then_some(app.identity)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(id: &str) -> Application {
        Application { identity: Identity { pid: 2, uid: 1, seconds: 0, micros: 0 }, name: "Own".into(), bundle_identifier: Some(id.into()) }
    }
    fn answer(mode: Option<&str>, address: &str) -> Answer {
        Answer { mode: mode.map(str::to_owned), title: " A  title\n".into(), address: address.into() }
    }
    #[test]
    fn a_private_or_unknown_window_gives_nothing() {
        let link = "https://example.org/a";
        let found = Some(Page { title: "A title".into(), address: link.into() });
        assert_eq!(page(Browser::Chromium, answer(Some("normal"), link)), found);
        assert_eq!(page(Browser::Chromium, answer(Some("incognito"), link)), None);
        assert_eq!(page(Browser::Chromium, answer(None, link)), None);
        assert_eq!(page(Browser::Safari, answer(None, link)), found);
        for address in ["", "about:blank", "chrome://settings", "favorites://", "file:///private"] {
            assert_eq!(page(Browser::Safari, answer(None, address)), None, "{address}");
        }
    }
    #[test]
    fn only_known_browsers_are_asked() {
        assert_eq!(browser(&app("com.apple.Safari")), Some(Browser::Safari));
        assert_eq!(browser(&app("com.brave.Browser")), Some(Browser::Chromium));
        assert_eq!(browser(&app("com.example.editor")), None);
    }
}
