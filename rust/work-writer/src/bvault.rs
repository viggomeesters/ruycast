//! The `bvault` command line, for writes that span several files (moves
//! and owner assignments update every link) and for bookmarks. Found via
//! `BVAULT`, then `PATH`, then `~/.local/bin/bvault`.
use crate::Result;
use serde_json::Value;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn binary() -> Result<PathBuf> {
    if let Some(path) = env::var_os("BVAULT") {
        return Ok(PathBuf::from(path));
    }
    let on_path = env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join("bvault"))
        .find(|path| path.is_file());
    let home = env::var_os("HOME").map(|home| Path::new(&home).join(".local/bin/bvault"));
    on_path
        .or(home.filter(|path| path.is_file()))
        .ok_or_else(|| "bvault is niet geïnstalleerd; installeer Bubble Vault 2.1.0".into())
}

/// Run `bvault ARGS --vault ROOT --json` and return its JSON result. A
/// refusal (`error`) or an unapplied write set (findings) is an error.
pub fn run(root: &Path, args: &[&str]) -> Result<Value> {
    let output = Command::new(binary()?)
        .args(args)
        .arg("--vault")
        .arg(root)
        .arg("--json")
        .current_dir(root)
        .output()
        .map_err(|e| format!("bvault kon niet starten: {e}"))?;
    let value: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr.trim().trim_start_matches("bvault: ");
        if message.is_empty() {
            "bvault gaf geen geldig resultaat".to_string()
        } else {
            message.to_string()
        }
    })?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_string());
    }
    if !output.status.success() {
        return Err("bvault weigerde de wijziging".into());
    }
    if value["applied"] == false && value["existing"] != true {
        let findings: Vec<&str> = value["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["message"].as_str())
            .collect();
        return Err(if findings.is_empty() {
            "bvault schreef niets".to_string()
        } else {
            format!("bvault schreef niets: {}", findings.join("; "))
        });
    }
    Ok(value)
}

/// Where `rel` ends up after the renames in a `bvault` result.
pub fn moved_path(result: &Value, rel: &str) -> String {
    let mut path = rel.to_string();
    for change in result["changes"].as_array().into_iter().flatten() {
        let (Some("rename"), Some(from), Some(to)) = (
            change["op"].as_str(),
            change["from"].as_str(),
            change["to"].as_str(),
        ) else {
            continue;
        };
        if path == from {
            path = to.to_string();
        } else if let Some(rest) = path.strip_prefix(&format!("{from}/")) {
            path = format!("{to}/{rest}");
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renames_carry_the_note_along() {
        let result = json!({"changes":[
            {"op":"replace","path":"inbox/a/a.md"},
            {"op":"rename","from":"inbox/a","to":"dossiers/example/a"}]});
        assert_eq!(
            moved_path(&result, "inbox/a/a.md"),
            "dossiers/example/a/a.md"
        );
        assert_eq!(moved_path(&result, "inbox/ab/ab.md"), "inbox/ab/ab.md");
    }
}
