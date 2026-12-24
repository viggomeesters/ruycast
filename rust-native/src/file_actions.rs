//! What can be done with a file or folder besides opening it.
use crate::action_menu::{Group, Item};
use rustcast_core::Command;
use std::path::{Path, PathBuf};

/// The absolute path behind a file or folder row.
pub fn path(command: &Command, home: &Path) -> Option<PathBuf> {
    if command.kind != "path" {
        return None;
    }
    let path = match command.target.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(&command.target),
    };
    (path.is_absolute() && !command.target.contains('\0')).then_some(path)
}
/// Only a found file goes to the Trash from here. For a saved command the
/// same key removes the command, never the folder behind it.
fn found(command: &Command) -> bool {
    command.id.starts_with("system.file.")
}
pub fn items(command: &Command) -> Vec<Item> {
    if command.kind != "path" || command.enabled == Some(false) {
        return vec![];
    }
    let mut items = vec![
        ("file.reveal", "Show in Finder", "cmd+return", Group::Open),
        ("file.quick-look", "Quick Look", "cmd+y", Group::Open),
        ("file.copy", "Copy File", "cmd+alt+c", Group::Copy),
    ];
    if found(command) {
        items.push(("file.trash", "Move to Trash", "ctrl+x", Group::Destructive));
    }
    items.into_iter().map(|(id, title, shortcut, group)| Item::new(id, title, Some(shortcut), group)).collect()
}
pub fn url(path: &Path) -> Result<String, String> {
    use objc2_foundation::{NSString, NSURL};
    let path = path.to_str().ok_or("This file name cannot be used here.")?;
    NSURL::fileURLWithPath(&NSString::from_str(path)).absoluteString().map(|url| url.to_string()).ok_or_else(|| "This file name cannot be used here.".into())
}
/// The first file of a clipboard item.
pub fn from_url(url: &str) -> Option<PathBuf> {
    use objc2_foundation::{NSString, NSURL};
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    url.isFileURL().then(|| url.path().map(|path| PathBuf::from(path.to_string()))).flatten()
}
/// Moves the file to the Trash and tells where it went. Not on the main
/// thread: this can copy between volumes.
pub fn trash(path: &Path) -> Result<PathBuf, String> {
    use objc2::rc::Retained;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let name = path.to_str().ok_or("This file name cannot be used here.")?;
    let mut moved: Option<Retained<NSURL>> = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&NSURL::fileURLWithPath(&NSString::from_str(name)), Some(&mut moved))
        .map_err(|error| format!("Could not move it to the Trash. {}", error.localizedDescription()))?;
    moved.and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string())).ok_or_else(|| "It is in the Trash, but cannot be put back from here.".into())
}
pub fn put_back(original: &Path, trashed: &Path) -> Result<(), String> {
    crate::storage_recovery::rename_new(trashed, original).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => "There is a new file with that name. Open the Trash to put the old one back.".into(),
        _ => "macOS did not allow this. Open the Trash and choose Put Back.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(id: &str, kind: &str, target: &str) -> Command {
        serde_json::from_value(serde_json::json!({"id":id,"title":id,"kind":kind,"target":target,"aliases":[]})).unwrap()
    }
    #[test]
    fn only_found_files_can_go_to_the_trash() {
        let ids = |command: &Command| items(command).iter().map(|item| item.id).collect::<Vec<_>>();
        assert_eq!(ids(&command("system.file.1", "path", "/own/a")), ["file.reveal", "file.quick-look", "file.copy", "file.trash"]);
        assert_eq!(ids(&command("path.documents", "path", "~/Documents")), ["file.reveal", "file.quick-look", "file.copy"]);
        assert!(ids(&command("a", "url", "https://example.org")).is_empty());
    }
    #[test]
    fn a_path_is_absolute_and_home_is_filled_in() {
        let home = Path::new("/own/home");
        assert_eq!(path(&command("a", "path", "~/Notes"), home), Some("/own/home/Notes".into()));
        assert_eq!(path(&command("a", "path", "/x y"), home), Some("/x y".into()));
        assert_eq!(path(&command("a", "path", "relative"), home), None);
        assert_eq!(path(&command("a", "url", "/x"), home), None);
        assert_eq!(from_url(&url(Path::new("/x y/50%.txt")).unwrap()), Some("/x y/50%.txt".into()));
        assert_eq!(from_url("https://example.org/a"), None);
    }
    #[test]
    fn putting_back_never_replaces_a_newer_file() {
        let base = std::env::temp_dir().join(format!("ruycast-put-back-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let (original, trashed) = (base.join("a"), base.join("in-trash"));
        std::fs::write(&trashed, b"old").unwrap();
        put_back(&original, &trashed).unwrap();
        assert_eq!(std::fs::read(&original).unwrap(), b"old");
        std::fs::write(&trashed, b"older").unwrap();
        assert!(put_back(&original, &trashed).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"old");
        std::fs::remove_dir_all(base).unwrap();
    }
}
