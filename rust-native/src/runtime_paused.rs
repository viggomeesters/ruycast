//! One short notice when another app keeps shortcuts paused. The main thread
//! looks who does that and decides when it is time; here the notice waits for
//! a free moment, and goes when the shortcuts work again.
use super::*;
use crate::{connected::About, hid_service, keyboard_state::SECURE_INPUT};
use rustcast_core::secure_input::{explanation as explain, message};

struct Offer {
    serial: u64,
    paused: hid_service::Paused,
    shown: bool,
}
#[derive(Default)]
pub(super) struct Paused {
    offer: Option<Offer>,
    /// The look that the last offer was about; the next one can try again.
    round: u64,
}
/// The status is the authority: it also knows a keyboard that stopped.
fn now(state: &SharedState) -> Option<(u64, hid_service::Paused)> {
    let keyboard = state.keyboard.as_ref()?;
    keyboard.shortcut_pause().filter(|_| keyboard.hook_health().status == SECURE_INPUT)
}
/// The app that has secure input, when it pauses shortcuts and has a name.
pub(super) fn holder(state: &SharedState) -> Option<String> {
    now(state)?.1.name
}
/// For Settings, below “Paused during secure input”.
pub(super) fn explanation(state: &SharedState) -> Option<String> {
    now(state).map(|(_, paused)| explain(paused.name.as_deref(), paused.system))
}
/// Nothing is open that it would come in front of, or would replace.
fn free(state: &SharedState, palette: &WindowRuntime, ui: &Connection) -> bool {
    let quiet = |ui: &Connection| ui.notice_until().is_none();
    !palette.session.visible && !ui.palette_visible() && !state.outside.asks()
        && quiet(ui) && ui.peer().is_none_or(|peer| quiet(&peer))
        && palette.passive_notice.as_ref().is_none_or(|notice| notice.serial == ui.notice_shown() || !notice.live(ui))
        && !state.utility.locked()
}
/// Every pass of the runtime, before the view is published.
pub(super) fn tick(state: &mut SharedState, palette: &mut WindowRuntime, ui: Option<&Arc<Connection>>) {
    let (Some(ui), Some(keyboard)) = (ui, state.keyboard.clone()) else { return };
    let on = state.configuration.current().paused_shortcuts_notice != Some(false);
    keyboard.set_pause_notice(on);
    let now = now(state);
    if now.is_none() && state.paused.offer.is_none() { return }
    if let Some(offer) = &mut state.paused.offer {
        if !offer.shown && offer.serial == ui.notice_shown() {
            offer.shown = true;
            keyboard.note_pause_told(offer.paused.pause);
        }
        let own = |notice: &crate::connected::PassiveNotice| notice.serial == offer.serial;
        let stays = on && if offer.shown {
            now.is_some()
        } else {
            now.as_ref().is_some_and(|(_, paused)| *paused == offer.paused) && offer.serial != ui.notice_held()
                && palette.passive_notice.as_ref().is_some_and(|notice| own(notice) && notice.live(ui))
        };
        if !stays {
            // Also when it was not shown yet: it can be on its way.
            if let Some(notice) = palette.passive_notice.as_mut().filter(|notice| own(notice)) { notice.about = About::Over; }
            state.paused.offer = None;
        }
    }
    let Some((round, paused)) = now.filter(|(round, paused)| on && paused.due && *round != state.paused.round && paused.pause != keyboard.pause_told()) else { return };
    if state.paused.offer.is_none() && free(state, palette, ui) {
        let serial = palette.offer(message(paused.shortcuts, paused.name.as_deref(), paused.system), None, ui);
        if let Some(notice) = &mut palette.passive_notice { notice.about = About::Pause; }
        state.paused = Paused { offer: Some(Offer { serial, paused, shown: false }), round };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard_service::{Client, HookHealth, Server};
    struct Host {
        state: SharedState,
        palette: WindowRuntime,
        ui: Arc<Connection>,
        keyboard: Client,
        round: u64,
        _server: Server,
        // Last, so that the profile goes after what uses it.
        _temp: Box<dyn std::any::Any>,
    }
    impl Host {
        fn new() -> Self {
            let (temp, mut state, _, _, _) = super::super::inline_tests::setup();
            let palette = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
            let (send, _) = mpsc::sync_channel(1);
            let (keyboard, server) = crate::keyboard_service::channel();
            state.keyboard = Some(keyboard.clone());
            Self { state, palette, ui: Connection::new(send, true), keyboard, round: 0, _server: server, _temp: Box::new(temp) }
        }
        /// The main thread looked, and it is time to tell about this app.
        fn look(&mut self, name: &str) {
            self.round += 1;
            let paused = hid_service::Paused { name: Some(name.into()), pause: 1, due: true, ..Default::default() };
            self.keyboard.publish_shortcut_pause(Some((self.round, paused)));
            self.keyboard.publish_hook_health(HookHealth { generation: 1, status: SECURE_INPUT.into(), ..Default::default() });
            self.pass();
        }
        fn works(&mut self) {
            self.keyboard.publish_shortcut_pause(None);
            self.keyboard.publish_hook_health(HookHealth { generation: 1, status: "On".into(), ..Default::default() });
            self.pass();
        }
        fn pass(&mut self) {
            tick(&mut self.state, &mut self.palette, Some(&self.ui));
        }
        fn waits(&self) -> Option<&str> {
            self.palette.passive_notice.as_ref().filter(|notice| notice.live(&self.ui)).map(|notice| notice.text.split(". ").next().unwrap())
        }
        fn serial(&self) -> u64 {
            self.palette.passive_notice.as_ref().unwrap().serial
        }
    }
    const OWN: &str = "Some hotkeys are paused by “Own App”";
    #[test]
    fn it_is_told_when_it_was_on_screen_and_then_leaves_with_the_pause() {
        let mut host = Host::new();
        host.look("Own App");
        assert_eq!((host.waits(), host.keyboard.pause_told()), (Some(OWN), 0));
        host.ui.note_notice_shown(host.serial(), Duration::from_secs(9));
        host.look("Own App");
        assert_eq!((host.waits(), host.keyboard.pause_told()), (Some(OWN), 1));
        let serial = host.serial();
        host.look("Other App");
        assert_eq!(host.serial(), serial, "once");
        host.works();
        assert_eq!((host.palette.passive_notice.as_ref().unwrap().about, host.serial()), (About::Over, serial));
        host.ui.note_notice_gone(serial);
        assert!(host.ui.notice_until().is_none(), "another notice does not wait for it");
    }
    #[test]
    fn one_that_was_not_seen_yet_follows_the_app_and_goes_with_the_pause() {
        let mut host = Host::new();
        host.look("Own App");
        let first = host.serial();
        host.look("Other App");
        assert_eq!(host.waits(), Some("Some hotkeys are paused by “Other App”"));
        assert_ne!(host.serial(), first);
        host.works();
        assert_eq!((host.waits(), host.keyboard.pause_told()), (None, 0));
        assert_eq!(host.palette.passive_notice.as_ref().unwrap().about, About::Over, "it can be on its way to the screen");
    }
    #[test]
    fn it_does_not_replace_another_notice_and_tries_again_only_after_another_look() {
        let mut host = Host::new();
        host.ui.note_notice_shown(900, Duration::from_secs(3600));
        host.look("Own App");
        assert_eq!(host.waits(), None);
        host.ui.note_notice_gone(900);
        host.look("Own App");
        assert_eq!(host.waits(), Some(OWN));
        // The screen got full just before it came.
        host.ui.hold_notice(host.serial());
        for _ in 0..3 {
            host.pass();
            assert_eq!(host.waits(), None);
        }
        host.look("Own App");
        assert_eq!(host.waits(), Some(OWN));
    }
}
