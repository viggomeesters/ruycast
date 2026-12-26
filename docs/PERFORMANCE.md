# Performance

## Budgets

| Check | Budget | Needs |
|---|---|---|
| Hotkey to launcher, p95 | 50 ms | 20 openings |
| Key to results, p95 | 16 ms, one frame at 60 Hz | 20 typed queries |
| Start of the process to searchable apps | 1,000 ms | the last start |
| Memory footprint | 120 MB, as Activity Monitor counts them | now |
| Processor while idle, median | 0.5% of one core | 3 idle stretches of 30 to 60 seconds |

The table is `BUDGETS` in `rust-native/src/performance_budget.rs`. Start is a single sample, often taken at login while other apps start too, so its limit is wide: about 0.1 seconds is normal, and 0.8 seconds was seen with seven copies starting at once.

## Check the running app

```sh
ruycast performance check
```

Each line says `pass`, `over budget` or `too few samples`. `NOT FINISHED` counts openings and queries that passed their limit and then got no duration, because the launcher was closed or the next key replaced the query. They do not fail the check: look at them when the number grows. The command exits 1 only when a line is over budget. It reads what the running app recorded in memory since its start, opens no window and sends nothing. Any use of Ruycast ends an idle stretch, and so do a copy, a snippet expansion, an open window, text recognition in images and a configuration change. Leave the Mac alone for a few minutes first. `ruycast performance summary` shows every stage, and `ruycast performance reset --confirm` clears all but the start time.

## Last measurement, 23 and 24 December 2026

On one Apple silicon Mac with macOS 26.6. The installed 0.9.0, before these changes, in daily use:

| Check | Result |
|---|---|
| Hotkey to launcher | median 27.6 ms, p95 44.6 ms (16 openings) |
| Key to results | median 7 ms, p95 12.7 ms, maximum 29.6 ms |
| Memory footprint | 88 MB |
| Processor while idle | 0.2–0.5% |

Background work, before and after polling was reduced, from isolated hidden hosts running side by side for three minutes:

| Host | Wakeups per second | Processor |
|---|---|---|
| No interface: app folders, configuration, Auto Quit off | 1.04 → 0.19 | 0.110% → 0.006% |
| Hidden interface, session unlocked | 3.07 → 2.62 | 0.44% → 0.44% |
| Hidden interface, screen locked or display asleep | 3.07 → 0.66 | 0.44% → 0.10% |
| Hidden interface, clipboard history paused | 3.08 → 0.16 | 0.32% → 0.016% |

The hidden interface runs fixture checks at every clipboard look, which cost most of its processor time; its app folder is empty. Read its rows as a comparison, not as the cost of the installed app. The locked pace was set by the fixture, not by locking a Mac. Sixteen warm starts took 90 to 145 ms.

What still looks at intervals: the clipboard, because macOS does not announce a copy (0.4 seconds, since a missed copy is worse than a wakeup; 2 seconds behind the lock screen or a sleeping display after 30 seconds without input; at once when another app comes forward or the history opens; not at all while history is off or paused), Auto Quit while an app counts down (2 seconds), keyboard health while Hyper or snippet keywords are on (2 seconds), and the runtime itself (10 seconds, or 3 while a window is open). App folders and configuration files are reported by macOS, with a slow check behind them. While you search for files, Ruycast asks at most once in three minutes, on a worker, whether Spotlight still finds new files; that takes about 40 milliseconds. Once an hour, and while its own file is missing, it also counts a part of the index, which takes less than a second.

These numbers cover software stages. They do not establish physical keyboard-to-display latency, energy use or a comparison with another launcher.

## Opening, 25 December 2026

Fourteen openings of the installed app in daily use had a median of 36 ms, and two took 60 ms ([#2123](https://github.com/viggomeesters/ruycast/issues/2123)). A hidden host with a profile of that size (about 390 commands, 160 apps, 200 copied items with long texts and images) shows where it went. Total per opening, median / p95 in ms, the range of three runs of 20 openings each, in alternating order. The table leaves out ordering the window, activating the app and real key focus, because a hidden host never does those:

| Opened | Before | After | After a pause of 15 seconds, median |
|---|---|---|---|
| Launcher | 6.8–9.0 / 8.0–10.2 | 6.8–8.5 / 8.0–9.4 | 9.6 → 8.1 |
| Launcher, after the clipboard history | 6.0–6.7 / 7.4–8.2 | 3.9–4.7 / 4.8–5.7 | 9.9 → 7.4 |
| Clipboard history, a long text first | 36–50 / 49–51 | 19–22 / 22–24 | 50.7 → 20.9 |
| Search Snippets, with its own shortcut | 45–50 / 51–53 | 9–11 / 11–12 | 49.5 → 11.8 |
| Search Files, with its own shortcut | 46–49 / 52–54 | 11–13 / 12–15 | 51.1 → 13.1 |

After pauses of two minutes, with only that one thing opened (8 openings each, no other build running), the launcher took 2.8 / 8.2 ms and the clipboard history 15.3 / 16.5 ms. The old version was not measured that way.

- **Writing before showing: 36 ms.** A view that a command opens wrote the command log twice and the usage once before it was published, and every write waits for the disk. The files now follow after the view is published; the use counts at once in memory, so that the rows do not move under a click.
- **All commands indexed again: 3 ms, 5 to 6 after a pause.** The clipboard history took the place of the prepared commands, so the next launcher made them again. In daily use this was 9 to 10 ms after each use of the clipboard history. They are now kept aside.
- **A long text without line breaks: about 20 ms.** The preview laid out the whole paragraph before anything showed. The window now opens with the first 4,000 characters; the rest follows 0.3 seconds later, or at once for whoever clicks in it, selects it or has VoiceOver read it.
- **The width of the same buttons, measured over and over: about 1 ms.**

Two changes concern what a hidden window cannot do, so only the installed app can show their gain. The closed launcher is prepared after every way of closing it, not only after Escape: of those fourteen openings two found it ready, and those spent 1.4 and 3.2 ms on ordering the window where the others spent 2.5 to 15.5. It is also given back the size of the last opening, and the clipboard history, text history and other lists with the search field can use it too. Whether the window is on the active Space is still asked once, when the prepared window is reused, but no longer a second time after the search field has the keyboard; that second question waited up to 11 ms for the window server. A prepared window that is reused is ordered in front again, because another window of the same level, such as the webcam, may have come before it; `launcher.raise` shows what that costs.

Forms and script results do not use the prepared window, because they place the keyboard focus without the check and the second attempt that the search field gets. They first take that window off the screen, and `launcher.parkedFallback` in `ruycast performance summary` shows how often and how long.

Memory of that host after 100 openings one after another was 64 to 65 MB before and 67 to 82 MB after, with pauses 62 and 51 MB, and per kind of opening 6 to 9 MB less; after 600 openings it was 71 MB. It varies that much between runs and does not grow.

Tried without a gain: a higher quality of service for the runtime thread. It made no difference on a quiet Mac, saved less than 1 ms on a fully loaded one, and let a stopping app close a connection before its reply was written.

Measure it again with a release build:

```sh
cargo build --release --locked --manifest-path rust-native/Cargo.toml --features test-tools --example keyboard-host
OPENING_ROUNDS=20 OPENING_PAUSE=15 cargo test --release --locked --manifest-path rust-native/Cargo.toml \
  --features test-tools --test native_keyboard_process -- --ignored --nocapture openings_by_phase
```

`OPENING_KIND` picks kinds, such as `Clipboard` or `Launcher,Clipboard`; a name that does not exist is refused. `LauncherAfterClipboard` opens the clipboard history first, without measuring it. In the output `request` is what happens before the view is made, `view` making and publishing it, `rows` everything that brings the screen in line. The host needs the environment of the other process tests: `RUYCAST_TEST_CLI` and `RUYCAST_NATIVE_TEST_FIXTURE_DIR`.

# History and tools

Everything below describes earlier campaigns and the tools they used.

## Performance probes and limits

The full Swift-comparison/F1 campaign ended on 10 November 2026. It is not a current issue or release gate. Run focused behavior checks for each change; when a task needs performance evidence, use the Rust passive sampler or isolated host driver below with a short, explicitly chosen duration.

The Rust probes measure software and process behavior. They do not establish physical keyboard-to-display latency, energy use, a Raycast comparison, or a repository-wide Rust performance gain. The measurements later in this document describe historical Swift-host revisions and remain historical evidence.

Script cleanup retains its bounded signal schedule before reaping the process-group leader. The owned `closed_pipes_do_not_prove_term_resistant_descendant_is_gone` process test demonstrates why EOF is not enough to end cleanup: a ready descendant can ignore TERM while both output pipes are closed. A control confirms that the descendant otherwise continues; the protected run checks kernel lock release and absence of its side effect. This does not prove every descendant or scheduler case, nor a hard deadline for kernel reap. See [#1933](https://github.com/viggomeesters/ruycast/issues/1933) for the latency investigation.

The campaign's runner, dataset validator and app endpoint are no longer in the tree; Git history before issue #2072 keeps them.

## Historical measurements and commands

Ruycast uses a cached Rust search index, materialized command/process results, background clipboard work and bounded icon requests. Local measurements are model/native-fixture measurements; they do not establish physical keyboard-to-display latency or a comparison against Raycast.

## Host duration-probe validity

`ruycast-build benchmark-host` verifies the isolated profile and a known search result after its idle observation, then requires an acknowledged quit and zero exit without forced cleanup. Success is written only after those checks. Failed operations write `ok: false` with the phase, error and cleanup result. A zero exit after termination is still forced cleanup, not graceful shutdown.

Init-config, CLI and counter-probe child calls have a five-second timeout by default (`--operation-timeout`). Each socket RPC has one deadline across connect, send and all receive chunks; a partial response cannot renew it. Graceful exit, termination and kill/reap waits are separately bounded. Phase durations must be finite and nonnegative; sample counts and the operation timeout must be positive. Configured active/idle durations exclude startup, CLI sampling and cleanup overhead. This is a controlled fixture driver, not a guarantee against every OS-level process failure.

The result separates `idleEndpoint`, `coldShutdowns` and `finalShutdown` from the resource observations. Failure receipts retain collected phase samples and completed-request counts with an explicit phase-completion flag. These checks prove endpoint responsiveness and observed shutdown for that isolated run. They do not prove physical presentation, real pasteboard-provider recovery, sleep/wake, display transitions or universal leak freedom.

The older driver could force-terminate fixture hosts yet exit zero with `ok: true`; an isolated reproduction demonstrates this measurement false positive, not a production Ruycast hang. Previously collected OS resource observations retain their stated scope, but cannot establish idle-endpoint or graceful-shutdown acceptance. Tests exercise responding, hanging, partial-response and termination-resistant children inside exclusive temporary process groups.

## Rust probe commands

```sh
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- disk-status --repo "$PWD"
```

Check the disk budget before a producer build. The Rust passive sampler observes an explicitly selected PID; it never launches a host. A short 60-second sample can be started with:

```sh
cargo build --locked --manifest-path rust-native/Cargo.toml --features test-tools --release --bin perf-probe
rust-native/.build/release/perf-probe --self-check
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml \
  --target-dir .build/delivery-tools --bin ruycast-build -- sample-performance \
  --pid PID --seconds 60 \
  --probe "$PWD/rust-native/.build/release/perf-probe" \
  --out "$PWD/.build/performance/passive-short.json" --label local-host-short
```

`benchmark-host` runs an isolated headless host/CLI fixture. Explicit 60-second active and idle windows keep a local probe bounded; cold starts and CLI calls add time. It does not test hotkeys, app discovery or visible presentation.

```sh
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml \
  --target-dir .build/delivery-tools --bin ruycast-build -- benchmark-host \
  --host "$PWD/.build/full-rust-release/native/aarch64-apple-darwin/release/ruycast-native" \
  --cli "$PWD/.build/full-rust-release/core/aarch64-apple-darwin/release/ruycast" \
  --probe "$PWD/rust-native/.build/release/perf-probe" \
  --active-seconds 60 --idle-seconds 60 --cold-starts 3 --samples 20 \
  --out "$PWD/.build/performance/benchmark-short.json"
```

## Measuring an installed build

Record the app version and bundle build number, macOS version and build, hardware model, memory, power source, and host, CLI and probe SHA-256 hashes. Run one sampling phase at a time. Note foreground workloads, system load and any events that affect the interval. Choose the duration and workload before collecting data. Keep the raw samples with their summary.

1. **Passive native resources.** Get the running PID with `ruycast status` and confirm `headless: false`. Verify that its executable is the installed host. Record its process start time, run `sample-performance`, and verify the executable, PID and start time again. Keep only the relevant status metadata. Use the sample count and elapsed interval to report CPU, physical footprint at start/end and maximum sampled footprint, wakeups and I/O. Describe an uncontrolled window as ordinary usage. Use a controlled idle or active label only when the workload was observed or coordinated.
2. **Controlled resources and software response.** Use `benchmark-host` with the absolute executable paths inside the installed bundle. Unset both `RUYCAST_CONFIG_DIR` and `RUSTCAST_CONFIG_DIR`. Keep the live app separate from the disposable headless host. Record the cold process-to-ready values, warm CLI status and search timings, active request count, and separate active and idle resource summaries. Preserve the driver’s sample counts and percentile convention. Verify the known result after idle and the graceful shutdown records for every owned host.
3. **Offscreen native rendering.** Run the installed host with `--check-profile-native OUTPUT dark 760 QUERY` using a new owned profile set through `RUYCAST_HOME` and a synthetic catalog. Unset both configuration overrides. Use a new output PNG for each process. Record wall time from launch to exit and verify `windowShown: false`, `externalExecution: false`, and the expected selected command. This route measures AppKit setup, query, layout and PNG output together. Each launch is a fresh process with ordinary OS caches.
4. **Visible launcher interaction.** With the owner’s agreement, have them perform the input. Start each trial with the launcher closed and keep the display, refresh rate, Space and wait between trials fixed. Record the chosen key-travel marker and the first frame with identifiable launcher content in the same fixed-frame-rate capture. Report frame uncertainty, missed openings and the count of first and later openings. Keep those timings separate from the software stages in `ruycast performance summary`. The first visible opening is counted once per process. Use before-and-after summaries for cumulative count changes. The percentiles describe rolling samples and cannot be differenced. Use a session-scoped trace for software timing during a dedicated session. Coordinate any live app restart or shutdown separately, and verify the resulting process state.

Report p50, p95, maximum and sample count for each latency set. Name the percentile convention. Retain individual observations for manually timed trials and state which measurements could be performed.

## Historical measurement contract

Release comparisons use500,1000,5000 and 10000 commands, fixed queries/seed,200 approximately8kB clipboard items,1000 synthetic processes, a960k-pixel image and a native Finder icon. Paired baseline/current runs alternate on the same Apple M4 Mac with16GiB RAM, on mains power. Counts and timings are fixtures, not personal usage data.

Durations use a monotonic clock. Per-stage results report sample count, median, p95, maximum, and p99 only for at least1000 observations. Clipboard publication timing waits for the completed asynchronous filter; enqueue timing is reported separately. Image/preview runs have fewer samples and are exploratory. OS caches are not forcibly flushed. Builds and aggressive UI stress are excluded from the paired timing window.

Process CPU counters are Mach-time values in [Apple's XNU implementation](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/kern/task.c). The probe converts them with `mach_timebase_info` using a128-bit intermediate. Its four-thread calibration compares against `getrusage`; the observed125/3 timebase must not be mistaken for1:1 nanoseconds. Physical footprint, resident bytes, wakeups and disk counters remain separate metrics.

## Changes that matter

- Ordinary command typing no longer filters clipboard history. Clipboard queries use one active and one latest pending background filter, preserving Unicode matching and discarding stale publications.
- PNG conversion, Rust retention, history writes and asset cleanup run on one clipboard worker. Only immutable pasteboard snapshots cross from the main thread. Imports/deletes/settings changes transact against the latest saved history; clear prevents old captures reappearing.
- Process ordering is rebuilt when data or sort changes, rather than during every result/selection read. PID/start-time selection checks remain intact.
- A coalescing directory watcher and metadata fallback replace repeated full config reads. Unrelated profile writes do not reread config bytes. Invalid edits retain the working configuration.
- Native icons and source labels have bounded caches and short refresh windows. Website work is limited to64 outstanding origins/four active fetches, with1024 retry entries. A failed fetch releases capacity and refreshes waiting visible rows.
- CLI workers are capped at16 clients with read/write timeouts. Bulk clipboard filtering/encoding runs from an immutable snapshot off the main thread.

Named-pasteboard and isolated-profile checks cover accepted capture followed by import, delete, settings reload and clear before main-thread publication; restart; image persistence; cleanup failure;1000 rapidly changing queries; Unicode parity; selected identity; atomic/in-place config edits; invalid recovery; and unchanged-file reads. Monitor cancellation checks use1000 start/stop cycles and the ordinary resource suite checks sampling stops when closed.

## Known measurement limits

The current 10,000-cycle native gate checks settled growth and the 1,000/5,000/10,000 checkpoints against a 10 MiB ceiling. It is a bounded regression test, not a proof of leak freedom. The earlier roughly 39 MiB result belongs to the initial round below; the follow-up identifies and repairs the native container lifecycle involved.

Full Xcode/Instruments was unavailable on the measurement host. Physical hotkey/focus/frame latency, Energy traces, secure-entry/sleep/wake behavior, battery-versus-mains comparison and a separate-session Raycast comparison remain unmeasured. This follow-up was explicitly limited to background measurements. Hidden native rendering and headless readiness do not establish physical presentation latency. Pasteboard providers, icon misses and external apps can introduce platform-owned delays.

See Apple's [Instruments tutorials](https://developer.apple.com/tutorials/instruments) and [hang investigation guide](https://developer.apple.com/documentation/xcode/understanding-hangs-in-your-app) for the full desktop profiling route.

## Initial measured round — 0.6.1, 25 October 2026

Three alternating release pairs on one M4 Mac reduced command typing with10,000 commands plus200 long clipboard entries from p95 **15.1–15.4 ms to4.0–4.1 ms**. Reading1000 process results fell from about10.9 ms to0.0011 ms by reusing materialized order. Clipboard enqueue work is below0.01 ms; completed filtering still takes about14 ms on the worker. Moving work is not eliminating it.

| Proposed budget | Assessment | Evidence / boundary |
|---|---|---|
| Warm open | not measured | Physical hotkey → presented frame was not measured. |
| Typing/arrows | not measured | Model and hidden-native behavior covered; presentation latency and main-thread traces remain open. |
| Model search | achieved | 500 commands p95 ~0.23 ms; 5000 ~2.1 ms, three paired release runs. |
| Cold host + hotkey ready | not measured | 30 headless starts cover RPC readiness only, not hotkeys/discovery. |
| Clipboard preview | not measured | Decode fixture ~15 ms; selection-to-visible and repeated-image cache budgets unmeasured. |
| Idle CPU/wakeups | achieved within observed scope | Headless600 s:0.068% of one core,1.54 interrupt wakeups/s. Installed0.6.1 personal profile600 s:0.097%,2.08/s. |
| Idle I/O | partially measured | Unchanged config/history tests pass. OS counters include delayed analytics flush; no claim of zero process I/O. |
| Personal-profile footprint | achieved within passive observation | Installed0.6.1,343commands:55.7→55.9 MiB, max56.0 MiB over600 s; no writes observed. |
| Long-lived growth | not achieved | 1000-cycle gate passes; 10000 hidden-native cycles retain ~38.9 MiB. Model-only5000-cycle growth ~0.23 MiB. |
| System Monitor overhead | not measured | Cancellation/lifecycle tested; isolated extra CPU and30-minute visible-open run remain open. |
| Warm CLI | achieved | 1000 status and search RPC subprocess samples within50 ms p95; noisy runs do not support a relative speed claim. |
| Correctness | achieved within tested scope | Isolated capture/config races, stale searches, selected identity, bounded resources and fake process effects pass. Live secure-entry/sleep/wake not remeasured. |

The first investigation and improvement round is complete. The full desktop acceptance is open: the native stress growth and unmeasured rows above are explicit follow-up work, rather than successful measurements.

The installed0.6.1 performance build retained the same binary throughout its600-second passive sample. The later0.6.2 source preview adds neutral defaults and packaging provenance; it is not a second full desktop timing run. Passive observation does not prove that every timer or external clipboard provider is idle.

## Background acceptance follow-up — 0.7.2, 25 October 2026

Repeating the old 0.7.0 native fixture retained **34.88 MiB** across 10,000 mode/search/action cycles. macOS heap and allocation-history samples identified growing `NSKeyValueDependency` / `NSKeyValueDependencyContext` bookkeeping through AppKit control/view attachment and SwiftUI display-list updates. A custom button style and a replacement text view did not solve the problem and were discarded.

The launcher now creates its native command and clipboard hosting containers once, keeps them attached, and switches visibility. Hidden command typing does not invalidate the clipboard subtree; history changes still reconcile deleted items. Leaving clipboard mode cancels image work, generation tokens reject delayed results, and preview ownership includes the clip identity. Metadata from cancelled or failed decodes is not presented as current.

The final-logic release fixture settled at **+1.52 MiB** over 10,000 cycles (42.74 → 44.25 MiB). Checkpoints at 1,000/5,000/10,000 cycles stayed within the 10 MiB gate. An independent build of the exported public source repeated the gate at **+5.34 MiB**; both final-logic builds passed every checkpoint. Another earlier persistent-container run settled below its starting footprint; allocator variation is why the gate uses a ceiling rather than requiring negative growth. The fixture also verifies container identity, a hidden panel and 1,000 monitor start/stop cancellation cycles. These are same-data hidden native results, not physical launcher-open timing or a universal leak claim.

An isolated offscreen CPU chart ran for 30 minutes at its ordinary two-second interval, rendering 901 frames. Independent `getrusage` counters measured 0.679% of one core while active and **0.535 percentage points extra CPU** versus the mean of one-minute idle windows before and after. Peak physical footprint was 19.08 MiB; history stayed at 60 samples and no new sample arrived after stop. This does not measure display presentation, battery power or external pasteboard providers.

The compatible frozen headless base completed **30 minutes active + 60 minutes idle**: 31,131 active requests, then 0.086% of one core and 1.542 interrupt wakeups/s while idle. Its idle footprint peaked at 41.80 MiB and ended at 31.75 MiB; it did not remain at one fixed size. This binary was frozen before the native lifecycle and snippet fixes, so it is a headless reference run rather than an exact final-app soak. A separate final-logic build completed two active minutes and **60 idle minutes**: idle 0.087% of one core, 1.540 interrupt wakeups/s, maximum 43.56 MiB footprint and 43.06 → 40.72 MiB start/end. This frozen fixture still carries the 0.7.1 label; every production source matches 0.7.2 after normalizing only the three version literals. Both host and CLI hashes were independently verified unchanged. No native UI logic differs.

The exact 0.7.2 executable completed two active minutes and ten idle minutes: idle 0.075% of one core, 1.548 interrupt wakeups/s, maximum 41.93 MiB footprint. Across 30 cold starts, headless RPC readiness was p95 121.9 ms; 1,000 subprocess samples per operation gave warm status/search p95 3.18/3.07 ms. These are absolute budget observations, not an alternating paired CLI speed comparison. Delayed analytics flushes and OS I/O are included; no zero-I/O claim is made.

A separate ten-minute passive observation of the installed 0.7.2 personal profile (343 commands, keyboard/snippet services enabled) averaged 0.226% of one core and 2.643 interrupt wakeups/s. Footprint moved from 57.63 to 58.00 MiB, maximum 58.05 MiB. Ordinary user activity was allowed; this is not an enforced idle session. The executable and PID were unchanged throughout. The host was an M4 with 16 GB; a mid-run environment observation reported battery power and no recorded thermal warning, without establishing a controlled battery comparison.

The selected background acceptance is complete. Physical hotkey/focus/frame latency, Energy/battery and a live Raycast comparison remain unmeasured by explicit scope choice; they are not successful measurements.

Longer background probes are opt-in:

The historical Swift-host comparison used the pre-migration Python runner. That runner has been retired; the current Rust driver accepts the Rust native host contract described above. Historical measurements remain historical and cannot be recreated with the current command. Use frozen copies of binaries for long probes. The probe never opens the launcher, installs global input hooks or uses the general clipboard. Do not substitute these numbers for the deliberately excluded physical latency, battery and Raycast practice checks.

## Interaction stages (0.7.13)

`ruycast performance` reports bounded in-memory software timings (last256 durations per fixed stage, count, cancellations, p50/p95/max). `ruycast performance reset --confirm` clears them. No query text, command identifiers, snippet bodies or clipboard data is recorded or written. Signposts use only fixed stage names in `nl.viggomeesters.ruycast/Interaction` and can be inspected with Instruments.

`menu.health` and its trigger stages measure the AppKit-thread Accessibility and Input Monitoring preflights. Running-app changes enter through the workspace running-apps observation and appear under `menu.health.state`; the old launch and terminate notification stages remain in the trace schema for historical comparisons. `menu.health.raycast` measures the separate cached-result check; `menu.health.raycastLookup` measures the actual running-app lookup on the worker. While that lookup is pending the status item shows a neutral checking state unless a previously confirmed conflict still requires attention; a lookup still unanswered after 15 seconds is shown as needing attention rather than checking indefinitely. These are independent samples, so a reset between phases can leave a cache sample without its earlier preflight sample. They do not establish physical display latency.

- `hotkey.handler`: handler delivery to callback return; excludes hardware/OS delivery before the handler.
- `hotkey.queue`: elapsed time from the registered shortcut callback to the runtime handler for a valid launcher shortcut, including toggling it closed.
- `open.ready`: show request through the queued native focus request; excludes compositor/display presentation. Closing or superseding an open cancels the interval.
- `open.publish`, `open.mainQueue` and `open.appKit`: show request to model publication, publication to AppKit processing, and AppKit processing through the field focus request. These stages help locate delay in the same software path as `open.ready`. A completed earlier phase may still appear when the opening is later cancelled.
- AppKit substeps: `open.layout` applies the model and window geometry, `open.reconcile` prepares the views, `open.keyWindow` measures AppKit making the window key and ordering it front, `open.activate` measures app activation, and `open.focus` measures the explicit responder request. Hidden fixtures skip window ordering and activation.
- Native work around launcher openings: `menu.health` measures visible menu-bar permission and app checks, `launcher.outsideMonitors` measures outside-click monitor registration. The `launcher.makeKey` and `launcher.orderFront` timings measure the AppKit requests for keyboard focus and front ordering. Use matching signpost timestamps to find them inside `open.keyWindow`. The `launcher.becomeKey` callback can itself be nested inside `launcher.makeKey`, so use interval boundaries to avoid counting it twice. These timings cover the Rust panel overrides when AppKit calls them. Hidden fixtures skip these system calls.
- The ordinary launcher prepares its window after startup and 0.75 seconds after it closes, however it was closed. While closed, the prepared window is transparent and cannot take focus or mouse input. A subsequent open can reuse its order on the active Space. Ruycast uses the ordinary AppKit ordering path when the window cannot be reused, including when the Space or search focus check fails. Escape still orders the window out before delayed preparation.
- `input.model`: native text-field delegate through synchronous model publication.
- `search.model`: the shared Rust catalog/index search and local result projection.
- `host.drawCallback`: native palette hosting-view draw hook. Offscreen `cacheDisplay` fixtures invoke it; zero means this sample observed no callback, not that no presentation occurred.
- `input.reconcile`: latest input applied by its owning Rust native field. Another field cannot complete it; superseding input, hide or field teardown cancels it. This is field reconciliation, not result drawing, compositor work or physical presentation.

The Rust `interaction-trace-process` route in `rust-native/examples/ui_completion.rs` drives 100 updates through a retained native search field, requires reconciliation before each offscreen capture, and checks a real host draw per cycle. It also checks hidden-window state, trace privacy, and cancellation after the palette closes. `rust-native/src/performance_trace.rs` tests bounded samples, field ownership, cancellation, reset identity, and active-span limits. These are software and offscreen-host checks; they do not prove physical desktop input, visible presentation, or key-to-screen latency. Launcher recency and argument privacy are checked by `execution_native_process::only_real_launcher_success_writes_recency_without_argument_text`.


## 0.7.14: typed search transfer

The indexed Swift path now receives native integer indices in a caller-owned, catalog-bounded buffer, avoiding JSON encoding in Rust and string/data/JSON decoding in Swift on every query. Matching, ordering, scope filtering and CLI limits are unchanged; the buffer is local to the synchronous call.

Six alternating release runs on the same Apple M4 Mac (baseline, candidate, candidate, baseline, baseline, candidate), without concurrent agent builds, produced these medians of per-run model p95:

| Commands | 0.7.13 baseline | 0.7.14 candidate | Reduction |
| --- | --- | --- | --- |
| 500 | 0.237 ms | 0.148 ms | 37.5% |
| 1,000 | 0.456 ms | 0.278 ms | 39.0% |
| 5,000 | 2.206 ms | 1.350 ms | 38.8% |
| 10,000 | 4.382 ms | 2.768 ms | 36.8% |

These are deterministic model fixtures with 1,000 samples per catalog per run, including empty queries. They establish a local model-cost reduction, not physical keyboard-to-display speed or a comparison with another launcher. The frozen baseline binary SHA-256 is `759699fe3081d8f23728f10beae8695de79c86a1cc30eaa84a97979cec7cdb0a`; candidate `89783a47474cf7ed5fc88e380ed4fc89483b935b2a077b54a3725d11f8944cca`.


## 0.7.15: search quality acceptance

Word-prefix, initials and subsequence matching share the existing Rust index and typed result boundary. Exact alias/ID priority is preserved even when a lower relevance match was used recently; exact titles also precede title prefixes. Tests cover these cases, Unicode/NUL parity, bounded metadata/retention/reset and hidden host execution proving only successful launcher selections train recency. Disabled and removed commands remain absent.

The model benchmark retains the original catalog/query matrix and adds a separate 10,000-command search with 512 recent choices. The original P2 figures compare 0.7.13 against 0.7.14; they must not be presented as a speed claim for the later, broader matching algorithm. Physical hotkey-to-display acceptance remains separate from these software fixtures.


## 0.7.16: correct the live measurement boundary

The visible acceptance attempt exposed a measurement gap: input.model recorded events while the NSHostingView draw override remained unused. The original 0.7.13–0.7.15 `input.draw`/`native.draw` counters therefore do not prove a live draw or result-presentation boundary. Schema 2 replaces them with the precisely limited stages above. The input endpoint now runs after the actual field binding is applied in updateNSView; it is independent of offscreen captures. Field teardown cancels pending work before an object address can be reused.

The launcher window was observed through accessibility, but the computer-use bridge repeatedly timed out or reported no available window. Visible typing/arrows/close acceptance is still open; no desktop keys were posted by the agent. This is separate from the successful hidden delegate/reconciliation tests and model/lifecycle budgets.


### Clipboard measurement correction (0.8.2)

The original completion wait inspected stored properties through Mirror. In 0.8.1, clipboardSearchBusy became a computed forwarding property, so that wait no longer waited. Earlier `clipboardSearch200x8kB` results for that architecture must not be interpreted as completed-filter latency. The independent `clipboardSearchEnqueue200x8kB` metric remains valid. Measurement version2 reads the state directly and fails if publication exceeds five seconds. Do not compare completed-filter results across these harness versions; retain enqueue comparisons separately.

## Size and idle cost experiments (0.8.3)

The release decision compares ordinary and trained search tails, executable bytes, new-process readiness, real CLI status/search, and headless CPU/wakeups/footprint/I/O. Exact compiler arguments, toolchains, environment overrides and prepared executable hashes are recorded in the build receipt. Source-build artifacts and locally signed installed artifacts are compared separately.

The initial matrix used two reversed-order runs per variant with the same corrected completion harness: default optimization, symbol stripping, Swift-wide `-Osize`, Rust thin LTO, and their combination. Removing debug and local symbol entries reduced the unchanged 0.8.2 host from 8,010,296 to 3,867,992 bytes while all 37 backed code/data sections stayed identical. The original executable and matching dSYM are retained privately for diagnostics.

Swift-wide size optimization was rejected: ordinary 10k-command model p95 increased from 2.2195415 to 2.4931665ms in that exploratory matrix. The selected arrangement keeps portable models/core speed-optimized and makes only the native UI target size-optimized. Pure empty-query projection preserves stable usage-count ties, filters/limits and catalog order. An empty query can retain the immutable catalog directly; with no usage history, projection skips sorting. Rust thin LTO uses one codegen unit and explicitly keeps unwind/panic containment.

The release preparation handles independently cached Cargo/SwiftPM outputs per artifact, preserving the original diagnostics of an unchanged executable. A durable preparation intent restores an interrupted pair before compilation; known hashes, matching UUIDs/dSYM and code/data-section parity are required. Real Mach-O fixture tests cover only-host/only-CLI relinks, second-replacement failure, rollback/retry and recovery without the in-memory handler. Build and install share the exclusive artifact lock.

Final confirmation uses three alternating model runs per variant. Host observations use ABBA order, 30 new-process starts and 1000 actual CLI samples per run, plus explicitly bounded 30-second active/idle windows. File caches are not flushed: process-cold readiness is not a disk-cold claim. The headless fixture has 500 commands and 200 clipboard records, no visible UI, global input, app discovery or general pasteboard access. Short counter windows do not establish long-session idle behavior or physical energy use. See the [0.8.3 release measurements](https://github.com/viggomeesters/ruycast/releases/tag/v0.8.3) for final results and tradeoffs.


## Remaining search and CLI costs (0.8.4)

The immutable Rust index prepares a stable numeric title/catalog order once. Queries compare this order only after relevance and recency tie, and determine the lowercased Unicode scalar-length threshold once rather than for every entry. The query sorter remains stable. Exactly equal titles retain catalog order; recency still precedes title order. No match classes, scope, limits or UI input handling changed.

Six alternating frozen release runs (baseline, candidate, candidate, baseline, baseline, candidate), 1,000 observations per catalog/run on the same Apple M4, produced these medians of per-run model p95. This is the complete Swift/Rust model fixture, separate from the narrower kernel experiment.

| Commands | 0.8.3 p95 | 0.8.4 p95 | Reduction |
| --- | --- | --- | --- |
| 500 | 0.068625 ms | 0.066666 ms | 2.9% |
| 1,000 | 0.124708 ms | 0.118291 ms | 5.1% |
| 5,000 | 0.603083 ms | 0.566375 ms | 6.1% |
| 10,000 | 1.205500 ms | 1.122500 ms | 6.9% |

The 10k per-run p95 ranges were 1.189166–1.257791 ms and 1.122500–1.131208 ms. With 512 recent choices, median per-run p95 fell from 0.566334 to 0.483250 ms (14.7%). The smallest catalogs overlap between runs, so the small deltas there have weaker evidence. All six fixture checksums matched. A separate differential fixture compared 1,200 complete ordered results across 12 catalogs, 600 entries each, four recency profiles and 25 Unicode/whitespace/alias/keyword queries. Permanent checks cover large title ties, recency, exact-alias precedence and Unicode lowercase expansion.

The tradeoff is one native word per indexed entry: 8 bytes on supported 64-bit Macs, or 80,000 bytes at 10k, plus temporary construction sorting storage. Forty alternating kernel-construction observations per variant gave median baseline/candidate 0.154854/0.164187 ms at 343 entries and 4.504500/4.898375 ms at 10k. This is a cold catalog/update cost, not a cost on every keystroke, and not a claim about whole-process resident memory.

Only the CLI adapter is built with `cargo rustc --bin ruycast -- -C opt-level=s`; the shared library retains the ordinary speed profile, thin LTO, one codegen unit and unwind containment. Prepared executables total 4,153,168 → 4,125,328 bytes (27,840 bytes / 0.67% smaller): host 3,379,608 → 3,396,408; CLI 773,560 → 728,920. These are source-build bytes before installation signing, with behavioral check code included.

Rejected experiments: replacing the hot stable sort with an unstable sort and explicit index tiebreaker increased host bytes and did not improve the full model's 10k tail. Optimizing the entire root Rust package for size made the selected kernel p95 0.458521 → 0.626979 ms (36.7% slower, six alternating runs); the CLI-only boundary avoids that shared-kernel regression. No new dependency or runtime cache was added.

Control-server startup now commits lock/socket ownership only after bind and listen succeed. Failure closes local descriptors and releases the instance lock; it does not leave a half-started object that requires stop before retry. Real Unix-socket checks cover lock contention, preservation of the active owner's socket, a bind failure on an occupied directory path, and subsequent same-instance recovery without explicit stop. The targeted fixture fails against the old code and passes against the candidate. Arbitrary preexisting-path handling and active-client cancellation are unchanged; this does not claim every possible OS socket failure was injected.

Four ABBA headless runs compared the frozen 0.8.3 pair with the selected 0.8.4 host and compact CLI. Each run used 30 fresh process starts, 1,000 real status subprocesses, 1,000 real search subprocesses, 15 active seconds and 30 idle seconds. Cold-ready p95 ranges overlapped: baseline 139.820–141.153 ms, candidate 135.551–141.904 ms. Status p95 ranged 10.177–12.674 versus 12.751–16.093 ms; search p95 2.243–2.905 versus 2.571–3.053 ms, all below the existing 50 ms budget. These noisy ranges do not establish a universal CLI speedup. A same-host, alternating-per-call CLI-only comparison separately checks the compiler boundary.

Idle interrupt wakeups stayed about 0.300/s in both variants. Idle CPU ranged 0.005–0.014% versus 0.008–0.009% of one core. End footprint was 14.860–15.360 versus 15.594–16.454 MiB; no resident-memory saving is claimed. Short windows, normal OS caches and process-cold readiness are not long-session idle, disk-cold, physical presentation or energy measurements. No global keys, visible window, general pasteboard, personal configuration or real process termination were used by these fixtures.

The final compiler-only check kept one canonical candidate host running and alternated speed/size CLI order on every call, with 1,000 retained observations per operation/variant. Status median/p95 was 9.409979/10.580250 ms versus 9.413646/10.652917 ms; search 2.118313/2.386750 versus 2.122542/2.378084 ms. These differences are within ordinary variation, supporting the size boundary without a CLI latency improvement claim. Canonical status maxima were 18.641/28.549 ms. An earlier prototype check observed 59.771/95.159 ms maxima, so p95 compliance is not a guarantee that every call stays below 50 ms.

The frozen ABBA CLI prototype and canonical build have identical hashes for all 14 backed Mach-O code/data sections. Their linker/signing metadata and UUID differ; the canonical executable is 8 bytes smaller. Full-model observations use the exact canonical host; the final compiler-only CLI comparison uses the exact canonical CLI. The prototype and canonical hashes remain separately recorded, and the source-build byte totals above use canonical filenames.

Final local validation passed Rust and Swift core/concurrency checks and 85 Python tests (one optional private-adapter test skipped in public source). The release-native 10,000-cycle gate retained +0.8125 MiB, with every required checkpoint below the 10 MiB ceiling. Hidden Settings checks rendered 20 light/dark states, preserved configuration/routing/race invariants, and confirmed no visible window or desktop input. These fixtures establish their bounded regression coverage, not live physical display latency or all possible OS failures.

## Build/check artifact ownership (0.8.5)

Public build, test, Settings and performance entrypoints now hold one checkout-local artifact lease through their final synchronous consumer. Previously, compilation released the lease before tests used the debug executable; a concurrent build could remove it. The regression fixture reproduces this failure against the old scripts. The retained descriptor also protects live consumers after SIGKILL or SIGINT of the Python controller. A failed build does not start consumers and releases its lease. Every previous Rust, Swift, Python and native budget check remains in place.

Successful pipeline receipts record separate stage durations, lock-wait time, input hashes and consumed executable/module hashes. A source/test/export-input or artifact edit invalidates revalidation; a failed new attempt removes the previous pass. This is a local consistency check, not a tamper-proof attestation. Settings checks now build the current debug host first rather than assuming an existing binary. Internal locked helpers are implementation entrypoints; use the public wrappers.

One fresh-output release build per variant in the same disposable extracted 0.8.4 source took 83.08 seconds before and 83.92 seconds with the candidate orchestration. Three subsequent cached builds took 3.434/1.697/1.663 seconds before and 1.724/1.558/1.514 seconds after. Toolchain/OS caches were not flushed. The candidate measurement preceded the final expanded receipt-input coverage and version-only 0.8.5 literals. These observations describe build cost; they do not establish a relative speedup. The accepted benefit is avoiding invalid/racy checks and repeated recovery work.

Eight disposable subprocess tests cover competing builds, live consumers surviving controller crash/interruption, failed builds, edits during checks, stale receipts after source/module/binary changes, failed-attempt cleanup, and all three verification wrappers. These are real kernel leases with stub compilers; full native integration remains separately required. A lease serializes one checkout only. Concurrent work in other checkouts can still distort CPU measurements.

## Recurring clipboard attribution work (0.8.6)

The ordinary clipboard timer remains at0.75seconds. When its pasteboard count is unchanged and no app-activation uncertainty needs settling, it now returns before resolving the foreground application. Activation still forces an ordinary settling poll; a changed payload still validates its source and count after the snapshot. Paused, disabled and in-flight capture, concealed/transient/generated types, excluded apps and a source switch during capture retain their guards. A missed activation notification remains conservative: a different observed PID discards that changed payload rather than assigning it to the wrong app.

The named-pasteboard regression first failed against the extracted original polling body at1,000 unchanged polls. The candidate covers stable capture, activation with and without a new payload, resume after settling, pasteboard mutation during attribution followed by the next successful poll, source mutation during snapshot, excluded/concealed content and polling while a prior capture is still in flight. Fixtures install no global keyboard hooks, read no general clipboard, and open no visible window.

Six frozen release runs alternated baseline, candidate, candidate, baseline, baseline, candidate on the same M4. The baseline keeps the original poll body behind the same named-pasteboard/provider seam and benchmark driver. These are tight-loop cost observations, with three runs per variant; they do not measure native idle sessions or physical energy.

| Workload | Original app lookups | Candidate app lookups | Original median CPU | Candidate median CPU |
| --- | --- | --- | --- | --- |
| 10,000 unchanged polls | 10,000 | 0 | 7.325 ms | 6.377 ms |
| 1,000 polls, changed every fourth poll | 1,250 | 500 | 166.722 ms | 167.196 ms |

The unchanged difference is only0.0948microseconds per poll. Original CPU ranges were7.255–9.245ms; candidate6.337–7.042ms. Active ranges overlap (164.386–170.755ms versus164.465–167.401ms), so no active CPU improvement is established. Foreground-app property calls are not proven IPC requests. No whole-app CPU, wakeup, energy or battery saving follows from eliminating them.

The Swift compile flag and launch route used in the historical 0.8.6 experiment are retired. The commands below invoke the current Rust-owned `test-tools` benchmark. It measures the current Rust `Clipboard::poll_with_application` path and commits each accepted capture synchronously through `Store::capture`. It is not directly comparable with the historical Swift `AppState` worker measurements or the Swift 0.75-second timer; current Rust polling runs on a 0.4-second timer. These commands measure a named synthetic pasteboard, not a user's clipboard:

```sh
cargo run --quiet --locked --offline --release --manifest-path rust-native/Cargo.toml --features test-tools --bin ruycast-native -- --benchmark-clipboard-poll 10000 unchanged
cargo run --quiet --locked --offline --release --manifest-path rust-native/Cargo.toml --features test-tools --bin ruycast-native -- --benchmark-clipboard-poll 1000 active
```

The Rust command exists only in builds with `test-tools`; the ordinary product binary does not expose it. The fixture rejects an ambient `RUYCAST_CONFIG_DIR` before creating state and uses its own private temporary profile. Append `current` after the mode only for deterministic provider tests; normal measurements use the workspace foreground-app provider. The historical six-run numbers above remain Swift measurements and make no claim about Rust CPU, wakeup, energy or battery behavior.

The recurring-work inventory retained the5-second configuration metadata fallback with500ms leeway,2-second keyboard/snippet recovery checks,60-second history/assets maintenance, the active-only2-second monitor, and coalesced event-driven analytics/log writers. Slowing capture or removing recovery checks was rejected. Physical power sampling requires unavailable administrator credentials in this session; CPU, wakeups and I/O remain separate observed metrics, with no energy claim.

Four additional frozen headless runs used ABBA order, the same CLI,500 commands/200 text fixtures,10 new-process starts,200 observations per CLI operation,15seconds active and60seconds idle. This host mode does not run the native clipboard poll; it checks the common background path rather than proving the targeted optimization's benefit. Active CPU ranges overlapped:18.04–18.92% baseline and17.95–20.01% candidate of one core. Idle CPU likewise overlapped:0.093–0.127% and0.091–0.119%. Interrupt wakeups stayed about0.267/s in all four runs; each idle window wrote8,192 disk bytes. One first baseline read69,632 bytes; the others read0, with ordinary OS caches left intact. No I/O reduction is claimed.

New-process RPC readiness p95 ranged133.4–142.6ms versus136.1–138.2ms. Status p95 ranged14.29–19.91ms versus12.21–12.79ms; search2.91–3.34ms across all runs. These short noisy host observations do not establish a causal CLI speedup; the native polling gate is not executed in headless mode.200samples are insufficient for the fixture's p99 reporting. Individual status maxima can exceed50ms even while the existing p95 budget passes.

A separate600-second passive observation of installed0.8.5build45 used121 OS counter samples:0.1016% of one CPU core,2.076 interrupt wakeups/s,54.24→54.61MiB footprint,2,113,536 disk bytes read and65,536 written. The PID and installed executable remained unchanged. Ordinary user and development activity was allowed, so this is contextual baseline evidence, not an enforced idle or paired causal energy comparison.

The diagnostic split was measured before acceptance. Prepared source-build host bytes are3,396,408 for0.8.5,3,412,952 for the0.8.6opt-in benchmark build, and3,396,424 for the ordinary0.8.6build: the ordinary host is16bytes larger, while the optional diagnostic body adds16,528bytes. The first unsplit ordinary prototype was3,412,856bytes and was rejected as the default. These are historical executable file sizes before local installation signing, not resident-memory measurements. The old Swift compile define and command are retired; only the Rust `test-tools` build exposes the benchmark route.

## 0.8.9: bounded typo recovery

Search keeps its existing relevance tiers and full ordering. Only when these rules return no matches, one alphanumeric query term of4–64 Unicode scalars may match a title word within one insertion, deletion, substitution or adjacent transposition. Exact IDs, aliases, arguments, disabled filtering and all ordinary matches retain their existing behavior. A weak existing match also suppresses typo recovery. No new index field, package or query history is added.

A pre-candidate26-intent synthetic fixture improves from19/26 intended top results to26/26; seven previously absent typo queries are recovered. An extended set of38 cases passes, including near negatives. These expected intents are based on public command titles; they do not measure a personal query distribution or daily typing speed. Native Core checks cover short/long bounds, Unicode/combining marks, ambiguity, exact resolution and recency; the native search check also covers disabled filtering and CLI/native parity. An independent generated edit-neighborhood test compares14,641 ordered pairs.

Six frozen release-core runs in BCCBBC order use170 synthetic/public-default commands,2329 queries and two recency snapshots. All4438 previously nonempty complete ordered rows among4658 rows remain identical.192 previously empty rows gain suggestions,28 remain empty; all six runs are deterministic. At343 repeated-fixture commands, median-of-run-medians for `fnider` is0.011583→0.014625ms and an unmatched `zzzzzz`0.009542→0.012375ms. At10000 commands these are0.327916→0.417792ms and0.273916→0.368083ms. Each query/size/run retains200 observations. This additional scan is a measured cost, approximately0.003ms at343 commands/~0.09ms at10k, not a latency improvement. Ordinary `finder` medians are0.011291→0.011417ms and0.324208→0.325125ms; empty-query differences are within0.000042ms. These are kernel/model observations, excluding physical input and display.

Six whole-app release model runs keep equal checksums. Median p95 at10000 is1.151792→1.160166ms (ranges1.130125–1.157959 vs1.152333–1.162750); with512 recent choices,0.483500→0.523583ms (ranges0.482541–0.494875 vs0.479542–0.532042). These figures do not support a speedup. An additional nine-run baseline/A/B comparison tests isolating miss-only code out of line; its p95 ranges overlap widely, including baseline recent-choice0.549–1.525583ms, A0.480250–2.112209ms and B0.513292–0.680958ms. No causal advantage is established; the extra helper/annotation is discarded. The simpler candidate remains. Every run passes existing model checks; this variability is retained, not hidden by selecting a favorable run.

Prepared ordinary source-build host size is3414664→3414696bytes (+32 bytes); CLI file size remains729080 bytes. File bytes, model latency and resident memory are distinct measures. Final native lifecycle, source review, publication and installation remain separate acceptance gates. No physical hotkey, energy or battery improvement is inferred.

## 0.8.10: title correction before weak subsequences

The0.8.9zero-result fallback can still hide an intended command: `fnider` matches the letters of a longer title such as Find Reminders, so Finder is never considered. The refined search keeps every complete result list containing an exact, prefix, word-start/initial or literal match unchanged. Only when ordinary matches are all weak subsequences (or empty), bounded title corrections come first: a full single-word title, then a word inside a longer title, then existing weak subsequences. Recency remains within tiers. The query, execution IDs/aliases and arguments stay literal. The4–64-scalar, one-alphanumeric-term, one-edit/transposition bounds remain. Existing weak results are retained; no new index field or package is added.

A39-case public synthetic fixture with the generic distractor improves36/39→39/39 against frozen0.8.9. It fixes fnider, fnder and remidners; ambiguous strong-prefix `fi` and short-subsequence `fn` retain their established ordering. Native checks also cover a recently used distractor, full Notes versus decorated Notes!, disabled filtering, literal substrings, Unicode/length bounds and CLI/native parity.

Six frozen release-core runs in BCCBBC order use172commands,2334queries and two recency snapshots (4668rows). All4344strong/empty and44ineligible ordered rows remain exactly equal. The280eligible weak rows match an independently computed reference ranking;29rows change. All old results and their relative order within each new relevance tier are retained, without duplicate IDs. The six runs are deterministic. These counts refer to the new distractor/decorated-title catalog, distinct from the earlier0.8.9experiment.

Kernel medians below are medians of three run medians per variant,200 retained observations per query/size/run. Repeated synthetic titles at controlled sizes; no physical input/display measurement.

|Query/catalog|0.8.9 median ms|0.8.10 median ms|
|---|---:|---:|
|finder/343|0.011458|0.011209|
|fnider/343|0.011667|0.016834|
|zzzzzz/343|0.012500|0.013458|
|(empty)/343|0.000042|0.000042|
|finder/10000|0.328542|0.328458|
|fnider/10000|0.364084|0.492625|
|zzzzzz/10000|0.421792|0.408417|
|(empty)/10000|0.001167|0.001084|

The fnider weak-path cost is about0.0052ms at343commands/~0.129ms at10k, rather than a speedup. A read-only live-catalog metadata preflight also finds the intended Finder first with the candidate, even with reversed catalog order; personal catalog/targets/bodies/arguments are not retained. Installation/readback remains separate from that kernel preflight.

Six whole-app ordinary release model runs pass with equal checksums, but observed p95 ranges are wide: at10000commands,0.8.9ranges1.165708–4.454166ms and0.8.10ranges1.152667–5.871500ms. Median p95 values are2.098708→3.332709ms. The512-recent-choice medians are0.494834→0.503791ms, with ranges0.493792–0.498833 and0.493500–1.563417ms. Other catalog sizes also vary substantially, including the unchanged frozen baseline. These runs establish no causal speed improvement or universal relative regression bound; raw variation is retained. Existing absolute model gates remain mandatory.

Prepared ordinary source-build host bytes are3414696→3414712(+16); CLI bytes stay729080. This is file size, not resident memory. No physical latency, general memory, energy or battery benefit is inferred.

## Launcher typing by phase (build 36 baseline)

The test-tools native completion example has two focused modes. Use the same qualified host and fixture environment as the other native completion checks.

- `ui_completion --typing-phases-only` measures 100 acknowledged edits per scenario after 12 warm-up edits. The fixture alternates two queries with one result each at fixed height, then alternates a many-result query with a one-result query to exercise a height change. The 502 commands are synthetic. The probe delivers native text field notifications to a hidden AppKit host with its own profile.

`typing.runtimeQueue` runs from query submission to runtime intake. `typing.worker` runs from intake to publication and includes search and other runtime publication work. `typing.mainQueue` runs from publication to the start of native application. It includes run-loop delivery and main-thread work ahead of adoption. `typing.appKit` ends after reconciliation and acknowledgement. `typing.total` is the elapsed time for the same completed edit. Compare its own percentiles directly. Each phase is matched to the acknowledged revision in this serialized workload. Physical keystrokes, compositor frames, overlapping edits, and an active user's catalog are outside the fixture.

Two runs of build 36 source at `10fcba7` with the measurement probes, 200 edits per scenario, produced the following p95 values in milliseconds. Concurrent work on the host contributed timing variation.

| Scenario | Runtime queue | Search worker and publication | Main queue | AppKit update | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed height | 1.32 | 12.89 | 19.71 | 6.34 | 40.09 |
| Changing height | 1.11 | 9.49 | 32.49 | 18.49 | 47.63 |

Moving result adoption ahead of ancillary main-thread work was rejected. In the alternating separate-process comparison it lowered the fixed-height total p95 from 40.09 to 37.82 ms and raised the changing-height total p95 from 47.63 to 74.91 ms. Alternating both modes inside the same process also showed a changing-height regression in both repeats.

The smaller change skips the foreground target snapshot while the launcher is already visible and clones an adoption snapshot only if there is a pending revision. It preserves callback order and the existing adoption checks. Two in-process repeats with 192 measurements per mode and scenario produced these pooled p95 values in milliseconds.

| Scenario and path | Runtime queue | Search worker and publication | Main queue | AppKit update | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed, original | 0.077 | 6.32 | 2.48 | 3.50 | 11.63 |
| Fixed, fewer copies | 0.024 | 5.63 | 1.80 | 3.29 | 8.93 |
| Changing, original | 0.026 | 6.11 | 3.86 | 7.92 | 14.36 |
| Changing, fewer copies | 0.025 | 4.73 | 3.11 | 4.85 | 10.88 |

The direction of the total p95 held when each repeat was pooled separately. Individual pairs were noisy: 5 of 16 improved at fixed height and 10 of 16 at changing height. The fixed-height total median increased from 4.60 to 5.22 ms. The changing-height median was 5.94 ms in both modes. Other phases also moved under the shared host load. The experiment establishes that fewer snapshots are copied and records an observed tail improvement in this fixture. It leaves the much larger stalls previously observed in the installed app unresolved.

The final code was checked with another 96 edits per mode and scenario. Main-queue p95 again decreased, from 1.61 to 1.33 ms at fixed height and from 4.54 to 3.02 ms at changing height. Total p95 was essentially flat at fixed height (10.29 to 10.37 ms) and increased from 15.15 to 15.60 ms at changing height. This repeat strengthens the observation for the targeted queue phase and leaves the end-to-end effect inconclusive.

The two follow-up repeats with the minimal injection acknowledgement do not
support shipping the snapshot-copy optimization. This table gives total p95
latency in milliseconds, in blocks with 96 edits per mode and height.

| Repeat and height | Original snapshots | Fewer copies |
| --- | ---: | ---: |
| 1, fixed | 16.27 | 21.28 |
| 1, changing | 15.98 | 18.44 |
| 2, fixed | 11.73 | 10.55 |
| 2, changing | 19.89 | 20.75 |

The AppKit handoff p95 also increased in three of the four comparisons.
The deployed snapshot path stays as in build 36.

### Installed launcher typing

The installed launcher reports five aggregate stages for acknowledged edits in
the search field, including entry into inline input. Use
`ruycast performance summary`. The stage names are `typing.runtimeQueue`,
`typing.worker`, `typing.mainQueue`, `typing.appKit` and `typing.total`.
They follow the same submitted edit through runtime intake, publication and
the first matching AppKit acknowledgement. The trace discards superseded
edits and retired openings. It stores counts and bounded duration statistics.
The endpoint precedes presentation on the display.

During Safari's existing one-second retry interval, ordinary edits use their
current local results without starting another tab worker. Opening the Actions
menu binds its controls to the current selection. While the menu is closed,
typing does not rebind its buttons. Consecutive search updates at the same
size reuse the form and result-panel geometry.

### Measuring typing without UI inspection

The older probe measured a native field notification followed by a rich inspection
in the same main-thread callback. `ui_completion --typing-injection-only`
alternates this probe with an acknowledgement carrying only the submission count
and epoch. Both inject the same native field notification. Both inspect query,
selection, rows and hidden window state after the phase timers have completed.
This uses 362 synthetic commands and 96 acknowledged edits per mode and
height in each repeat. `--typing-phases-only` also uses the minimal acknowledgement.
The first comparison above used the older probe and 502 commands.

| Repeat and height | Main queue p95, rich / minimal | Total p95, rich / minimal |
| --- | ---: | ---: |
| 1, fixed | 0.85 / 1.52 ms | 4.58 / 9.39 ms |
| 1, changing | 1.84 / 2.66 ms | 7.18 / 11.81 ms |
| 2, fixed | 0.86 / 0.92 ms | 3.98 / 3.85 ms |
| 2, changing | 1.95 / 2.50 ms | 7.46 / 7.11 ms |

Removing inspection eliminates this extra main-thread work from the measured
callback. The paired timings vary and do not isolate a latency contribution
from that inspection or attribute the installed-app stall to it.

Each run also submits 40 groups of three different edits. The edits in each
group overlap because the field notifications arrive within one native callback.
The final edit supplies the first and final correctly acknowledged view in each
group. Both repeats recorded 120 submissions, 40 acknowledged views and
80 edits superseded before native application. This does not count runtime
mailbox replacements. From the first field injection to the acknowledgement,
p95 was 7.22 and 5.94 ms, with maxima of 7.94 and 6.50 ms. From the final
query submission to that same acknowledgement, p95 was 6.27 and 5.37 ms,
with maxima of 6.81 and 5.91 ms. The fixture measures software timings only.

### AppKit delivery and result work

`typing.mainDelivery` runs from publication to the start of the main source
callback. When publication happens during that callback this interval is zero.
`typing.callbackBeforeApply` covers the remainder of the published-to-apply
interval. Publications are tracked by revision so an optional later view cannot
overwrite the timing of the actual acknowledged view.

Two repetitions of 100 edits per scenario used the minimal field probe. Figures
below are the two-run ranges of p95 values in milliseconds. The layout interval
includes launcher sizing, any window resize, and theme and redraw requests.
It excludes the later compositor frame. The row interval covers the primary
result-table reload branch. The reload count also includes the title-width branch.

| Scenario | Main delivery | Callback before apply | Layout and theme | Row update | Full reloads per 100 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Different one-row matches | 0.04–0.60 | 0.47–0.55 | 0.17–0.19 | 0.44–0.47 | 100 |
| Alternating window height | 1.35–1.89 | 0.43–0.44 | 1.33–1.51 | 1.22–1.34 | 100 |
| Same one-row match | 0.05–0.57 | 0.47–0.50 | 0.20–0.21 | under 0.01 | 0 |
| Fixed long result list | 1.42–1.86 | 0.43–0.50 | 0.15–0.18 | under 0.01 | 0 |

Copying the adopted view cost at most 0.002 ms at p95 for both the one-row and
long-list scenarios. Rows are already shared through an Arc. Keep the current
copy. Resizing and table update are stronger candidates when rows change.

A follow-up uses an untimed read of the row IDs in the viewport and compares
ordered positions. Alternating adjacent prefixes with identical ranked rows
changed zero visible positions and triggered zero reloads. Swapping different
one-row matches changed 100 positions and triggered 100 reloads in 100 edits.
Alternating overlapping `Example 1` and `Example 12` result lists changed 1,000
visible positions and triggered 100 reloads. This workload offers little scope
for reloading only individually changed rows. The next candidate to evaluate is
unchanged layout and theme work on fixed-height updates. These are hidden AppKit
timings, with no physical display data.

## Inline command lookup after whitespace

The launcher prepares canonical saved command keys when it observes a new
configuration revision. A multiword edit folds only the first word for the
lookup. The first matching saved entry, Unicode normalization, and subsequent
execution and template checks follow the existing behavior.

An optimized standalone Rust benchmark used the same Foundation
normalization and lookup implementations with 362 synthetic commands, one
alias each. Over 300 measured repetitions per mode, p95 was 2.08 ms
versus 3.42 µs for a series of ordinary multiword misses and 1.30 ms
versus 2.17 µs for composed and decomposed alias hits. The initial index
build took 1.44 ms in this run. These times cover the lookup and include
normalization of the first word. They exclude ranking, template preparation,
authority revalidation and rendering.

The native fixture `ui_completion --inline-timing-only linear|indexed` measures
the same lookup modes with a single test-tools binary and separate owned hosts.
A 362-command catalog puts the Unicode alias of an input script last. The miss
scenario types successive Office Mail prefixes. The hit scenario checks the
expected editor, command identity and input value, then cancels with Escape
outside the measured interval. It does not execute the script. Each scenario
has eight warm-up and 80 measured edits per host. The host order is linear,
indexed, indexed, linear. Times below are p95 in milliseconds.

| Scenario and round | Worker, linear / indexed | Software total, linear / indexed |
| --- | ---: | ---: |
| Miss 1 | 21.59 / 1.35 | 58.41 / 56.31 |
| Miss 2 | 8.94 / 2.19 | 42.13 / 10.70 |
| Unicode hit 1 | 8.43 / 0.27 | 41.56 / 70.93 |
| Unicode hit 2 | 8.41 / 0.30 | 68.06 / 46.35 |

The worker interval improved for both workloads in both repeats. The Unicode
hit's total interval varied by run. Its timing ends after applying the
expected inline editor to the hidden AppKit window. Physical display and key
latencies are outside the fixture.

### First local results and optional Safari publication

On 30 November 2026, an isolated Rust runtime fixture compared main at
`d86d12e` with local rank reuse for [#1965](https://github.com/viggomeesters/ruycast/issues/1965).
A held Safari worker returns two tabs after the connection publishes two local
results from a catalog with 342 owned fixture commands plus built-in commands.
The test checks the query epoch, exact row order and selection at both
publications. It times the native owner up to the connection view and uses no
real Safari, global input, or AppKit drawing.

Both variants use the same optimized test configuration, warm up for eight
samples and then record 80 samples per process. The runs alternate baseline,
candidate, candidate, baseline. Values are in microseconds.

| Stage | Run A p50 / p95 before → after | Run B p50 / p95 before → after |
| --- | ---: | ---: |
| Submit query to first local publication | 88.42 / 102.00 → 41.04 / 50.29 | 87.75 / 99.12 → 50.08 / 62.12 |
| Provider wake to final publication | 45.58 / 50.67 → 7.71 / 10.25 | 44.08 / 51.46 → 7.96 / 11.46 |
| Release provider to final publication | 71.75 / 85.42 → 31.25 / 42.62 | 71.29 / 87.21 → 34.62 / 49.58 |

The release-to-final stage includes fixture worker scheduling. Separate regression
checks verify one local rank per edit across repeated admission attempts and
late tab adoption.

```sh
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=1 \
  cargo test --locked --offline --manifest-path rust-native/Cargo.toml --lib \
  main_launcher_optional_publication_timing -- --ignored --nocapture --test-threads=1
```

### Safari tab cache

On 30 November 2026, `Provider::tabs` was measured against main at
`cb89fe9` for [#1966](https://github.com/viggomeesters/ruycast/issues/1966).
An owned fixture supplies four windows with 128 or 512 tabs. A two-term
Unicode query matches one tab in sixteen. A separate empty query returns all
tabs. The measurements include reading the in-memory fixture on discovery,
with no Safari IPC, external browser, or AppKit work.

Each process uses eight warm-ups and 80 measured samples for each workload.
The run order is baseline, candidate, candidate, baseline. Every sample starts
with a fresh provider, repeats the lookup on the same cache, and then forces
the cache age to one second before measuring expiry. The fixture verifies
ordered titles and URLs, one identity read and the same result IDs on a hit,
and renewed IDs after expiry. Values are in microseconds, before → after.

| Tabs | Query | Cache state | Run A p50 / p95 | Run B p50 / p95 |
| ---: | --- | --- | ---: | ---: |
| 128 | Nonempty, narrow | cold | 588.4 / 636.5 → 338.0 / 364.6 | 597.6 / 625.2 → 336.7 / 351.1 |
| 128 | Nonempty, narrow | hit | 484.8 / 521.9 → 9.6 / 11.6 | 490.8 / 506.9 → 9.6 / 10.1 |
| 128 | Nonempty, narrow | expired | 619.7 / 686.8 → 345.5 / 380.9 | 627.2 / 668.8 → 345.7 / 350.6 |
| 128 | Empty, all tabs | cold | 134.6 / 135.5 → 106.4 / 109.2 | 133.8 / 137.1 → 105.6 / 108.4 |
| 128 | Empty, all tabs | hit | 34.8 / 35.2 → 15.8 / 16.7 | 34.2 / 35.0 → 15.9 / 16.3 |
| 128 | Empty, all tabs | expired | 163.8 / 166.5 → 113.6 / 115.0 | 163.8 / 169.9 → 112.4 / 114.9 |
| 512 | Nonempty, narrow | cold | 2347.2 / 2406.6 → 1320.0 / 1383.9 | 2382.1 / 2759.4 → 1320.9 / 1366.2 |
| 512 | Nonempty, narrow | hit | 1948.2 / 2005.1 → 27.1 / 29.0 | 1968.2 / 2231.0 → 27.6 / 29.1 |
| 512 | Nonempty, narrow | expired | 2497.1 / 2605.3 → 1352.2 / 1393.3 | 2514.7 / 3194.6 → 1359.8 / 1433.0 |
| 512 | Empty, all tabs | cold | 523.4 / 538.9 → 418.8 / 432.8 | 524.3 / 572.1 → 415.9 / 437.5 |
| 512 | Empty, all tabs | hit | 135.5 / 138.5 → 62.2 / 64.8 | 133.4 / 143.0 → 61.2 / 66.5 |
| 512 | Empty, all tabs | expired | 639.7 / 657.9 → 446.2 / 454.4 | 641.5 / 742.0 → 444.0 / 458.1 |

Lazy search text adds 4,096 B of cache slots at 128 tabs and 16,384 B at 512
tabs. Empty-query runs allocated no folded text. The nonempty runs also
retained 7,640 B and 30,560 B of folded string capacity respectively. These are
search-text costs. The optimized cache also drops duplicated metadata keys and
the retained metadata hash table, so these measurements do not represent a
net heap or RSS change.

```sh
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=1 \
  cargo test --locked --offline --manifest-path rust-native/Cargo.toml --lib \
  safari_provider_cache_timing -- --ignored --nocapture --test-threads=1
```

### Settings grouping and scoped Snippets ordering

On 30 November 2026, the model benchmark for
[#1967](https://github.com/viggomeesters/ruycast/issues/1967) compared main at
`dc972e1` with the rank and group reuse changes. It uses 362 fixture commands.
Settings measures through native `View::from_session`, including grouped rows.
The scoped Snippets case uses synthetic usage counts and measures through
`Session`, with the 100-row result limit. The Settings workload uses no usage
history, matching its runtime path. The timings end before AppKit draws.

Three baseline/candidate/candidate/baseline sequences supply six runs per
variant. Each process performs eight warm-ups and 80 measured samples per
workload. The table retains all runs, including the candidate run with higher
Settings tail times. Values are in microseconds, before → after.

| Boundary | Median of run p50s | Range of run p95s | Lower p95 pairs |
| --- | ---: | ---: | ---: |
| Settings Outlook search | 54.1 → 27.4 | 58.6–83.5 → 30.0–65.5 | 5/6 |
| Settings clear query | 456.4 → 445.4 | 472.7–579.0 → 463.5–1017.5 | 5/6 |
| Settings catalog change | 698.6 → 689.8 | 725.3–826.5 → 738.5–1537.0 | 4/6 |
| Snippets empty, prepared order | 82.7 → 1.3 | 88.8–111.8 → 2.2–11.5 | 6/6 |
| Snippets after usage change | 84.0 → 23.2 | 88.0–114.2 → 26.3–59.5 | 6/6 |
| Snippets after catalog change | 322.2 → 258.3 | 333.9–398.9 → 276.1–540.4 | 5/6 |

The empty and rebuilt Settings views show mixed p95 results. The Outlook
search uses one rank for both rows and groups. Scoped empty queries reuse the
prepared usage order until usage or the catalog changes. Separate functional
checks cover stable ties, disabled entries, group collapse, and limiting only
after scope filtering.

```sh
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=1 \
  cargo test --locked --offline --manifest-path rust-native/Cargo.toml --lib \
  settings_and_scoped_rank_timing -- --ignored --nocapture --test-threads=1
```

### Website icon updates in the native result table

On 30 November 2026, an owned hidden AppKit table with 100 search results
compared the former full-reload and per-cell image construction behavior with
targeted title-column refresh for [#1968](https://github.com/viggomeesters/ruycast/issues/1968).
The comparison uses both behaviors in one test-tools binary and shares its
owned completion channel. It makes no network requests. The table and delegate
count actual reload calls and title-cell binds. The image path counts
`NSImage` constructions. Both light and dark runs produced these counts.

| Completion | Full reloads | Title-cell binds | Website image constructions |
| --- | ---: | ---: | ---: |
| First PNG for a shared origin | 1 → 0 | 10 → 6 | 6 → 1 |
| Identical PNG bytes | 1 → 0 | 10 → 0 | 6 → 0 |
| Changed PNG after scrolling | 1 → 0 | 10 → 5 | 5 → 1 |
| Failed completion after scrolling | 1 → 0 | 10 → 0 | 5 → 0 |

The first and changed PNG each issue one partial title-column reload. The
check verifies a single shared native image per publication, the original
selected ID and scroll position, the selected fallback, readable title labels,
and decorative images hidden from accessibility. The owned render verifies the
application fallback and the generic link symbol. The stock hidden check also
runs without external icon fixtures.

The main-thread cache retains up to 32 entries. Normalized PNGs are bounded
to 128 KiB each before reaching it, so at most 4 MiB of encoded payload is held
by the entries. AppKit's image objects and images retained by active cells
have separate memory costs. Available prepared rows can retry a missed worker
admission when progress frees capacity, with no title rebind for unchanged
origins.

### Per-opening launcher phases

For [#1970](https://github.com/viggomeesters/ruycast/issues/1970), every
opening includes `opening.surface` (launcher, clipboard, scope, search,
utility, form, results or settings), `opening.position` and
`opening.intervalsMS` in `ruycast performance summary`. Position marks
the first search opening attempted by this process or a later one. The
`pointsMS.handled` is where the request was done and making the view began. The
trace separately reports whether the opening became ready or was cancelled.

Each interval is a pair of start and end offsets in milliseconds from the
opening request. Layout and reconciliation precede key-window ordering,
activation and the focus phase. Focus covers the responder and window checks,
including an optional fallback ordering attempt. Compare
`initialOrder` and `fallbackOrder` separately. Fallback ordering overlaps
focus. A reused window or cancelled request can omit phases it did not reach.

These are bounded software measurements with fixed labels and durations.
Hidden fixtures keep their existing aggregate timings and establish local
input handling. Physical-shortcut observations on the installed app supply
the desktop focus and first-character evidence.

```sh
ruycast performance summary | jq '.result.completedRuns[] | select(.opening)'
```

### Launcher opening geometry and field focus

The opening path positions the panel at its final compact or fitted height before
ordering it. Reconciliation lays out the result panel once using those bounds.
Ordinary launcher openings can start an optional Safari tab permission check.
This background work keeps its execution guards and allows the compact search
bar to remain visible. If Safari is closed, the background check leaves local
search and any existing notice alone. An explicit Safari access request or
Search Safari Tabs command still reports that Safari must be open. Explicit notices and foreground actions still use the
larger surface.

On the desktop, `opening.fieldFocusAttempts` records the responder identity
check (`checkMS`), the conditional `makeFirstResponderMS` and the conditional
post-request check (`verifyMS`). Missing fields mean the operation was
skipped. A parked-window fallback can produce a second attempt. These times
are nested inside the existing focus interval.

In an owned AppKit process, a launcher gesture with a delayed synthetic Safari
check opened at 490 pt on build 43 source and shrank to 72 pt upon completion.
The candidate stayed at 72 pt with the same search-field origin throughout.
The [compact launcher](screenshots/launcher-empty.png) shows the empty state.

Two optimized test-tools hosts ran in alternating order on the same Mac in
24 fresh processes. Each opened once, then five more times after Escape. The
fixture verified a locally delivered first character on each opening. Median
opening request to software ready (ms):

| Offscreen opening | Samples per variant | Build 43 source | Candidate |
| --- | ---: | ---: | ---: |
| First in process | 12 | 35.03 | 38.87 |
| Later in process | 60 | 4.10 | 3.57 |

First-opening timings varied across blocks. The offscreen field-focus median
was 0.001 ms in all four groups. This fixture excludes desktop ordering,
activation and active-Space checks; its geometry and field editor have a
different first-use cost. The candidate made one result-panel layout during
each opening before the ordering step.

The installed baseline had one first opening at 186.30 ms and 22 later
openings with median 11.79 ms and maximum 124.15 ms. The user observed all ten
first characters in a manual series. See [#1970](https://github.com/viggomeesters/ruycast/issues/1970)
for the installed comparison and the separately timed offscreen series.

### Direct Settings row projection

Settings groups command references before constructing display rows. Each
command row is constructed once, and the group list still determines heading
order and collapsed counts. This change builds on the ranking reuse in #1967.
[#1980](https://github.com/viggomeesters/ruycast/issues/1980)

The optimized profile compared `View::from_session` with the frozen
`069b548` implementation in the same test process. Three runs each alternated
call order and kept 120 samples per variant per catalog after warm-up.
Each pair produced equal complete views. Separate checks include selection,
filters, collapsed groups with and without a query, and the regular launcher.
These are model projection times before AppKit.

| Commands | Run 1 p95 (ms) | Run 2 p95 (ms) | Run 3 p95 (ms) |
| ---: | ---: | ---: | ---: |
| 362 | 0.510 → 0.340 | 0.349 → 0.238 | 0.338 → 0.226 |
| 5,000 | 5.614 → 3.756 | 5.183 → 3.318 | 5.320 → 3.362 |

### Launcher result cells while typing

A five-second main-thread sample of the build 46 host found 122 samples in
table reloads within reconciliation, 48 in panel resizing and 37 in the
snippet hotkey control. Reloading purges visible AppKit rows. Rows without a
shortcut now omit the shortcut cell, which used to allocate an empty text
field even for ordinary search results. The [Outlook result](screenshots/launcher-outlook-result.png)
shows an unbound result from the synthetic profile.

On one arm64 Mac, four fresh offscreen AppKit processes per version each
typed and erased `outlook` three times, with 120 ms between edits and a
362-command fixture. The runs alternated between build 46 source and the
candidate. Each edit checked native input, model query and the final Outlook
selection. Timings end at native acknowledgement.

| Paced typing, 168 edits per version | Build 46 p95 (ms) | Candidate p95 (ms) |
| --- | ---: | ---: |
| Main thread waiting to apply results | 6.737 | 6.180 |
| Applying results in AppKit | 6.233 | 5.943 |
| Table reload inside AppKit | 3.148 | 2.782 |
| Total | 11.525 | 10.380 |

Median total time was 4.776 and 4.816 ms. In a separate immediate replay
(448 edits per version), table reload p95 fell from 0.806 to 0.684 ms and
total p95 was 4.763 and 4.750 ms. Main-thread scheduling varied between
runs. Installed desktop observations are recorded in
[#1960](https://github.com/viggomeesters/ruycast/issues/1960).

### First edits after opening the launcher

The first eight accepted search-field edits of an ordinary launcher opening
appear in `completedRuns[].opening.edits`. Each edit has an ordinal and an
outcome. Its timestamps share the origin of `intervalsMS` and
`layoutIntervalsMS`, the software opening request. `elapsedMS` still ends
when the opening is ready. `processAgeMS` is measured from entry into the
native host. Opening IDs are local to the process.

The layout breakdown covers model application, result geometry, display
selection, native panel frame changes, chrome layout, appearance and field
synchronization. A missing phase means it was skipped or unavailable.
The edit timeline records the field-change callback, submission, worker
intake, publication, native source callback (when available), start of AppKit
application and the terminal point. The source callback can already be
servicing other events at publication, so its timestamp may precede publication.
Superseded and cancelled edits retain whichever earlier points were reached.
An acknowledgement uses the exact applied revision. Timings carry no query
text, result IDs, screen coordinates or physical key events.

For desktop comparison, pair the first opening after each process restart
with another opening on the same display and Space. Record the first typed
character and selected result manually. A hidden test host can verify trace
correlation and search behavior without exercising desktop window ordering
or actual keyboard focus. See [#1990](https://github.com/viggomeesters/ruycast/issues/1990).
