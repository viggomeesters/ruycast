//! Whether somebody used a profile before, for whoever writes its first
//! configuration: the app, the installer or `ruycast config init`.
use std::path::Path;

/// Holds the step of an unfinished welcome guide.
pub const MARKER: &str = "welcome-pending";
/// What the marker says before the first step.
pub const START: &str = "0";
/// Written by an earlier run, whatever happened to the configuration since.
pub const TRACES: [&str; 10] = ["config.json", "config-location.json", "config.last-good.json", "clipboard.json", "usage.json", "command-log.json", "analytics.json", "search-ranking.json", "utilities.json", "argument-values.json"];

fn absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}
/// Nobody used this profile, and the chosen configuration is not there yet.
/// What cannot be read counts as used.
pub fn unused(root: &Path, config: &Path) -> bool {
    absent(config) && TRACES.iter().all(|name| absent(&root.join(name)))
}
