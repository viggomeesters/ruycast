# Architecture

Ruycast is one Rust program with a command line next to it. The app draws with AppKit through Rust bindings (`objc2`); there is no web view, no other language and no server. Everything stays on this Mac, except what a command itself opens and the website icons it fetches.

This page is about how it works now. Older designs are in the Git history and in the [decision records](adr/0001-native-modular-core.md). How it should look is in [Design](DESIGN.md).

## The parts

| Part | What it is |
|---|---|
| `rust/` | The core: configuration and its checks, search ranking, placeholders, calculator, clipboard rules, script folder, links, permissions given on this Mac. No AppKit; it builds and tests on Linux too |
| `rust/src/cli/` | `ruycast` in the terminal. `table.rs` declares every command once; parsing, help and completion follow from it |
| `rust-native/` | The app: window, menu bar, services and everything that talks to macOS |
| `rust-native/src/bin/` | Development tools: `ruycast-build` (build and check), `ruycast-install`, `ruycast-source` (which files are public) |

The core decides, the app connects. A rule that can be tested without a Mac belongs in `rust/`.

## Who owns what

There are three kinds of threads, and one rule: only plain data crosses between them.

- **The runtime thread** (`runtime.rs` and `runtime_*.rs`) owns the state: configuration, catalogue, sessions, clipboard history, open questions. It handles one event at a time from one queue: a key, a request from the CLI, a finished job, a copied item. It never draws and never waits for a slow job.
- **The main thread** (`native*.rs`) owns every window and every AppKit object. It shows the last view that the runtime published and sends back what the user did. It does not search and does not wait for a slow job.
- **Workers** do what can take long: discovering apps, searching files, running scripts, decoding images, reading text in images, writing the configuration. Each has a bounded queue, usually one running job and the newest one waiting. A result carries the request it belongs to, and the runtime drops what nobody waits for any more.

`connected.rs` is the connection between the first two. The runtime publishes a complete, immutable view with a number (the epoch). An action from the screen carries that number and the ID of its row, so that a click on an old list cannot run a new row.

`runtime.rs` has the state and the loop. What the loop calls is in a file of its own:

| `runtime_…` | Concern |
|---|---|
| `window`, `inputs`, `management` | What a window shows; keys and choices in the launcher; the Settings window |
| `fields`, `creation`, `named` | Values a command asks for; a new quicklink; actions by name |
| `commands`, `jobs`, `opens`, `snippets`, `hotkeys` | Finding a command and starting it |
| `completion`, `records` | How a run ended; ranking, usage, logs and remembered values |
| `requests`, `outside` | The command line; links, assistants and every question that comes first |
| `configuration` | Changing the configuration and taking over the result |
| `system`, `clipboard`, `utilities`, `builtins`, `menu`, `answers`, `private`, `welcome`, `weekly`, `paused` | One area each |

`native.rs` has the owner of a window, a `Controller`, and the loop of the app. Its parts:

| `native_…` | Concern |
|---|---|
| `panel`, `outside`, `build` | The window itself and when it may show; clicks outside it; making it |
| `view`, `reconcile` | Taking over a published view; bringing the screen in line with it |
| `keys`, `editing`, `recording`, `pages` | Who gets a key; forms and the input of a command; hotkeys; what the pages send |
| `launcher`, `rows`, `results`, `arguments`, `actions`, `surface`, `settings`, … | One surface each |
| `probe` | What the tests of a hidden window can ask and do; not in the app |

### From key to result

1. The search field changes. The main thread sends the text with its number.
2. The runtime asks the catalogue (`catalog.rs`), an index prepared when commands change, so a key costs a lookup and no serialization. Windows, tabs, files and processes come from workers and are added when they arrive.
3. The runtime publishes rows. The main thread changes only the rows that differ.
4. Return sends the row's ID. The runtime checks it against the current catalogue, asks for arguments or permission where needed, and starts the job.

What this may cost is in [Performance](PERFORMANCE.md); `ruycast performance check` compares the running app with it.

## Files

`profile.rs` knows where everything is. The configuration (`config.json` and the `scripts` folder) may be synced; the rest belongs to one Mac: clipboard history, usage, ranking, remembered values. Permissions for scripts, links and assistants are kept outside the profile, so that a synced folder cannot grant them.

- Writes go through `private_storage.rs`: a private temporary file, then an atomic replacement. The configuration has one writer at a time, in the app or the CLI, and a write based on an old version is refused.
- A file that cannot be read is set aside, never overwritten (`storage_recovery.rs`). A broken configuration keeps the last good one running.
- `observe.rs` follows the configuration with kqueue and `application_watch.rs` the app folders with FSEvents. A slow check behind each covers what macOS does not report.

The list of files and what they hold is in [Configuration](CONFIG.md).

## The terminal, links and assistants

The app listens on `control.sock`, a socket in the private profile folder. `ruycast` is a client of it, and `ruycast mcp` translates between that socket and an assistant. Commands about the configuration also work while the app is not running. Links arrive through macOS.

The app checks every request itself, whatever the client says. `runtime_outside.rs` decides what may start from outside and what is asked on screen first; [Scripts, links and assistants](OUTSIDE.md) has the rules and the threats behind them.

## Scripts

Scripts run in a separate process, started by a small supervisor (`supervision.rs`, `rust/src/script.rs`), without a shell in between. They get a process group of their own, so that ending one also ends what it started. Output is bounded, and a script that was started is never silently started again. Results and choices from scripts are untrusted text.

## Commands and actions

`rust/src/builtins.rs` describes every command that Ruycast brings itself, once: ID, target, title, aliases, symbol, where it is offered, the text it asks for, its own shortcut, what it needs, whether it can be a fallback, whether a link or an assistant may start it, and what it runs. The catalogue, `ruycast commands --all`, the switches under More Commands in Settings, the check of a configuration, the icons, the rules for links and the window layouts read that table.

To add a built-in:

1. Add one row to `ROWS`, where it should stand in the lists, and raise `COUNT`. Take `Offer::Standard` for a command everyone gets, or `optional(…)` for one with a switch in Settings. `Offer::Configuration` also needs its entry in `config/default.json`, because that file is the user's from then on.
2. Give it a `Run`. A new search, effect or utility is a new variant of that enum, and the compiler then names every place that needs a handler: `runtime_builtins.rs` for views, searches and effects, `utilities.rs` for utilities. A layout has its frame in `rust/src/lib.rs`.
3. Name its target in the table of [built-in actions](CONFIG.md); a test looks for it.

Leave `outside` off for anything that changes the configuration, reads private data or can quit an app. Tests check that names are unique, that the symbol exists and that no other source file names a target: elsewhere, ask `builtins::of(command)` what a command is, or `builtins::runs(command, …)`. The catalogue that people already have is recorded in `management_commands.rs`; new commands may be added between those lines, but the lines themselves stay.

`rust-native/src/action_menu.rs` is the same for the actions on a selected row: ID, title, symbol, shortcut and group, also of the file actions. An `Item` can only be made there. `runtime_named.rs` runs them by ID.

## Services

Clipboard capture, hotkeys, snippet expansion and Auto Quit live on the main thread, because macOS wants them there. `background.rs` watches them: a service that fails stops alone, is tried again, and is named in the menu bar icon and `ruycast status`. `crash_record.rs` remembers an unexpected stop. macOS starts the app again after a crash through the LaunchAgent of the installer.

Calls into macOS that can go wrong are behind small tables of functions (`hid_io.rs`, `keyword_io.rs`, `workspace.rs`). Tests replace the whole table, so a test can never type, paste or open something on the Mac it runs on.

## How it is tested

- **Unit tests** beside the code, for rules.
- **Process tests** in `rust-native/tests/`: a real, hidden app with a profile of its own. They press keys, read what is on screen and in the accessibility labels, and check that no window appeared.
- **Layout rules** (`layout_rules.rs`) on those hidden windows: nothing overlaps, is cut off, stands outside the window or has too little contrast.
- **The gate**, `ruycast-build check-native`, runs all of it with a clean build and writes down what was tested. GitHub Actions is not needed for it. Commands are in [the native guide](../rust-native/README.md#current-build-and-validation-routes).

Hidden tests cannot show how something feels. Real hotkeys, permissions, focus between apps and VoiceOver need a person at a Mac.

## Building and releasing

`rust/src/product_version.rs` is the only place with the version. A release build records its sources, both programs and the commands that made them; the installer refuses anything that does not match, keeps the previous version until the new one runs, and puts it back when it does not. `PUBLIC-SOURCE.json` lists every public file with its digest. See [Installation](INSTALLATION.md), [Releasing](RELEASING.md) and [Source export](SOURCE-EXPORT.md).
