# Contributing

Saved native script commands can opt into invocation provenance by putting the literal `{invocation-provenance}` first in `arguments`. It is not passed to the script. The supervisor gives the script a `VIGGOBSIDIAN_INVOCATION_ID` UUID and `VIGGOBSIDIAN_INVOCATION_AT` UTC timestamp sampled at admission. In this mode any `{uuid}` argument uses that same UUID. Literal input cannot enable the mode. Persist both values if the script supports recovery; running the command again is a new action, not a replay.

Ruycast is the native macOS app, CLI, and build tools in this repository. The app uses AppKit through Rust bindings. Start with the [architecture](docs/ARCHITECTURE.md), [product contract](docs/vision.json), and [release guide](docs/RELEASING.md). Write public issue titles, descriptions, pull requests, and documentation in English.

## Rust-only source policy

Ruycast must stay 100% Rust. All executable code maintained in this repository must be written in Rust. This applies to the app, CLI, helpers, test fixtures that execute code, benchmarks, build and release tooling, and temporary migration tooling checked into the repository.

- Keep implementation in Rust, including when an external script or second language would be quicker. Do not ship generated or vendored foreign-language code as a substitute for a Rust implementation.
- Reject workarounds that hide executable code, including renamed extensions, archived source copies, embedded programs in Rust strings or data files, and Rust wrappers around non-Rust implementations. Do not change Linguist rules or export exclusions to conceal a violation.
- Use Rust bindings to call macOS APIs. Existing platform utilities such as `codesign` and `gzip` may perform their standard platform functions. User-authored scripts run by Ruycast, shell commands shown in documentation, and non-executable configuration, fixtures and assets are outside the owned-code rule.

For changes that add or move code, run the local policy check from the repository root after fetching dependencies:

```sh
cargo run --locked --offline --manifest-path rust-native/Cargo.toml \
  --target-dir .build/delivery-tools --bin rust-only-policy -- --root "$(pwd -P)"
```

The same check refuses a link or picture in a Markdown file when the file it points to does not exist.

Review what each executable actually runs. A passing check or the GitHub language bar alone cannot prove that code is free of workarounds.

## Build and check

Follow the [setup and dependency fetch steps](docs/INSTALLATION.md) before running locked offline commands. For a focused change, run its affected Rust test target and case with `cargo test`; use the existing test target's command in `rust-native/src/bin/ruycast-build/validation.rs` when it has a native fixture or timeout wrapper. Check disk headroom before producer builds:

```sh
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- disk-status --repo "$PWD"
```

The full Swift-comparison/F1 campaign ended on 10 November 2026 and is not a contribution or release gate. The focused Rust measurements in [Performance](docs/PERFORMANCE.md) do not substitute for functional tests or physical desktop acceptance. Use an explicitly isolated `RUYCAST_HOME` profile for experiments. Build output lives in `.build`; runtime profiles and personal data do not belong in Git.

Builds, validation, packaging and installation share `.build/artifacts.lock` through the final synchronous consumer. Nested Rust tools inherit a descriptor plus checked root/device/inode/owner metadata. Concurrent entrypoints wait; a controller crash does not release a live child's lease. Never unlink the lock file. Invoke the locked native build directly with `cargo run --quiet --locked --offline --target-dir .build/delivery-tools --manifest-path rust-native/Cargo.toml --bin ruycast-build -- compat build-receipt --repo "$(pwd -P)" -- build`; add `--configuration release` after `build` when needed.

## Build artifact cleanup

Check free disk space and the size of project-owned build/cache directories before expensive builds and after each completed issue or task. Once its consumers and required evidence are finished, remove task-owned temporary exports, fixtures, failed partial outputs and reproducible build caches. Repeat the check when generated output grows materially or disk space becomes tight.

For focused Rust tests and crate builds, set `CARGO_INCREMENTAL=0` and reuse the existing `rust-native/.build` directory, where `.cargo/config.toml` sends the output of both crates (hidden, so Spotlight does not index it); run Cargo from inside the checkout, because it reads that file from the working directory, and do not create a target directory per issue. Build-tool routes use the existing `.build/delivery-tools` directory. Keep outputs in `rust-native/.build` when their tests or evidence readers name that path. Run `cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- clean-build-caches --repo "$PWD"` to remove only named Cargo caches in this checkout while holding its artifact lease. It retains top-level binaries, reports, receipts and lock files. It can remove compiled test executables under `deps`, so run it only after their consumers and required evidence are finished; verify its reported removed directories and actual free space afterward. Clean the caches when a change is merged and installed: a full gate leaves tens of gigabytes behind, and every cache is rebuilt when needed.

Before large producer builds, run the direct Cargo `disk-status --repo "$PWD"` command shown above. It measures available bytes with `statvfs` and reports the 35,000,000,000-byte floor plus each operation's estimated peak. Product builds refuse before touching their receipt or outputs when headroom is below the floor plus the estimated peak; full native validation uses an 8 GB peak estimate, and the combined check/settings pipeline uses 11 GB before it removes its prior receipt or builds. The initial `cargo run` bootstrap for the build tool is small but happens before its Rust command can perform this check.

The `clean-build-caches --repo "$PWD"` Cargo route acquires this checkout's exclusive artifact lease and waits for cooperating consumers to finish. It removes only Cargo `build`, `deps`, `incremental` and `.fingerprint` directories inside the named Ruycast build target roots. It also removes the whole `target` folder of a crate when an older version left one there. It does not remove receipts, release symbols, preparation/recovery records, verification reports, SDKs, screenshots, lock files or worktree edits. Run the direct `disk-status --repo "$PWD"` Cargo command and inspect `git status --short` after cleanup. Run the command separately in each Ruycast worktree whose caches should be retired; each checkout has its own lease. Direct Cargo processes that bypass the repository build routes do not participate in the lease and must be stopped before cleanup.

The direct `ruycast-build compat build-receipt --repo "$PWD" -- check` command runs the check pipeline. The full pipeline requires the disk headroom preflight. The separate `settings` inventory source-qualifies all 16 selector gates; that result does not mean the full Settings matrix ran or grant production acceptance. The `verify-*` entrypoints revalidate corresponding receipts; an inventory or native-only pass cannot replace full validation. Inspect the IDs with `cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- gate-inventory --repo "$PWD" --pipeline check` (or `settings`). No historical gate is silently skipped.

For a focused change, run the affected Rust test targets with bounded child-process timeouts. Reuse evidence only while its relevant sources, dependencies, toolchain and artifacts are unchanged. Related changes may share one reviewed PR and source export; rerun broader integration checks when shared behavior changes and at integration boundaries.

The complete native route runs the ordered leaf matrix, four hidden renders and reference/SDK bindings, including the clipboard-parser, Rust benchmark-driver contracts and temporal-lease cases. Use `cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- validation-plan --repo "$PWD"` for the current matrix; its report is `rust-native/.build/verification/report.json`. Run this broader route at relevant integration boundaries after checking disk headroom and completing a verified release build:

```sh
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- disk-status --repo "$PWD"
CARGO_INCREMENTAL=0 cargo run --locked --offline --release --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- build --repo "$PWD"
CARGO_INCREMENTAL=0 cargo run --locked --offline --release --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- check-native --repo "$PWD"
```

`check-native` is the single entrypoint for the whole test suite. Tests marked `#[ignore]` are manual measurements and stay out of it, apart from the steps that name them. It runs the Core tests, every default-feature target through `unit`, the library and binaries again with `test-tools` (except `ruycast-build` and `ruycast-install`, which have no test-tools code and run once, in `unit`), and each test-tools-only integration target as its own step. The three unit steps run on four test threads. One unbroken group of 24 process steps, listed as `SIDE_BY_SIDE`, is built with a single Cargo call and then runs three steps at a time straight from the test executables, because every `cargo test` replaces the binaries another step may be running. The other test steps stay serial. Add a step to the group only after repeated trials beside the others. It builds the SDK fixtures and release examples those steps load, creates the owned fixture parent with its UI marker, and supplies each step's environment: the release core CLI, SDK paths, provider test parents and `CARGO_TARGET_DIR` for the release examples. A unit test fails when a test-tools-only target in `rust-native/tests`, gated by an inner `cfg` attribute or by `required-features` in `Cargo.toml`, has no matrix step, so add one with any new target. Run it from a checkout with a short path, such as `~/Dev/ruycast`, because the owned UI sockets must fit the 104-byte Unix socket path limit; from a deeper path, such as a worktree, the first step that needs a socket fails. It stops at the first failing step; that step's logs are in `rust-native/.build/verification`. Adding `--resume` then continues with the steps that have not passed yet. It refuses when any repository file, the build tool, the Rust toolchain, macOS or its SDK, the build environment, the build receipt, a test artifact or the evidence of a passed step changed since the failed run started, or when the first failure is more than 12 hours old. With `--keep-going` it runs the other steps too after a failure and lists every failure at the end; a run without failures is an ordinary full pass. The renders and the final policy step always run again, and the report lists every earlier failure under `resumedAfter`.

Source fingerprints live in one place: the SHA-256 per file in `PUBLIC-SOURCE.json`. The settings gates in `rust-native/src/bin/ruycast-build/oracles.rs` list their live sources by path only, so a source edit changes no oracle; add a new source to a gate's list when that gate's steps cover it. After changing files, run `cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- pins --repo "$PWD"` to rewrite the stale ones; it prints what it updated and writes nothing if a listed file is missing. Add `--check` to only list stale fingerprints, a quick preflight before a gate run. A new source file still needs its own entry, mode and role in `PUBLIC-SOURCE.json`. Only recorded reference data, the `*_reference.json` files under `rust-native/tests`, has a stored digest, in the test that reads it or in `FROZEN_REFERENCES`; it never changes, and the source digests written inside it belong to the recording. No test stores the digest of a live file: a test that must know its sources did not change, such as the keyboard SDK build, takes their digests before and after.

Tests of the windows check rules instead of exact frames: every control inside its window, no overlap, unclipped and readable text, controls large enough to hit, and shared edges or lines where they matter. `rust-native/src/layout_rules.rs` holds the rules and `layout_parts.rs` reads the controls of a hidden window. See [Design](docs/DESIGN.md#checking-a-screen) for how to check a screen. Compare heights and positions with another measured state, not with a number, so a design change only breaks a test when it breaks the window.

For a small change, `check-quick` runs only the matrix steps that cover the files changed since a base, after the same `build`: `CARGO_INCREMENTAL=0 cargo run --locked --offline --release --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- check-quick --repo "$PWD" [--base origin/main]`. It always runs the policy steps, both clippy steps, every build step and the four renders, and adds the steps that the settings gates bind to the changed sources, the tests whose compiled files or spawned binaries changed, the host's process and binary tests for a module of the running host, every step that opens a hidden window for the theme, the components and the layout rules, the UI example's steps when `ui_completion.rs` changed, and the earlier steps those read from. It first checks that every fingerprint is current. It refuses, pointing at `check-native`, when a change can reach every step: the build tool, installer and source tool, the core crate, Cargo manifests and lock files, the toolchain, `config/default.json`, the host's `main.rs` and `lib.rs`, the policy binaries, SDK fixtures and probe examples, resources and assets, or a manifest change beyond added files and digests. It also refuses unless the night run of the full gate on main passed within 36 hours on a commit that contains the branch's merge base; the night job below writes `~/.cache/ruycast/nightly/latest.json`. Its report is `rust-native/.build/verification/quick-report.json` with `"gate":"quick"`; it never replaces `report.json` or counts as a full pass.

The night job is `ruycast-build night`. Install or refresh it with the same Cargo route and `night --repo "$PWD" --install`; it copies the tool to `~/.local/share/ruycast/ruycast-night` and loads the launch agent `local.ruycast.nightly-gate`. Every half hour that agent first removes the Cargo caches if no build is active and nothing has written to them for two hours. Then it checks whether the Mac has been idle for 20 minutes, is quiet and on AC power, and whether the clone is on a clean main; if so it runs the full gate, once per main commit and again when that result is 20 hours old. After a failure it resumes once; resuming a night run by hand needs the same `PATH` it used, so a plain new run is usually simpler. A pass on the resumed run counts as green and is recorded as flaky, unless the same step also needed that the night before. A run that stays red, or four days without any run, shows a notice that remains on screen. After a green run it removes the Cargo caches at once, so the next build starts cold. Remove the job with `launchctl bootout gui/$(id -u)/local.ruycast.nightly-gate` and by deleting its plist from `~/Library/LaunchAgents`.

Every failed step of `check-native` and `check-quick` is recorded in `~/.cache/ruycast/gate-journal.jsonl`. `ruycast-build flaky` lists the tests that failed and also passed on exactly the same files.

The Core gate builds the Rust static library, links it to a Rust ABI probe, and runs the probe against ABI version, JSON call/free, and search-index create/search/free. Its receipt does not establish app UI, startup or desktop acceptance. The standalone pre-main Swift compile/link smoke is retired because it duplicated that check; the pre-main search crosswalk remains source-qualified in the gate inventory. The retired concurrency and task-date helpers map to existing Rust tests in the gate inventory. Core source/artifact receipts are under `.build/receipts`. These checks do not establish full product acceptance, signing or physical desktop behavior.

Production release builds use explicit host-target output paths and v4 receipts. A release receipt requires matching retained originals/dSYM, unchanged backed sections/UUID and the hashed release-preparation record. Debug receipts have `releasePreparation: null` and cannot authorize packaging or installation. V2/v3 build receipts and historical candidate 67 remain historical evidence. Failed release builds invalidate their previous build receipt.

Build, install, version, source export and compatibility check entrypoints use Rust tools. The Core receipt binds the Rust ABI probe and current source policy. The product version comes from `rust/src/product_version.rs`. Keep parity fixtures as non-executable data.

The lease descriptor is inherited by synchronous consumers. If the controller is interrupted, a still-running child keeps the lease until it exits; another build can therefore keep waiting after cancellation. Avoid deleting `.build/artifacts.lock` or invoking the internal helpers directly. Separate checkouts have separate leases and can still contend for CPU during measurements.

## Scope and evidence

`ruycast-build compat build-receipt --repo ROOT -- build` preserves its debug default; append `--configuration release` to request release. The native Rust buildtool's `build --repo` keeps its existing release default. Both configurations use explicit target paths; only prepared release authority can enter packaging/install.

Keep each change focused on a user-visible outcome. Describe the trigger, resulting behavior and relevant validation in your pull request. Preserve CLI/configuration compatibility, atomic writes, permission boundaries and clear error feedback.

Use named pasteboards, hidden native views and complete owned SDK/process fixtures in tests. Never send global keys, move the contributor's windows or kill real processes as part of an automated check. Fixtures must replace every selected SDK effect before initialization; a hidden flag alone is not a safety boundary. The validator removes inherited profile/SDK overrides and supplies a fresh owned fixture parent (or an explicitly supplied absolute `RUYCAST_NATIVE_TEST_FIXTURE_DIR`).

For direct native tests, create a fresh, short, owner-only fixture directory. Some socket tests deliberately reject a parent with group or other access, including a directory created with the default mode `0755`.

```sh
export RUYCAST_NATIVE_TEST_FIXTURE_DIR="$(mktemp -d /private/tmp/ruycast-test.XXXXXX)"
```

Use that directory for the test run and remove it when the run is finished.

Measure release builds and label model/offscreen timing separately from physical display latency.

All validation runs locally; this project does not use GitHub Actions.

## Public source

Keep credentials, exports, clipboard contents, personal integrations, local workflow evidence and private screenshots out of shared source and releases. Review the [security policy](SECURITY.md) before sharing diagnostics. Preserve third-party licenses and identify implementation references; do not copy code under an incompatible license.

## Issues and pull requests

Report reproducible bugs or suggest features through [GitHub Issues](https://github.com/viggomeesters/ruycast/issues). Include macOS version, source tag and the smallest reproducible example. Review logs for private details before sharing; do not attach personal profiles or clipboard history.

Fork the repository or create a focused branch, make the change and open a pull request against `main`. Describe the behavior before and after, and the local checks you ran. The maintainer reviews and merges changes; `main` is the stable source branch. For UI changes, include public-safe native screenshots. Use a separate configuration/runtime profile for tests and preserve signing and existing user data.
