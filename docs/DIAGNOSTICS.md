# Command diagnostics

Inspect recent failures after an error toast disappears:

```sh
ruycast logs --errors --limit 20
ruycast logs --command script.my-action --errors
ruycast logs path
ruycast logs summary --since 7d
ruycast logs retention 60
```

The Rust runtime records a redacted command identifier, source, start/completion, elapsed time, fixed outcome code and an available script exit status. Failed responses include a `diagnosticID`; matching log entries use `traceID`. The operational log does not persist provider stderr or actionable error excerpts; inspect the current error response when needed.

`ruycast logs summary` lists, per command over the period (1–90 days, default `7d`; `2w` also works), the finished runs, the failures, the failure rate, the first and last failure and the last error. Runs are counted per UTC day, so the first day of the period counts whole.

The owner-only `command-log.json` file lives in your profile. It is bounded to 500 entries, a seven-day window at pruning and a byte budget below 2 MB. Failures are also kept in `command-failures.json` next to it: 30 days by default (`ruycast logs retention 30–90`), at most 500, so frequent successful commands never push a failure out. That file also holds a per-day count of runs and failures per command (no inputs or output) for the same period. `ruycast logs --errors` reads failures from it. `ruycast logs clear --confirm` empties both files.

When a pending recorded native action loses its execution context, the local log uses the `interrupted` code and a bounded `cancellationReason` for an observed scope, supersession, dismissal, configuration or shutdown change. `multiple` means several changes were observed, and `unknown` means no single cause was established. An action whose time was up gets the `timeout` code instead, without a reason. These reasons do not prove whether an external effect occurred. Aggregate analytics uses the existing `interrupted` category; interruption remains a failed outcome in historical success/failure totals.

`ruycast performance summary` reports bounded, in-memory software timings since the host started or the measurements were reset. For supervised scripts, `script.helperSpawn` covers the helper spawn call; `script.helperReady` waits for its ready message; `script.dispatch` sends the validated request; `script.response` waits from dispatch until the helper response ends; and `script.finalize` waits for the helper exit and validates its reply. Response time includes provider startup, execution, interaction and cancellation; it is not provider startup alone. Failed or cancelled attempts contribute elapsed samples for stages they entered. Cleanup after an early response error is outside these timings. These stage aggregates contain no command identity, arguments or contents and are not physical input-to-display measurements.

Menu health timings distinguish state updates, app activation, and workspace launch and termination events, and separately measure Accessibility, Input Monitoring and Raycast detection. A failed check short-circuits subsequent checks, so their sample counts can differ. These independent aggregates cannot correlate a particular component sample to a trigger. They contain no application names or event payloads and do not measure visible launcher latency.

The same summary retains up to 32 volatile `completedRuns` with fixed kinds, outcomes and elapsed phase offsets; no command, path, query or input is recorded. Script runs begin after runtime validation and concurrency-budget admission, before the worker is created, and end when the owner has prepared the response, before socket delivery or visible presentation. `dispatched` to `responseReceived` includes writer admission, external execution, transport and any user interaction, which cannot be separated by these measurements alone. `ownerProcessed` describes the measurement endpoint, not whether an external effect succeeded; `handoff` marks an intermediate step. Palette-opening runs begin at request receipt and end at software readiness or cancellation; they include clipboard and settings surfaces as well as the launcher. Neither run type measures physical input-to-display latency. Reset discards completed and active run records without reviving in-flight work.

Launcher timings distinguish the first visible search-opening callback in a process from later ones, including layout, window ordering, activation and focus. Field focus, parked-window checks and later focus fallback are measured separately. Parked fallback covers taking a parked window off the screen and restoring its surface, for a form or a script result or when it could not be reused; `launcher.raise` is ordering a reused one in front, within `open.keyWindow`; the subsequent order call is part of `open.keyWindow`, not that fallback measurement. A reset clears samples but does not restart the process or its first-opening marker. Percentiles use nearest-rank over retained samples: with two observations p95 is the larger one. Sample counts remain essential when interpreting small sets.

The analytics dashboard also uses nearest-rank p95. It retains up to 32 recent duration samples per command and 256 per aggregate measurement. A p95 from a small sample is descriptive of those retained observations, not a reliable prediction.

## Weekly errors

Once a week Ruycast shows a short notice when commands failed in the past 7 days, such as “6 failures this week, most often “Deploy” and “Back Up”.” **Show Errors** opens the dashboard at **Errors This Week**, which stays there after the notice is gone. A week without failures passes in silence.

- It is a notice of Ruycast itself, in the corner of the screen for 10 seconds, without sound. It needs no permission of macOS and does not take the keyboard from the app that you use.
- It waits for a moment just after you used the launcher, Settings or a hotkey of Ruycast: both windows are closed, nothing runs, no question or other notice is open and the screen is not locked. Copying or expanding a snippet in another app is no such moment. It never comes in the first five minutes after the start.
- When the app in front has the whole screen, it waits until the next time that you use Ruycast. macOS tells that without a permission.
- What you or Ruycast itself interrupted, such as an action that another one replaced, is no failure here; what was stopped because its time was up is one. The dashboard does count it.
- It has titles of commands that exist now, never an ID, an argument or an error. A command that was removed is counted without a name, and so are files, windows and tabs.
- Settings → Advanced → **Weekly Notice** (`weeklyErrors`) turns it off. **Error Text in Notice** (`weeklyErrorText`) adds the last error of the command that failed most; that text can contain paths.

It reads the command log above; there is no second one. `weekly-errors.json` in the profile only holds when the next look is, which is a week after the last one, however long the Mac was off. While the Mac runs, that wait follows a clock that nobody can set, so sleep, another time zone or a changed date do not matter. The date only counts over a restart of the Mac: a date that is wrong at that moment can bring the notice early, or keep it away for at most one more week. If Ruycast stops at the very moment of the notice, that week has none rather than two.

That file is saved before anything is said. When it cannot be saved there is no notice, and `ruycast status` has the reason in `weeklyNoticeError` until it can; the rest of Ruycast is not affected and `health` does not change. After an hour Ruycast tries again; when it was time for a notice, that is just after the next time that you use Ruycast. A file that is damaged is replaced at once by one that waits a week.

## Privacy

Command diagnostics are separate from aggregate analytics. Payloads, stdout/stderr, capture input, command arguments, queries and clipboard bodies are not persisted in this log. Command IDs are bounded and redact known input values, the home path, URLs and common credential patterns. Current error responses can still contain provider-authored context, so review them before sharing. The analytics export does not include this operational log.

For a failed Work task-router action, a verified provider can attach the original Work-relative Markdown path as `affectedFile` in the local command log. The path is tied to that invocation, never to a later active editor. It uses the same retention as other command-log entries and is not added to aggregate analytics or its exports. If the source was not verified, the field is absent. Source text and selections are not included.

Clear the log explicitly:

```sh
ruycast logs clear --confirm
```

Clearing logs leaves configuration, history and analytics intact. A command still running can record its completion afterward.

## Investigate an action

First read existing logs. A dry run (`ruycast run ID --dry-run`) inspects the definition without executing it; it does not validate the receiving app or its current document. Reproduce document-changing actions only with the intended note open or an isolated fixture. Do not repeatedly retry an action that reports an uncertain or partially applied result.

Errors from before command logging was installed cannot be reconstructed from aggregate failure counts. A successful read-only preflight also does not prove that a later write succeeds.

## Release diagnostics

Rust release preparation retains matching unstripped binaries and dSYM under `.build/full-rust-release/symbols/`. Its receipt binds the UUID and every backed code/data section before and after stripping. V4 build verification also checks those retained diagnostic hashes. Keep them for local crash investigation; candidate apps and public source archives do not include them. A failed or interrupted preparation must recover its recorded known pair before another compiler invocation; unknown changed outputs are preserved and refused.

## Unexpected restarts

`ruycast status` reports `stability.lastUnexpectedRestart` (when, which build, why) and `stability.lastInternalError` (time, build, code location, thread). They come from `crashes.jsonl` in the profile, at most 50 entries, without error messages because those can hold user data. `launcher.log` names the place in the code too, and leaves out the message. The app keeps `running.json` while it runs and removes it at every intended end: Quit, `ruycast restart`, an update, logout or shutdown. A file left by an earlier run in the same boot session means that run died. A crash in system code leaves no location; macOS keeps its own report in Console → Crash Reports. `ruycast restart` of a host that no longer answers is reported too. A force quit of Ruycast from outside cannot be told apart from a crash.

## Startup and control socket recovery

A failed startup exits with a nonzero status after releasing its own resources. Inspect the startup error before retrying. The profile's `instance.lock` must be a regular file owned by the current user; a symlink, FIFO or other unexpected type is rejected.

Ruycast preserves an existing regular file or symlink at `control.sock`. It also preserves an existing socket if a nonblocking connection succeeds or its stale state cannot be established. An owned socket that refuses connections is recovered automatically. When stopping or rolling back, Ruycast removes the socket only while its filesystem identity still matches the one created at startup.

If startup reports an occupied or unexpected path, first determine which process or file owns it. Stop that process deliberately, or preserve the unexpected file and resolve its location before retrying. Do not blindly delete the profile or its control files: they may belong to a running instance or contain unrelated data. These checks coordinate normal Ruycast peers through the private profile and instance lock; they do not provide atomic protection against hostile concurrent namespace changes by another process running as the same user.
## Work status admission

For a compatible, verified Work status writer, a native status action may ask
the host for admission after its source is bound and before it publishes a
task binding or editor request. Closing the launcher before admission cancels
the action; after admission, closing it detaches the stale UI while the writer
finishes. Timeout and host shutdown still stop the writer, and an incomplete
post-admission result is reported as unknown. A private-vault status route
declines admission and keeps its prior behavior. Status actions started from an
existing result surface, CLI calls, older writers and other operations retain
their prior cancellation behavior. No automatic replay is performed.
The local `script.writerCapability` timing measures the compatibility probe;
it is separate from helper startup and provider execution.
An explicit Work error after admission can also follow a partial write; inspect
the Work writer journal and recover if needed before any manual retry.

The compatibility probe and pre-exec identity checks detect ordinary writer
replacement, but are not an atomic guarantee against a malicious same-user
process or a replacement between the final path check and exec. Install and
verify the compatible writer before updating the paired Ruycast host/helper.
