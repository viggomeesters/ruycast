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

fn report(lock: &Path) -> Value {
    let run = |options: &[&str]| {
        let child = Command::new("cargo")
            .args(["audit", "--json", "--file"])
            .arg(lock)
            .args(options)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child_output::wait(child, Duration::from_secs(90));
        // It also ends with an error when it found something, so only the
        // report counts.
        serde_json::from_slice(&output.stdout).map_err(|_| String::from_utf8_lossy(&output.stderr).into_owned())
    };
    run(&[]).unwrap_or_else(|online| {
        // Without a connection the copy of the last check has to do.
        run(&["--no-fetch", "--stale"]).unwrap_or_else(|local| {
            panic!("cargo audit gave no report; `cargo install cargo-audit --locked` installs it.\n{online}\n{local}")
        })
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
    for (folder, shipped) in [("rust", true), ("rust-native", true), ("rust/work-writer", false)] {
        let lock = root.join(folder).join("Cargo.lock");
        // The public source export leaves the last one out.
        if !shipped && !lock.exists() {
            continue;
        }
        let report = report(&lock);
        assert!(report["lockfile"]["dependency-count"].as_u64().is_some_and(|count| count > 0), "{folder}: {report}");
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
