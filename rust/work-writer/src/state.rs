//! A Work root: its Bubble Vault profile, the writer's private state folder,
//! one lock per root, receipts per invocation UUID and a journal that makes
//! every single-file write recoverable after a crash.
//!
//! Order of a write: journal, apply, receipt, remove journal. `recover`
//! finishes or forgets an interrupted write by comparing the file with the
//! digests the journal recorded.
use crate::{PENDING_WRITE, Result};
use bubble_vault_core::{Change, Profile};
use bubble_vault_fs::{CreateError, apply_create, apply_replace, inside};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const STATE: &str = ".work-command-state";
pub const PROFILE: &str = ".bubble-vault/profile.toml";
const JOURNAL: &str = "pending.json";
const JOURNAL_SCHEMA: &str = "ruycast.work-writer.journal.v1";
pub const OTHER_REQUEST: &str = "Deze actie hoort bij een andere vault, note of opdracht.";

/// Set once a journal exists: from then on a failure may have changed Work.
static WRITE_BEGUN: AtomicBool = AtomicBool::new(false);

/// Set when a command failed before it could touch Work.
static UNAPPLIED: AtomicBool = AtomicBool::new(false);

pub fn write_begun() -> bool {
    WRITE_BEGUN.load(Ordering::SeqCst)
}

/// Record that the running command failed before writing.
pub fn mark_unapplied() {
    UNAPPLIED.store(true, Ordering::SeqCst);
}

/// Whether a failure may have left a change in Work.
pub fn may_have_written() -> bool {
    write_begun() || !UNAPPLIED.load(Ordering::SeqCst)
}

pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub struct Root {
    pub path: PathBuf,
    pub profile: Profile,
    state: PathBuf,
    _lock: File,
}

/// One planned single-file write.
pub enum Planned {
    Create {
        rel: String,
        content: String,
    },
    Replace {
        rel: String,
        before: String,
        after: String,
    },
}

impl Root {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_mode(path, false)
    }

    /// `recovering` admits a root with an interrupted write.
    pub fn open_mode(path: &Path, recovering: bool) -> Result<Self> {
        if !path.is_absolute() {
            return Err("Een exacte Work-root is vereist".into());
        }
        let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err("Work-root mag geen symlink zijn".into());
        }
        let root = path.canonicalize().map_err(|e| e.to_string())?;
        let profile = load_profile(&root)?;
        let state = root.join(STATE);
        match fs::symlink_metadata(&state) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => return Err("Onveilige Work-writerstate".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::DirBuilder::new()
                .mode(0o700)
                .create(&state)
                .map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(state.join("lock"))
            .map_err(|e| e.to_string())?;
        // SAFETY: flock only reads the descriptor the File keeps open.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err("Een andere Work-schrijfactie is actief".into());
        }
        if !recovering && state.join(JOURNAL).exists() {
            return Err(format!("{PENDING_WRITE} '{}'", root.display()));
        }
        Ok(Self {
            path: root,
            profile,
            state,
            _lock: lock,
        })
    }

    pub fn abs(&self, rel: &str) -> Result<PathBuf> {
        inside(&self.path, rel).map_err(|e| e.to_string())
    }

    pub fn read(&self, rel: &str) -> Result<String> {
        fs::read_to_string(self.abs(rel)?).map_err(|e| format!("{rel}: {e}"))
    }

    pub fn receipt(&self, name: &str) -> Result<Option<Value>> {
        match fs::read(self.state.join(name)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| "Ongeldig Work-receipt".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save_receipt(&self, name: &str, body: &Value) -> Result<()> {
        publish(&self.state, name, body.to_string().as_bytes())
    }

    /// Journal, apply and confirm one write; the receipt lands before the
    /// journal goes. `Ok(false)` means a create found its folder taken
    /// (nothing written, journal removed): plan again with another name.
    pub fn commit(&self, planned: &Planned, receipt: &str, body: &Value) -> Result<bool> {
        let (kind, rel, before, after) = match planned {
            Planned::Create { rel, content } => ("create", rel, None, content),
            Planned::Replace { rel, before, after } => {
                ("edit", rel, Some(hash(before.as_bytes())), after)
            }
        };
        let journal = json!({"schema":JOURNAL_SCHEMA,"kind":kind,"path":rel,"before":before,
            "after":hash(after.as_bytes()),"receipt":{"name":receipt,"body":body}});
        publish(&self.state, JOURNAL, journal.to_string().as_bytes())?;
        WRITE_BEGUN.store(true, Ordering::SeqCst);
        let applied = match planned {
            Planned::Create { rel, content } => match apply_create(&self.path, rel, content) {
                Ok(()) => true,
                Err(CreateError::Taken) => false,
                Err(CreateError::Other(e)) => return Err(e.to_string()),
            },
            Planned::Replace { rel, before, after } => {
                let change = Change::Replace {
                    path: rel.clone(),
                    before: before.clone(),
                    after: after.clone(),
                };
                let target = self.abs(rel)?;
                if let Err(error) = apply_replace(&target, &change) {
                    // A refused replace writes nothing; forget the journal
                    // unless the file somehow carries the new text.
                    if fs::read(&target).map(|b| hash(&b)).ok() != Some(hash(after.as_bytes())) {
                        fs::remove_file(self.state.join(JOURNAL)).map_err(|e| e.to_string())?;
                        WRITE_BEGUN.store(false, Ordering::SeqCst);
                    }
                    return Err(error.to_string());
                }
                true
            }
        };
        if applied {
            self.save_receipt(receipt, body)?;
        } else {
            WRITE_BEGUN.store(false, Ordering::SeqCst);
        }
        fs::remove_file(self.state.join(JOURNAL)).map_err(|e| e.to_string())?;
        Ok(applied)
    }

    pub fn health(&self) -> Result<Value> {
        let mut captures = 0;
        let mut edits = 0;
        let mut intakes = 0;
        for entry in fs::read_dir(&self.state).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            let name = name.to_string_lossy();
            if name == JOURNAL || name.starts_with("pending") {
                return Err(
                    "Er staat een onvoltooide Work-schrijfactie. Herstel via viggo-work-writer recover ROOT"
                        .into(),
                );
            }
            let Some(stem) = name.strip_suffix(".json") else {
                continue;
            };
            if stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
                captures += 1;
            } else if stem.starts_with("edit-") {
                edits += 1;
            } else if stem.starts_with("intake-") {
                intakes += 1;
            }
        }
        Ok(
            json!({"ok":true,"work_root":self.path,"captures":captures,"task_edits":edits,
            "raw_intakes":intakes,"pending":false,"detail":format!(
            "Inboxcaptures: {captures}\nTaakwijzigingen: {edits}\nRaw-taken: {intakes}\nOnvoltooide schrijfacties: 0")}),
        )
    }

    pub fn recover(&self) -> Result<Value> {
        let journal_path = self.state.join(JOURNAL);
        let bytes = match fs::read(&journal_path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(
                    json!({"ok":true,"recovered":false,"confirmed":false,"rolled_back":false}),
                );
            }
            Err(e) => return Err(e.to_string()),
        };
        let journal: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Ongeldig Work-journal".to_string())?;
        if journal["schema"] != JOURNAL_SCHEMA {
            return Err("Deze onderbroken schrijfactie komt van de vorige Work-writer; herstel haar eerst met die versie".into());
        }
        let field = |key: &str| {
            journal[key]
                .as_str()
                .ok_or_else(|| format!("Work-journal mist {key}"))
        };
        let rel = field("path")?;
        let after = field("after")?;
        let receipt = journal["receipt"]["name"]
            .as_str()
            .filter(|n| !n.contains('/') && n.ends_with(".json"))
            .ok_or("Work-journal mist receipt")?;
        let target = self.abs(rel)?;
        let current = match fs::read(&target) {
            Ok(bytes) => Some(hash(&bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let confirmed = current.as_deref() == Some(after);
        if confirmed {
            self.save_receipt(receipt, &journal["receipt"]["body"])?;
        } else if current.as_deref() != journal["before"].as_str() {
            return Err(format!(
                "{rel} past niet bij de onderbroken schrijfactie; controleer de note handmatig"
            ));
        } else if current.is_none()
            && let Some(package) = target.parent()
            && package != self.path
        {
            // An empty package folder is all an interrupted create leaves.
            let _ = fs::remove_dir(package);
        }
        fs::remove_file(&journal_path).map_err(|e| e.to_string())?;
        Ok(json!({"ok":true,"recovered":true,"confirmed":confirmed,"rolled_back":!confirmed}))
    }
}

pub fn load_profile(root: &Path) -> Result<Profile> {
    let path = root.join(PROFILE);
    let text = fs::read_to_string(&path)
        .map_err(|_| "Deze map is geen Bubble Vault-vault (profiel ontbreekt)".to_string())?;
    Profile::from_toml(&text).map_err(|e| format!("{PROFILE}: {e}"))
}

/// Write a state file atomically (temporary name, fsync, rename).
fn publish(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, dir.join(name)))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;

    #[test]
    fn interrupted_edit_is_confirmed_or_rolled_back() {
        let vault = Vault::new();
        vault.file("inbox/a/a.md", "before\n");
        let root = Root::open(&vault.path).unwrap();
        // A journal for a write that reached the file: confirm.
        let body = json!({"path":"inbox/a/a.md"});
        let journal = json!({"schema":JOURNAL_SCHEMA,"kind":"edit","path":"inbox/a/a.md",
            "before":hash(b"before\n"),"after":hash(b"after\n"),"receipt":{"name":"edit-x.json","body":body}});
        publish(&root.state, JOURNAL, journal.to_string().as_bytes()).unwrap();
        drop(root);
        assert_eq!(
            Root::open(&vault.path).err(),
            Some(format!("{PENDING_WRITE} '{}'", vault.path.display()))
        );
        fs::write(vault.path.join("inbox/a/a.md"), "after\n").unwrap();
        let root = Root::open_mode(&vault.path, true).unwrap();
        let result = root.recover().unwrap();
        assert_eq!(result["confirmed"], true);
        assert_eq!(root.receipt("edit-x.json").unwrap(), Some(body));
        // No journal: nothing to recover.
        assert_eq!(root.recover().unwrap()["recovered"], false);
        // A journal whose write never happened: roll back.
        let unapplied = json!({"schema":JOURNAL_SCHEMA,"kind":"edit","path":"inbox/a/a.md",
            "before":hash(b"after\n"),"after":hash(b"later\n"),"receipt":{"name":"edit-y.json","body":{}}});
        publish(&root.state, JOURNAL, unapplied.to_string().as_bytes()).unwrap();
        assert_eq!(root.recover().unwrap()["rolled_back"], true);
        assert_eq!(root.receipt("edit-y.json").unwrap(), None);
    }

    #[test]
    fn foreign_journal_and_drift_refuse_recovery() {
        let vault = Vault::new();
        vault.file("inbox/a/a.md", "drifted\n");
        let root = Root::open(&vault.path).unwrap();
        publish(&root.state, JOURNAL, br#"{"schema":"other.work-edit.v1"}"#).unwrap();
        assert!(root.recover().unwrap_err().contains("vorige Work-writer"));
        let journal = json!({"schema":JOURNAL_SCHEMA,"kind":"edit","path":"inbox/a/a.md",
            "before":hash(b"x"),"after":hash(b"y"),"receipt":{"name":"edit-x.json","body":{}}});
        publish(&root.state, JOURNAL, journal.to_string().as_bytes()).unwrap();
        assert!(root.recover().unwrap_err().contains("handmatig"));
        assert!(root.health().unwrap_err().contains("recover ROOT"));
    }

    #[test]
    fn a_second_writer_waits_for_the_lock() {
        let vault = Vault::new();
        let _first = Root::open(&vault.path).unwrap();
        assert_eq!(
            Root::open(&vault.path).err().as_deref(),
            Some("Een andere Work-schrijfactie is actief")
        );
    }
}
