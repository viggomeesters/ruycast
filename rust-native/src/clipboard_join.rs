//! ⌘C pressed twice adds the new copy to the one before it. This decides from
//! the presses and the texts that were seen what belongs together; it reads no
//! clipboard and no keyboard itself. All times are seconds since the Mac started.
use std::collections::VecDeque;

/// The time between the two presses.
const TWICE: f64 = 0.5;
/// How long the app gets to put its second copy on the clipboard.
pub const SETTLE: f64 = 0.25;

/// A text that history may keep, and where it was copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Copied {
    pub text: String,
    pub app: i32,
    pub source: String,
}
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    count: isize,
    at: f64,
    /// Nothing for what may not be joined: private, excluded, or no text.
    copied: Option<Copied>,
}
#[derive(Clone, Debug, PartialEq)]
struct Press {
    at: f64,
    app: i32,
    before: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    first: Press,
    /// The last press, and where the clipboard stood then.
    last: f64,
    count: isize,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Joined {
    pub before: String,
    pub piece: String,
    pub text: String,
    /// The app of the piece.
    pub source: String,
}
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The copy of the last press is not there yet.
    Later,
    Nothing,
    Join(Joined),
}
#[derive(Default)]
pub struct Joining {
    /// The newest last; only what was there before the press and what came after.
    seen: VecDeque<Seen>,
    first: Option<Press>,
    pair: Option<Pair>,
    /// The pair before, for a press that still belongs to it.
    dealt: Option<Pair>,
}
impl Joining {
    /// Notes a change of the clipboard, first without a text and again with it
    /// once it is certain that history may keep it.
    pub fn saw(&mut self, count: isize, at: f64, copied: Option<Copied>) {
        match self.seen.back_mut().filter(|seen| seen.count == count) {
            Some(seen) => {
                if copied.is_some() {
                    seen.copied = copied;
                }
            }
            None => {
                self.seen.push_back(Seen { count, at, copied });
                if self.seen.len() > 2 {
                    self.seen.pop_front();
                }
            }
        }
    }
    /// ⌘C in another app, with the clipboard at `count`. True when it was not
    /// the first of a series. A third quick press belongs to the same series.
    pub fn pressed(&mut self, at: f64, app: i32, count: isize) -> bool {
        let quick = |last: f64| (0. ..=TWICE).contains(&(at - last));
        if let Some(pair) = self.pair.take().or_else(|| self.dealt.take()).filter(|pair| pair.first.app == app && quick(pair.last)) {
            self.pair = Some(Pair { last: at, count, ..pair });
            return true;
        }
        if let Some(first) = self.first.take().filter(|first| first.app == app && quick(first.at)) {
            self.pair = first.before.is_some().then_some(Pair { first, last: at, count });
            return self.pair.is_some();
        }
        let before = self.seen.iter().rev().find(|seen| seen.at <= at).and_then(|seen| Some(seen.copied.as_ref()?.text.clone()));
        self.first = Some(Press { at, app, before });
        false
    }
    pub fn waiting(&self) -> bool {
        self.pair.is_some()
    }
    /// What the presses made, now that the clipboard stands at `count`. Only
    /// the last try takes a copy that may be the one of an earlier press: a
    /// slow app would still write over the result.
    pub fn outcome(&self, count: isize, max: usize, last_try: bool) -> Outcome {
        let Some(pair) = &self.pair else { return Outcome::Nothing };
        let Some(before) = &pair.first.before else { return Outcome::Nothing };
        let Some(seen) = self.seen.back().filter(|seen| seen.count == count && (last_try || count != pair.count)) else { return Outcome::Later };
        let Some(copied) = seen.copied.as_ref().filter(|copied| seen.at > pair.first.at && copied.app == pair.first.app && copied.text != *before) else {
            return Outcome::Nothing;
        };
        let text = format!("{before}{}{}", if before.ends_with('\n') { "" } else { "\n" }, copied.text);
        if text.len() > max {
            return Outcome::Nothing;
        }
        Outcome::Join(Joined { before: before.clone(), piece: copied.text.clone(), text, source: copied.source.clone() })
    }
    /// The pair is dealt with.
    pub fn done(&mut self) {
        self.dealt = self.pair.take();
    }
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn copy(text: &str) -> Option<Copied> {
        Some(Copied { text: text.into(), app: 7, source: "own.app".into() })
    }
    fn copied(joining: &mut Joining, count: isize, at: f64, text: &str) {
        joining.saw(count, at, None);
        joining.saw(count, at, copy(text));
    }
    fn joined(joining: &Joining, count: isize) -> String {
        match joining.outcome(count, 100, false) {
            Outcome::Join(joined) => joined.text,
            other => format!("{other:?}"),
        }
    }
    #[test]
    fn two_presses_add_to_the_copy_before_them_and_a_third_piece_follows() {
        let mut joining = Joining::default();
        copied(&mut joining, 1, 1., "one");
        assert!(!joining.pressed(5., 7, 1));
        // The first of the two copies may be seen before the second press.
        copied(&mut joining, 2, 5.1, "two");
        assert!(joining.pressed(5.3, 7, 2) && joining.waiting());
        // A slow app still has to write its second copy.
        assert_eq!(joining.outcome(2, 100, false), Outcome::Later);
        assert!(matches!(joining.outcome(2, 100, true), Outcome::Join(_)));
        assert_eq!(joining.outcome(3, 100, true), Outcome::Later, "not looked at");
        copied(&mut joining, 3, 5.5, "two");
        assert_eq!(joined(&joining, 3), "one\ntwo");
        joining.done();
        joining.saw(4, 5.6, copy("one\ntwo"));
        // The next look finds the same change again.
        joining.saw(4, 5.9, None);
        assert!(!joining.pressed(9., 7, 4) && joining.pressed(9.2, 7, 5));
        copied(&mut joining, 6, 9.4, "three");
        assert_eq!(joined(&joining, 6), "one\ntwo\nthree");
        assert_eq!(joining.outcome(6, 12, false), Outcome::Nothing, "too long");
    }
    #[test]
    fn nothing_is_joined_without_two_different_texts() {
        let fresh = |text: Option<&str>| {
            let mut joining = Joining::default();
            joining.saw(1, 1., text.and_then(copy));
            joining
        };
        // Nothing, a private copy or a picture came before.
        let mut joining = fresh(None);
        assert!(!joining.pressed(5., 7, 1) && !joining.pressed(5.2, 7, 1) && !joining.waiting());
        // Too slow, or in two apps.
        for (second, app) in [(5.6, 7), (5.2, 8)] {
            let mut joining = fresh(Some("one"));
            assert!(!joining.pressed(5., 7, 1) && !joining.pressed(second, app, 1));
        }
        // Nothing was selected, so the clipboard did not change.
        let mut joining = fresh(Some("one"));
        assert!(!joining.pressed(5., 7, 1) && joining.pressed(5.2, 7, 1));
        assert_eq!(joining.outcome(1, 100, true), Outcome::Nothing);
        // The same text again, a private one, and one from another app.
        copied(&mut joining, 2, 5.3, "one");
        assert_eq!(joining.outcome(2, 100, false), Outcome::Nothing);
        joining.saw(3, 5.4, None);
        assert_eq!(joining.outcome(3, 100, false), Outcome::Nothing);
        joining.saw(4, 5.4, Some(Copied { app: 8, ..copy("two").unwrap() }));
        assert_eq!(joining.outcome(4, 100, false), Outcome::Nothing);
    }
    #[test]
    fn more_quick_presses_belong_to_the_same_series() {
        let mut joining = Joining::default();
        copied(&mut joining, 1, 1., "one\n");
        assert!(!joining.pressed(5., 7, 1) && joining.pressed(5.2, 7, 2));
        copied(&mut joining, 3, 5.3, "two");
        assert!(joining.pressed(5.4, 7, 3));
        assert_eq!(joining.outcome(3, 100, false), Outcome::Later);
        copied(&mut joining, 4, 5.5, "two");
        assert_eq!(joined(&joining, 4), "one\ntwo");
        joining.done();
        joining.saw(5, 5.6, copy("one\ntwo"));
        // This one overwrites the result, so it is made again.
        assert!(joining.pressed(5.8, 7, 5));
        copied(&mut joining, 6, 5.9, "two");
        assert_eq!(joined(&joining, 6), "one\ntwo");
        joining.done();
        assert!(!joining.pressed(6.5, 7, 7));
    }
}
