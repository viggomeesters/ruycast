//! Compares every lock file with the RustSec advisories through `cargo audit`.
//! Unlike the other tests it looks at the outside world: a new advisory makes
//! it fail while nothing here changed.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/child_output.rs"]
mod child_output;
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

/// Advisories that were read and accepted, with the reason.
const ACCEPTED: [(&str, &str); 1] = [
    // chrono: no longer maintained and no fixed version. It has no known
    // vulnerability in the version in use; see issue #2142.
    ("RUSTSEC-2026-0543", "chrono"),
];

/// Reads the report of one lock file; it also ends with an error when it found
/// something, so only the report counts.
fn audit(lock: &Path, options: &[&str]) -> Result<Value, String> {
    let child = Command::new("cargo")
        .args(["audit", "--json", "--file"])
        .arg(lock)
        .args(options)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child_output::try_wait_with_limit(child, Duration::from_secs(40), 1024 * 1024).map_err(|error| error.to_string())?;
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    if said.contains("couldn't check if the package is yanked") {
        return Err(said);
    }
    serde_json::from_slice(&output.stdout).map_err(|_| said)
}
/// Without a connection the copy of the last check has to do, from then on.
fn report(lock: &Path, online: &mut bool) -> Value {
    let mut said = String::new();
    if *online {
        match audit(lock, &[]) {
            Ok(report) => return report,
            Err(error) => said = error,
        }
        *online = false;
    }
    audit(lock, &["--no-fetch", "--stale"]).unwrap_or_else(|error| {
        panic!("cargo audit gave no complete report; `cargo install cargo-audit --locked` installs it.\n{said}\n{error}")
    })
}
/// Every advisory and withdrawn version in a report, as (name to accept, package).
fn problems(report: &Value) -> Vec<(String, String)> {
    let listed = report["vulnerabilities"]["list"].as_array().expect("a list of vulnerabilities").iter();
    let warned = report["warnings"].as_object().expect("the warnings by kind").values().flat_map(|kind| kind.as_array().unwrap());
    listed
        .chain(warned)
        .map(|entry| {
            let id = entry["advisory"]["id"].as_str().or(entry["kind"].as_str()).expect("an advisory or a kind");
            (id.to_owned(), entry["package"]["name"].as_str().unwrap().to_owned())
        })
        .collect()
}

#[test]
fn lock_files_have_no_unread_advisory_or_withdrawn_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = vec![];
    let mut online = true;
    for (folder, shipped) in [("rust", true), ("rust-native", true), ("rust/work-writer", false)] {
        let lock = root.join(folder).join("Cargo.lock");
        // The public source export leaves the last one out.
        if !shipped && !lock.exists() {
            continue;
        }
        let report = report(&lock, &mut online);
        assert!(report["lockfile"]["dependency-count"].as_u64().is_some_and(|count| count > 0), "{folder}: {report}");
        // An audit.toml of this user could hide something.
        assert_eq!(report["settings"]["ignore"], serde_json::json!([]), "{folder}");
        found.extend(problems(&report).into_iter().map(|(id, package)| (folder, id, package)));
    }
    let accepted = |id: &str, package: &str| ACCEPTED.contains(&(id, package));
    let unread: Vec<_> = found.iter().filter(|(_, id, package)| !accepted(id, package)).collect();
    assert!(unread.is_empty(), "update these, or accept them here with a reason: {unread:?}");
    for (id, package) in ACCEPTED {
        assert!(found.iter().any(|(_, seen, name)| seen == id && name == package), "{id} is no longer reported; remove it here");
    }
}
#[test]
fn vulnerabilities_warnings_and_withdrawn_versions_all_count() {
    let report = serde_json::json!({
        "vulnerabilities": {"list": [{"advisory": {"id": "RUSTSEC-1"}, "package": {"name": "a"}}]},
        "warnings": {
            "unmaintained": [{"kind": "unmaintained", "advisory": {"id": "RUSTSEC-2"}, "package": {"name": "b"}}],
            "yanked": [{"kind": "yanked", "advisory": null, "package": {"name": "c"}}],
        },
    });
    let expected = [("RUSTSEC-1", "a"), ("RUSTSEC-2", "b"), ("yanked", "c")];
    assert_eq!(problems(&report), expected.map(|(id, name)| (id.to_owned(), name.to_owned())));
}
