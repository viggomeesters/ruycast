//! Layout-independent physical key recording, matching the shipped recorder.
//! No hook or event listener: the native focused control supplies these events.
use crate::keyboard_state::{self, TapSequence};
use std::time::Instant;

pub const CONTROL: u64 = 1 << 18;
pub const OPTION: u64 = 1 << 19;
pub const SHIFT: u64 = 1 << 17;
pub const COMMAND: u64 = 1 << 20;
pub const LEFT_COMMAND: u64 = 0x8;
pub const RIGHT_COMMAND: u64 = 0x10;
pub fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        0 => "a",
        1 => "s",
        2 => "d",
        3 => "f",
        4 => "h",
        5 => "g",
        6 => "z",
        7 => "x",
        8 => "c",
        9 => "v",
        11 => "b",
        12 => "q",
        13 => "w",
        14 => "e",
        15 => "r",
        16 => "y",
        17 => "t",
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        22 => "6",
        23 => "5",
        25 => "9",
        26 => "7",
        28 => "8",
        29 => "0",
        30 => "]",
        31 => "o",
        32 => "u",
        33 => "[",
        34 => "i",
        35 => "p",
        37 => "l",
        38 => "j",
        40 => "k",
        45 => "n",
        46 => "m",
        48 => "tab",
        49 => "space",
        36 => "return",
        123 => "left",
        124 => "right",
        125 => "down",
        126 => "up",
        39 => "'",
        41 => ";",
        50 => "`",
        51 => "delete",
        53 => "escape",
        43 => ",",
        47 => ".",
        44 => "/",
        27 => "-",
        24 => "=",
        42 => "\\",
        122 => "f1",
        120 => "f2",
        99 => "f3",
        118 => "f4",
        96 => "f5",
        97 => "f6",
        98 => "f7",
        100 => "f8",
        101 => "f9",
        109 => "f10",
        103 => "f11",
        111 => "f12",
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
pub enum Recorded {
    Ignore,
    Cancel,
    Clear,
    Shortcut(String),
    /// Ask `waited` after [`SECOND_TAP`], unless another key comes first.
    Wait,
}
/// The time that the keyboard filter gives a second tap, and a little more.
pub const SECOND_TAP: f64 = 0.36;
#[derive(Default)]
pub struct Recorder {
    solo: Option<u16>,
    single: Option<&'static str>,
    taps: TapSequence,
}
impl Recorder {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn key(&mut self, code: u16, flags: u64, repeated: bool, separate: bool) -> Recorded {
        if repeated {
            return Recorded::Ignore;
        }
        self.reset();
        if code == 53 {
            return Recorded::Cancel;
        }
        let mods = flags & (CONTROL | OPTION | SHIFT | COMMAND);
        if code == 51 && mods == 0 {
            return Recorded::Clear;
        }
        let mut names: Vec<&str> = [
            (CONTROL, "ctrl"),
            (OPTION, "alt"),
            (SHIFT, "shift"),
            (COMMAND, "cmd"),
        ]
        .into_iter()
        .filter(|(flag, _)| mods & flag != 0)
        .map(|(_, name)| name)
        .collect();
        if flags & crate::keyboard_state::FUNCTION != 0
            && key_name(code).is_some_and(|name| !name.starts_with('f') || name == "f")
        {
            names.push("fn");
        }
        if names.is_empty() {
            return Recorded::Ignore;
        }
        if names.len() != 4 {
            if flags & (crate::keyboard_state::LEFT_OPTION | crate::keyboard_state::RIGHT_OPTION)
                == crate::keyboard_state::RIGHT_OPTION
            {
                if let Some(i) = names.iter().position(|&name| name == "alt") {
                    names[i] = "right-alt";
                }
            }
            if let Some(i) = names.iter().position(|&name| separate && name == "cmd") {
                match flags & (LEFT_COMMAND | RIGHT_COMMAND) {
                    LEFT_COMMAND => names[i] = "left-cmd",
                    RIGHT_COMMAND => names[i] = "right-cmd",
                    _ => {}
                }
            }
        }
        let Some(key) = key_name(code) else {
            return Recorded::Ignore;
        };
        Recorded::Shortcut(format!("{}+{key}", names.join("+")))
    }
    /// One tap of a modifier records it alone, when that is a hotkey, and two
    /// taps the double tap. The first tap waits for the second one.
    pub fn flags(&mut self, code: u16, flags: u64, separate: bool, now: Instant) -> Recorded {
        let function = keyboard_state::FUNCTION;
        let all = flags;
        let flags = flags & (CONTROL | OPTION | SHIFT | COMMAND | function);
        self.single = None;
        let Some((specific, generic, mask, side)) = keyboard_state::modifier_key(code).filter(|(_, _, mask, _)| flags & !mask == 0) else {
            self.reset();
            return Recorded::Ignore;
        };
        let down = keyboard_state::modifier_down(generic, mask, side, all);
        let tap = self.taps.observe(code, down, false, now);
        if down {
            self.solo = (flags == mask && matches!(code, 58 | 59 | 63)).then_some(code);
            return Recorded::Ignore;
        }
        let solo = self.solo.take();
        if tap == Some(true) {
            self.reset();
            return Recorded::Shortcut(format!("double:{}", if generic == "cmd" && separate { specific } else { generic }));
        }
        self.single = solo.map(|code| match code {
            59 => "ctrl+left-control",
            63 => "fn",
            _ => "alt+left-option",
        });
        if self.single.is_some() { Recorded::Wait } else { Recorded::Ignore }
    }
    /// No second tap came: the single one counts.
    pub fn waited(&mut self) -> Recorded {
        // Without one a key may be down again, and that tap goes on.
        let Some(single) = self.single.take() else { return Recorded::Ignore };
        self.reset();
        Recorded::Shortcut(single.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn physical_keys_sides_hyper_and_clear_match_shipped_contract() {
        let mut r = Recorder::default();
        assert_eq!(
            r.key(45, COMMAND | RIGHT_COMMAND, false, true),
            Recorded::Shortcut("right-cmd+n".into())
        );
        assert_eq!(
            r.key(45, COMMAND | LEFT_COMMAND, false, true),
            Recorded::Shortcut("left-cmd+n".into())
        );
        assert_eq!(
            r.key(45, COMMAND | RIGHT_COMMAND, false, false),
            Recorded::Shortcut("cmd+n".into())
        );
        assert_eq!(
            r.key(
                45,
                COMMAND | CONTROL | SHIFT | OPTION | RIGHT_COMMAND,
                false,
                true
            ),
            Recorded::Shortcut("ctrl+alt+shift+cmd+n".into())
        );
        assert_eq!(r.key(51, 0, false, true), Recorded::Clear);
        assert_eq!(
            r.key(51, COMMAND, false, true),
            Recorded::Shortcut("cmd+delete".into())
        );
        assert_eq!(r.key(53, COMMAND, false, true), Recorded::Cancel);
        assert_eq!(r.key(45, COMMAND, true, true), Recorded::Ignore);
        assert_eq!(r.key(45, 0, false, true), Recorded::Ignore);
    }
    fn recorded(key: &str) -> Recorded {
        Recorded::Shortcut(key.into())
    }
    /// Presses and releases one modifier, each a moment after the last event.
    fn tap(r: &mut Recorder, at: &mut Instant, code: u16, flags: u64, separate: bool) -> Recorded {
        *at += Duration::from_millis(80);
        assert_eq!(r.flags(code, flags, separate, *at), Recorded::Ignore);
        *at += Duration::from_millis(80);
        r.flags(code, 0, separate, *at)
    }
    #[test]
    fn solo_modifier_candidates_are_cancelled_by_chords_and_reset() {
        let (mut r, mut at) = (Recorder::default(), Instant::now());
        for (code, flags, key) in [(59, CONTROL, "ctrl+left-control"), (58, OPTION, "alt+left-option"), (63, keyboard_state::FUNCTION, "fn")] {
            assert_eq!(tap(&mut r, &mut at, code, flags, false), Recorded::Wait);
            assert_eq!(r.waited(), recorded(key));
            assert_eq!(r.waited(), Recorded::Ignore);
        }
        r.flags(59, CONTROL, false, at);
        r.key(45, CONTROL, false, true);
        assert_eq!(r.flags(59, 0, false, at), Recorded::Ignore);
        // A key during the wait takes the tap away.
        assert_eq!(tap(&mut r, &mut at, 59, CONTROL, false), Recorded::Wait);
        assert_eq!(r.key(45, COMMAND, false, false), recorded("cmd+n"));
        assert_eq!(r.waited(), Recorded::Ignore);
        r.flags(58, OPTION, false, at);
        r.reset();
        assert_eq!(r.flags(58, 0, false, at), Recorded::Ignore);
        // Two modifiers together are no tap of either.
        r.flags(59, CONTROL, false, at);
        r.flags(56, CONTROL | SHIFT, false, at);
        r.flags(56, CONTROL, false, at);
        assert_eq!(r.flags(59, 0, false, at), Recorded::Ignore);
        assert_eq!(r.waited(), Recorded::Ignore);
    }
    #[test]
    fn two_taps_of_one_modifier_are_a_double_tap() {
        let (mut r, mut at) = (Recorder::default(), Instant::now());
        for (code, flags, separate, key) in [
            (59, CONTROL | 0x1, false, "double:ctrl"),
            (62, CONTROL | 0x2000, false, "double:ctrl"),
            (58, OPTION | 0x20, true, "double:alt"),
            (56, SHIFT | 0x2, false, "double:shift"),
            (63, keyboard_state::FUNCTION, false, "double:fn"),
            (55, COMMAND | LEFT_COMMAND, false, "double:cmd"),
            (55, COMMAND | LEFT_COMMAND, true, "double:left-cmd"),
            (54, COMMAND | RIGHT_COMMAND, true, "double:right-cmd"),
        ] {
            tap(&mut r, &mut at, code, flags, separate);
            assert_eq!(tap(&mut r, &mut at, code, flags, separate), recorded(key));
            assert_eq!(rustcast_core::shortcut(key).as_deref(), Ok(key));
            assert_eq!(r.waited(), Recorded::Ignore);
        }
        // One tap of a key that is no hotkey alone records nothing.
        assert_eq!(tap(&mut r, &mut at, 55, COMMAND, false), Recorded::Ignore);
        assert_eq!(r.waited(), Recorded::Ignore);
        // Left and right, or too slow, are two single taps.
        tap(&mut r, &mut at, 55, COMMAND | LEFT_COMMAND, false);
        assert_eq!(tap(&mut r, &mut at, 54, COMMAND | RIGHT_COMMAND, false), Recorded::Ignore);
        assert_eq!(tap(&mut r, &mut at, 59, CONTROL, false), Recorded::Wait);
        at += Duration::from_millis(400);
        assert_eq!(tap(&mut r, &mut at, 59, CONTROL, false), Recorded::Wait);
        // While the second one is down, the first does not count yet.
        r.flags(59, CONTROL, false, at);
        assert_eq!(r.waited(), Recorded::Ignore);
        at += Duration::from_millis(400);
        assert_eq!(r.flags(59, 0, false, at), Recorded::Wait);
        assert_eq!(r.waited(), recorded("ctrl+left-control"));
    }
}
