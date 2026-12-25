//! Compatible successful-choice persistence. No query or argument recording;
//! choices per query are in `query_ranking`, as keyed hashes.
use crate::{catalog::bounded_recency, private_storage, profile::SaveReceipt};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct State {
    schema: u32,
    entries: HashMap<String, f64>,
    /// The same without edits of snippets, for the suggestions. Absent in an
    /// older file, whose entries then all count as used.
    #[serde(default)]
    opened: Option<HashMap<String, f64>>,
}
pub struct RankingStore {
    file: PathBuf,
    entries: HashMap<String, f64>,
    opened: HashMap<String, f64>,
    pub revision: u64,
    /// Uses that are in memory already and not in the file yet, with their time.
    noted: Vec<(String, f64)>,
    pub queries: crate::query_ranking::QueryRanking,
}
impl RankingStore {
    fn load(file: &Path) -> Option<State> {
        let state: State = serde_json::from_slice(&read_bytes(file)?).ok()?;
        (state.schema == 1).then_some(state)
    }
    /// The next success would write over a file that cannot be read.
    pub fn damaged(root: &Path) -> bool {
        let file = root.join("search-ranking.json");
        std::fs::symlink_metadata(&file).is_ok() && Self::load(&file).is_none()
    }
    pub fn open(root: &Path, now: f64) -> Self {
        let file = root.join("search-ranking.json");
        let (entries, opened) = Self::load(&file).map(|state| {
            let opened = state.opened.unwrap_or_else(|| state.entries.clone());
            (bounded_recency(state.entries, now), bounded_recency(opened, now))
        }).unwrap_or_default();
        Self {
            file,
            entries,
            opened,
            revision: 0,
            noted: vec![],
            queries: crate::query_ranking::QueryRanking::open(root, now),
        }
    }
    pub fn entries(&self) -> &HashMap<String, f64> {
        &self.entries
    }
    pub fn opened(&self) -> &HashMap<String, f64> {
        &self.opened
    }
    fn valid(id: &str, now: f64) -> bool {
        !id.is_empty() && id.len() <= 512 && now.is_finite() && now >= 0.
    }
    fn with(&self, id: &str, now: f64) -> [HashMap<String, f64>; 2] {
        [&self.entries, &self.opened].map(|known| {
            let mut known = known.clone();
            known.insert(id.into(), now);
            bounded_recency(known, now)
        })
    }
    /// Ranks a use before `record_success` writes it, so that a view published
    /// in between has the order that it keeps.
    pub fn note_success(&mut self, id: &str, now: f64) {
        if Self::valid(id, now) {
            [self.entries, self.opened] = self.with(id, now);
            self.noted.push((id.into(), now));
            self.revision = self.revision.wrapping_add(1);
        }
    }
    /// Writes a use. One that was noted keeps the time of its note.
    pub fn record_success(&mut self, id: &str, now: f64) -> Result<SaveReceipt, String> {
        if !Self::valid(id, now) {
            return Err("Invalid successful choice".into());
        }
        if let Some(at) = self.noted.iter().position(|(noted, _)| noted == id) {
            self.noted.remove(at);
            return self.publish(self.entries.clone(), self.opened.clone());
        }
        let [entries, opened] = self.with(id, now);
        self.publish(entries, opened)
    }
    /// Snippets that were edited rank as recent, but were not used.
    pub fn record_many(&mut self, ids: &[String], now: f64) -> Result<SaveReceipt, String> {
        if !now.is_finite() || now < 0. {
            return Err("Invalid successful choice".into());
        }
        let valid = ids.iter().filter(|id| !id.is_empty() && id.len() <= 512);
        let mut entries = self.entries.clone();
        entries.extend(valid.map(|id| (id.clone(), now)));
        let opened = bounded_recency(self.opened.clone(), now);
        self.publish(bounded_recency(entries, now), opened)
    }
    pub fn reset(&mut self) -> Result<SaveReceipt, String> {
        self.queries.reset()?;
        self.publish(HashMap::new(), HashMap::new())
    }
    fn publish(&mut self, entries: HashMap<String, f64>, opened: HashMap<String, f64>) -> Result<SaveReceipt, String> {
        let state = State { schema: 1, entries, opened: Some(opened) };
        let bytes = serde_json::to_vec_pretty(&state).map_err(|e| e.to_string())?;
        let receipt =
            SaveReceipt::from_outcome(private_storage::write_outcome(&self.file, &bytes, true)?);
        if read_bytes(&self.file).as_deref() != Some(bytes.as_slice()) {
            return Err("Ranking changed after publication".into());
        }
        let opened = state.opened.unwrap_or_default();
        if self.entries != state.entries || self.opened != opened {
            self.entries = state.entries;
            self.opened = opened;
            self.revision = self.revision.wrapping_add(1);
        }
        Ok(receipt)
    }
}

/// Larger batches are imports, first loads or sync, not edits by hand.
pub const MAX_EDITED_SNIPPETS: usize = 16;

/// Snippets that are new or whose content changed between two configurations.
/// Returns nothing for bulk changes above [`MAX_EDITED_SNIPPETS`].
pub fn edited_snippets(
    before: &[rustcast_core::Command],
    after: &[rustcast_core::Command],
) -> Vec<String> {
    let before: HashMap<&str, &rustcast_core::Command> = before
        .iter()
        .filter(|c| c.kind == "snippet")
        .map(|c| (c.id.as_str(), c))
        .collect();
    let edited: Vec<String> = after
        .iter()
        .filter(|c| c.kind == "snippet")
        .filter(|c| {
            before.get(c.id.as_str()).is_none_or(|b| {
                b.title != c.title
                    || b.target != c.target
                    || b.keyword != c.keyword
                    || b.aliases != c.aliases
                    || b.snippet_output != c.snippet_output
                    || b.arguments != c.arguments
                    || b.input_prompt != c.input_prompt
            })
        })
        .map(|c| c.id.clone())
        .collect();
    if edited.len() > MAX_EDITED_SNIPPETS {
        return vec![];
    }
    edited
}

pub(crate) fn read_bytes(path: &Path) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 1_000_000 {
        return None;
    }
    let mut bytes = vec![];
    file.take(1_000_001).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= 1_000_000).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn edited_snippets_are_new_or_changed_and_bulk_changes_are_ignored() {
        let mut before = crate::session::fixture(4);
        for command in &mut before {
            command.kind = "snippet".into();
        }
        before[3].kind = "url".into();
        let mut after = before.clone();
        after[0].target = "changed text".into();
        after[1].enabled = Some(false);
        after[3].target = "https://changed.example".into();
        let mut new = before[2].clone();
        new.id = "snippet.new".into();
        after.push(new);
        assert_eq!(edited_snippets(&before, &after), ["fixture.0", "snippet.new"]);
        assert!(edited_snippets(&before, &before).is_empty());

        let mut bulk = crate::session::fixture(MAX_EDITED_SNIPPETS + 1);
        for command in &mut bulk {
            command.kind = "snippet".into();
        }
        assert!(edited_snippets(&[], &bulk).is_empty());
        assert_eq!(edited_snippets(&[], &bulk[..MAX_EDITED_SNIPPETS]).len(), MAX_EDITED_SNIPPETS);
    }

    #[test]
    fn original_prepared_ranking_snapshots_track_success_reset_and_replacement() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-prepared-ranking-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_761_420_900.;
        let mut ranking = RankingStore::open(&root.0, now);
        let mut commands = crate::session::fixture(2);
        commands[0].id = "a".into();
        commands[0].title = "Same".into();
        commands[0].target = "https://example.com".into();
        commands[1].id = "b".into();
        commands[1].title = "Same".into();
        commands[1].target = "https://example.com".into();

        let ids = |catalog: &crate::catalog::Catalog| {
            catalog
                .search("same", 0)
                .iter()
                .map(|&index| catalog.command(index).id.clone())
                .collect::<Vec<_>>()
        };
        let mut original = crate::catalog::Catalog::new(commands.clone());
        original.prepare_recency(ranking.entries());
        let initial = ranking.revision;
        ranking.record_success("b", now).unwrap();
        assert_ne!(ranking.revision, initial);
        let mut trained = crate::catalog::Catalog::new(commands.clone());
        trained.prepare_recency(ranking.entries());
        assert_eq!(ids(&original), ["a", "b"]);
        assert_eq!(ids(&trained)[0], "b");

        let before_reset = ranking.revision;
        ranking.reset().unwrap();
        assert_ne!(ranking.revision, before_reset);
        let mut after_reset = crate::catalog::Catalog::new(commands);
        after_reset.prepare_recency(ranking.entries());
        assert_eq!(ids(&after_reset)[0], "a");

        let before_batch = ranking.revision;
        ranking.record_many(&["a".into(), "b".into()], now).unwrap();
        assert_ne!(ranking.revision, before_batch);
        assert_eq!(ranking.entries().get("a"), Some(&now));
        assert_eq!(ranking.entries().get("b"), Some(&now));
        ranking.record_many(&[String::new(), "c".into()], now).unwrap();
        assert!(!ranking.entries().contains_key(""));
        assert_eq!(ranking.entries().get("c"), Some(&now));
        assert!(ranking.record_many(&["d".into()], f64::NAN).is_err());
        assert!(!ranking.opened().contains_key("c"), "an edit is not a use");
        ranking.record_success("c", now).unwrap();
        assert_eq!(ranking.opened().get("c"), Some(&now));
        ranking.reset().unwrap();

        let mut replacement_commands = crate::session::fixture(1);
        replacement_commands[0].id = "new".into();
        replacement_commands[0].title = "Same".into();
        replacement_commands[0].target = "https://example.com".into();
        let mut replacement = crate::catalog::Catalog::new(replacement_commands);
        replacement.prepare_recency(&HashMap::from([("b".into(), 100.)]));
        assert_eq!(ids(&replacement), ["new"]);
    }
    #[test]
    fn original_loaded_ranking_rejects_future_timestamp() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-future-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let mut entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        entries.insert("future".into(), now + 61.0);
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": entries})).unwrap();
        fs::write(root.0.join("search-ranking.json"), bytes).unwrap();

        let ranking = RankingStore::open(&root.0, now);
        assert!(!ranking.entries().contains_key("future"));
    }

    #[test]
    fn original_loaded_ranking_rejects_expired_timestamp() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-expired-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let path = root.0.join("search-ranking.json");

        let mut original_entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        original_entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        original_entries.insert("future".into(), now + 61.0);
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": original_entries}))
                .unwrap(),
        )
        .unwrap();
        let original = RankingStore::open(&root.0, now);
        assert!(original.entries().contains_key("id.0"));
        assert!(!original.entries().contains_key("expired"));

        let isolated_entries = HashMap::from([
            ("recent".to_string(), now - 1.0),
            ("expired".to_string(), now - 90.0 * 86400.0 - 1.0),
        ]);
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": isolated_entries}))
                .unwrap(),
        )
        .unwrap();
        let isolated = RankingStore::open(&root.0, now);
        assert!(isolated.entries().contains_key("recent"));
        assert!(!isolated.entries().contains_key("expired"));
    }

    #[test]
    fn original_loaded_ranking_is_capped_at_512_entries() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-limit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let mut entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        entries.insert("future".into(), now + 61.0);
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": entries})).unwrap();
        fs::write(root.0.join("search-ranking.json"), bytes).unwrap();

        let ranking = RankingStore::open(&root.0, now);
        assert_eq!(ranking.entries().len(), 512);
    }

    #[test]
    fn original_reset_ranking_is_empty_after_reopen() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-reset-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let mut entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        entries.insert("future".into(), now + 61.0);
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": entries})).unwrap();
        fs::write(root.0.join("search-ranking.json"), bytes).unwrap();

        let mut ranking = RankingStore::open(&root.0, now);
        assert_eq!(ranking.entries().len(), 512);
        ranking.record_success("chosen", now).unwrap();
        ranking.reset().unwrap();
        let reopened = RankingStore::open(&root.0, now);
        assert!(reopened.entries().is_empty());
    }

    #[test]
    fn original_successful_choice_timestamp_survives_reopen() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-reopen-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let mut entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        entries.insert("future".into(), now + 61.0);
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": entries})).unwrap();
        fs::write(root.0.join("search-ranking.json"), bytes).unwrap();

        let mut ranking = RankingStore::open(&root.0, now);
        assert_eq!(ranking.entries().len(), 512);
        ranking.record_success("chosen", now).unwrap();
        let reopened = RankingStore::open(&root.0, now);
        assert_eq!(reopened.entries().get("chosen"), Some(&now));
    }

    #[test]
    fn original_successful_choice_ranking_file_has_private_permissions() {
        use std::os::unix::fs::PermissionsExt;
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0.join("search-ranking.json"));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-private-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        private_storage::secure_directory(&root.0).unwrap();
        let now = 1_800_000_000.0;
        let mut entries = (0..600)
            .map(|i| (format!("id.{i}"), now - f64::from(i)))
            .collect::<HashMap<_, _>>();
        entries.insert("expired".into(), now - 90.0 * 86400.0 - 1.0);
        entries.insert("future".into(), now + 61.0);
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema": 1, "entries": entries})).unwrap();
        fs::write(root.0.join("search-ranking.json"), bytes).unwrap();

        let mut ranking = RankingStore::open(&root.0, now);
        assert_eq!(ranking.entries().len(), 512);
        ranking.record_success("chosen", now).unwrap();
        let mode = fs::metadata(root.0.join("search-ranking.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn failed_durable_write_preserves_revision_and_entries() {
        struct TemporaryRoot(PathBuf);
        impl Drop for TemporaryRoot {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = TemporaryRoot(std::env::temp_dir().join(format!(
            "ruycast-ranking-failed-write-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        let now = 1_800_000_000.;
        let mut ranking = RankingStore::open(&root.0, now);
        ranking.record_success("b", now).unwrap();
        ranking.reset().unwrap();
        fs::remove_dir_all(&root.0).unwrap();
        fs::write(&root.0, b"not a directory").unwrap();
        let revision = ranking.revision;
        let entries = ranking.entries().clone();
        assert!(ranking.record_success("b", now).is_err());
        assert_eq!(ranking.revision, revision);
        assert_eq!(ranking.entries(), &entries);
    }
    #[test]
    fn roundtrip_schema_retention_reset_and_no_query_fields() {
        let root = std::env::temp_dir().join(format!(
            "ruycast-ranking-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        private_storage::secure_directory(&root).unwrap();
        let mut ranking = RankingStore::open(&root, 10_000_000.);
        ranking.record_success("fixture.one", 10_000_000.).unwrap();
        assert!(RankingStore::open(&root, 10_000_001.)
            .entries()
            .contains_key("fixture.one"));
        assert!(RankingStore::open(&root, 20_000_000.).entries().is_empty());
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("search-ranking.json")).unwrap()).unwrap();
        assert_eq!(value.as_object().unwrap().keys().collect::<Vec<_>>(), ["entries", "opened", "schema"]);
        assert!(value.get("query").is_none());
        ranking.reset().unwrap();
        assert!(RankingStore::open(&root, 10_000_001.).entries().is_empty());
        fs::write(root.join("search-ranking.json"), b"broken").unwrap();
        assert!(RankingStore::open(&root, 0.).entries().is_empty());
        let fifo = root.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(read_bytes(&fifo).is_none());
        fs::remove_dir_all(&root).unwrap();
    }
}
