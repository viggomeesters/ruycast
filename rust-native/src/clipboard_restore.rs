//! Set-aside clipboard histories: where they are, and the only safe way back.
//! Putting files back by hand while the app runs loses the images, because the
//! cleanup removes every image the current list does not use.
use super::*;
use crate::storage_recovery as recovery;

const ASSETS: &str = "clipboard-assets";
fn images_of(copy: &str) -> String {
    copy.trim_end_matches(".json").replacen("clipboard.", "clipboard-assets.", 1)
}
fn copied(origin: &Path, clip: &Clip) -> Option<Vec<u8>> {
    let name = asset_name(clip.data_file.as_deref()?).ok()?;
    read(&origin.join(name), 100_000_000).ok()?
}
impl Store {
    pub fn damaged_copies(&self) -> Vec<String> {
        recovery::copies(&self.root)
            .into_iter()
            .filter(|name| name.starts_with("clipboard"))
            .collect()
    }
    /// Shown until the user restores or dismisses: a notice alone is gone in
    /// seconds, and the history looks simply empty after that.
    pub(super) fn note_damaged(&mut self) {
        let dismissed = recovery::dismissed(&self.root);
        let open: Vec<_> = self
            .damaged_copies()
            .into_iter()
            .filter(|name| !dismissed.contains(name))
            .collect();
        self.recovery = (!open.is_empty()).then(|| {
            format!(
                "An unreadable clipboard history is kept as {}. Repair it and run ruycast clipboard restore, or run ruycast recovery dismiss.",
                open.join(", ")
            )
        });
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn refresh_recovery(&mut self) {
        self.note_damaged();
    }
    /// Merges every readable copy back. The copies stay; they are only no
    /// longer reported.
    pub fn restore(&mut self, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<Value> {
        let _lock = Lock::acquire(&self.root)?;
        let (_, base) = self.load()?;
        let (mut found, mut images, mut unreadable) = (vec![], std::collections::HashMap::new(), vec![]);
        let mut restored = vec![];
        let mut missing = 0;
        for copy in self.damaged_copies() {
            if copy.starts_with(ASSETS) {
                continue;
            }
            let clips = read(&self.root.join(&copy), 1_100_000_000)
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Vec<Clip>>(&bytes).ok());
            let Some(clips) = clips else {
                unreadable.push(copy);
                continue;
            };
            let origin = self.root.join(images_of(&copy));
            for clip in clips {
                if base.iter().chain(&found).any(|known: &Clip| known.id == clip.id) {
                    continue;
                }
                if clip.content_type.as_deref() == Some("image") {
                    if copied(&origin, &clip).is_none() {
                        missing += 1;
                        continue;
                    }
                    images.insert(clip.id.clone(), origin.clone());
                }
                found.push(clip);
            }
            restored.push(copy);
        }
        if restored.is_empty() {
            return Err(if unreadable.is_empty() {
                "There is no set-aside clipboard history.".into()
            } else {
                format!("Still unreadable: {}. Repair the file first; nothing was changed.", unreadable.join(", "))
            });
        }
        let mut merged = base.clone();
        merged.extend(found.iter().cloned());
        merged.sort_by_key(|clip| {
            std::cmp::Reverse(chrono::DateTime::parse_from_rfc3339(&clip.date).map_or(i64::MIN, |d| d.timestamp()))
        });
        let merged = rustcast_core::history(&merged, None, settings, &now())?;
        let added: Vec<_> = merged.iter().filter(|clip| found.iter().any(|f| f.id == clip.id)).collect();
        self.copy_images(&added, &images, settings)?;
        let count = added.len();
        let expired = found.len() - count;
        let receipt = self.update_locked(settings, live, |_| Ok(merged))?;
        if receipt.durable {
            recovery::dismiss(&self.root, &restored.iter().flat_map(|c| [c.clone(), images_of(c)]).collect::<Vec<_>>())?;
        }
        self.note_damaged();
        Ok(json!({"ok":true,"result":{"restored":count,"outsideLimits":expired,"missingImages":missing,"stillUnreadable":unreadable,"kept":restored},"durabilityWarning":receipt.warning}))
    }
    /// Images go first: a list must never point at an image that is not there.
    fn copy_images(
        &self,
        clips: &[&Clip],
        origins: &std::collections::HashMap<String, PathBuf>,
        settings: &ClipboardSettings,
    ) -> Result<()> {
        if !clips.iter().any(|clip| origins.contains_key(&clip.id)) {
            return Ok(());
        }
        let dir = self.assets()?;
        let present = dir.names()?;
        let limit = settings.max_total_asset_bytes.unwrap_or(100_000_000) as u64;
        let mut total = 0;
        // Images that only undo still needs do not count.
        let used = |name: &String| clips.iter().any(|clip| clip.data_file.as_deref().and_then(|f| asset_name(f).ok()) == Some(name));
        for name in present.iter().filter(|name| used(name)) {
            if let Ok(file) = dir.open(name) {
                total += file.metadata().map_err(|e| e.to_string())?.len();
            }
        }
        let wanted: Vec<_> = clips
            .iter()
            .filter_map(|clip| Some((clip, origins.get(&clip.id)?)))
            .filter(|(clip, _)| !clip.data_file.as_deref().and_then(|f| asset_name(f).ok()).is_some_and(|n| present.iter().any(|p| p == n)))
            .collect();
        for (clip, origin) in &wanted {
            let name = asset_name(clip.data_file.as_deref().unwrap_or_default())?;
            total += fs::metadata(origin.join(name)).map_err(|e| e.to_string())?.len();
        }
        if total > limit {
            return Err("The set-aside images do not fit in the clipboard image limit. Raise maxTotalAssetBytes and try again; nothing was changed.".into());
        }
        for (clip, origin) in wanted {
            let bytes = copied(origin, clip).ok_or("A set-aside image changed. Try again.")?;
            dir.write(asset_name(clip.data_file.as_deref().unwrap_or_default())?, &bytes)?;
        }
        Ok(())
    }
    /// Only on the user's explicit request; nothing else deletes a copy.
    pub fn delete_damaged_copies(&mut self) -> Result<Vec<String>> {
        let _lock = Lock::acquire(&self.root)?;
        let copies = self.damaged_copies();
        for name in &copies {
            let path = self.root.join(name);
            let kind = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if kind.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) }
                .map_err(|e| format!("{name} could not be deleted: {e}"))?;
        }
        self.note_damaged();
        Ok(copies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ruycast-restore-{name}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn settings() -> ClipboardSettings {
        rustcast_core::validate(&rustcast_core::default_config()).unwrap().clipboard
    }
    #[test]
    fn a_repaired_copy_comes_back_with_its_images_and_survives_cleanup() {
        let root = temp("merge");
        let image = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.png";
        fs::write(root.join("clipboard.json"), b"[ damaged").unwrap();
        fs::create_dir(root.join(ASSETS)).unwrap();
        fs::write(root.join(ASSETS).join(image), b"owned image").unwrap();
        let mut store = Store::open(&root, &settings()).unwrap();
        assert!(store.set_aside_now && store.items.is_empty());
        store.capture(Payload::Text("newer".into()), "fixture".into(), now(), &settings(), || true).unwrap();
        assert!(store.restore(&settings(), || true).unwrap_err().contains("Still unreadable"));
        let copy = store.damaged_copies().into_iter().find(|n| n.ends_with(".json")).unwrap();
        // The report outlives a restart.
        assert!(Store::open(&root, &settings()).unwrap().recovery.unwrap().contains(&copy));
        let repaired = json!([{"id":"old","text":"Image","date":now(),"source":"fixture","contentType":"image","dataFile":format!("clipboard-assets/{image}")},
            {"id":"gone","text":"Image","date":now(),"source":"fixture","contentType":"image","dataFile":"clipboard-assets/ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee.png"}]);
        fs::write(root.join(&copy), repaired.to_string()).unwrap();
        let done = store.restore(&settings(), || true).unwrap();
        assert_eq!((&done["result"]["restored"], &done["result"]["missingImages"]), (&json!(1), &json!(1)));
        assert_eq!(store.items.len(), 2);
        store.prune().unwrap();
        assert_eq!(fs::read(root.join(ASSETS).join(image)).unwrap(), b"owned image");
        assert!(root.join(&copy).exists() && store.recovery.is_none());
        assert!(Store::open(&root, &settings()).unwrap().recovery.is_none());
        // Clearing keeps the copies; only the explicit request deletes them.
        store.delete(None, &settings(), || true).unwrap();
        assert_eq!(store.damaged_copies().len(), 2);
        store.delete_damaged_copies().unwrap();
        assert!(store.damaged_copies().is_empty() && root.join("clipboard.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unwritable_history_starts_with_its_items_and_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        for (name, history) in [("full", json!([
                {"id":"expired","text":"x","date":"2001-01-01T00:00:00Z","source":"fixture"},
                {"id":"kept","text":"y","date":now(),"source":"fixture"}]).to_string()), ("damaged", "[ damaged".into())] {
            let root = temp(name);
            fs::write(root.join("clipboard.json"), &history).unwrap();
            fs::write(root.join("clipboard.lock"), b"").unwrap();
            let mode = |mode| fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
            mode(0o500);
            let opened = Store::open(&root, &settings());
            mode(0o700);
            let store = opened.unwrap();
            assert!(store.cleanup_error.is_some(), "{name}");
            assert_eq!(store.items.len(), if name == "full" { 2 } else { 0 });
            assert_eq!(fs::read_to_string(root.join("clipboard.json")).unwrap(), history);
            fs::remove_dir_all(root).unwrap();
        }
    }
}
