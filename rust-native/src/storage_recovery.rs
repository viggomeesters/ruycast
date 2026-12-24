//! What the app does with user data it cannot read at start: keep the file as
//! the user left it, run on something safe and say so.
use rustcast_core::Config;
use serde_json::Value;
use std::{
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;

pub const LAST_GOOD: &str = "config.last-good.json";

/// The configuration on disk is unusable. It stays in place for the user to
/// fix; `disk` is what was found there, so only a different file is adopted.
#[derive(Clone)]
pub struct ConfigRecovery {
    pub disk: Option<(PathBuf, Vec<u8>)>,
    pub error: String,
    pub last_good: bool,
}
impl ConfigRecovery {
    pub fn message(&self) -> String {
        let running = if self.last_good {
            "Your last working settings are active and Auto Quit is paused"
        } else {
            "Default settings are active; clipboard history and Auto Quit are off"
        };
        format!(
            "config.json cannot be used. {running}; fix the file and it loads by itself. ({})",
            self.error
        )
    }
    pub fn refusal(&self) -> String {
        format!(
            "config.json cannot be used and is kept as it is. Fix it before changing settings. ({})",
            self.error
        )
    }
}

/// Defaults know neither the user's excluded apps nor their history limits:
/// they must not record anything and must not trim what is already stored.
pub fn safe_defaults() -> Result<(Value, Config)> {
    let mut value = rustcast_core::default_config();
    value["clipboard"]["enabled"] = false.into();
    let mut config: Config = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    config.clipboard.limit = usize::MAX;
    config.clipboard.max_text_bytes = usize::MAX;
    config.clipboard.retention_days = u32::MAX;
    Ok((value, config))
}

/// Files whose damage would stop the launch, disable their part for good or be
/// written over later. The command log and analytics keep a damaged file
/// themselves until the user resets them.
pub fn set_damaged_aside(root: &Path) -> Vec<String> {
    let checks: [(&str, bool); 3] = [
        ("usage.json", crate::activity::Activity::usage_damaged(root)),
        ("utilities.json", crate::utility_storage::profile_damaged(root)),
        ("search-ranking.json", crate::ranking::RankingStore::damaged(root)),
    ];
    let stamp = stamp();
    checks
        .into_iter()
        .filter(|(_, damaged)| *damaged)
        .map(|(name, _)| name)
        .chain(crate::query_ranking::QueryRanking::damaged(root))
        .map(|name| match set_aside(root, name, &stamp) {
            Ok(kept) => format!("{name} could not be read and starts empty. The old file is kept as {kept}."),
            Err(error) => format!("{name} could not be read and is left untouched. ({error})"),
        })
        .collect()
}
const DISMISSED: &str = "recovery-dismissed.json";
/// Every file set aside earlier and still there, oldest first.
pub fn copies(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| {
            ["clipboard", "clipboard-assets", "usage", "utilities", "search-ranking", "search-queries"]
                .iter()
                .any(|stem| name.strip_prefix(stem).is_some_and(|rest| rest.starts_with(".damaged-")))
        })
        .collect();
    names.sort();
    names
}
pub fn dismissed(root: &Path) -> Vec<String> {
    std::fs::read(root.join(DISMISSED))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
/// Stops reporting these copies. The files stay.
pub fn dismiss(root: &Path, names: &[String]) -> Result<()> {
    let existing = copies(root);
    let mut all = dismissed(root);
    all.extend(names.iter().cloned());
    all.retain(|name| existing.contains(name));
    all.sort();
    all.dedup();
    let bytes = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
    write_replaceable(&root.join(DISMISSED), &bytes).map_err(|e| e.to_string())
}
pub fn reported(root: &Path) -> Vec<String> {
    let dismissed = dismissed(root);
    copies(root).into_iter().filter(|name| !dismissed.contains(name)).collect()
}
pub fn stamp() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .format("%Y%m%d-%H%M%S")
        .to_string()
}
/// Renames `<stem>.<extension>` to a dated name beside it, content untouched.
/// An existing file is never replaced. Returns the new file name.
pub fn set_aside(root: &Path, name: &str, stamp: &str) -> Result<String> {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    let from = root.join(name);
    for attempt in 1..100 {
        let again = if attempt == 1 { String::new() } else { format!("-{attempt}") };
        let next = format!("{stem}.damaged-{stamp}{again}{extension}");
        match rename_new(&from, &root.join(&next)) {
            Ok(()) => {
                let _ = keep_private(&root.join(&next));
                return Ok(next);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("No free name for the damaged file.".into())
}
/// Replaces a private file whole, without waiting for the directory: losing
/// this write in a power cut only means the previous content.
pub fn write_replaceable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let staged = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&staged);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_data())
        .and_then(|()| std::fs::rename(&staged, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written
}
/// Renames without ever replacing something at the new name.
pub fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
fn keep_private(path: &Path) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)?;
    let mode = if file.metadata()?.is_dir() { 0o700 } else { 0o600 };
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_damaged_file_keeps_its_bytes_under_a_new_private_name_and_replaces_nothing() {
        let root = std::env::temp_dir().join(format!("ruycast-set-aside-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let write = |text: &str| {
            std::fs::write(root.join("clipboard.json"), text).unwrap();
            std::fs::set_permissions(root.join("clipboard.json"), PermissionsExt::from_mode(0o644)).unwrap();
        };
        write("first");
        let first = set_aside(&root, "clipboard.json", "20260101-000000").unwrap();
        write("second");
        let second = set_aside(&root, "clipboard.json", "20260101-000000").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(root.join(&first)).unwrap(), b"first");
        assert_eq!(std::fs::read(root.join(&second)).unwrap(), b"second");
        assert_eq!(std::fs::metadata(root.join(&first)).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!root.join("clipboard.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn safe_defaults_neither_capture_nor_trim_history() {
        let (_, config) = safe_defaults().unwrap();
        let old = |id: &str| rustcast_core::Clip {
            id: id.into(),
            text: "x".repeat(2_000_000),
            date: "2001-01-01T00:00:00Z".into(),
            source: String::new(),
            content_type: None,
            data_file: None,
            ..Default::default()
        };
        let items = [old("a"), old("b")];
        let kept = rustcast_core::history(&items, Some(old("new")), &config.clipboard, &crate::clipboard_history::now()).unwrap();
        assert_eq!(kept.len(), items.len());
    }
}
