# Architecture

## Current Rust candidate

The maintainer selected a complete Rust rewrite after the earlier hybrid decision. The production palette, Settings, menu bar, runtime services, CLI, configuration and delivery policy are Rust. AppKit/Foundation are accessed through Rust bindings; production builds do not compile or fall back to a Swift host/helper.

| Owner | Responsibility |
|---|---|
| `rust/src/` | Shared deterministic model/config/search rules and the Rust CLI |
| `rust-native/src/main.rs`, `native*.rs` | Native AppKit entrypoint, presentation and interaction |
| `rust-native/src/runtime*.rs` | Serialized state, bounded services, cancellation and CLI/native routing |
| `rust-native/src/startup.rs`, `profile.rs` | Explicit profile/config authority, legacy aliases, offline relocation and safe startup selection |
| `rust/src/private_storage.rs` | Shared checked storage and atomic private writes |
| `rust-native/src/bin/ruycast-build*` | Explicit-target builds, v4 receipts, disk headroom gates, lease-protected Cargo-cache cleanup, diagnostics, unsigned packaging and validation orchestration |
| `rust-native/src/artifact_lease.rs` | One inherited checkout-local artifact lease through final synchronous consumers |
| `rust-native/src/bin/ruycast-source*` | Explicit allowlisted local source export; no implicit publication |

`rust/src/product_version.rs` is the one product-version literal. Host and CLI handle `--version` before resolving profiles or initializing native services. The build tool validates the narrow literal, both compiled metadata responses and the current source inventory. The executable source, build and test tools are Rust. The retired Swift package is recorded in the [source export guide](SOURCE-EXPORT.md).

Release builds use concrete Rust host-target paths under `.build/full-rust-release/{core,native}/TARGET/release`. Debug builds use `.build/full-rust-debug`. V4 release authority binds sources, both binaries, library loads, version, build commands and mandatory release preparation. Preparation retains matching original executables and dSYM under `.build/full-rust-release/symbols`, verifies backed sections/UUID, and persists a recoverable intent before replacing a pair. A debug or historical v3 receipt cannot authorize packaging/install.

The shared lease transfers a live descriptor with checked root/device/inode/owner identity. It is not released by an explicit unlock when a controller exits; synchronous children keep it alive. Tool process groups are retired before their leader is reaped, including descendants holding pipes after leader exit. Source/artifact readbacks and final lease validation precede evidence publication.

Native validation retains the full ordered leaf-validator matrix. Explicit-target outputs may be copied to old hardcoded test paths only with fresh hash binding and `productionAuthority: false`. Production package/install authority never reads those compatibility aliases. The full Swift-comparison/F1 campaign ended on 10 November 2026 and is not a current release requirement. Current changes use focused behavior checks and short launcher-time or memory measurements when relevant; those do not replace final product acceptance. None of these development receipts alone declares the whole rewrite accepted.

For current commands, use the [native build and validation routes](../rust-native/README.md#current-build-and-validation-routes) and the [source export guide](SOURCE-EXPORT.md). The historical helper paths below are not build prerequisites or runnable entrypoints in the current checkout.

## Commands and actions

`rust/src/builtins.rs` describes every command that Ruycast brings itself, once: ID, target, title, aliases, symbol, where it is offered, the text it asks for, its own shortcut, what it needs, whether it can be a fallback, whether a link or an assistant may start it, and what it runs. The catalogue, `ruycast commands --all`, the switches under More Commands in Settings, the check of a configuration, the icons, the rules for links and the window layouts read that table.

To add a built-in:

1. Add one row to `ROWS`, where it should stand in the lists, and raise `COUNT`. Take `Offer::Standard` for a command everyone gets, or `optional(…)` for one with a switch in Settings. `Offer::Configuration` also needs its entry in `config/default.json`, because that file is the user's from then on.
2. Give it a `Run`. A new search, effect or utility is a new variant of that enum, and the compiler then names every place that needs a handler: `runtime_builtins.rs` for views, searches and effects, `utilities.rs` for utilities. A layout has its frame in `rust/src/lib.rs`.
3. Name its target in the table of [built-in actions](CONFIG.md); a test looks for it.

Leave `outside` off for anything that changes the configuration, reads private data or can quit an app. Tests check that names are unique, that the symbol exists and that no other source file names a target: elsewhere, ask `builtins::of(command)` what a command is, or `builtins::runs(command, …)`. The catalogue that people already have is recorded in `management_commands.rs`; new commands may be added between those lines, but the lines themselves stay.

`rust-native/src/action_menu.rs` is the same for the actions on a selected row: ID, title, symbol, shortcut and group, also of the file actions. An `Item` can only be made there. `runtime.rs` runs them by ID.

## Historical hybrid architecture (0.8.x, removed from the checkout)

The remaining sections describe the previous shipped Swift host and its measurements. They are preserved as migration contracts and test-oracle history, not the current production language, version or build authority. That split was selected on 24 October 2026 and later superseded by the complete Rust decision.

| Layer | Responsibility |
|---|---|
| `rust/src/lib.rs` | Strict config validation, normalized shortcut syntax, search ranking, clipboard retention/deduplication and window geometry |
| `rust/src/bin/ruycast.rs` | CLI entry point: profile paths and Unix-socket client |
| `rust/src/cli/` | One command table (`table.rs`) that drives parsing, help and shell completion; readable or JSON output; config locking/atomic editing with SHA-256 conflict checks; starting and restarting the host; bounded script supervision |
| `Sources/LauncherModels/` | Portable Codable/Sendable value types, independently compiled in Swift 6 mode; no platform or runtime dependencies |
| `Sources/CRuycastCore/` | Clang-imported C declarations, explicit ownership/length/count rules and ABI version |
| `Sources/LauncherCore/` | Rust bridge, prepared search snapshots, templates and explicitly separate file/ranking persistence |
| `Sources/RuycastApp/` | Native palette/menu, macOS app discovery/opening, pasteboard observation, global Carbon hotkeys, Accessibility window API, socket host and platform-owned persistence |

The native host uses `AppState` as a non-observable coordinator. `LauncherSettingsState`, `PaletteSession`, `ClipboardState` and `CatalogState` own observable properties; views track actual reads rather than subscribe to every app mutation. The catalog owns its prepared Rust snapshot and revision. Clipboard query/selection are independent from command navigation. Forwarded intents preserve validation, side effects and async generation guards. Persistent native result hosts retain their identity across mode changes. The menu watches only configuration and health dependencies; Combine remains for independent analytics and workspace notifications. All Swift targets now compile in Swift 6 language mode. UI state, event handlers and native controllers are explicitly MainActor-isolated.

Both GUI and CLI use the same JSON action catalog. Config validation runs in Rust on both paths. Search and retention rules execute in Rust even when called from the native UI. The app links Rust statically; no separate model service, Node runtime or webview is required.

Swift imports C declarations from `ruycast_core.h` rather than manually declaring symbols. The bridge checks ABI version1 when creating a catalog; real linked-library checks cover lengths, canaries, invalid UTF-8, error responses and retained handle lifetime. The C ABI accepts an operation and JSON payload and returns a heap-owned JSON response. Swift frees every returned pointer with `rustcast_free`. Panics are contained before crossing the ABI boundary. Platform adapters keep AppKit work on the main queue; socket I/O and subprocesses run in background queues. The control server admits at most16 simultaneous clients, bounds request reads and socket writes, and dispatches bulk clipboard reads from immutable snapshots off the main queue.

One host owns the profile through an OS file lock. The control socket is private (0600) inside a private profile directory (0700). Config and history files are readable by the user (0600); clipboard bodies never enter source Git. Runtime data is local and uses no vault writer.

Config changes are observed through a coalescing directory watcher (including atomic replacement), with a five-second metadata fallback, or explicitly reloaded. Unchanged files are not reread. Background observations carry validated snapshot bytes; stale queued deliveries are invalidated by explicit reloads. The host validates before adopting config; invalid edits retain the previous model. Shortcut updates stage additions before removing old registrations, so conflicts keep the previous set. The CLI serializes its own edits with flock, checks an optional expected SHA-256 and checks for manual changes before atomic replacement. An unrelated editor which does not honor the lock can still race the final check/rename; callers needing coordinated changes should use the CLI.

A valid external `config-location.json` change rebinds the Rust host to the selected configuration. Writers holding an older `ConfigStore` snapshot refuse to save; after rebinding, CLI edits apply to the selected file and preserve the previous file. The retired Python manual-selector case expected the frozen Swift host to keep its old path and reject an immediate CLI edit; those timing-dependent expectations are not the current Rust contract.

The Rust host's offline `--init-config` mode uses the same profile and configuration override authority as startup, creates only a missing selected configuration and returns `{ok, path}` without starting native services. The installer uses this mode before stopping an existing app; the CLI's `config init` follows the same override precedence. The config-directory scenarios now use Rust integration tests, including the actual `ruycast-build import-raycast` consumer; the historical manual-selector behavior remains qualified as described above.

External app opening reports macOS acceptance; it does not claim that remote pages finished loading. Script success requires a zero exit status. Output is drained while retaining at most 64 KiB per stream. Scripts receive no shell interpolation and run in a fresh process group; the runner terminates the group at completion or timeout, including descendants retaining stdout/stderr. Window moves read the resulting frame and report app-enforced constraints. Clipboard paste verifies that the intended app activated before emitting Command–V.

## Native design

A compact keyboard-first palette with familiar launcher conventions: neutral gray/dark and white/light surfaces, 38-point command rows, genuine 24-point application icons, inline alias badges, right-aligned action kinds, system type and a short footer. The palette opens centered in the cursor display’s visibleFrame and clamps to smaller displays. Native icon lookup is cached by command kind/target and retains original icon colors. The native menu provides launcher, clipboard, configuration, reload and quit. Toasts do not activate a window or intercept input and disappear after five seconds. Search/palette opening is an explicit action; startup and reload do not steal focus.

Offscreen content renders validate layout only. Live global shortcuts, focus, Accessibility and window movement require a separate desktop interaction check. No such check is inferred from a build or process listing.

## Primary API references

The C boundary follows Rust's [FFI guidance](https://doc.rust-lang.org/nomicon/ffi.html). The script runner uses the stable Unix [CommandExt.process_group](https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html#method.process_group) API. Installed build toolchains: Rust 1.92.0 and Swift 6.2.3, targeting macOS 14+.

## Search hot path

The Mac host owns one immutable Rust `SearchIndex` through `CommandSearchIndex`. Catalog changes rebuild normalized ids, titles, aliases and searchable text once. Query bytes cross the C boundary with an explicit UTF-8 byte length, including embedded NULs; results are native-word indices written into a Swift-owned buffer bounded by the catalog size. Swift validates the returned count and indices. The index has an explicit free function; the legacy JSON-result ABI remains available for compatibility. The existing stateless Rust search uses the same ranking implementation.

`AppState` publishes materialized results when the query, configuration, discovered apps or relevant usage ranking changes. Selection, drawing and repeated result reads do not rerun search or serialize commands. Clipboard filtering runs only in clipboard mode on a bounded worker with one active and one latest pending request. Old publications are canceled; a pending query clears actionable old results. Normal command typing never scans history. CLI searches query the index directly without changing the visible query or results. Folder commands use the shared neutral glyph family; application rows retain native colored icons.

## Daily launcher flows (0.2)

The search field is a native NSTextField/field-editor delegate: edit notifications update the query synchronously, and movement/Return/Escape selectors reach shared selection actions. The panel handles Command–K; selected-item actions provide open/insert, copy, edit and remove, plus creation and library navigation. Memory-only forms request capture text/template arguments or edit commands. Capture adapters call the existing provider scripts; they do not create a new vault writer. Provider JSON is checked before success and partial daily-link failures remain visible. GUI Quick Note opens the saved note; background CLI capture only saves and returns its path.

Snippet expansion uses an ephemeral bounded matcher and a main-run-loop CGEvent tap. The final trigger key is consumed only after synchronous delivery setup and a second focus/security check; failed checks pass the original event through. Generated events carry a private tag and no modifiers. The shared edit executor removes the preceding keyword, emits Unicode in <=16 UTF-16-unit scalar-safe chunks and restores the template cursor. Automatic expansion leaves the clipboard unchanged. Secure entry, excluded apps, modified/repeat keys, pointer/cursor/app changes and the visible palette reset matching. Application frameworks can interpret injected events differently; native payload checks and offscreen editing do not prove compatibility with every external app.

The direct `ruycast-build compat build-receipt --repo ROOT -- build` route writes host/CLI artifacts bound by v4 receipts; release preparation rejects stale or mismatched artifacts before packaging or installation.

## Clipboard work and resource bounds

Pasteboard access stays on the main thread. A bounded immutable text/file/image snapshot crosses to one utility worker, which owns PNG conversion, Rust retention, history writes and asset cleanup. At most one capture is in flight; polling rechecks the latest clipboard change after it completes. This remains polling, not a guarantee to record every OS clipboard transition. Revision checks prevent stale publications. Imports, deletions and clipboard-setting changes read the latest persisted history inside the same queue transaction so an accepted capture cannot be overwritten by an older main-thread snapshot. Clear intentionally removes it. Cleanup failure after a successful save preserves and publishes the capture with an error.

Process ordering is materialized when a batch or sort choice changes, preserving PID/start-time identity. Native icon caches have at most512 entries and a30-second refresh window; missing apps can recover after installation. Website work has at most64 outstanding origins, four active fetches and1024 retry entries. Icon misses also notify views when slots become available. Preview decoding remains serial and bounded; no speculative larger preview cache was added.

See [performance measurements and limits](PERFORMANCE.md) for reproducible commands and the distinction between model timings, hidden native fixtures and physical desktop measurements.


### Search quality and local recency

The shared Rust index ranks exact IDs/aliases/keywords first, then exact titles, title prefixes, title word prefixes/initials, existing all-term substring matches, and title subsequences. Recency sorts only within the same relevance tier; title ordering remains the deterministic fallback. Empty queries retain the existing usage-count behavior.

`SearchRanking` keeps at most 512 command IDs and successful launcher-selection timestamps in a private `search-ranking.json`. Entries older than 90 days and invalid/future timestamps are removed at load/save. CLI runs, hotkeys, dry runs and failed actions do not train launcher ranking. The typed ranked ABI receives catalog-aligned weights; unknown/stale IDs cannot add commands to a search. Diagnostics expose only entry count and limits. This optional local metadata is included in installer preservation/backup checks. No query, argument, snippet or clipboard text enters it. What was chosen per typed query is kept apart in `search-queries.json`, as keyed hashes with the key in `search-queries.key`; see [Search ranking](CONFIG.md#search-ranking).


Interaction tracing scopes a pending input span to ObjectIdentifier of the native SearchInput. Its representable update completes the span after applying the current binding; dismantle cancels it. Other fields cannot complete/cancel that owner's span. NSHostingView.draw only records an optional callback counter, independent of reconciliation: live layer-backed drawing may bypass that callback. Hidden tests drive the actual retained field/delegate and wait for reconciliation before explicit captures. These are software boundaries, not display presentation.

## Prepared search and migration boundaries

See [ADR0001](adr/0001-native-modular-core.md) for the architecture investigation and scope. `PreparedCommandSearch` retains one immutable catalog and its aligned recency vector. The host realigns only when catalog identity or the successful persistent ranking revision changes. Reset, reload, disabled/removed commands and direct CLI search use the same boundary. A failed ranking save leaves both revision and active entries unchanged. Per-call output buffers remain local: isolated reuse did not provide a repeatable gain and would add mutable ownership.

All Swift targets compile in Swift6 mode with warnings treated as errors in local checks. Compiler probes verify that UI mutation from a nonisolated function and UI access inside a Sendable clipboard worker are rejected. Local architecture tests also reject platform/runtime imports in portable models and manual Swift symbol declarations.


## Concurrency ownership

The MainActor owns native UI state and intents. Main-run-loop timers use an explicit adapter whose callback runs inline on that executor. Explicit stop/cancel methods release event taps, sockets and timers; Swift6.2 isolated destructors provide fallback cleanup. macOS14 deployment compilation/linking is checked, but execution on that OS version has not been performed.

Workers accept Sendable values and callbacks. Clipboard transactions capture immutable settings, history and store references rather than the UI coordinator. `ReplySink` separates synchronous MainActor UI responses from wire responses: bulk clipboard JSON is encoded on the worker and only owned Data crosses to the socket client. The listener retains its descriptor until its accept worker releases its lease; shutdown wakes accept without reusing a closed descriptor.

Each system-search consumer owns a `SystemSearchSession`. Interactive cancellation cannot cancel an independent CLI request. Each session retains at most one running and one latest pending job; a completed job rejoins the serial queue so a typing burst cannot monopolize it. Existing generation checks still reject obsolete UI publications.

`LockedValue` provides closure-scoped NSLock access to Sendable state. Narrow unchecked Sendable owners are limited to audited legacy implementations: configuration observation combines a worker-confined state with locked delivery revisions; clipboard search locks revisions and pending work; resource sampling locks previous counters; analytics, command logs and tracing retain their existing locks and serial writers; system services lock registries and confine their process cache to their worker. These annotations do not make UI state transferable.

Search predicates and empty-query comparators use immutable Sendable snapshots, so their per-item work does not capture MainActor state. Ordinary command searches skip a redundant all-true filtering pass. This keeps compiler isolation and runtime checks enabled while avoiding repeated executor checks inside collection loops.


## Release cost boundaries

The native UI target uses `-Osize` in release builds; portable models and the core retain normal speed optimization. `CommandProjection.emptyQuery` owns stable count-based ordering and applies limits before materializing selected commands. It receives immutable values and never reads UI state. The Rust release profile uses thin LTO with one codegen unit and explicitly retains unwind behavior for C-boundary panic containment.

The release build strips debug/local symbol-table entries after saving matching unstripped executables and the host dSYM under `.build/symbols/`. It verifies every file-backed Mach-O section and UUID before replacing either build output, then records the exact prepared binaries, diagnostics and compiler provenance. The installer verifies that receipt before stopping the current app. Retained diagnostics are local build artifacts and are not included in the app or public source archive.

A headless host has neither palette refresh nor pasteboard polling; its recurring UI timer now runs once per minute solely for retention maintenance. Config watching and its metadata fallback remain independent. Changes in the app folders come from FSEvents, with a check every 15 minutes behind them. The configuration files and folders are watched with kqueue, with a metadata check every minute, or every five seconds where macOS cannot report changes.

## Operational product version

The former Swift version literal is available in [the retired package revision](https://github.com/viggomeesters/ruycast/blob/f1259ea51dd312c3049d6af77b9275a7fdad54e3/Sources/LauncherCore/ProductVersion.swift).

`rust/src/product_version.rs` is the sole production version authority. The Rust reader accepts one owned `CURRENT` semantic-version literal and rejects missing, linked, non-regular, ambiguous, nonliteral or malformed sources. The source exporter binds that exact source to its compiled version and refuses drift before output creation. Rust tests compare the reader with the actual Rust compiler, export an actually rebuilt `17.23.409` tool, and check invalid-source refusal without export/archive creation. `cargo run --quiet --locked --offline --target-dir .build/delivery-tools --manifest-path rust-native/Cargo.toml --bin ruycast-build -- compat version --repo "$PWD" --` invokes the Rust authority directly. The obsolete Python product-version test file was removed under #174; the compatibility wrapper and its import reader are removed under #802.

All sixteen original installer/migration scenarios now run as Rust tests. The Python test module and its unused filesystem helper have been removed. Compiler, export and installer verification use the Rust version authority. Historical Swift expectations and owned fixture tests do not qualify a real host installation or change state/cache/generation/identity boundaries.
