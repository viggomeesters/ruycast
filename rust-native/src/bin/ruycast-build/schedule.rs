//! The order of the matrix steps: what runs side by side and what waits.
//!
//! Three chains each do one step at a time, in the matrix order: the builds
//! with test-tools, the default-feature steps, and the optimized builds. Cargo
//! locks a build folder, so two steps of one chain could not overlap anyway.
//! The core crate has a folder of its own and shares no lock with them.
//! When the builds with test-tools are done, one Cargo call builds every test
//! program. The process steps then run straight from those files, because each
//! `cargo test` puts the host and probe binaries in place again while another
//! step may be starting them. They also wait for the unit steps: those run on
//! four threads each and can slow a host beside them down to a third.
use super::*;
use std::sync::Condvar;

/// Steps running at once. Every test starts a host of its own in a folder of
/// its own and mostly waits for it; the limit is what the slowest supported
/// Mac, with four fast cores and 16 GB, keeps up with.
pub(super) const LANES: usize = 6;
/// The one build that is no matrix step: every test program of the steps that
/// `runs_directly` names. Its logs are in the evidence folder like a step's.
pub(super) const PROGRAMS: &str = "test-programs-build";
/// These measure time or load, so nothing else runs beside them.
const ALONE: &[&str] = &[
    "clipboard-poll-benchmark-process",
    "benchmark-contract-1",
    "benchmark-contract-2",
    "benchmark-driver-process",
];
/// The longest steps, in seconds of a quiet run. They start first, so none is
/// left running on its own at the end. A wrong number only costs time.
const LONG: &[(&str, u32)] = &[
    // Starts first: other steps wait for the keyboard SDK it leaves behind.
    ("native-keyboard-process", 200),
    ("look-process", 65),
    ("lib-test-tools", 65),
    ("clipboard-history-host-process", 55),
    ("native-open-basic-process", 55),
    ("editor-process", 50),
    ("actions-process", 40),
    ("remaining-macos-process", 40),
    ("snippet-effects-host-process", 40),
    ("input-process-rust", 35),
    ("outside-process", 35),
    ("utility-process", 35),
    ("applications-discovery-process", 30),
    ("bins-test-tools", 30),
    ("native-dashboard-dialog-process", 30),
    ("rich-process-rust", 30),
    ("runtime-process", 30),
    ("system-search-sdk", 30),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    /// Default features, in the build folder of their own.
    Default,
    /// Optimized builds, and the core crate's tests before them.
    Optimized,
    /// Everything built with test-tools, and Clippy.
    Tools,
    Free,
    Alone,
}
impl Lane {
    fn chain(self) -> bool {
        matches!(self, Lane::Default | Lane::Optimized | Lane::Tools)
    }
}
fn lane(step: &Step) -> Lane {
    let has = |value: &str| step.arguments.iter().any(|argument| argument == value);
    if ALONE.contains(&step.name.as_str()) {
        Lane::Alone
    } else if has("--release") || step.name == "core-unit" {
        Lane::Optimized
    } else if has(DEFAULT_TARGET) || has(RUST_POLICY_ALIAS) {
        Lane::Default
    } else if has("build") || has("clippy") || step.name == "snippet-html-import" {
        Lane::Tools
    } else {
        Lane::Free
    }
}
/// The test target of a test-tools process step.
pub(super) fn test_target(step: &Step) -> Option<&str> {
    let index = step.arguments.iter().position(|argument| argument == "--test")?;
    step.arguments.get(index + 1).map(String::as_str)
}
fn example(step: &Step) -> Option<&str> {
    let index = step.arguments.iter().position(|argument| argument == "--example")?;
    (step.arguments.get(1)? == "run").then(|| step.arguments.get(index + 1).map(String::as_str))?
}
/// Whether the step runs a program from the shared build instead of Cargo.
/// Library and binary unit tests are not among them: running those replaces
/// no file that another step starts.
pub(super) fn runs_directly(step: &Step) -> bool {
    !lane(step).chain() && (test_target(step).is_some() || example(step).is_some())
}
/// Steps outside the builds with test-tools that make a file `step` loads.
fn producers(step: &str) -> &'static [&'static str] {
    match step {
        // They load the keyboard SDK that this step binds to its sources.
        "startup-process" | "system-search-sdk" | "item-binding-original-process" => &["native-keyboard-process"],
        // Both builds write the workspace SDK that it loads.
        "remaining-macos-process" => &["remaining-workspace-sdk-build", "provider-sdk-build"],
        _ if PROVIDER_STEPS.iter().any(|(name, _)| *name == step) => &["provider-sdk-build"],
        // One of its tests runs the policy program that this step leaves.
        "rust-only-policy" | "unit" => &["rust-only-policy-build"],
        _ => &[],
    }
}

pub(super) struct Job<'a> {
    /// `None` is the shared build of the test programs.
    pub(super) step: Option<&'a Step>,
    lane: Lane,
    /// The jobs that must have ended before this one.
    needs: Vec<usize>,
    /// Those among them that make what it runs or loads. When one fails, this
    /// job would run on files of an earlier build, so it does not run at all.
    uses: Vec<usize>,
}
impl Job<'_> {
    fn name(&self) -> &str {
        self.step.map_or(PROGRAMS, |step| step.name.as_str())
    }
}
/// Whether the step starts hosts of its own and waits for their answers.
fn drives_hosts(step: &Step) -> bool {
    runs_directly(step) || step.name == "cli-contract-process"
}
/// The jobs for `steps`, the most urgent first.
pub(super) fn plan<'a>(steps: &[&'a Step]) -> Vec<Job<'a>> {
    let mut jobs: Vec<Job> = steps.iter().map(|step| Job { step: Some(*step), lane: lane(step), needs: vec![], uses: vec![] }).collect();
    if steps.iter().any(|step| runs_directly(step)) {
        jobs.push(Job { step: None, lane: Lane::Tools, needs: vec![], uses: vec![] });
    }
    // Stable, so a chain and equal steps keep the order of the matrix.
    jobs.sort_by_key(|job| {
        let seconds = LONG.iter().find(|(name, _)| *name == job.name()).map_or(0, |(_, seconds)| *seconds);
        (!job.lane.chain(), std::cmp::Reverse(seconds))
    });
    let uses = |index: usize| {
        let job = &jobs[index];
        let made = |other: usize| {
            let theirs = &jobs[other];
            // Clippy and the like leave nothing that another step runs.
            let build = theirs.step.is_none_or(|step| step.arguments.iter().any(|argument| argument == "build"));
            other != index && (!job.lane.chain() && theirs.lane == Lane::Tools && build || producers(job.name()).contains(&theirs.name()))
        };
        (0..jobs.len()).filter(|other| made(*other)).collect::<Vec<_>>()
    };
    let needs = |index: usize| {
        let job = &jobs[index];
        let earlier = |other: usize| {
            let theirs = &jobs[other];
            if other == index {
                return false;
            }
            if job.lane.chain() && job.lane == theirs.lane {
                return other < index;
            }
            // The last writer of a shared copy is the last one in the matrix.
            let position = |job: &Job| steps.iter().position(|step| step.name == job.name());
            let same_copy = job.step.zip(theirs.step).is_some_and(|(one, two)| {
                one.copies.iter().any(|(_, alias)| two.copies.iter().any(|(_, other)| other == alias))
            });
            !job.lane.chain() && theirs.lane == Lane::Tools
                || producers(job.name()).contains(&theirs.name())
                || job.step.is_some_and(drives_hosts) && PARALLEL_UNIT_STEPS.contains(&theirs.name())
                // Both build one shim into the same folder and load it.
                || job.name() == "lib-test-tools" && theirs.name() == "unit"
                // The same folder of the core crate, so the same lock.
                || job.name() == "cli-contract-process" && theirs.name() == "core-unit"
                || same_copy && position(theirs) < position(job)
        };
        (0..jobs.len()).filter(|other| earlier(*other)).collect::<Vec<_>>()
    };
    let all: Vec<_> = (0..jobs.len()).map(|index| (needs(index), uses(index))).collect();
    for (job, (needs, uses)) in jobs.iter_mut().zip(all) {
        job.needs = needs;
        job.uses = uses;
    }
    jobs
}

#[derive(Default)]
struct State {
    started: Vec<bool>,
    ended: Vec<bool>,
    /// Failed, or not run because of a failure.
    lost: Vec<bool>,
    failed: bool,
}
enum Next {
    Job(usize),
    Wait,
    End,
}
fn next(jobs: &[Job], state: &State) -> Next {
    if state.failed || state.started.iter().all(|started| *started) {
        return Next::End;
    }
    let running: Vec<Lane> = (0..jobs.len()).filter(|index| state.started[*index] && !state.ended[*index]).map(|index| jobs[index].lane).collect();
    if running.contains(&Lane::Alone) {
        return Next::Wait;
    }
    let mut waiting = (0..jobs.len()).filter(|index| !state.started[*index]);
    let ready = waiting.find(|index| jobs[*index].lane != Lane::Alone && jobs[*index].needs.iter().all(|need| state.ended[*need]));
    if let Some(index) = ready {
        return Next::Job(index);
    }
    let others = (0..jobs.len()).any(|index| jobs[index].lane != Lane::Alone && !state.ended[index]);
    match (0..jobs.len()).find(|index| !state.started[*index]) {
        Some(index) if !others => Next::Job(index),
        _ => Next::Wait,
    }
}
pub(super) struct Ran<T> {
    /// In the order they ended.
    pub(super) results: Vec<(String, Result<T>)>,
    /// The jobs that did not run because one they use failed.
    pub(super) skipped: Vec<String>,
}
/// Runs the jobs on `LANES` threads. After a failure the running jobs finish,
/// but no new one starts unless the run keeps going. It then still leaves out
/// what would run on the files of a failed job, so nothing passes on them.
pub(super) fn run<T: Send>(
    jobs: &[Job],
    keep_going: bool,
    work: impl Fn(&Job) -> Result<T> + Sync,
) -> Ran<T> {
    let none = || vec![false; jobs.len()];
    let state = Mutex::new(State { started: none(), ended: none(), lost: none(), failed: false });
    let changed = Condvar::new();
    let (results, skipped) = (Mutex::new(vec![]), Mutex::new(vec![]));
    std::thread::scope(|scope| {
        for _ in 0..LANES.min(jobs.len()) {
            scope.spawn(|| loop {
                let index = {
                    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                    loop {
                        match next(jobs, &state) {
                            Next::Job(index) => {
                                state.started[index] = true;
                                if !jobs[index].uses.iter().any(|used| state.lost[*used]) {
                                    break index;
                                }
                                state.ended[index] = true;
                                state.lost[index] = true;
                                skipped.lock().unwrap_or_else(PoisonError::into_inner).push(jobs[index].name().to_owned());
                                changed.notify_all();
                            }
                            Next::Wait => state = changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                            Next::End => return,
                        }
                    }
                };
                // A panic must not leave the others waiting for this job.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&jobs[index])))
                    .unwrap_or_else(|_| Err(format!("{} panicked in the build tool; see the message above.", jobs[index].name())));
                let failed = result.is_err();
                results.lock().unwrap_or_else(PoisonError::into_inner).push((jobs[index].name().to_owned(), result));
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                state.ended[index] = true;
                state.lost[index] = failed;
                state.failed |= failed && !keep_going;
                changed.notify_all();
            });
        }
    });
    Ran {
        results: results.into_inner().unwrap_or_else(PoisonError::into_inner),
        skipped: skipped.into_inner().unwrap_or_else(PoisonError::into_inner),
    }
}

/// The test executables in Cargo's JSON build messages.
fn test_executables(messages: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(messages)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| message["profile"]["test"] == true || message["target"]["kind"][0] == "example")
        .filter_map(|message| Some((message["target"]["name"].as_str()?.to_owned(), message["executable"].as_str()?.to_owned())))
        .collect()
}
/// Builds the programs of every step that runs one directly, and the unit
/// tests with test-tools, so that no step compiles beside a running test.
pub(super) fn build(site: Site, target: &str, steps: &[&Step]) -> Result<BTreeMap<String, String>> {
    let Site { root, lease, fixture, short_tmp } = site;
    // A build failure must not be explained by an older run's logs.
    remove_logs(root, PROGRAMS)?;
    let direct = || steps.iter().filter(|step| runs_directly(step));
    let mut tests: Vec<&str> = direct().filter_map(|step| test_target(step)).flat_map(|name| ["--test", name]).collect();
    for step in steps.iter().filter(|step| matches!(step.name.as_str(), "lib-test-tools" | "bins-test-tools")) {
        let unit = |index: &usize| step.arguments[*index] == "--lib" || step.arguments[*index] == "--bin" || step.arguments[index.saturating_sub(1)] == "--bin";
        tests.extend((0..step.arguments.len()).filter(unit).map(|index| step.arguments[index].as_str()));
    }
    // The UI example starts this fixture.
    let mut examples = vec!["--bin", "private-results-fixture"];
    let names: std::collections::BTreeSet<&str> = direct().filter_map(|step| example(step)).collect();
    examples.extend(names.iter().flat_map(|name| ["--example", name]));
    let mut output = vec![];
    for (command, selected) in [(&["test", "--no-run"][..], tests), (&["build"], examples)] {
        // Without a selection Cargo would build every target.
        if selected.is_empty() {
            continue;
        }
        let mut cargo = Command::new("cargo");
        cargo
            .args(command)
            .args(["--manifest-path", "rust-native/Cargo.toml", "--features", "test-tools", "--locked", "--offline"])
            .args(["--target", target, "--target-dir", TOOLS_TARGET, "--message-format=json-render-diagnostics"])
            .args(selected)
            .current_dir(root);
        sanitized(&mut cargo, root, lease, fixture, short_tmp)?;
        let logs = |stream: &str| log(&root.join(DIRECTORY).join(format!("{PROGRAMS}.{stream}")));
        let captured = process::capture_logged(cargo, Duration::from_secs(720), 64 * 1024 * 1024, Some((logs("stdout")?, logs("stderr")?)))
            .map_err(|error| format!("The test programs did not build, see {DIRECTORY}/{PROGRAMS}.stderr. {error}"))?;
        if !captured.status.success() {
            return Err(format!("The test programs did not build ({}); inspect {DIRECTORY}/{PROGRAMS}.stderr.", captured.status));
        }
        output.extend(captured.stdout);
    }
    Ok(test_executables(&output))
}
/// The command that does what the step's Cargo command does after building.
pub(super) fn program(step: &Step, programs: &BTreeMap<String, String>) -> Result<Vec<String>> {
    let name = test_target(step).or_else(|| example(step)).ok_or("This step names no program.")?;
    let mut command = vec![programs.get(name).ok_or_else(|| format!("Cargo built no program for {}.", step.name))?.clone()];
    let separator = step.arguments.iter().position(|argument| argument == "--").unwrap_or(step.arguments.len());
    // The words before `--` that are no option or its value are test filters.
    let mut words = step.arguments[2..separator].iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--locked" | "--offline" => (),
            "--manifest-path" | "--features" | "--test" | "--example" | "--target" | "--target-dir" => {
                words.next();
            }
            option if option.starts_with('-') => return Err(format!("{} has an unknown Cargo option: {option}", step.name)),
            filter => command.push(filter.to_owned()),
        }
    }
    command.extend(step.arguments.iter().skip(separator + 1).cloned());
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: &str = "aarch64-apple-darwin";
    fn named(name: &str, lane: Lane, needs: &[usize]) -> (Step, Lane, Vec<usize>) {
        (Step { name: name.into(), arguments: vec![], copies: vec![] }, lane, needs.to_vec())
    }
    fn jobs(steps: &[(Step, Lane, Vec<usize>)]) -> Vec<Job<'_>> {
        steps.iter().map(|(step, lane, needs)| Job { step: Some(step), lane: *lane, needs: needs.clone(), uses: needs.clone() }).collect()
    }
    #[test]
    fn every_step_gets_one_job_and_the_plan_can_finish() {
        let steps = matrix(TARGET).unwrap();
        let plan = plan(&steps.iter().collect::<Vec<_>>());
        assert_eq!(plan.len(), steps.len() + 1, "the matrix and the shared build");
        let ran = run(&plan, false, |_| Ok(())).results;
        assert_eq!(ran.len(), plan.len());
        let ended = |name: &str| ran.iter().position(|(ran, _)| ran == name).unwrap();
        for (one, two) in [
            ("rust-only-policy-build", "rust-only-policy"),
            ("clippy", PROGRAMS),
            ("clipboard-history-sdk-build", "settings-ui-process"),
            ("native-keyboard-process", "startup-process"),
            ("native-keyboard-process", "system-search-sdk"),
            ("native-keyboard-process", "item-binding-original-process"),
            ("remaining-workspace-sdk-build", "remaining-macos-process"),
            ("provider-sdk-build", "remaining-macos-process"),
            ("unit", "lib-test-tools"),
            ("unit", "cli-contract-process"),
            ("core-unit", "cli-contract-process"),
            ("provider-sdk-build", "hid-provider"),
            ("unit", "snippet-effects-host-process"),
            ("lib-test-tools", "native-keyboard-process"),
            ("bins-test-tools", "native-keyboard-process"),
            ("host-build", "system-search-tools-build"),
        ] {
            assert!(ended(one) < ended(two), "{one} before {two}");
        }
        for (name, _) in LONG {
            assert!(steps.iter().any(|step| step.name == *name), "{name} is no step");
        }
        for name in ALONE {
            assert!(steps.iter().any(|step| step.name == *name), "{name} is no step");
        }
    }
    #[test]
    fn a_step_beside_others_starts_no_cargo_that_replaces_their_binaries() {
        for step in matrix(TARGET).unwrap().iter().filter(|step| !lane(step).chain()) {
            let units = step.arguments.iter().any(|argument| argument == "--lib" || argument == "--bin");
            assert!(runs_directly(step) != units, "{}", step.name);
            assert!(step.copies.is_empty(), "{} binds an artifact, so it belongs in a chain", step.name);
        }
    }
    #[test]
    fn default_and_test_tools_builds_never_share_a_folder() {
        for step in matrix(TARGET).unwrap() {
            let has = |value: &str| step.arguments.iter().any(|argument| argument == value);
            assert_eq!(has(CORE_TARGET), has("rust/Cargo.toml"), "{}", step.name);
            if has("rust-native/Cargo.toml") && !has("clippy") && !has("--release") {
                assert_eq!(has(TOOLS_TARGET), has("test-tools"), "{}", step.name);
                assert_eq!(has(DEFAULT_TARGET), !has("test-tools"), "{}", step.name);
            }
        }
    }
    #[test]
    fn a_direct_run_keeps_the_filters_and_the_test_arguments() {
        let steps = matrix(TARGET).unwrap();
        let programs = BTreeMap::from([("startup_process", "/t/startup"), ("clipboard_pause_repair", "/t/pause"), ("ui_completion", "/t/ui")].map(|(name, path)| (name.to_owned(), path.to_owned())));
        let command = |name: &str| program(steps.iter().find(|step| step.name == name).unwrap(), &programs).unwrap();
        assert_eq!(command("startup-process"), ["/t/startup", "--test-threads=1"]);
        assert_eq!(command("settings-ui-process"), ["/t/ui", "--settings-only"]);
        assert_eq!(command("clipboard-pause-original"), ["/t/pause", "real_host_preserves_invalid_pause_and_requires_confirmed_explicit_resume", "--exact", "--test-threads=1"]);
        assert_eq!(command("benchmark-contract-1"), ["/t/startup", "benchmark_cli_contracts::real_rust_benchmark_ignores_external_configuration_with_500_commands", "--ignored", "--exact", "--test-threads=1"]);
        for step in steps.iter().filter(|step| runs_directly(step)) {
            let name = test_target(step).or_else(|| example(step)).unwrap();
            program(step, &BTreeMap::from([(name.to_owned(), "/t".to_owned())])).unwrap();
        }
    }
    #[test]
    fn cargo_messages_name_each_test_program() {
        let messages = [
            serde_json::json!({"reason":"compiler-artifact","target":{"name":"input_process","kind":["test"]},"profile":{"test":true},"executable":"/t/input"}),
            serde_json::json!({"reason":"compiler-artifact","target":{"name":"ui_completion","kind":["example"]},"profile":{"test":false},"executable":"/t/ui"}),
            serde_json::json!({"reason":"compiler-artifact","target":{"name":"ruycast-native","kind":["bin"]},"profile":{"test":false},"executable":"/t/host"}),
            serde_json::json!({"reason":"build-finished","success":true}),
        ]
        .map(|message| message.to_string())
        .join("\n");
        assert_eq!(test_executables(messages.as_bytes()), BTreeMap::from([("input_process", "/t/input"), ("ui_completion", "/t/ui")].map(|(name, path)| (name.to_owned(), path.to_owned()))));
    }
    #[test]
    fn after_a_failure_running_jobs_finish_and_none_starts_unless_it_keeps_going() {
        let steps: Vec<_> = (0..9).map(|index| named(&index.to_string(), Lane::Free, &[])).collect();
        let all = run(&jobs(&steps), true, |job| if job.name() == "1" { Err("failed".into()) } else { Ok(()) }).results;
        assert_eq!((all.len(), all.iter().filter(|(_, result)| result.is_err()).count()), (9, 1));
        let barrier = std::sync::Barrier::new(LANES);
        let release = std::sync::Barrier::new(LANES - 1);
        let failed = run(&jobs(&steps), false, |job| {
            // Only the first lanes meet, so a late start fails instead of hanging.
            if job.name().parse::<usize>().unwrap() >= LANES { return Ok(()); }
            barrier.wait();
            if job.name() == "1" { return Err("failed".into()); }
            release.wait();
            std::thread::sleep(Duration::from_secs(2));
            Ok(())
        }).results;
        assert_eq!(failed.len(), LANES, "the running jobs finish and no new one starts");
        assert_eq!(failed.iter().filter(|(_, result)| result.is_err()).count(), 1);
    }
    #[test]
    fn a_panic_is_a_failed_step_and_the_others_do_not_wait_for_it() {
        let steps = [named("panics", Lane::Free, &[]), named("uses it", Lane::Free, &[0]), named("another", Lane::Free, &[])];
        for keep_going in [false, true] {
            let ran = run(&jobs(&steps), keep_going, |job| if job.name() == "panics" { panic!("owned test panic") } else { Ok(()) });
            let failed: Vec<_> = ran.results.iter().filter_map(|(name, result)| Some((name.as_str(), result.as_ref().err()?.as_str()))).collect();
            assert_eq!(failed, [("panics", "panics panicked in the build tool; see the message above.")]);
            assert!(!ran.results.iter().any(|(name, _)| name == "uses it"));
        }
    }
    /// The steps that pass and those left out when `broken` fails.
    fn without(broken: &str) -> (Vec<String>, Vec<String>) {
        let steps = matrix(TARGET).unwrap();
        let ran = run(&plan(&steps.iter().collect::<Vec<_>>()), true, |job| if job.name() == broken { Err("failed".into()) } else { Ok(()) });
        assert_eq!(ran.results.len() + ran.skipped.len(), steps.len() + 1);
        (ran.results.into_iter().filter(|(_, result)| result.is_ok()).map(|(name, _)| name).collect(), ran.skipped)
    }
    #[test]
    fn a_run_that_keeps_going_passes_nothing_on_the_files_of_a_failed_step() {
        for (broken, unusable) in [
            ("headless-tools-build", &["cli-contract-process", "runtime-process", "settings-ui-process", "benchmark-contract-1"][..]),
            ("snippet-effects-sdk-build", &["snippet-effects-host-process"]),
            ("benchmark-driver-tools", &["benchmark-driver-process", "benchmark-contract-2"]),
            (PROGRAMS, &["runtime-process", "settings-ui-process", "clipboard-poll-benchmark-process", "cli-contract-process"]),
            ("native-keyboard-process", &["startup-process", "system-search-sdk", "item-binding-original-process"]),
            ("remaining-workspace-sdk-build", &["remaining-macos-process"]),
            ("provider-sdk-build", &["remaining-macos-process", "hid-provider", "workspace-provider"]),
            ("rust-only-policy-build", &["rust-only-policy", "unit"]),
        ] {
            let (passed, skipped) = without(broken);
            for name in unusable {
                assert!(skipped.iter().any(|skipped| skipped == name), "{name} uses {broken}");
                assert!(!passed.iter().any(|passed| passed == name), "{name} passed without {broken}");
            }
        }
        // A failure that leaves no file behind still shows every other result.
        for broken in ["clippy", "unit", "lib-test-tools", "look-process", "release-build"] {
            assert_eq!(without(broken).1, Vec::<String>::new(), "{broken}");
        }
        assert_eq!(without("native-keyboard-process").1.len(), 3);
    }
    #[test]
    fn a_chain_and_a_step_alone_never_overlap() {
        let mut steps: Vec<_> = (0..4).map(|index| named(&index.to_string(), Lane::Free, &[])).collect();
        steps.extend([named("alone", Lane::Alone, &[]), named("second", Lane::Alone, &[])]);
        let running = std::sync::atomic::AtomicUsize::new(0);
        let ran = run(&jobs(&steps), false, |job| {
            let beside = running.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(job.lane != Lane::Alone || beside == 0, "{} ran beside others", job.name());
            std::thread::sleep(Duration::from_millis(20));
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        assert!(ran.results.iter().all(|(_, result)| result.is_ok()));
        let steps = matrix(TARGET).unwrap();
        for job in plan(&steps.iter().collect::<Vec<_>>()).iter().enumerate().filter(|(_, job)| job.lane.chain()).map(|(index, _)| index).collect::<Vec<_>>().windows(2) {
            let plan = plan(&steps.iter().collect::<Vec<_>>());
            if plan[job[0]].lane == plan[job[1]].lane {
                assert!(plan[job[1]].needs.contains(&job[0]), "{} waits for {}", plan[job[1]].name(), plan[job[0]].name());
            }
        }
    }
}
