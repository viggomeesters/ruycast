//! ⌘C pressed twice adds the new copy to the one before it. This decides from
//! the presses and the texts that were seen what belongs together; it reads no
//! clipboard and no keyboard itself. All times are seconds since the Mac started.
use std::collections::VecDeque;

/// The time between the two presses.
const TWICE: f64 = 0.5;
/// How long the app gets to put its second copy on the clipboard.
pub const SETTLE: f64 = 0.25;

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    count: isize,
    at: f64,
    /// Nothing for what may not be joined: private, excluded, or no text.
    text: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
struct Press {
    at: f64,
    app: i32,
    before: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Joined {
    pub before: String,
    pub piece: String,
    pub text: String,
}
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The newest copy was not looked at yet.
    Later,
    Nothing,
    Join(Joined),
}
#[derive(Default)]
pub struct Joining {
    /// The newest last; only what was there before the press and what came after.
    seen: VecDeque<Seen>,
    first: Option<Press>,
    pair: Option<Press>,
}
impl Joining {
    /// Notes a change of the clipboard, first without a text and again with it
    /// once it is certain that history may keep it.
    pub fn saw(&mut self, count: isize, at: f64, text: Option<String>) {
        match self.seen.back_mut().filter(|seen| seen.count == count) {
            Some(seen) => {
                if text.is_some() {
                    seen.text = text;
                }
            }
            None => {
                self.seen.push_back(Seen { count, at, text });
                if self.seen.len() > 2 {
                    self.seen.pop_front();
                }
            }
        }
    }
    /// ⌘C in another app. True when this was the second of two.
    pub fn pressed(&mut self, at: f64, app: i32) -> bool {
        if let Some(first) = self.first.take().filter(|first| first.app == app && (0. ..=TWICE).contains(&(at - first.at))) {
            self.pair = first.before.is_some().then_some(first);
            return self.pair.is_some();
        }
        let before = self.seen.iter().rev().find(|seen| seen.at <= at).and_then(|seen| seen.text.clone());
        self.first = Some(Press { at, app, before });
        false
    }
    pub fn waiting(&self) -> bool {
        self.pair.is_some()
    }
    /// What the two presses made, now that the clipboard stands at `count`.
    pub fn outcome(&self, count: isize, app: i32, max: usize) -> Outcome {
        let Some(Press { at, app: pressed_in, before: Some(before) }) = &self.pair else { return Outcome::Nothing };
        if *pressed_in != app {
            return Outcome::Nothing;
        }
        let Some(seen) = self.seen.back().filter(|seen| seen.count == count) else { return Outcome::Later };
        let Some(piece) = seen.text.as_ref().filter(|text| seen.at > *at && *text != before) else { return Outcome::Nothing };
        let text = format!("{before}{}{piece}", if before.ends_with('\n') { "" } else { "\n" });
        if text.len() > max {
            return Outcome::Nothing;
        }
        Outcome::Join(Joined { before: before.clone(), piece: piece.clone(), text })
    }
    /// The pair is dealt with.
    pub fn done(&mut self) {
        self.pair = None;
    }
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn copied(joining: &mut Joining, count: isize, at: f64, text: &str) {
        joining.saw(count, at, None);
        joining.saw(count, at, Some(text.into()));
    }
    fn joined(joining: &Joining, count: isize) -> String {
        match joining.outcome(count, 7, 100) {
            Outcome::Join(joined) => joined.text,
            other => format!("{other:?}"),
        }
    }
    #[test]
    fn two_presses_add_to_the_copy_before_them_and_a_third_piece_follows() {
        let mut joining = Joining::default();
        copied(&mut joining, 1, 1., "one");
        assert!(!joining.pressed(5., 7));
        // The first of the two copies may be seen before the second press.
        copied(&mut joining, 2, 5.1, "two");
        assert!(joining.pressed(5.3, 7) && joining.waiting());
        assert_eq!(joining.outcome(3, 7, 100), Outcome::Later);
        copied(&mut joining, 3, 5.5, "two");
        assert_eq!(joined(&joining, 3), "one\ntwo");
        joining.done();
        joining.saw(4, 5.6, Some("one\ntwo".into()));
        // The next look finds the same change again.
        joining.saw(4, 5.9, None);
        assert!(!joining.pressed(9., 7) && joining.pressed(9.2, 7));
        copied(&mut joining, 6, 9.4, "three");
        assert_eq!(joined(&joining, 6), "one\ntwo\nthree");
        assert_eq!(joining.outcome(6, 7, 12), Outcome::Nothing, "too long");
        assert_eq!(joining.outcome(6, 8, 100), Outcome::Nothing, "another app came forward");
    }
    #[test]
    fn nothing_is_joined_without_two_different_texts() {
        let fresh = |text: Option<&str>| {
            let mut joining = Joining::default();
            joining.saw(1, 1., text.map(Into::into));
            joining
        };
        // Nothing, a private copy or a picture came before.
        let mut joining = fresh(None);
        assert!(!joining.pressed(5., 7) && !joining.pressed(5.2, 7) && !joining.waiting());
        // Too slow, or in two apps.
        for (second, app) in [(5.6, 7), (5.2, 8)] {
            let mut joining = fresh(Some("one"));
            assert!(!joining.pressed(5., 7) && !joining.pressed(second, app));
        }
        // Nothing was selected, so the clipboard did not change.
        let mut joining = fresh(Some("one"));
        assert!(!joining.pressed(5., 7) && joining.pressed(5.2, 7));
        assert_eq!(joining.outcome(1, 7, 100), Outcome::Nothing);
        // The same text again, and a private one.
        copied(&mut joining, 2, 5.3, "one");
        assert_eq!(joining.outcome(2, 7, 100), Outcome::Nothing);
        joining.saw(3, 5.4, None);
        assert_eq!(joining.outcome(3, 7, 100), Outcome::Nothing);
    }
    #[test]
    fn a_third_press_does_not_undo_the_pair() {
        let mut joining = Joining::default();
        copied(&mut joining, 1, 1., "one\n");
        assert!(!joining.pressed(5., 7) && joining.pressed(5.2, 7) && !joining.pressed(5.3, 7));
        copied(&mut joining, 4, 5.4, "two");
        assert_eq!(joined(&joining, 4), "one\ntwo");
    }
}
