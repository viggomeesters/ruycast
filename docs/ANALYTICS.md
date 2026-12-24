# Local analytics

Open **Ruycast Dashboard** from the launcher or the Dashboard tab in Settings. It starts with what the counts mean for you, followed by Technical Details with hourly activity, command latency and recent errors. All records stay in the local profile, in `analytics.json` (0600), with no telemetry service.

```sh
ruycast analytics                         # local command-level data and insights
ruycast analytics export                  # privacy-reduced summary as JSON
ruycast analytics pause
ruycast analytics resume
ruycast analytics retention 7             # recent daily totals/errors; 1–90 days
ruycast analytics reset --confirm          # analytics only
ruycast show analytics
```

## What the figures mean

`insights` in the output of `ruycast analytics summary` and the top of the Dashboard hold the same figures. They are computed from the counts below when you look; nothing extra is stored.

- **Last 7 days**: uses today and in the six days before, against the seven days before that. There is no comparison until those seven days were recorded, which also needs a retention of at least 14 days, nor when recording was paused in either week.
- **Most used** and **how you start commands**: shares of all uses since the last reset. Uses imported from `usage.json` count, but how they were started is unknown.
- **Time saved**: an estimate. It assumes a fixed number of seconds per successful use, compared with doing it by hand: 10 for a script, 8 for a snippet, 4 for a link or file, 3 for a window action, and 2 for an app or another command. `secondsPerUse` repeats the assumption, `secondsSaved` is the sum.
- **Suggestions**: up to three enabled commands without a hotkey or keyword that you opened at least five times by searching. **Never used** counts enabled commands of your configuration without a recorded use; it stays silent in the first week, once the command table is full, while recording is paused, and after a pause until the pause is older than the retention period or you reset the analytics. **Show Commands** opens them with the Never Used filter, where you can turn them off.

## What is counted

A use is an executable action attempt after command/input validation, including attempts that fail. Opening an input form is not yet execution; dry runs and searches are not command uses. Launcher, hotkey, CLI and automatic snippet delivery use the same local collector. Snippet success means event delivery was initiated, not that every external editor accepted the expansion. In-flight actions finish counting if collection is paused after they began.

Existing `usage.json` successful counts are imported once as prior successes. Their failure rates and timings are unknown; they are not fabricated. Existing usage ranking remains intact. Lifetime aggregate counts stay until reset. Recent daily totals and diagnostic events use the configured retention period; the list keeps at most 200 errors. Top-level totals remain exact when the per-command table reaches its 2,048-entry limit; the dashboard reports additional uses separately.

## Timings and errors

Monotonic intervals measure search model work, clipboard filtering and command acceptance/completion through the platform adapter. CLI dispatch is time spent dispatching a request on the host, not the full round-trip. Values are milliseconds. Runtime p95 uses the most recent 32 observations per command and 256 per measurement; totals and maximums are lifetime aggregates. These timings do not measure physical display presentation or page load.

Errors retain a timestamp, category, opaque command key and a fixed reason code; script failures may include their numeric exit status. Full exception messages, stdout/stderr, targets, arguments, URLs, queries, typed input and clipboard content are excluded. Unknown exception text becomes a fixed generic code. The error list is diagnostic context; the action still shows its specific failure in the existing UI.

## Storage and controls

Persisted analytics and saved summary exports use the private writer described in [Security and data storage](../SECURITY.md#private-writes-and-recovery): payload files start private, including under inherited ACLs. The explicit export still contains the same reduced fields.

Counters update in memory under a short lock. One background writer coalesces persistence, normally within three seconds, and flushes at clean exit. A forced termination may lose the most recent unflushed records. No analytics failure blocks an action. A malformed existing file is preserved; **Reset Analytics** explicitly replaces it. A failed write is visible in Dashboard and retried on the next update or Refresh.

Storage is bounded to 8 MB, 2,048 command summaries, a fixed set of timing names and bounded samples. Command identifiers are stored as stable opaque SHA-256 keys and resolved to titles from the current catalog only in Dashboard and in the local answer to `analytics summary`, never in the file or the export. The key is lowercase hex SHA-256 of UTF-8 `ruycast.command:` followed by the canonical command ID, so local agents can map the current catalog without storing raw IDs. No raw IDs, arbitrary metric names or diagnostic text are accepted. Pausing stops new collection; it does not delete existing data. Reset discards pre-reset in-flight analytics completions and preserves commands, shortcuts and clipboard history. `analytics.json` is separate from the shared action configuration and available through the CLI.

The diagnostic export omits command IDs, titles, dates of individual events, profile paths and daily activity. It contains aggregate counts, fixed timing names and error categories/codes. Exporting is explicit and local; Ruycast does not upload it. Inspect any file before sharing it externally.

## Development checks

Rust unit and process tests are the development checks for analytics storage, import, retention, privacy, reset, dry-run exclusion, command instrumentation and dashboard rendering. The former Swift `RuycastApp --check-analytics OUTPUT` route and its four-PNG output contract have been retired; they are not pixel-for-pixel or filename-compatible with the Rust dashboard evidence. The focused dashboard cases are `actual_dashboard_renders_themes_widths_and_preserves_scroll` and `populated_paused_errors_confirmation_roles_values_and_local_key_loop` in `rust-native/tests/native_dashboard_dialog_process.rs`.

## Hourly activity

The last 24 hours use UTC hour buckets with local time labels, including repeated daylight-saving hours. An action outcome is counted in the hour its attempt began. Existing schema-1 totals migrate without changes; hourly recording starts at migration, and earlier hours remain unavailable. Hourly buckets follow the configured retention period and are capped at 2,161 entries. They are excluded from summary exports.
