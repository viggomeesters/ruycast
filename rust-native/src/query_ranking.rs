//! Which item was chosen for which typed query, so that choice rises next time.
//!
//! Typed queries are user data. The file holds a keyed hash (HMAC-SHA-256) of
//! each normalized query and never the text; the random key is in a file of
//! its own. This keeps typed text out of the file, its copies and backups. It
//! does not stop someone who holds both files from testing guesses.
use crate::private_storage;
use rustcast_core::{normalized, Learned};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::JoinHandle,
};

pub const LIMIT: usize = 512;
pub const RETENTION_DAYS: u32 = 90;
/// Longer queries are not learned.
const MAX_QUERY: usize = 64;
const MAX_ITEMS: usize = 4;
/// A few repeats settle a choice; a cap keeps an old habit from holding on.
const MAX_WEIGHT: f64 = 4.;
const HALF_LIFE: f64 = 30. * 86400.;
const DATA: &str = "search-queries.json";
const KEY: &str = "search-queries.key";

#[derive(Clone, Serialize, Deserialize)]
struct Choice {
    id: String,
    weight: f64,
    at: f64,
}
impl Choice {
    fn weight_at(&self, now: f64) -> f64 {
        self.weight * 0.5f64.powf((now - self.at).max(0.) / HALF_LIFE)
    }
}
type Entries = HashMap<String, Vec<Choice>>;
#[derive(Serialize, Deserialize)]
struct File {
    schema: u32,
    entries: HashMap<String, Vec<Choice>>,
}
#[derive(Default)]
struct State {
    /// Created by the first choice.
    key: Option<[u8; 32]>,
    entries: HashMap<String, Vec<Choice>>,
}
struct Shared {
    data: PathBuf,
    key: PathBuf,
    state: Mutex<State>,
    /// Held while writing. Every writer stores the newest state, so an older
    /// one can never overwrite it.
    storage: Mutex<()>,
    queued: AtomicBool,
}
/// The live choices, read by every catalog.
#[derive(Clone)]
pub struct Reader(Arc<Shared>);
pub struct QueryRanking {
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}
fn hmac(key: &[u8; 32], text: &str) -> String {
    let pad = |byte: u8| {
        let mut block = [byte; 64];
        block.iter_mut().zip(key).for_each(|(b, k)| *b ^= k);
        block
    };
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(text).finalize();
    let hash = Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize();
    hash[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}
fn bounded(entries: HashMap<String, Vec<Choice>>, now: f64) -> HashMap<String, Vec<Choice>> {
    let oldest = now - f64::from(RETENTION_DAYS) * 86400.;
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter(|(hash, _)| hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .filter_map(|(hash, mut choices)| {
            choices.retain(|c| {
                !c.id.is_empty()
                    && c.id.len() <= 512
                    && c.weight.is_finite()
                    && c.weight > 0.
                    && c.at.is_finite()
                    && c.at > oldest
                    && c.at <= now + 60.
            });
            choices.truncate(MAX_ITEMS);
            let last = choices.iter().map(|c| c.at).max_by(f64::total_cmp)?;
            Some((last, hash, choices))
        })
        .collect();
    entries.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    entries.truncate(LIMIT);
    entries.into_iter().map(|(_, hash, choices)| (hash, choices)).collect()
}
impl Shared {
    fn write(&self) -> Result<(), String> {
        let _storage = lock(&self.storage);
        self.queued.store(false, Ordering::Release);
        let (key, bytes) = {
            let state = lock(&self.state);
            let file = File { schema: 1, entries: state.entries.clone() };
            (state.key, serde_json::to_vec(&file).map_err(|e| e.to_string())?)
        };
        let Some(key) = key else { return Ok(()) };
        if crate::ranking::read_bytes(&self.key).as_deref() != Some(&key) {
            private_storage::write_outcome(&self.key, &key, true)?;
        }
        private_storage::write_outcome(&self.data, &bytes, true).map(|_| ())
    }
}
impl Reader {
    /// The choices for this query and for every shorter start of it. What was
    /// chosen for the longest start weighs most; for the query itself the
    /// weight is the plain number of recent picks.
    pub fn learned(&self, query: &str, now: f64, index: impl Fn(&str) -> Option<usize>) -> Vec<Learned> {
        let state = lock(&self.0.state);
        let Some(key) = state.key.filter(|_| !state.entries.is_empty()) else { return vec![] };
        let query = normalized(query);
        let mut found: Vec<Learned> = vec![];
        let ends = query.char_indices().map(|(at, c)| at + c.len_utf8()).take(MAX_QUERY).collect::<Vec<_>>();
        for (length, end) in ends.into_iter().enumerate().rev() {
            for choice in state.entries.get(&hmac(&key, &query[..end])).into_iter().flatten() {
                let Some(index) = index(&choice.id) else { continue };
                if found.iter().all(|l| l.index != index) {
                    let exact = end == query.len();
                    let start = if exact { 0. } else { length as f64 * 2. * MAX_WEIGHT };
                    found.push(Learned { index, weight: start + choice.weight_at(now), exact });
                }
            }
        }
        found
    }
}
impl QueryRanking {
    fn load(data: &Path, key: &Path) -> Option<([u8; 32], Entries)> {
        let key: [u8; 32] = crate::ranking::read_bytes(key)?.try_into().ok()?;
        let file: File = serde_json::from_slice(&crate::ranking::read_bytes(data)?).ok()?;
        (file.schema == 1).then_some((key, file.entries))
    }
    /// The files to set aside together: hashes mean nothing without their key,
    /// and the next choice would write over both. A key alone is an early stop.
    pub fn damaged(root: &Path) -> Vec<&'static str> {
        let present: Vec<_> = [DATA, KEY].into_iter().filter(|name| std::fs::symlink_metadata(root.join(name)).is_ok()).collect();
        let whole = Self::load(&root.join(DATA), &root.join(KEY)).is_some();
        let key_alone = present == [KEY] && crate::ranking::read_bytes(&root.join(KEY)).is_some_and(|key| key.len() == 32);
        if whole || key_alone { vec![] } else { present }
    }
    pub fn open(root: &Path, now: f64) -> Self {
        let (data, key_file) = (root.join(DATA), root.join(KEY));
        let state = Self::load(&data, &key_file).map(|(key, entries)| State { key: Some(key), entries: bounded(entries, now) });
        let state = Mutex::new(state.unwrap_or_default());
        Self {
            shared: Arc::new(Shared {
                data,
                key: key_file,
                state,
                storage: Mutex::default(),
                queued: AtomicBool::new(false),
            }),
            writer: None,
        }
    }
    pub fn reader(&self) -> Reader {
        Reader(self.shared.clone())
    }
    /// Number of queries with a learned choice.
    pub fn entries(&self) -> usize {
        lock(&self.shared.state).entries.len()
    }
    /// Learns that `id` was chosen after typing `query`. It counts at once and
    /// is saved in the background, so opening the item never waits for a disk.
    pub fn record(&mut self, query: &str, id: &str, now: f64) {
        let query = normalized(query);
        if query.is_empty() || query.chars().count() > MAX_QUERY || id.is_empty() || id.len() > 512 {
            return;
        }
        {
            let mut state = lock(&self.shared.state);
            let key = match state.key {
                Some(key) => key,
                None => {
                    let mut key = [0u8; 32];
                    // SAFETY: the buffer is writable for its whole length.
                    if unsafe { libc::getentropy(key.as_mut_ptr().cast(), key.len()) } != 0 {
                        return;
                    }
                    *state.key.insert(key)
                }
            };
            let choices = state.entries.entry(hmac(&key, &query)).or_default();
            for choice in choices.iter_mut() {
                // Another choice halves the rest: two picks change the order.
                let share = if choice.id == id { 1. } else { 0.5 };
                (choice.weight, choice.at) = (choice.weight_at(now) * share, now);
            }
            match choices.iter_mut().find(|c| c.id == id) {
                Some(choice) => choice.weight = (choice.weight + 1.).min(MAX_WEIGHT),
                None => choices.push(Choice { id: id.into(), weight: 1., at: now }),
            }
            choices.retain(|c| c.weight > 0.05);
            choices.sort_by(|a, b| b.weight.total_cmp(&a.weight));
            state.entries = bounded(std::mem::take(&mut state.entries), now);
        }
        if !self.shared.queued.swap(true, Ordering::AcqRel) {
            let shared = self.shared.clone();
            let writer = std::thread::Builder::new()
                .name("ruycast-query-ranking".into())
                .spawn(move || {
                    // The choices stay in memory; the next one tries again.
                    let _ = shared.write();
                });
            match writer {
                Ok(writer) => self.writer = Some(writer),
                Err(_) => self.shared.queued.store(false, Ordering::Release),
            }
        }
    }
    pub fn reset(&mut self) -> Result<(), String> {
        *lock(&self.shared.state) = State::default();
        let _storage = lock(&self.shared.storage);
        for path in [&self.shared.data, &self.shared.key] {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
                _ => {}
            }
        }
        // Damaged files set aside earlier hold choices too.
        let root = self.shared.data.parent().unwrap_or(Path::new("."));
        for name in crate::storage_recovery::copies(root).iter().filter(|name| name.starts_with("search-")) {
            std::fs::remove_file(root.join(name)).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}
impl Drop for QueryRanking {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        if self.shared.queued.load(Ordering::Acquire) {
            let _ = self.shared.write();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: f64 = 1_800_000_000.;
    struct Root(PathBuf);
    impl Root {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ruycast-queries-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            private_storage::secure_directory(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    const IDS: [&str; 3] = ["a", "b", "c"];
    /// Learned IDs, best first, with whether the whole query was the match.
    fn learned(ranking: &QueryRanking, query: &str, now: f64) -> Vec<(&'static str, bool)> {
        let mut found = ranking.reader().learned(query, now, |id| IDS.iter().position(|known| *known == id));
        found.sort_by(|a, b| b.exact.cmp(&a.exact).then(b.weight.total_cmp(&a.weight)));
        found.iter().map(|l| (IDS[l.index], l.exact)).collect()
    }
    #[test]
    fn a_choice_counts_for_the_query_and_its_extensions_and_survives_a_restart() {
        let root = Root::new("extend");
        let mut ranking = QueryRanking::open(&root.0, NOW);
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 0, "opening writes nothing");
        ranking.record(" Pro ", "a", NOW);
        assert_eq!(learned(&ranking, "pro", NOW), [("a", true)]);
        assert_eq!(learned(&ranking, "project", NOW), [("a", false)]);
        assert!(learned(&ranking, "pr", NOW).is_empty());
        // The choice for the longer start wins from more frequent short ones.
        ranking.record("pro", "a", NOW);
        ranking.record("proj", "b", NOW);
        assert_eq!(learned(&ranking, "project", NOW), [("b", false), ("a", false)]);
        drop(ranking);
        let ranking = QueryRanking::open(&root.0, NOW);
        assert_eq!(learned(&ranking, "proj", NOW), [("b", true), ("a", false)]);
        assert_eq!(ranking.entries(), 2);
    }
    #[test]
    fn damaged_choices_and_their_key_leave_together_and_return_together() {
        let root = Root::new("damaged");
        let path = |name: &str| root.0.join(name);
        assert!(QueryRanking::damaged(&root.0).is_empty());
        QueryRanking::open(&root.0, NOW).record("pro", "a", NOW);
        assert!(QueryRanking::damaged(&root.0).is_empty());
        let (data, key) = (std::fs::read(path(DATA)).unwrap(), std::fs::read(path(KEY)).unwrap());
        std::fs::write(path(KEY), b"short").unwrap();
        assert_eq!(crate::storage_recovery::set_damaged_aside(&root.0).len(), 2);
        assert!(!path(DATA).exists() && !path(KEY).exists());
        let copies = crate::storage_recovery::copies(&root.0);
        assert!(copies.iter().any(|name| std::fs::read(path(name)).unwrap() == data), "the choices are kept whole");
        // The key alone is what an interrupted first save leaves behind.
        std::fs::write(path(KEY), &key).unwrap();
        assert!(QueryRanking::damaged(&root.0).is_empty());
        std::fs::write(path(DATA), &data).unwrap();
        assert_eq!(learned(&QueryRanking::open(&root.0, NOW), "pro", NOW), [("a", true)]);
    }
    #[test]
    fn a_new_habit_replaces_an_old_one_and_unused_choices_expire() {
        let root = Root::new("habit");
        let mut ranking = QueryRanking::open(&root.0, NOW);
        for _ in 0..20 {
            ranking.record("q", "a", NOW);
        }
        ranking.record("q", "b", NOW);
        assert_eq!(learned(&ranking, "q", NOW)[0].0, "a");
        ranking.record("q", "b", NOW);
        assert_eq!(learned(&ranking, "q", NOW)[0].0, "b");
        drop(ranking);
        assert_eq!(QueryRanking::open(&root.0, NOW + 91. * 86400.).entries(), 0);
    }
    #[test]
    fn files_hold_no_typed_text_stay_bounded_and_reset_removes_them() {
        let root = Root::new("private");
        let mut ranking = QueryRanking::open(&root.0, NOW);
        for index in 0..LIMIT + 20 {
            ranking.record(&format!("secret project {index}"), "a", NOW + index as f64 / 100.);
        }
        assert_eq!(ranking.entries(), LIMIT);
        ranking.record(&"x".repeat(MAX_QUERY + 1), "a", NOW + 9.);
        assert!(learned(&ranking, &"x".repeat(MAX_QUERY + 1), NOW + 9.).is_empty());
        drop(ranking);
        let data = std::fs::read_to_string(root.0.join(DATA)).unwrap();
        assert!(!data.contains("secret") && !data.contains("project"));
        // Without its key the file says nothing, and starts over.
        let key = std::fs::read(root.0.join(KEY)).unwrap();
        std::fs::write(root.0.join(KEY), b"damaged").unwrap();
        assert_eq!(QueryRanking::open(&root.0, NOW).entries(), 0);
        std::fs::write(root.0.join(KEY), key).unwrap();
        let mut ranking = QueryRanking::open(&root.0, NOW + 9.);
        assert_eq!(ranking.entries(), LIMIT);
        std::fs::write(root.0.join("search-queries.damaged-20260101-000000.key"), b"old").unwrap();
        ranking.reset().unwrap();
        assert_eq!(ranking.entries(), 0);
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 0);
    }
}
