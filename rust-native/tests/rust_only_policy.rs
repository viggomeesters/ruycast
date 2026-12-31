//! Real Rust policy CLI; every mutation is confined to an owned disposable tree.
#[allow(dead_code)]
#[path = "support/child_output.rs"]
mod child_output;
use serde_json::{Value, json};
use std::{
    ffi::{CString, OsString},
    fs,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".build/rust-only-policy-fixtures");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "rust-policy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let fixture = Self(root);
        for path in ["rust/src/lib.rs", "rust-native/src/main.rs"] {
            fixture.write(path, "// own policy fixture\n");
        }
        fixture
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command) -> std::process::Output {
    child_output::wait(
        command
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
        Duration::from_secs(60),
    )
}

fn verify(root: &Path) -> Value {
    let output = run(Command::new(env!("CARGO_BIN_EXE_rust-only-policy"))
        .arg("--root")
        .arg(root));
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.code(),
        Some(if result["ok"] == true { 0 } else { 1 }),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(result["schema"], "ruycast.rust-only-source-policy.v1");
    assert_eq!(result["policy"], "Rust-only executable source");
    assert_eq!(result["productionReady"], false);
    result
}

fn assert_refusal(root: &Path, expected: &str) {
    let result = verify(root);
    assert_eq!(result["ok"], false, "{result}");
    assert!(
        result["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error == expected),
        "{expected}: {result}"
    );
}

#[test]
fn real_repository_is_rust_only() {
    let result = verify(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap());
    assert_eq!(result["ok"], true, "{result}");
    assert!(result["rustRuntimeFiles"].as_u64().unwrap() > 2);
    assert!(
        !result
            .as_object()
            .unwrap()
            .contains_key("frozenLegacyFiles")
    );
    assert!(!result.as_object().unwrap().contains_key("lockSHA256"));
}

#[test]
fn rust_changes_and_data_remain_allowed() {
    let fixture = Fixture::new();
    fixture.write("rust-native/src/main.rs", "fn main() {}\n");
    fixture.write("rust/src/�.rs", "pub fn execute() {}\n");
    fixture.write("scripts/check.rs", "fn main() {}\n");
    fixture.write("rust-native/tests/example.json", "{}");
    fixture.write("tests.md", "# Testing\n");
    fixture.write("assets/icon.svg", "<svg/>");
    fixture.write("docs/old-host.md", "# Historical Swift input\n");
    let result = verify(&fixture.0);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["rustRuntimeFiles"], 3);
    assert_eq!(result["errors"], json!([]));
}

/// Every sample is put together here, so that no file holds one.
#[test]
fn keys_tokens_and_passwords_are_refused_without_repeating_them() {
    let fixture = Fixture::new();
    let body = "a1B2".repeat(20);
    let begin = "-----BEGIN ";
    let cases = [
        ("assets/note.svg", format!("first\nkey = \"ghp_{body}\""), "possible GitHub token: assets/note.svg:2"),
        ("rust/src/lib.rs", format!("// AKIA{}\n", "Q7".repeat(8)), "possible AWS key: rust/src/lib.rs:1"),
        ("rust-native/tests/example.json", format!("[\"sk-ant-{body}\"]"), "possible API key: rust-native/tests/example.json:1"),
        ("docs/key.md", format!("{begin}EC PRIVATE KEY-----"), "possible private key: docs/key.md:1"),
        ("docs/link.md", format!("<https://me:{}@example.org/a>", "hunter2!"), "possible password in an address: docs/link.md:1"),
        ("docs/link.md", format!("postgres://admin:{}@host", "hunter2$x{y}"), "possible password in an address: docs/link.md:1"),
    ];
    for (path, text, expected) in cases {
        let before = fs::read_to_string(fixture.0.join(path)).unwrap_or_default();
        fixture.write(path, &text);
        assert_refusal(&fixture.0, expected);
        let said = verify(&fixture.0).to_string();
        assert!(!said.contains(&body) && !said.contains("hunter2"), "{said}");
        fixture.write(path, &before);
    }
    fixture.write("docs/plain.md", &format!(
        "<https://user:secret@example.org> <https://example.org:8080/a@b> <https://{{name}}:{{password}}@example.org> http://localhost:3000,me@example.org ASIA_PACIFIC_NORTHEAST_REGION npm_config_{body} ghp_short xghp_{body} {begin}CERTIFICATE-----"
    ));
    let result = verify(&fixture.0);
    assert_eq!(result["ok"], true, "{result}");
}

/// What the policy says about `text` as the guide of a small repository.
fn missing(fixture: &Fixture, text: &str) -> Vec<String> {
    fixture.write("docs/GUIDE.md", text);
    let errors = verify(&fixture.0)["errors"].as_array().unwrap().clone();
    errors.iter().map(|error| error.as_str().unwrap().strip_prefix("missing file in docs/GUIDE.md: ").unwrap().to_owned()).collect()
}
fn documented() -> Fixture {
    let fixture = Fixture::new();
    for path in ["README.md", "docs/foo_(bar).md", "docs/a b.md", "docs/caf\u{e9}.md"] {
        fixture.write(path, "# Text\n");
    }
    for path in ["docs/pictures/light.svg", "docs/pictures/dark.svg"] {
        fixture.write(path, "<svg/>");
    }
    fixture
}
#[test]
fn documents_point_only_to_files_that_exist() {
    let fixture = documented();
    for (text, wanted) in [
        ("![Dark](pictures/no.svg)", "pictures/no.svg"),
        ("![Dark](pictures/Dark.svg)", "pictures/Dark.svg"),
        ("[Out](../../README.md)", "../../README.md"),
        ("[Titled](no.md \"A title\")", "no.md"),
        ("[Titled](no.md\t'A title')", "no.md"),
        ("[Titled](no.md\n(A title))", "no.md"),
        ("[Spaces](<no such.md>)", "no such.md"),
        ("[Round](no_(such).md)", "no_(such).md"),
        ("[Code](n%C3%B3.md)", "n%C3%B3.md"),
        ("[![Dark](pictures/dark.svg)](no.md)", "no.md"),
        ("[Two\nlines](no.md)", "no.md"),
        ("[Two](\nno.md)", "no.md"),
        ("[a]: no.md", "no.md"),
        ("[a]:no.md", "no.md"),
        ("[b]: ../README.md\n[a]: <no.md> \"A title\"\n", "no.md"),
        ("<a href=\"gone/\">Gone</a>", "gone/"),
        ("<IMG SRC=no.svg>", "no.svg"),
        ("<img alt=\"a > b\" src = 'no.svg' />", "no.svg"),
        ("<p>\n    <img\n      src=\"no.svg\">\n</p>", "no.svg"),
        ("<source srcset=\"pictures/dark.svg, no.svg 2x\">", "no.svg"),
        ("<source srcset=\"no.svg 1x,pictures/dark.svg 2x\">", "no.svg"),
        // A line of code that looks like a fence does not hide the rest.
        ("```one``` and `two`\n\n[a](no.md)", "no.md"),
        ("````\n```\n````\n[a](no.md)", "no.md"),
        ("- ```sh\n  a\n  ```\n\n[a](no.md)", "no.md"),
        ("> ```\n> a\n\n[a](no.md)", "no.md"),
        ("> [a](no.md)", "no.md"),
        ("A ` backtick\n\n[a](no.md) and ` more", "no.md"),
        ("<!-- one --> [a](no.md) <!-- two -->", "no.md"),
        ("1 < 2 [a](no.md)", "no.md"),
    ] {
        assert_eq!(missing(&fixture, text), [wanted], "{text}");
    }
}
#[test]
fn good_documents_raise_no_alarm() {
    let fixture = documented();
    for text in [
        "[Start](../README.md) ![Light](pictures/light.svg \"In light\") [Root](/README.md#start) [Folder](pictures/) [Here](#start)",
        "[Site](https://example.com/a.png) [Mail](mailto:a@example.com) [Same](//example.com/a.png) <https://example.com/a>",
        "[Round](foo_(bar).md) [Escaped](foo_\\(bar\\).md) [Space](a%20b.md) [Pointed](<a b.md>) [Accent](caf%C3%A9.md)",
        "[Tab](../README.md\t\"A title\") [Wrapped](\n../README.md\n\"A title\")",
        "A note[^1].\n\n[^1]: no.md says so",
        "[^1]: no.md",
        "[Note]: this is no.md",
        "[Note]: done.",
        "Use `[a](no.md)`, ``[b](no.md) ` `` and `two\nlines [c](no.md)`.",
        "```sh\n[a](no.md)\n```\n~~~\n[a](no.md)\n```\n[a](no.md)\n~~~",
        "````md\n```\n[a](no.md)\n```\n[a](no.md)\n````",
        "- ```\n  [a](no.md)\n  ```",
        "> ```\n> [a](no.md)\n> ```\n\n>     [a](no.md)",
        "Text\n\n    [a](no.md)\n\n    <img src=\"no.svg\">\n\n\t[a]: no.md",
        "<!-- [a](no.md) --> Text <!--\n\n<img src=\"no.svg\">\n\n-->",
        "Call arr[i](no.md), \\[a](no.md) and [a] (no.md).",
        "[Open](no.md and [open",
        "<img data-src=\"no.svg\" src=\"pictures/light.svg\"> x src=\"no.svg\"",
        "<source srcset=\"data:image/png;base64,AAAA 1x, pictures/dark.svg 2x\">",
        "<source srcset='pictures/dark.svg 1x, pictures/light.svg'>",
    ] {
        assert_eq!(missing(&fixture, text), [""; 0], "{text}");
    }
}
#[test]
fn a_document_in_another_encoding_is_named() {
    let fixture = documented();
    fs::write(fixture.0.join("docs/OLD.md"), b"caf\xe9").unwrap();
    assert_refusal(&fixture.0, "Markdown is not UTF-8: docs/OLD.md");
}

#[test]
fn repository_owned_inline_interpreter_programs_are_refused() {
    for (path, program) in [
        (
            "rust/src/helper.rs",
            r#"fn helper() { std::process::Command::new("python3").args(["-c", "print(42)"]); }"#,
        ),
        (
            "rust-native/tests/helper.rs",
            r#"fn helper() { std::process::Command::new("/usr/bin/osascript").arg("-e").arg("return 42"); }"#,
        ),
        (
            "scripts/helper.rs",
            r#"fn helper() { std::process::Command::new(concat!("/bin/", "sh")).arg("-c").arg(format!("printf {}", 42)); }"#,
        ),
        (
            "rust-native/src/helper.rs",
            r#"fn helper() { std::process::Command::new("/usr/bin/osascript").args(["-l", "AppleScript", "-e", "return 42"]); }"#,
        ),
    ] {
        let fixture = Fixture::new();
        fixture.write(path, program);
        assert_refusal(
            &fixture.0,
            &format!("repository-owned inline interpreter program: {path}"),
        );
    }
}

#[test]
fn programs_in_strings_of_product_code_are_refused() {
    for program in [
        r##"const S: &str = "#!/bin/sh\necho hi\n";"##,
        r##"fn f() -> String { format!("#!/usr/bin/env {}\n# note\nprint(1)\n", "python3") }"##,
        r##"fn f(out: &mut String) { out.push_str("_own() {\n  local x\n}\n"); }"##,
        r##"fn f() { g(vec![("a", "function own () {\n")]); }"##,
    ] {
        let fixture = Fixture::new();
        fixture.write("rust/src/helper.rs", program);
        assert_refusal(&fixture.0, "program in a Rust string: rust/src/helper.rs");
    }
    let fixture = Fixture::new();
    fixture.write(
        "rust/src/helper.rs",
        r##"
        const HEADER: &str = "#!/bin/sh\n# ruycast: title = Own\n\n";
        const LINE: &str = "complete -C 'ruycast __complete bash' ruycast\n";
        const HELP: &str = "Call f() { … } from Rust";
        #[cfg(test)]
        mod tests { const USER: &str = "#!/bin/sh\necho hi\n"; }
    "##,
    );
    fixture.write("rust/src/own_tests.rs", r##"const USER: &str = "#!/bin/sh\necho hi\n";"##);
    assert_eq!(verify(&fixture.0)["ok"], true);
}

#[test]
fn native_tools_user_scripts_and_literal_refusal_fixtures_remain_allowed() {
    let fixture = Fixture::new();
    fixture.write(
        "rust/src/helper.rs",
        r##"
        use std::process::Command;
        fn helper(interpreter: &str, user_script: &str, script_path: &str) {
            Command::new("/usr/bin/codesign").args(["-s", "-"]);
            Command::new("/usr/bin/osascript").arg("-e").arg(user_script);
            Command::new(interpreter).arg("-c").arg(user_script);
            Command::new("/usr/bin/osascript").arg("-l").arg("JavaScript").arg(user_script);
            Command::new("python3").arg(script_path).args(["-c", "fixture argument"]);
            Command::new("node").args(["--", "fixture.js", "-e", "fixture argument"]);
            Command::new("/usr/bin/osascript").arg("-e").arg(format!("{}", user_script));
            // Command::new("python3").args(["-c", "print(42)"]);
            let _negative_fixture = r#"Command::new("python3").args(["-c", "print(42)"])"#;
        }
    "##,
    );
    assert_eq!(verify(&fixture.0)["ok"], true);
}

#[test]
fn retired_paths_fail_even_with_no_swift_bytes() {
    for path in [
        "Sources",
        "Package.swift",
        "rust-native/swift-reference-lock.json",
        "Tests/LauncherCoreTests",
    ] {
        let fixture = Fixture::new();
        if path == "Sources" || path == "Tests/LauncherCoreTests" {
            fs::create_dir_all(fixture.0.join(path)).unwrap();
        } else {
            fixture.write(path, "");
        }
        assert_refusal(&fixture.0, &format!("retired Swift input: {path}"));
    }
    let fixture = Fixture::new();
    symlink("missing", fixture.0.join("Sources")).unwrap();
    assert_refusal(&fixture.0, "retired Swift input: Sources");
}

#[test]
fn non_rust_executable_source_fails_in_every_scope() {
    for (path, scope) in [
        ("rust-native/src/bridge.swift", "runtime"),
        ("rust/src/bridge.m", "runtime"),
        ("rust-native/tests/oracle.swift", "tooling"),
        ("rust-native/scripts/check.py", "tooling"),
        ("rust/tests/oracle.swift", "tooling"),
        ("rust/scripts/check.py", "tooling"),
        ("Tests/fixtures/oracle.swift", "tooling"),
        ("scripts/check.py", "tooling"),
        ("scripts/nested/helper.sh", "tooling"),
        ("scripts/unowned/target/oracle.swift", "tooling"),
        ("rust-native/NewHost.swift", "product"),
        ("rust-native/web/runtime.js", "product"),
        ("rust/NewHost.go", "product"),
        ("helper.sh", "repository"),
        ("helpers/run", "repository"),
        ("assets/Host.swift", "repository"),
        ("docs/runtime.py", "repository"),
    ] {
        let fixture = Fixture::new();
        fixture.write(path, "// forbidden executable source fixture\n");
        assert_refusal(
            &fixture.0,
            &format!("non-Rust/unknown {scope} input: {path}"),
        );
    }
}

#[test]
fn executable_data_and_disguised_scripts_fail() {
    let fixture = Fixture::new();
    fixture.write("config/default.json", "{}");
    fs::set_permissions(
        fixture.0.join("config/default.json"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fixture.write("rust-native/tests/wrapped.md", "#!/bin/sh\nexit 0\n");
    assert_refusal(
        &fixture.0,
        "non-Rust/unknown repository input: config/default.json",
    );
    assert_refusal(
        &fixture.0,
        "non-Rust/unknown tooling input: rust-native/tests/wrapped.md",
    );
}

#[test]
fn only_real_known_build_outputs_are_skipped() {
    let fixture = Fixture::new();
    for output in [
        ".build",
        ".claude/worktrees",
        ".dist",
        "rust/.build",
        "rust-native/.build",
        "rust/target",
        "rust-native/target",
    ] {
        fixture.write(&format!("{output}/generated.py"), "generated fixture\n");
    }
    fixture.write(".git", "gitdir: /worktree/.git/worktrees/fixture\n");
    assert_eq!(verify(&fixture.0)["ok"], true);
    fixture.write(".claude/other.py", "not a worktree\n");
    assert_refusal(&fixture.0, "non-Rust/unknown repository input: .claude/other.py");
    fs::remove_file(fixture.0.join(".claude/other.py")).unwrap();
    fs::remove_dir_all(fixture.0.join(".dist")).unwrap();
    symlink(".build", fixture.0.join(".dist")).unwrap();
    assert_refusal(&fixture.0, "repository source symlink: .dist");
}

#[test]
fn missing_runtime_and_source_links_fail_closed() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.0.join("rust/src/lib.rs")).unwrap();
    symlink("missing", fixture.0.join("rust/src/alias.rs")).unwrap();
    symlink("../rust/src", fixture.0.join("rust-native/tests")).unwrap();
    assert_refusal(
        &fixture.0,
        "runtime source root must contain Rust source: rust/src",
    );
    assert_refusal(&fixture.0, "runtime source symlink: rust/src/alias.rs");
    assert_refusal(&fixture.0, "tooling source symlink: rust-native/tests");
}

#[test]
fn symlinked_repository_root_fails_closed() {
    let fixture = Fixture::new();
    let link = fixture.0.join("alias");
    symlink(&fixture.0, &link).unwrap();
    assert_refusal(
        &link,
        "Rust-only policy: repository root must be a real directory",
    );
}

#[test]
fn nonregular_resource_fails_closed() {
    let fixture = Fixture::new();
    let path = fixture.0.join("config");
    fs::create_dir(&path).unwrap();
    let fifo = CString::new(path.join("default.json").as_os_str().as_bytes()).unwrap();
    // The fixture owns the parent directory and the C string lives through the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_refusal(
        &fixture.0,
        "nonregular repository input: config/default.json",
    );
}

#[test]
fn relative_root_argument_scans_the_current_directory() {
    let fixture = Fixture::new();
    let output = run(Command::new(env!("CARGO_BIN_EXE_rust-only-policy"))
        .arg("--root")
        .arg(".")
        .current_dir(&fixture.0));
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["rustRuntimeFiles"], 2);
}

#[test]
fn non_utf8_root_and_entry_are_json_refusals() {
    let fixture = Fixture::new();
    let root = fixture.0.join(OsString::from_vec(b"root-\xff".to_vec()));
    assert_refusal(&root, "Rust-only policy: filesystem path is not UTF-8");
    let path = fixture
        .0
        .join("rust/src")
        .join(OsString::from_vec(b"\xff.rs".to_vec()));
    if fs::write(&path, "// own fixture\n").is_ok() {
        assert_refusal(&fixture.0, "Rust-only policy: filesystem path is not UTF-8");
    }
    let output = run(Command::new(env!("CARGO_BIN_EXE_rust-only-policy"))
        .arg(OsString::from_vec(b"--flag-\xff".to_vec())));
    assert_eq!(output.status.code(), Some(2));
}
