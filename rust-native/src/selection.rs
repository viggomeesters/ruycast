//! Selected text of the app in front, for `{selection}`. It goes into the
//! rendered template only: no log, history or error message ever holds it.
use crate::system_search::{main_bridge, Application, Identity, Platform, Ticket};
use std::sync::Arc;

pub const NONE: &str = "Select some text first, or this app does not share its selection.";
const PERMISSION: &str =
    "Allow Ruycast in System Settings → Privacy & Security → Accessibility to use selected text.";
const EXCLUDED: &str = "This app is excluded in the clipboard settings, so its text is not used.";
const PROTECTED: &str = "Text in a password field cannot be used.";

/// What a worker needs to find the app that was in front of the launcher.
pub struct Source {
    pub platform: Arc<dyn Platform>,
    pub previous: Option<Application>,
    pub foreground: Option<main_bridge::Client>,
    /// Apps whose text is never read, the same list as for clipboard history.
    pub excluded: Vec<String>,
}
impl Source {
    pub fn read(&self, ticket: &Ticket) -> Result<String, String> {
        let app = match (&self.previous, &self.foreground) {
            (Some(app), _) => Some(app.clone()),
            (None, Some(foreground)) => foreground.foreground(ticket)?,
            _ => None,
        };
        let app = app.ok_or(NONE)?;
        let bundle = app.bundle_identifier.as_deref().unwrap_or("");
        if self.excluded.iter().any(|excluded| excluded.eq_ignore_ascii_case(bundle)) {
            return Err(EXCLUDED.into());
        }
        read(&*self.platform, app.identity, ticket)
    }
}
fn read(platform: &dyn Platform, app: Identity, ticket: &Ticket) -> Result<String, String> {
    ticket.check()?;
    if !platform.trusted() {
        return Err(PERMISSION.into());
    }
    if platform.secure_input() {
        return Err(PROTECTED.into());
    }
    if platform.identity(app.pid) != Some(app) {
        return Err(NONE.into());
    }
    let root = platform.application(app.pid, ticket)?;
    let field = platform.element(root, "AXFocusedUIElement", ticket)?.ok_or(NONE)?;
    if platform.string(field, "AXSubrole", ticket)?.as_deref() == Some("AXSecureTextField") {
        return Err(PROTECTED.into());
    }
    platform.selected_text(field, ticket)?.filter(|text| !text.is_empty()).ok_or(NONE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_search::{fixture::Fixture, Element};
    use std::time::{Duration, Instant};

    #[test]
    fn an_excluded_app_is_never_read() {
        let fixture = Arc::new(Fixture::default());
        let source = Source {
            previous: fixture.previous(),
            platform: fixture.clone(),
            foreground: None,
            excluded: vec!["Invalid.Ruycast.Owned".into()],
        };
        let ticket = Ticket { deadline: Instant::now() + Duration::from_secs(2), live: Arc::new(|| true) };
        assert_eq!(source.read(&ticket).unwrap_err(), EXCLUDED);
        assert_eq!(fixture.reads.load(std::sync::atomic::Ordering::Acquire), 0);
    }
    #[test]
    fn reads_the_focused_field_and_explains_every_refusal() {
        let fixture = Fixture::default();
        let app = fixture.previous().unwrap().identity;
        let ticket = Ticket { deadline: Instant::now() + Duration::from_secs(2), live: Arc::new(|| true) };
        assert_eq!(read(&fixture, app, &ticket).unwrap_err(), NONE);
        fixture.edit(Element(1), |n| {
            n.elements.insert("AXFocusedUIElement".into(), Element(2));
        });
        assert_eq!(read(&fixture, app, &ticket).unwrap_err(), NONE);
        fixture.edit(Element(2), |n| {
            n.strings.insert("AXSelectedText".into(), "chosen Ω\n".into());
        });
        assert_eq!(read(&fixture, app, &ticket).unwrap(), "chosen Ω\n");
        fixture.secure_input.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(read(&fixture, app, &ticket).unwrap_err(), PROTECTED);
        fixture.secure_input.store(false, std::sync::atomic::Ordering::Release);
        fixture.edit(Element(2), |n| {
            n.strings.insert("AXSubrole".into(), "AXSecureTextField".into());
        });
        assert_eq!(read(&fixture, app, &ticket).unwrap_err(), PROTECTED);
        fixture.trusted.store(false, std::sync::atomic::Ordering::Release);
        assert_eq!(read(&fixture, app, &ticket).unwrap_err(), PERMISSION);
    }
}
