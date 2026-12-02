//! The note open in Obsidian, read through Obsidian's own command-line
//! interface (`vault info=path` and `file`). No program is injected into
//! Obsidian. `RUYCAST_WORK_WRITER_ACTIVE` ("ROOT\nREL") replaces the query
//! for tests and offline verification.
use crate::Result;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ACTIVE_ENV: &str = "RUYCAST_WORK_WRITER_ACTIVE";
const CLI: &str = "/Applications/Obsidian.app/Contents/MacOS/obsidian-cli";
pub const NO_NOTE: &str = "Open de gewenste note in Obsidian.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    /// The canonical vault root.
    pub root: PathBuf,
    /// The note, relative to `root`.
    pub rel: String,
}

/// Which provider owns the active vault.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// A vault with its own task controller (`.agents/bin/vault-task`).
    Private(PathBuf),
    /// A Bubble Vault vault: Work.
    Work,
}

pub fn note() -> Result<Active> {
    let (root, rel) = match env::var(ACTIVE_ENV) {
        Ok(seam) => {
            let (root, rel) = seam.split_once('\n').ok_or(NO_NOTE)?;
            (root.to_string(), rel.to_string())
        }
        Err(_) => (query(&["vault", "info=path"])?, active_path()?),
    };
    let root = PathBuf::from(root.trim());
    if !root.is_absolute() {
        return Err("De actieve Obsidian-vault kon niet worden bevestigd.".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "De actieve Obsidian-vault kon niet worden bevestigd.")?;
    let rel = rel.trim().to_string();
    if rel.is_empty() || !rel.ends_with(".md") {
        return Err(NO_NOTE.into());
    }
    bubble_vault_fs::check_relative(&rel).map_err(|e| e.to_string())?;
    Ok(Active { root, rel })
}

pub fn route(root: &Path) -> Result<Route> {
    let controller = root.join(".agents/bin/vault-task");
    if is_executable(&controller) {
        return Ok(Route::Private(controller));
    }
    if root.join(crate::state::PROFILE).is_file() {
        return Ok(Route::Work);
    }
    Err("Deze vault heeft geen aangesloten taakprovider.".into())
}

/// Whether the active Obsidian vault has a plugin enabled.
pub fn plugin_enabled(id: &str) -> Result<bool> {
    Ok(query(&["plugins:enabled"])?.lines().any(|l| l.trim() == id))
}

/// Run an Obsidian command in the active window.
pub fn run_command(id: &str) -> Result<()> {
    let out = query(&["command", &format!("id={id}")])?;
    if out.trim_start().starts_with("Error") {
        return Err(out.trim().to_string());
    }
    Ok(())
}

fn active_path() -> Result<String> {
    let out = query(&["file"])?;
    out.lines()
        .find_map(|line| line.strip_prefix("path\t"))
        .map(str::to_string)
        .ok_or_else(|| NO_NOTE.into())
}

fn query(args: &[&str]) -> Result<String> {
    let cli = env::var("OBSIDIAN_CLI").unwrap_or_else(|_| CLI.into());
    let output = Command::new(&cli)
        .args(args)
        .current_dir("/")
        .output()
        .map_err(|_| "Obsidian is niet bereikbaar; open Obsidian en probeer opnieuw.")?;
    if !output.status.success() {
        return Err("Obsidian is niet bereikbaar; open Obsidian en probeer opnieuw.".into());
    }
    String::from_utf8(output.stdout).map_err(|_| "Obsidian gaf geen geldige tekst".into())
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;

    #[test]
    fn seam_names_the_note_and_the_route_follows_the_vault() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        unsafe {
            env::set_var(
                ACTIVE_ENV,
                format!("{}\ninbox/a/a.md", vault.path.display()),
            )
        };
        let active = note().unwrap();
        assert_eq!(active.rel, "inbox/a/a.md");
        assert_eq!(route(&active.root).unwrap(), Route::Work);
        unsafe { env::set_var(ACTIVE_ENV, format!("{}\n../a.md", vault.path.display())) };
        assert!(note().is_err());
        unsafe { env::set_var(ACTIVE_ENV, format!("{}\n", vault.path.display())) };
        assert_eq!(note().unwrap_err(), NO_NOTE);
        unsafe { env::remove_var(ACTIVE_ENV) };
        std::fs::remove_file(vault.path.join(crate::state::PROFILE)).unwrap();
        assert!(route(&vault.path).is_err());
    }
}
