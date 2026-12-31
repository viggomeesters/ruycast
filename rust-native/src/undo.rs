//! What the user just removed, for as long as it can be brought back. Lives in
//! memory only; images of removed clipboard items stay on disk until then.
use rustcast_core::Clip;
use serde_json::Value;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub const WINDOW: Duration = Duration::from_secs(60);
const DEPTH: usize = 20;
const BYTES: usize = 32_000_000;
/// Image files kept on disk for undo. They do not count against the history.
const IMAGE_BYTES: u64 = 250_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct RemovedClip {
    pub clip: Clip,
    /// The item that followed it, to find its place again.
    pub next: Option<String>,
    /// The item before it, for when nothing after it is left.
    pub previous: Option<String>,
    /// The size of its image file.
    pub image_bytes: u64,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Removed {
    Clips(Vec<RemovedClip>),
    /// Two copies that became one item. `text` is that item, `piece` the copy
    /// that was on the clipboard before it.
    Joined { removed: Vec<RemovedClip>, id: String, text: String, piece: String },
    /// The command as it stood in the configuration file.
    Command { file: PathBuf, index: usize, value: Value },
    File { original: PathBuf, trashed: PathBuf },
    Text(crate::utilities::RemovedText),
}
impl Removed {
    fn bytes(&self) -> usize {
        match self {
            Self::Clips(clips) => clip_bytes(clips),
            Self::Joined { removed, text, piece, .. } => clip_bytes(removed) + text.len() + piece.len(),
            Self::Command { value, .. } => value.to_string().len(),
            Self::File { .. } => 256,
            Self::Text(removed) => removed.bytes(),
        }
    }
}
fn clip_bytes(clips: &[RemovedClip]) -> usize {
    clips.iter().map(|removed| removed.clip.text.len() + removed.clip.recognized_text.as_ref().map_or(0, String::len) + 256).sum()
}
struct Entry {
    id: u64,
    label: String,
    removed: Removed,
    at: Instant,
    /// Being brought back right now.
    claimed: bool,
}
impl Entry {
    fn image_bytes(&self) -> u64 {
        match &self.removed {
            Removed::Clips(clips) => clips.iter().map(|removed| removed.image_bytes).sum(),
            _ => 0,
        }
    }
    fn open(&self, now: Instant) -> bool {
        !self.claimed && now.duration_since(self.at) < WINDOW
    }
}
#[derive(Default)]
struct Entries {
    last_id: u64,
    list: Vec<Entry>,
}
#[derive(Clone, Default)]
pub struct Stack(Arc<Mutex<Entries>>);
/// One removal that is being brought back. It stays available when this ends
/// without `done`: refused, cancelled or never run.
pub struct Claim {
    stack: Stack,
    id: u64,
    pub removed: Removed,
}
impl Claim {
    pub fn done(self) {
        self.stack.entries().list.retain(|entry| entry.id != self.id);
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(entry) = self.stack.entries().list.iter_mut().find(|entry| entry.id == self.id) {
            entry.claimed = false;
        }
    }
}
impl Stack {
    fn entries(&self) -> MutexGuard<'_, Entries> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Remembers one removal, however many things it covered, and names it.
    /// Nothing when it is too large to keep; then it cannot be brought back.
    pub fn offer(&self, label: String, removed: Removed) -> Option<u64> {
        self.offer_at(label, removed, Instant::now())
    }
    fn offer_at(&self, label: String, removed: Removed, at: Instant) -> Option<u64> {
        let mut entries = self.entries();
        let id = entries.last_id + 1;
        let entry = Entry { id, label, removed, at, claimed: false };
        if entry.removed.bytes() > BYTES || entry.image_bytes() > IMAGE_BYTES {
            return None;
        }
        entries.last_id = id;
        entries.list.push(entry);
        let full = |list: &[Entry]| {
            list.len() > DEPTH
                || list.iter().map(|entry| entry.removed.bytes()).sum::<usize>() > BYTES
                || list.iter().map(Entry::image_bytes).sum::<u64>() > IMAGE_BYTES
        };
        while full(&entries.list) {
            entries.list.remove(0);
        }
        Some(id)
    }
    /// What ⌘Z would bring back now, with its number.
    pub fn latest(&self) -> Option<(u64, String)> {
        self.latest_at(Instant::now())
    }
    fn latest_at(&self, now: Instant) -> Option<(u64, String)> {
        self.entries().list.iter().rev().find(|entry| entry.open(now)).map(|entry| (entry.id, entry.label.clone()))
    }
    /// Starts to bring back this removal, or the latest one.
    pub fn claim(&self, id: Option<u64>) -> Option<Claim> {
        self.claim_at(id, Instant::now())
    }
    fn claim_at(&self, id: Option<u64>, now: Instant) -> Option<Claim> {
        let mut entries = self.entries();
        let entry = entries.list.iter_mut().rev().find(|entry| entry.open(now) && id.is_none_or(|id| entry.id == id))?;
        entry.claimed = true;
        Some(Claim { stack: self.clone(), id: entry.id, removed: entry.removed.clone() })
    }
    /// Forgets what is too old. True when that released something.
    pub fn expire(&self) -> bool {
        self.expire_at(Instant::now())
    }
    fn expire_at(&self, now: Instant) -> bool {
        let mut entries = self.entries();
        let before = entries.list.len();
        entries.list.retain(|entry| entry.claimed || entry.open(now));
        entries.list.len() != before
    }
    /// Forgets everything, as when Ruycast quits.
    pub fn clear(&self) {
        self.entries().list.clear();
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.entries().list.iter().filter(|entry| !entry.claimed).map(|entry| entry.at + WINDOW).min()
    }
    /// Image files that a removed item still needs.
    pub fn assets(&self) -> HashSet<String> {
        self.entries()
            .list
            .iter()
            .filter_map(|entry| match &entry.removed {
                Removed::Clips(clips) => Some(clips),
                _ => None,
            })
            .flatten()
            .filter_map(|removed| removed.clip.data_file.clone())
            .collect()
    }
}
/// The removed items and what is left, with every place remembered.
/// `size` tells how large the image file of an item is.
pub fn split(items: &[Clip], size: impl Fn(&Clip) -> u64, remove: impl Fn(&Clip) -> bool) -> (Vec<RemovedClip>, Vec<Clip>) {
    let (mut removed, mut left) = (vec![], vec![]);
    for (index, clip) in items.iter().enumerate() {
        if remove(clip) {
            removed.push(RemovedClip { clip: clip.clone(), next: items.get(index + 1).map(|next| next.id.clone()), previous: index.checked_sub(1).map(|at| items[at].id.clone()), image_bytes: size(clip) });
        } else {
            left.push(clip.clone());
        }
    }
    (removed, left)
}
/// Puts removed items back in their place. One that was copied again since is
/// already there and is not doubled.
pub fn merge(items: &[Clip], removed: &[RemovedClip]) -> Vec<Clip> {
    let mut items = items.to_vec();
    for RemovedClip { clip, next, previous, .. } in removed.iter().rev() {
        let again = |other: &Clip| {
            other.id == clip.id
                || (other.content_type.as_deref() != Some("image") && other.text == clip.text && other.content_type == clip.content_type && other.file_urls == clip.file_urls)
        };
        if let Some(present) = items.iter_mut().find(|other| again(other)) {
            present.pinned |= clip.pinned;
            continue;
        }
        // Before the nearest following item that is still there.
        let mut following = next.as_ref();
        let at = std::iter::from_fn(|| {
            let id = following?;
            following = removed.iter().find(|other| &other.clip.id == id).and_then(|other| other.next.as_ref());
            Some(items.iter().position(|other| &other.id == id))
        })
        .flatten()
        .next();
        let after = || Some(1 + items.iter().position(|other| Some(&other.id) == previous.as_ref())?);
        // Items are stored newest first.
        let at = at.or_else(after).unwrap_or_else(|| items.iter().position(|other| other.date < clip.date).unwrap_or(items.len()));
        items.insert(at, clip.clone());
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip(id: &str) -> Clip {
        Clip { id: id.into(), text: format!("text {id}"), date: "2026-10-24T10:00:00Z".into(), source: "app".into(), ..Clip::default() }
    }
    fn ids(items: &[Clip]) -> String {
        items.iter().map(|clip| clip.id.as_str()).collect()
    }
    #[test]
    fn several_items_come_back_together_in_their_old_places() {
        let items: Vec<_> = ["a", "b", "c", "d", "e"].into_iter().map(clip).collect();
        let (removed, left) = split(&items, |_| 0, |clip| ["b", "c", "e"].contains(&clip.id.as_str()));
        assert_eq!(ids(&left), "ad");
        assert_eq!(merge(&left, &removed), items);
        // Something new was copied, and one of the removed texts again.
        let mut again = clip("x");
        again.text = "text c".into();
        let mut later = vec![clip("n"), again];
        later.extend(left);
        assert_eq!(ids(&merge(&later, &removed)), "nxabde");
    }
    #[test]
    fn removals_are_forgotten_after_a_minute_and_the_latest_comes_first() {
        let stack = Stack::default();
        let start = Instant::now();
        let mut image = clip("a");
        image.data_file = Some("clipboard-assets/a.png".into());
        let first = stack.offer_at("first".into(), one(image, 0), start).unwrap();
        let file = Removed::File { original: "/a".into(), trashed: "/b".into() };
        let second = stack.offer_at("second".into(), file, start + Duration::from_secs(30)).unwrap();
        assert_eq!(stack.assets().len(), 1);
        assert_eq!(stack.latest_at(start + Duration::from_secs(59)), Some((second, "second".into())));
        // A notice brings back its own removal, not the latest.
        drop(stack.claim_at(Some(first), start).unwrap());
        assert!(stack.expire_at(start + WINDOW));
        assert!(stack.assets().is_empty());
        assert!(stack.claim_at(Some(first), start + WINDOW).is_none());
        assert_eq!(stack.latest_at(start + 2 * WINDOW), None);
    }
    #[test]
    fn a_removal_stays_until_it_is_really_back() {
        let stack = Stack::default();
        let start = Instant::now();
        let mut image = clip("a");
        image.data_file = Some("clipboard-assets/a.png".into());
        stack.offer_at("first".into(), one(image, 0), start).unwrap();
        let claim = stack.claim_at(None, start).unwrap();
        assert!(stack.latest_at(start).is_none() && stack.claim_at(None, start).is_none(), "one at a time");
        // Its image is kept while it is on its way, however long that takes.
        assert!(!stack.expire_at(start + 2 * WINDOW));
        assert_eq!(stack.assets().len(), 1);
        drop(claim);
        assert!(stack.latest_at(start).is_some());
        stack.claim_at(None, start).unwrap().done();
        assert!(stack.latest_at(start).is_none() && stack.assets().is_empty());
        stack.offer("again".into(), one(clip("b"), 0)).unwrap();
        stack.clear();
        assert!(stack.latest().is_none());
    }
    fn one(clip: Clip, image_bytes: u64) -> Removed {
        Removed::Clips(vec![RemovedClip { clip, next: None, previous: None, image_bytes }])
    }
    #[test]
    fn memory_and_disk_are_bounded() {
        let stack = Stack::default();
        let big = |size: usize| one(Clip { text: "x".repeat(size), ..clip("a") }, 0);
        assert!(stack.offer("too much".into(), big(BYTES + 1)).is_none());
        for _ in 0..3 {
            assert!(stack.offer("half".into(), big(BYTES / 2)).is_some());
        }
        assert_eq!(stack.entries().list.len(), 1);
        for _ in 0..2 * DEPTH {
            stack.offer("small".into(), big(1));
        }
        assert!(stack.entries().list.len() <= DEPTH);
        assert!(stack.offer("images".into(), one(clip("a"), IMAGE_BYTES + 1)).is_none());
        stack.offer("images".into(), one(clip("a"), IMAGE_BYTES)).unwrap();
        stack.offer("images".into(), one(clip("a"), 1)).unwrap();
        assert_eq!(stack.entries().list.len(), 1);
    }
}
