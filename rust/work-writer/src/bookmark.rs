//! `bookmark ROOT UUID`: keep the page open in Safari, Chrome or Arc as a
//! Bubble Vault bookmark note in the inbox. The page is not downloaded: the
//! note holds the URL and title. A page already bookmarked in the inbox is
//! reported, not written twice. `RUYCAST_WORK_WRITER_BROWSER` ("URL\nTITLE")
//! replaces the browser query for tests and offline verification.
use crate::state::{Planned, Root, hash};
use crate::{Result, clock, request_id};
use bubble_vault_core::Change;
use bubble_vault_core::bookmark::{self, Bookmark};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;

pub const BROWSER_ENV: &str = "RUYCAST_WORK_WRITER_BROWSER";
const ATTEMPTS: usize = 5;
const BROWSER: &str = r#"tell application "System Events" to set appName to name of first application process whose frontmost is true
if appName is "Safari" then
 tell application "Safari" to return (URL of front document) & linefeed & (name of front document)
else if appName is "Google Chrome" then
 tell application "Google Chrome" to return (URL of active tab of front window) & linefeed & (title of active tab of front window)
else if appName is "Arc" then
 tell application "Arc" to return (URL of active tab of front window) & linefeed & (title of active tab of front window)
else
 error "Open een pagina in Safari, Chrome of Arc."
end if"#;

fn browser() -> Result<(String, String)> {
    let text = match std::env::var(BROWSER_ENV) {
        Ok(seam) => seam,
        Err(_) => {
            let output = Command::new("/usr/bin/osascript")
                .args(["-e", BROWSER])
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(if stderr.contains("Open een pagina") {
                    "Open een pagina in Safari, Chrome of Arc.".into()
                } else {
                    "De browser gaf geen paginabron".into()
                });
            }
            String::from_utf8(output.stdout).map_err(|e| e.to_string())?
        }
    };
    let (url, title) = text
        .trim_end_matches('\n')
        .split_once('\n')
        .ok_or("De browser gaf geen paginabron")?;
    Ok((url.trim().to_string(), title.trim().to_string()))
}

/// The notes directly in `parent`: package notes and loose `.md` files.
fn notes_in(root: &Path, parent: &str) -> Vec<(String, String)> {
    let Ok(entries) = fs::read_dir(root.join(parent)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let note = if kind.is_dir() {
            format!("{parent}/{name}/{name}.md")
        } else if kind.is_file() && name.ends_with(".md") {
            format!("{parent}/{name}")
        } else {
            continue;
        };
        if let Ok(text) = fs::read_to_string(root.join(&note)) {
            out.push((note, text));
        }
    }
    out
}

pub fn run(root: &Root, id: &str) -> Result<Value> {
    if !request_id(id) {
        return Err("Ongeldig bookmark-id".into());
    }
    let (url, title) = browser()?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("De actieve pagina heeft geen HTTP(S)-URL".into());
    }
    capture(root, id, &url, &title)
}

fn capture(root: &Root, id: &str, url: &str, title: &str) -> Result<Value> {
    let receipt = format!("bookmark-{}.json", hash(id.as_bytes()));
    if let Some(saved) = root.receipt(&receipt)? {
        if saved["url"] != url {
            return Err("Dit request-id hoort bij een andere webpagina".into());
        }
        let path = saved["path"].as_str().ok_or("Bookmarkreceipt mist note")?;
        if !root.abs(path)?.is_file() {
            return Err("Het eerdere bookmark is verplaatst of verwijderd".into());
        }
        return Ok(json!({"ok":true,"path":root.abs(path)?,"reused":true}));
    }
    let at = clock::at(id, &root.profile)?;
    let base = root.path.to_string_lossy().into_owned();
    let request = Bookmark {
        url,
        title: Some(title).filter(|t| !t.is_empty()),
        at,
        author: &root.profile.author,
        base: Some(&base),
    };
    let parent = root.profile.folders.inbox.trim_matches('/').to_string();
    for _ in 0..ATTEMPTS {
        let texts = notes_in(&root.path, &parent);
        let notes: Vec<(&str, &str)> = texts
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let planned = bookmark::plan(&root.profile, &request, &parent, &notes, |rel| {
            root.abs(rel).map(|p| p.exists()).unwrap_or(true)
        })
        .map_err(|e| e.to_string())?;
        let change = match planned {
            bookmark::Planned::Existing(path) => {
                let body = json!({"url":url,"path":path});
                root.save_receipt(&receipt, &body)?;
                return Ok(
                    json!({"ok":true,"path":root.abs(&path)?,"url":url,"reused":false,"existing":true}),
                );
            }
            bookmark::Planned::New(change) => change,
        };
        let Change::Create { path, content } = change else {
            return Err("Bubble Vault plande geen nieuwe note".into());
        };
        let body = json!({"url":url,"path":path});
        let planned = Planned::Create {
            rel: path.clone(),
            content,
        };
        if root.commit(&planned, &receipt, &body)? {
            return Ok(json!({"ok":true,"path":root.abs(&path)?,"url":url,"reused":false}));
        }
    }
    Err("Geen vrije notenaam gevonden; probeer opnieuw".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Vault;

    const ID: &str = "0123abcd-0000-4000-8000-000000000020";
    const OTHER: &str = "0123abcd-0000-4000-8000-000000000021";

    #[test]
    fn a_page_becomes_one_bookmark_note() {
        let _guard = crate::test_env::lock();
        let vault = Vault::new();
        let root = Root::open(&vault.path).unwrap();
        unsafe { std::env::set_var(BROWSER_ENV, "https://example.test/page\nExample page") };
        let first = run(&root, ID).unwrap();
        assert_eq!(first["reused"], false);
        let text = std::fs::read_to_string(first["path"].as_str().unwrap()).unwrap();
        assert!(text.contains("https://example.test/page"));
        assert_eq!(run(&root, ID).unwrap()["reused"], true);
        let other = run(&root, OTHER).unwrap();
        assert_eq!(other["existing"], true);
        assert_eq!(other["path"], first["path"]);
        unsafe { std::env::set_var(BROWSER_ENV, "https://example.test/else\nElse") };
        assert_eq!(
            run(&root, ID).unwrap_err(),
            "Dit request-id hoort bij een andere webpagina"
        );
        unsafe { std::env::set_var(BROWSER_ENV, "file:///etc/hosts\nHosts") };
        assert_eq!(
            run(&root, OTHER).unwrap_err(),
            "De actieve pagina heeft geen HTTP(S)-URL"
        );
        unsafe { std::env::remove_var(BROWSER_ENV) };
    }
}
