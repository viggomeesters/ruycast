//! The guide for a first start: whether this is one, and how far it came. A
//! marker in the profile keeps an unfinished guide over a restart, which macOS
//! may ask for after a permission. Without it nothing opens by itself.
use crate::profile::ProfilePaths;
use rustcast_core::first_run::{unused, MARKER, START};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::path::PathBuf;

pub const STEPS: usize = 4;
/// Until this step is behind the user nothing is copied into the history.
pub const CLIPBOARD_STEP: usize = 2;

/// What the page of the guide shows besides the settings themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    pub step: usize,
    /// What in macOS has the hotkey of the launcher.
    pub taken_by: Option<String>,
    /// Clipboard history has not started yet.
    pub holds: bool,
}
fn new(paths: &ProfilePaths) -> bool {
    paths.config_file().is_ok_and(|file| unused(&paths.root, &file))
}
/// Writes the configuration of a new installation, which starts later. The
/// marker goes first: with a configuration the profile looks used.
pub fn initialize(paths: &ProfilePaths) -> Result<PathBuf, String> {
    if new(paths) {
        crate::private_storage::secure_directory(&paths.root)?;
        crate::private_storage::write(&paths.root.join(MARKER), START.as_bytes(), true)?;
    }
    paths.initialize()
}
/// How far somebody came in the guide of a first start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reached {
    step: usize,
    /// The clipboard step was passed, also when the user went back since.
    recording: bool,
}
impl Reached {
    fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let step = words.next()?.parse().ok().filter(|step| *step < STEPS)?;
        let recording = match words.next() {
            None => step > CLIPBOARD_STEP,
            Some("recording") => true,
            Some(_) => return None,
        };
        words.next().is_none().then_some(Self { step, recording })
    }
    fn text(self) -> String {
        format!("{}{}", self.step, if self.recording { " recording" } else { "" })
    }
}
/// The guide of this profile.
pub struct Progress {
    marker: PathBuf,
    /// None without a guide, and after it.
    reached: Cell<Option<Reached>>,
}
impl Progress {
    /// Looks before the first start creates its files.
    pub fn begin(paths: &ProfilePaths) -> Self {
        let marker = paths.root.join(MARKER);
        let stored = std::fs::read_to_string(&marker);
        let mut reached = stored.as_deref().ok().and_then(Reached::parse);
        if reached.is_none() {
            if !matches!(&stored, Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
                // Damaged: nobody can go on from it.
                let _ = std::fs::remove_file(&marker);
            }
            reached = new(paths).then_some(Reached { step: 0, recording: false });
        }
        Self { marker, reached: Cell::new(reached) }
    }
    /// The step to open at this start.
    pub fn step(&self) -> Option<usize> {
        self.reached.get().map(|reached| reached.step)
    }
    /// Remembers the step. Only the guide of a first start is remembered:
    /// one that was opened again does not come back by itself.
    pub fn reach(&self, step: usize) {
        let Some(old) = self.reached.get() else { return };
        let reached = Reached { step, recording: old.recording || step > CLIPBOARD_STEP };
        self.reached.set(Some(reached));
        let _ = crate::private_storage::write(&self.marker, reached.text().as_bytes(), true);
    }
    pub fn unfinished(&self) -> bool {
        self.reached.get().is_some()
    }
    /// What is copied now is not kept.
    pub fn holds(&self) -> bool {
        self.reached.get().is_some_and(|reached| !reached.recording)
    }
    pub fn finish(&self) {
        if self.reached.take().is_some() {
            let _ = std::fs::remove_file(&self.marker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ruycast-first-run-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn paths(&self) -> ProfilePaths {
            ProfilePaths::new(self.0.clone(), self.0.clone(), None)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn step(paths: &ProfilePaths) -> Option<usize> {
        Progress::begin(paths).step()
    }
    #[test]
    fn only_an_unused_profile_starts_the_guide() {
        let temp = Temp::new("unused");
        assert_eq!(step(&temp.paths()), Some(0));
        assert_eq!(step(&ProfilePaths::new(temp.0.join("not yet"), temp.0.clone(), None)), Some(0));
        // A configuration that is kept elsewhere came from another Mac.
        let elsewhere = temp.0.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("config.json"), "{}").unwrap();
        assert_eq!(step(&ProfilePaths::new(temp.0.clone(), temp.0.clone(), Some(elsewhere.display().to_string()))), None);
        // Each file of an earlier version alone is enough.
        for name in rustcast_core::first_run::TRACES {
            std::fs::write(temp.0.join(name), "damaged").unwrap();
            let progress = Progress::begin(&temp.paths());
            assert!(!progress.unfinished() && !progress.holds(), "{name}");
            std::fs::remove_file(temp.0.join(name)).unwrap();
        }
    }
    #[test]
    fn a_new_installation_has_a_configuration_before_its_first_start() {
        let temp = Temp::new("install");
        let paths = ProfilePaths::new(temp.0.join("profile"), temp.0.clone(), None);
        assert!(initialize(&paths).unwrap().is_file());
        let progress = Progress::begin(&paths);
        assert_eq!(progress.step(), Some(0));
        progress.finish();
        // Installing again over a profile that is in use.
        initialize(&paths).unwrap();
        assert_eq!(step(&paths), None);
    }
    #[test]
    fn an_unfinished_guide_goes_on_after_a_restart_and_a_finished_one_never_returns() {
        let temp = Temp::new("resume");
        Progress::begin(&temp.paths()).reach(0);
        std::fs::write(temp.0.join("config.json"), "{}").unwrap();
        let progress = Progress::begin(&temp.paths());
        progress.reach(CLIPBOARD_STEP);
        assert!(progress.holds() && Progress::begin(&temp.paths()).holds());
        progress.reach(CLIPBOARD_STEP + 1);
        progress.reach(1);
        // Back at an earlier step, history goes on as it was.
        let again = Progress::begin(&temp.paths());
        assert_eq!(again.step(), Some(1));
        assert!(again.unfinished() && !again.holds());
        again.finish();
        // Opened again by hand: nothing is remembered.
        again.reach(2);
        assert_eq!(step(&temp.paths()), None);
    }
    #[test]
    fn a_damaged_marker_is_removed_and_holds_nothing_back() {
        let temp = Temp::new("damaged");
        std::fs::write(temp.0.join("config.json"), "{}").unwrap();
        for text in [&b"99"[..], b"", b"one", b"1 later", b"1 recording twice", &[0xff, 0xfe]] {
            std::fs::write(temp.0.join(MARKER), text).unwrap();
            let progress = Progress::begin(&temp.paths());
            assert!(!progress.unfinished() && !progress.holds() && !temp.0.join(MARKER).exists(), "{text:?}");
        }
    }
}
