# Configuration and control

Configuration defaults to `~/.config/ruycast/config.json`. Choose another folder in **Settings → Advanced → Configuration Folder**, or use the background CLI:

```sh
ruycast config directory                          # Show the active folder
ruycast config directory "$HOME/Documents/Ruycast" # Copy configuration and select this folder
ruycast config path                               # Show the active config.json
```

The folder choice persists in the machine-local `~/.config/ruycast/config-location.json`. CLI commands, Finder launches, login startup and future installations use it automatically. A running host switches without restarting; edits at the new location still reload automatically. An existing destination `config.json` is never overwritten. The previous file remains at its original location as a recovery copy, and is no longer active. An unavailable selected folder reports an error instead of silently creating a fresh configuration.

For an explicit environment override, set `RUYCAST_CONFIG_DIR` to an absolute folder path for both the app and CLI. It takes precedence over the saved choice; unset it before changing folders through Settings or `config directory`. For a separate *runtime profile* in tests, use `RUYCAST_HOME`; its own `config-location.json` and runtime files remain isolated. Precedence: `RUYCAST_CONFIG_DIR` → the profile’s saved directory → the profile itself. `RUSTCAST_HOME` remains a compatible explicit runtime override. Unrelated RustCast profiles are never selected automatically.

If you edit the machine-local selector directly, restart the host to apply that location. Prefer Settings or `config directory` for a live switch.

Only `config.json` moves; move a `scripts` folder yourself. Clipboard history, image assets, analytics, utility state, sockets, locks, logs and the directory selector stay in the local runtime profile. A custom synced folder may expose the scripts, snippets and URLs in your configuration to your sync provider and other synced devices. A new Mac still needs its own app installation, folder selection, permissions and any external scripts. Selecting a folder does not publish it or add it to the source repository.


The shipped version-1 example is `config/default.json`. Unknown fields, invalid types, duplicate IDs/aliases and duplicate/invalid hotkeys fail validation. Configured IDs and aliases are case-insensitive. Commands are data, so an agent can add or remove them without rebuilding the app. Source is available for changing the UI or adding a new kind.

| Field | Meaning |
|---|---|
| `version` | Must be 1 |
| `launcherHotkey`, `clipboardHotkey` | `ctrl+alt+space`, `ctrl+alt+v`; combinations of ctrl/alt/shift/cmd and a supported physical key |
| `clipboard.enabled` | Capture enabled; the persisted runtime pause flag can additionally pause capture |
| `clipboard.limit` | 1–1000 text items; default 200 |
| `clipboard.maxTextBytes` | Per-item UTF-8 limit, 1–1000000; default 100000 |
| `clipboard.retentionDays` | 1–365 days; default 30 |
| `clipboard.excludedApps` | Bundle IDs excluded while in the foreground; concealed/transient items and uncertain app-switch intervals are also skipped |
| `clipboard.recognizeText` | Read the text in copied images so that you can search it; on unless `false`, and only while `clipboard.enabled` is on. It runs on this Mac with the Vision framework of macOS, one image at a time in a separate short-lived process, and uses no network. An image that cannot be read is not tried again. Text that was already found stays with its image until the image is deleted |
| `clipboard.joinCopies` | Pressing ⌘C twice within half a second in the same app adds the new text to the one before it, on a new line; off unless `true`, and only while history records. The result is plain text, also after Undo. Never from an excluded app or marked private, not after a picture or a text that Ruycast itself put on the clipboard, and not longer than `clipboard.maxTextBytes`. History keeps one item instead of the parts, pinned parts excepted; Undo takes them apart for one minute. Needs Accessibility. While it is on, macOS tells Ruycast about key presses in other apps, not in password fields; everything but ⌘C is dropped at once and nothing is kept |
| `clipboard.maxAssetBytes`, `clipboard.maxTotalAssetBytes` | Largest image, at most 100 MB, and room for all images, at most 1 GB; default 15 MB and 100 MB |
| `snippetExpansionEnabled` | Type a keyword anywhere to insert its snippet; off unless `true` |
| `hyperKeyEnabled` | Caps Lock works as Hyper; off unless `true` |
| `separateCommandKeys` | See [Left and right Command](#left-and-right-command) |
| `theme` | `system`, `light`, `dark` or `graphite`; `system` when absent |
| `menuBarVisible` | Show the menu bar icon; on unless `false` |
| `autoQuit` | See [Auto Quit preferences](#auto-quit-preferences) |
| `calculator` | Answers to sums, units, dates and time zones in the launcher; on unless `false` |
| `favorites` | At most 20 command IDs shown in this order while nothing is typed; see [Favorites and suggestions](#favorites-and-suggestions) |
| `showSuggestions` | `false` opens the launcher as a search field only, without favorites and suggestions |
| `fallbacks` | At most 10 command IDs offered with the typed text when nothing matches well; see [Fallbacks](#fallbacks) |
| `scriptFolder` | Folder whose scripts appear as commands; `scripts` next to `config.json` when absent. See [Scripts, links and assistants](OUTSIDE.md) |
| `weeklyErrors` | A short notice once a week when commands failed; on unless `false`. See [Weekly errors](DIAGNOSTICS.md#weekly-errors) |
| `weeklyErrorText` | That notice also shows the last error, which can contain paths; off unless `true` |
| `pausedShortcutsNotice` | A short notice when another app keeps shortcuts paused; on unless `false`. See [When another app pauses shortcuts](#when-another-app-pauses-shortcuts) |
| `commands` | Ordered command array; exact aliases rank first for typed searches, and usage ranks `ruycast search` without a query |

`ruycast config set KEY JSON` changes any of these, also one that is not in the file yet, such as `ruycast config set calculator false`. A setting that does not exist is refused with the name that comes closest.

### Auto Quit preferences

The optional `autoQuit` object stores preferences by application bundle identifier,
independently of launcher command IDs. Missing applications and omitted `enabled`
values are disabled. `minutes` is required and must be a positive whole number
up to 4,294,967,295. Disabling a preference preserves its duration. Bundle identifiers
use letters, digits, hyphens and nonempty period-separated components; identifiers
that differ only by case cannot appear together.

```json
"autoQuit": {
  "test.synthetic.Editor": { "enabled": false, "minutes": 30 }
}
```

Open an application's **Edit** form from its Actions menu in the launcher or
Settings → Applications. Set **Auto Quit** and **Quit after (minutes)**, then save.
An application without a saved preference starts disabled with a proposed
30-minute duration. Disabling retains the saved duration; Cancel discards edits.
Changes to an application's identity require saving and reopening before its
Auto Quit preference can be changed. Concurrent changes to the same preference
report a conflict instead of replacing the other change.

Auto Quit also requires the separate **Allow quitting when activity is unknown**
checkbox for that application. It starts off, including for previously enabled
preferences. Its warning is deliberate: recordings and helper audio can be
missed and interrupted. Do not enable it for a meeting, recording or media app
whose activity you need to preserve. This is an explicit per-app acceptance of
incomplete detection, not a claim that unknown activity is inactive.

```json
"autoQuit": {
  "test.synthetic.Editor": {
    "enabled": true,
    "minutes": 30,
    "allowUnverifiedActivity": true
  }
}
```

The native monitor queries only enabled configured bundle identifiers: every two
seconds while an app counts down, otherwise when an app starts or comes forward,
when the settings change and every 30 seconds. With no enabled app it does not
run. A fresh interval begins when an application is first observed in the
background. Foreground activation, sleep/wake, session locking, process restart,
missing/unknown app state and changes to duration or acknowledgement reset it.
Startup restores no elapsed time. Multiple instances have separate process
lifetimes and intervals. Invalid/unreadable configuration retires all intervals.

Immediately before a normal quit request, the runtime rereads configuration and
checks live process lifetime, foreground state and Core Audio input/output.
Positive input or output activity blocks quitting even with acknowledgement.
Failed/unavailable audio reads, stale identity and notification invalidation
also block. Missing audio process objects remain unknown; unknown coverage is
accepted only by the explicit acknowledgement. The public foreground APIs used
are deprecated Process Manager calls, avoiding AppKit's main-runloop property
cache. API failures fail closed.

Only the main app process has qualified positive Core Audio observations; camera,
screen recording and helper-process activity are not comprehensively detected.
An enabled preference without acknowledgement does not quit the app. No force
kill or automatic save-prompt confirmation is used. A normal request may be
refused or remain pending in a save prompt. When the app keeps running, Ruycast
asks again after 1, 5 and then every 15 minutes, at most five times per idle
interval, and only while the app is known to show no dialog. Foreground use or
disabling/re-enabling starts a fresh interval.
No RAM or compute saving has been measured.

A command requires `id`, `title`, `kind` and `target`; optional `aliases`, `arguments`, `hotkey` and `timeout` customize it. `confirm` on a script asks before every run. Permission for [links and assistants](OUTSIDE.md) is not part of the configuration. `importedHotkey` holds a hotkey that an import brought along; it does nothing until you [activate it](#importing-from-another-configuration).

| Kind | Target |
|---|---|
| `app` | Installed bundle identifier, e.g. `com.apple.Safari` |
| `url` | Absolute URL/deeplink, including custom app schemes; javascript/data URLs are rejected |
| `path` | Absolute or `~/` file/folder path |
| `script` | Absolute or `~/` executable; literal `arguments` that may [ask for values](#arguments), timeout 0.1–300 seconds (default 30) |
| `window` | `left-half`, `right-half`, `first-third`, `center-third`, `last-third`, `first-two-thirds`, `last-two-thirds`, `maximize`, `restore`, `next-screen`, `previous-screen`, `top-half`, `bottom-half`, `top-left-quarter`, `top-right-quarter`, `bottom-left-quarter`, `bottom-right-quarter`, `center`, `almost-maximize`, or `arrangement` with saved `windows`; see [Window layouts](#window-layouts) |
| `builtin` | One of the built-in actions below |

Built-in actions, by target:

| Target | Action |
|---|---|
| `clipboard`, `snippets`, `quicklinks` | Open that view |
| `create-snippet`, `create-quicklink` | Open a new, empty editor |
| `settings`, `analytics`, `welcome` | Ruycast Settings, Ruycast Dashboard, the guide of the first start |
| `open-config`, `reload-config`, `restart` | Open Configuration, Reload Configuration, Restart Ruycast |
| `search-files`, `search-menu-items`, `switch-windows`, `search-safari-tabs`, `apple-shortcuts`, `kill-process` | Open that search |
| `system-monitor`, `lock-screen`, `open-webcam` | System Monitor, lock the screen, webcam preview |
| `save-window-arrangement` | Save where the open windows are, as a command that puts them back |
| `utility-set-text`, `utility-paste-text`, `utility-text-history` | Keep a text, paste it, browse older texts |
| `utility-generate-password`, `utility-password-history` | Generate a password, browse earlier ones |
| `utility-generate-username`, `utility-username-history` | Generate a username, browse earlier ones |
| `utility-generate-credentials` | Generate a username and a password together |

Without configuration Ruycast offers Settings, Dashboard, the guide, the three
configuration actions, System Monitor, Open Webcam, Save Window Arrangement,
the window layouts from `top-half` on, and the searches for windows, menu
actions, Safari tabs, files and Apple Shortcuts. A new configuration file starts
with the clipboard, snippet and quicklink commands and the other layouts, which
you can remove. The rest appears once you add it, for example under
[More Commands](#settings-and-configuration-keys). The earlier targets `utility-password`, `utility-username` and
`utility-generate-password-characters` (a password without words) keep working
for commands that already use them.

Generated passwords are kept in **Password History**, the latest 50, in the
macOS Keychain. macOS may ask whether Ruycast may use that item. The new value is
copied before that, so take the time you need; values that you generate meanwhile
are added too. If you refuse, or the Keychain gives an error, a notice says that
the value was copied but not kept, and the history stays as it was. The notice
waits while the screen is locked, and Password History says it too until you open
it. A refusal counts for every value that was waiting; the next one you generate
asks again. While macOS waits for you, Password History says that it waits for
the Keychain; the other commands and histories work as usual. Quitting Ruycast
does not wait for the answer, and the next start says that a value may be
missing. The username of Generate Username and Password is copied, not kept.

**Text History** keeps the latest 100 texts of Set Text, at most 100 KB each. Its
actions (⌘K) work on one text:

- **Name…** (⌘E) gives it a name, which the list then shows with the text behind
  it. Search finds the name and the text. An empty name removes it.
- **Mask** (⇧⌘M) hides the text in Ruycast. The row shows the name, or `••••`
  and the length. Search then finds the name only, not what is in the text. Type
  Text, Use Text and Paste Text still use the text itself. **Unmask** shows it
  again.
- **Delete** (⌃X) removes it, and ⌘Z or Undo in the notice brings it back for a
  while, like [other removals](#clipboard-history). When it is the text that Paste
  Text types, Paste Text has no text until you set or choose another one;
  otherwise a deleted text would still be stored and typed.

A text with a name or a mask stays when newer texts arrive: the oldest text
without either leaves the list first. When all 100 have one, Paste Text gets the
new text but the list does not, and a notice says so. Bringing a text back in a
full list works the same way: the oldest text without a name or a mask goes, and
the notice says so. Setting the same text again keeps its name and mask.

`ruycast search "" --mode text-history` and assistants get the same titles as the
launcher, so a masked text is also masked there, and no command prints it. A mask
hides a text from the screen; it does not encrypt it. The text is readable in
`utilities.json`, a file only your account can open. Keep passwords in a password
manager. An older version of Ruycast reads the same file, but it shows masked
texts and drops names and masks the next time it saves a text or a username.

Configured hotkeys are physical macOS keycodes (US key-position naming). An initial hotkey conflict is visible in `status.hotkeyWarnings`; choose another hotkey. A reload conflict keeps the existing bindings and reports an error.

Use `right-alt+k` for Right Option, `fn+k` for Fn plus an ordinary key, or `fn`
for a short Fn/Globe tap. Use `double:ctrl`, `double:alt`, `double:cmd`,
`double:space`, `double:fn` or `double:right-cmd` for two short taps.
Recording a hotkey takes a double tap of ⌃, ⌥, ⌘, ⇧ or Fn too: press it twice
quickly. With `separateCommandKeys` on, the left and right ⌘ are recorded apart. Other double taps are set in the configuration file or with the CLI. They observe
both taps and leave the key events available to the focused app. A single
tap binding cannot share the same physical key with a double tap binding.
These bindings require Accessibility and Input Monitoring. Fn/Globe works
when macOS delivers the key event to the app's keyboard filter.

## CLI

### Importing from another configuration

Use `ruycast config import-commands SOURCE --dry-run` to preview a local
import of URL and file quicklinks and scripts from another Ruycast
`config.json`. Remove `--dry-run` to apply it. The CLI uses the destination
profile selected by `RUYCAST_HOME`. If you still use the separate local beta,
point that variable at its existing profile,
`~/Library/Application Support/Ruycast Rust Preview`, and use its CLI.
Unset `RUYCAST_CONFIG_DIR` and `RUSTCAST_CONFIG_DIR` for these commands and
check `ruycast config path` before applying the import.

Exact repeats are skipped. Conflicting entries are reported and existing
commands are kept. The import keeps script paths and arguments and reports
unavailable script files. Scripts are executed only when invoked separately.
`added` lists what every new command opens or runs. Read it before you import a file from someone else.
Use `ruycast config import-commands SOURCE --without-hotkeys` when the original app keeps using the hotkeys.
They are saved as `importedHotkey`, and the launcher shows them as inactive. Rerunning the import
also restores the display for matching commands imported by earlier betas.

To move these hotkeys to the destination profile, first run
`ruycast config activate-imported-hotkeys --dry-run` there. Release the
matching hotkeys in the previous app, then run
`ruycast config activate-imported-hotkeys --expect-sha256 SHA`, using the
destination hash returned by `config get`. Activation checks for collisions
and retains the previous destination configuration if the running app rejects
the new bindings. Caps Lock as Hyper needs a single app handling the remap.

Use `ruycast config import-window-hotkeys SOURCE --dry-run` to check window
hotkeys separately. The source command ID and layout must match an enabled
command in the destination. Save a copy of the source configuration before
releasing its hotkeys and use that copy as `SOURCE` for the import. Check
that the running destination reports Accessibility access, release the old
hotkeys, then apply with `--expect-sha256 SHA`. The destination keeps its
other command settings.

### Output, help and exit codes

In a terminal the CLI prints readable text and short tables, and errors on
standard error. Bold headings are left out when `NO_COLOR` is set. In a pipe, a
script or with `--json`, which may stand anywhere, it prints one line of JSON on
standard output: `{"ok":true,...}` or `{"ok":false,"error":"..."}`.

| Exit code | Meaning |
|---|---|
| 0 | Done |
| 1 | The command failed, or Ruycast refused it. Also when `performance check` finds something over budget |
| 2 | Wrong usage: an unknown command or option, or a missing or invalid argument. Nothing was attempted |

`ruycast help`, `ruycast help snippets add` and `ruycast snippets add --help`
explain commands. Mistyped names get a suggestion. Write `--` before text that
starts with two dashes, such as `ruycast search -- --json`. Commands that search
for words read `-h` as such a word; use `--help` there.

A reply that cannot be written, for example because the disk is full, exits 1.
In a terminal `config get` prints the hash for `--expect-sha256` on standard
error, so standard output stays valid JSON.

Shell completion:

```sh
# zsh, in ~/.zshrc after compinit
autoload -U bashcompinit
bashcompinit
complete -o nospace -o default -C 'ruycast __complete zsh' ruycast

# bash, in ~/.bashrc; also for the bash 3.2 of macOS
complete -o nospace -C 'ruycast __complete bash' ruycast

# fish, in ~/.config/fish/completions/ruycast.fish
complete -c ruycast -f -a '(ruycast __complete fish (commandline -cp))'
```

`ruycast completion zsh|bash|fish` prints these lines. The shell then asks `ruycast` itself what may follow. That reads the words on the line and the names of files, works without the running app, and keeps or runs nothing.

### Commands

Commands about the configuration and scripts work while Ruycast is stopped; the others need the running app. `ruycast help COMMAND` explains the arguments of each.

**Looking around**

- `ruycast status`: process/profile/version, commands/discovered apps, clip count and state, Accessibility, config and hotkey errors. No clipboard bodies. `configFallback` is `last-good` or `defaults` while `config.json` cannot be used, `clipboardRecovery` and `recoveredFiles` name set-aside files that you have not restored or dismissed, `stoppedServices` lists background services that stopped after an error, and `stability` holds the last unexpected restart and internal error. `ruycast version` prints the version of the command-line tool.
- `ruycast commands [--all]`: the configured commands. `--all` adds the standard commands, discovered applications and System Settings panes, which `run` also accepts.
- `ruycast search [QUERY] [--mode MODE] [--limit N]`: ranked matches over that same catalogue, or over another source with `--mode`. Without `--limit` the command catalogue gives at most 100 results; `--limit 0` gives all. Other sources keep their own bounds.
- `ruycast processes [QUERY]`: running apps and processes with their processor and memory use, and an ID for `run`, which then asks that process to quit.
- `ruycast monitor`: the figures of System Monitor once, without its window: processor, memory, disk and battery.
- `ruycast usage`: successful action counts collected since Ruycast started recording them; historical Raycast evidence is separate. [Analytics](ANALYTICS.md), [logs and response times](DIAGNOSTICS.md) and [budgets](PERFORMANCE.md) have pages of their own.

**Running and opening**

- `ruycast run ID_OR_ALIAS [--dry-run] [--input JSON_OR_TEXT] [--secrets] [--app BUNDLE_ID] [--confirm]`: execute or inspect; dry run neither executes nor increments usage. `--input` fills in [arguments](#arguments) and `--secrets` asks for passwords. `--app` opens a link, file or folder once with that app and does not change the saved `applicationID`; other kinds refuse it. A script marked `confirm` asks on screen, unless you pass `--confirm`. A new or changed script from the folder always asks. For an ID from `processes`, `ruycast run ID --force-quit --confirm` ends the process at once without saving. A menu action runs in the app that the search found it in: pass the `foreground` object of that search's `--json` reply as `ruycast run ID --foreground JSON` when another app may have come to the front since.
- `ruycast window LAYOUT`: execute the configured `window.LAYOUT` action.
- `ruycast show [MODE]`: open the launcher or one view, such as `ruycast show clipboard`.
- `ruycast welcome`: open the guide of the first start again. It opens by itself only on a profile that nobody used before; the file `welcome-pending` in the profile holds the step until you finish or close the guide. Until the clipboard step is passed nothing is recorded, whatever `clipboard.enabled` says. While a form is open in Settings the guide does not open.

**Snippets, quicklinks and favorites**

- `ruycast snippets add --name NAME [--text TEXT] [--keyword KEYWORD] [--output plain|teams|html] [--alias ALIAS] [--hotkey KEYS] [--id ID]`, and `ruycast snippets list`, `ruycast snippets show`, `ruycast snippets remove`.
- `ruycast quicklinks add --name NAME --url URL [--app BUNDLE_ID]`, or `ruycast quicklinks add --name NAME --path PATH` for a file or folder, both with `[--alias ALIAS] [--hotkey KEYS] [--id ID]`, and `ruycast quicklinks list`, `ruycast quicklinks show`, `ruycast quicklinks remove`.

  Repeat `--alias` for more names. Both `add` commands also take a complete JSON object, and [Snippets, inputs and quicklinks](#snippets-inputs-and-quicklinks-02) has examples.
- `ruycast favorites list`, `ruycast favorites add ID`, `ruycast favorites remove ID`, `ruycast favorites move ID PLACE`: see [Favorites and suggestions](#favorites-and-suggestions).

**Clipboard history and utilities**

- `ruycast clipboard list [QUERY]`, `ruycast clipboard copy ID`, `ruycast clipboard paste ID`, `ruycast clipboard delete ID`, `ruycast clipboard pause`, `ruycast clipboard resume`.
- `ruycast clipboard clear [--pinned]` keeps pinned items unless you add `--pinned`, and reports how many it kept. `ruycast clipboard clear --with-damaged-copies` and `ruycast clipboard restore` are about [damaged histories](#local-files).
- `ruycast clipboard export [QUERY]` prints the items as JSON, with everything you copied in it, so mind where you save it. `ruycast clipboard import @FILE` takes the text and file items that a [Raycast import](#raycast-import) makes, with IDs that start with `raycast-`, at most 100 items and 1 MiB at a time; the limits and excluded apps of this Mac apply. It refuses the export of Ruycast itself, so these two do not move a history to another Mac.
- `ruycast utilities import JSON_OR_@FILE` adds the saved text and the text and username histories of the utilities: an object with `savedText`, `textHistory` and `usernameHistory`, whose entries have a `value` and a `created` date; a text can also have a `label` (its name) and `"secret": true` (masked). An import fills the free places of a history and pushes nothing out. What you have already stays, and passwords are not accepted.
- `ruycast arguments list`, `ruycast arguments clear [ID]`: see [Arguments](#arguments). `ruycast search-ranking summary`, `ruycast search-ranking reset --confirm`: see [Search ranking](#search-ranking).

`ruycast run` with a command that generates a password copies it first and then waits up to 30 seconds for the history. `utilitiesStorageOutcome` in the JSON answer says what became of it: `published` (kept), `unchanged` or `unknown`. If it was copied but not kept, the answer is `"ok":false` with `"actionCompleted":true` and the reason. If the Keychain still waits after that time, the answer is `"ok":true` with `unknown` and a `durabilityWarning`, and the history is saved once you answer. The same goes for a run that ends early, for example because you quit Ruycast. So `"ok":true` means that the value was copied; only `published` means that it was kept too. Do not run it again for `actionCompleted`: that makes another password.

**Scripts, links and assistants**

- `ruycast scripts list`, `ruycast scripts new`, `ruycast scripts approve`, `ruycast scripts check`, `ruycast links allow`, `ruycast links deny`, `ruycast mcp`, `ruycast mcp allow`, `ruycast mcp deny`: see [Scripts, links and assistants](OUTSIDE.md).

**Configuration**

- `ruycast config path`, `ruycast config directory [ABSOLUTE_PATH]`: where it is, and choosing another folder.
- `ruycast config get`, `ruycast config init`, `ruycast config validate [PATH]`, `ruycast config reload` (also `ruycast reload`).
- `ruycast config set KEY JSON`, `ruycast config add JSON`, `ruycast config remove ID`.
- `ruycast config replace @FILE --expect-sha256 SHA` replaces the whole file, for example after editing a copy. It needs the hash that `config get` gave with that copy, so a change made in the meantime is never lost. The other commands that change the configuration take `--expect-sha256 SHA` as an option: `config set`, `config add`, `config remove`, `snippets add`, `snippets remove`, `quicklinks add`, `quicklinks remove`, `config import-commands`, `config activate-imported-hotkeys` and `config import-window-hotkeys`.

**Starting and stopping**

- `ruycast services restart`: start background services (clipboard capture, Auto Quit) that stopped after an error. Ruycast tries twice by itself, after 10 seconds and after a minute.
- `ruycast recovery dismiss`: stop reporting [files that were set aside](#local-files).
- `ruycast start [--headless]`, `ruycast quit`: explicit lifecycle. Headless mode uses an isolated profile in tests, registers no hotkeys and captures no clipboard.
- `ruycast restart [--headless]`: stop the profile's running host and start it again; with no host running it behaves like `start`. When the production LaunchAgent (`nl.viggomeesters.ruycast`) owns the profile, the restart goes through `launchctl kickstart -k` so launchd keeps its pinned `RUYCAST_HOME`; a host started by hand for that profile is quit first, `--headless` is refused, and the command refuses without quitting anything when `launchctl print` cannot inspect the job. Otherwise the CLI quits the host, waits until `control.sock` is gone and starts it again; a headless host stays headless. The reply is the new `status`, including the new `pid`; the command exits non-zero when the host does not come back. `reload` only re-reads configuration.

For direct local integrations the profile contains `control.sock`. Send one JSON object terminated by newline, max 1 MiB; the reply is one JSON object terminated by newline. Supported operations are visible in `AppState.handle`; the CLI is the maintained interface. No network listener is started.

## Local files

`config.json` is never replaced while it cannot be read or validated. Ruycast then runs on `config.last-good.json`, a private copy of the last configuration that worked, kept in the profile. Without that copy it runs on the defaults with clipboard history off; existing history is not trimmed. Changes from Settings and the CLI are refused until the file is fixed, and the fixed file loads without a restart; Auto Quit is paused until then. The same happens when `config.json` has disappeared: put it back, or run `ruycast config init` to start over with defaults. A new default file is only made when there is no last-good copy either. A `clipboard.json` that cannot be read at start becomes `clipboard.damaged-DATE.json`, with its images in `clipboard-assets.damaged-DATE`; Ruycast never deletes either by itself. The clipboard view and `status` keep naming them until you answer: repair the JSON and run `ruycast clipboard restore` to merge the entries and images back (the copies stay), or run `ruycast recovery dismiss` to stop the report. Do not move the images back by hand while Ruycast runs: images the current history does not use are cleaned up. `ruycast clipboard clear` names leftover copies and deletes them only with `--with-damaged-copies`. `usage.json`, `utilities.json`, `search-ranking.json` and `search-queries.json` with its key are set aside the same way. A damaged command log or `analytics.json` stays in place, unused, until you reset it.

`config.json` in the selected directory owns settings; `clipboard.json` holds the clipboard history, with pins and the text found in images; `usage.json` holds action counts; `utilities.json` holds the text of Paste Text and the text and username histories, with names and masks; `paused.json` holds the capture pause preference; `password-unsaved` is empty and only there while a generated password waits for the Keychain, or until you were told that it was not kept; `weekly-errors.json` holds when the next [weekly notice](DIAGNOSTICS.md#weekly-errors) can come; approved scripts and allowed commands are kept outside the profile, in `~/Library/Application Support/Ruycast`. `control.sock`, `instance.lock`, `config.lock` and `launcher.log` are runtime files. Keep runtime/history files outside configuration Git. `RUYCAST_HOME` selects a separate local runtime profile; the production LaunchAgent pins that profile explicitly.

Do not start a second profile casually: each non-headless profile registers its own hotkeys and observes the same system clipboard. The instance lock guarantees one host per profile, not a machine-wide singleton across deliberately separate profiles.

## Clipboard history

Pinned items stay when the number and age limits remove others; an item of an app that you exclude later loses that protection and cannot be pinned or edited. Clearing the history or deleting the last hour or day keeps pinned items. Deleting a pinned item by itself, or unpinning it, still works as asked; an old item starts its time again when you unpin it.

When the image storage is full, the oldest images that are not pinned make room for a new one. When pinned images fill it, a new image is refused and Ruycast says so.

An edit is saved as a new item and the original stays. Several chosen items paste in the order in which you chose them: texts become lines of one text, files become one list, and a mix of kinds is offered to the app as separate items, of which some apps take only the first.

An older version of Ruycast reads the same `clipboard.json`. It does not know pins or found text, applies its own limits to all items and drops those two fields the next time it saves.

A removed clipboard item, command or file can be brought back: with **Undo** in the notice, which stays for 10 seconds, or with ⌘Z in the launcher, for one minute. Until then a removed item stays in memory, and its image in the private profile; quitting Ruycast ends that earlier and deletes those images. After a crash or a forced quit nothing can be brought back, and the images left behind are deleted at the next start. A notice brings back its own removal; ⌘Z brings back the latest, but first undoes what you typed in the search field since. Items that you bring back stay at least until the limits are applied again, within a minute. A file from the search goes to the Trash of macOS.

## Calculator

Type a sum, conversion, date or time in the launcher. The answer is the first result and Return copies it. Below the answer is how the text was read. Nothing leaves the Mac and nothing you type is logged. Set `calculator` to `false` to turn it off.

| Kind | Examples |
|---|---|
| Sums | `2 + 3 * 4`, `2^10`, `20% of 80`, `100 + 19%`, `10 mod 3`, `max(1, 5)`, `sin(30°)` |
| Functions | `sqrt`, `abs`, `round`, `floor`, `ceil`, `min`, `max`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `ln`, `log`, `log2`, `exp`; angles are radians unless marked with `°` |
| Units | `10 km in miles`, `72 f to c`, `3,5 kg naar lb`; length, mass, temperature, area, volume (US), speed, data, time, energy and pressure |
| Number bases | `255 in hex`, `10 to binary`, `0xff in decimal` |
| Dates | `today + 45 days`, `1 mar + 2 weeks`, `days until 1 mar`, `dagen tot 1 maart`, `days between 1 mar and 5 apr`, `2 weken geleden` |
| Time zones | `time in New York`, `15:00 in Tokyo` (your time), `9:30 pst to cet` |

**Decimal marks.** When a number has both separators, the last one is the decimal mark: `1,234.5` and `1.234,5` are the same number. A separator that repeats groups thousands. A single separator is the decimal mark, unless exactly three digits follow it. Only `1.234` and `1,234` can be read both ways: they follow the other numbers in the sum, and otherwise the region set in macOS. Mixing both styles gives no answer.

**When there is no answer.** The whole query must be a sum or conversion. Numbers with only `-` or `/` between them and no spaces are more often a date, range, ratio, phone number or address, such as `2023/2024`, `9.30-17.00` and `555-1234`, and give no answer. Add spaces or an equals sign to calculate them: `24 / 7` or `24/7=`. A spaced date such as `15 / 12 / 2026` gives no answer either. Currency is not supported.

Sums are exact: `0.1 + 0.2 - 0.3` is 0. Only results without an end, such as `1 / 3`, are rounded to 15 digits. For data, capitals count: `Mb` is megabit and `MB` is megabyte. Without any capitals in the query, `mb` means megabyte. An item whose name or alias is exactly the typed text stays above the answer.

Months and years keep the day of the month and end on the last day of a shorter month. A date without a year is its next occurrence. Time zones come from the database in macOS.

## Favorites and suggestions

Before you type, the launcher shows your favorites and below them the five commands you opened last. Someone new sees a few commands to begin with. The suggestions come from the times that already rank search results on this Mac; nothing else is kept. A snippet that was only edited is not a suggestion.

**Add to Favorites** (⇧⌘F) in the actions menu pins the selected command, and the same keys take it away. ⌥⌘↑ and ⌥⌘↓ move it. ⌘1 to ⌘9 open the first nine rows. From the command line: `ruycast favorites list`, `add ID`, `remove ID` and `move ID PLACE`.

The order is `favorites` in the configuration. An ID without a command is kept and not shown; moving goes past the next favorite that you see. **Settings → General → Favorites and Suggestions** turns the list off, so that the launcher is a search field until you type. After a link opened the launcher no row is selected.

## Fallbacks

When nothing matches the query, or only loosely, the launcher offers commands that take the typed text: `Search the Web for “…”`. Nothing is sent until you press Return, and Return does nothing until all sources have been searched or you select the row with an arrow key. Without a `fallbacks` setting this is one web search with DuckDuckGo. An empty list turns fallbacks off.

```json
"fallbacks": ["quicklink.web-search", "files", "script.add-task"]
```

A command can be a fallback when it is a quicklink or script with exactly one text field, which is no password, or a `search-files` command. Other, disabled and unknown IDs are skipped. To use another search engine, save your own quicklink under the ID `quicklink.web-search`, for example by editing Search the Web in the launcher:

```sh
ruycast quicklinks add '{"id":"quicklink.web-search","title":"Search the Web","kind":"url","target":"https://www.example.com/search?q={query}"}'
```

## Files, folders and other apps

**Search Files** (alias `files`) finds files and folders by name. In ⌘K, or with the shortcut alone:

| Action | Keys | Does |
|---|---|---|
| Open | Return | Opens it in its own app |
| Open With… | ⌘O | Lists the apps that can open it and opens it once |
| Show in Finder | ⌘Return | Selects it in its folder |
| Quick Look | ⌘Y | Shows it without opening it |
| Copy File, Copy Path | ⌥⌘C, ⇧⌘C | Puts the file, or its path as text, on the clipboard |
| Move to Trash | ⌃X | Can be undone for a minute |

**When files are missing.** Search Files asks Spotlight, the index of macOS. That index can stop taking in new files while macOS still calls it enabled. Ruycast says so when it is sure, in the empty list and in a line below what it did find. Restarting the Mac may help. If it does not, let macOS build the index again: add your disk to **Search Privacy** in System Settings → Spotlight and remove it again.

To see this, Ruycast keeps one or two small files, named `Spotlight check`, in `~/Library/Application Support/Ruycast`, with what it saw in `spotlight.json` beside them. While you search for files it asks Spotlight for them, at most once in three minutes. It only says that the index stands still when all of this is true: an earlier file was found there and still is, a newer one of at least half an hour old is not, the Mac was awake that long and on for two hours, and two looks at least ten minutes apart saw no movement in the index: no newer dates, and the same count of a fixed sample, about one file in fifty. So it says nothing when it never saw the index work, shortly after a restart, or about a disk or folder that you left out. It says that the index is still being built when that sample grows fast while the newer file is missing. macOS may also put indexing off for a long time, for example to save power; that can look the same. An index that is off is only named in an empty list.

A file search from the command line waits at most 1.5 seconds for a look that is still running. The small files stay when you remove Ruycast; you can delete them.

`ruycast status` has the answer of the last hour in `fileIndex`: `working`, `building`, `stalled`, `stuck` when a restart did not help, `off`, or `unknown` when nothing is proven.

Open With… also works for quicklinks and saved folders. **Always Open With…** (⇧⌘O) saves the app on a command of your own, as `applicationID`; choose macOS Default there to undo it. The list opens on the app that is saved, also when it is no longer installed, and on nothing when none is saved, so a second Return changes nothing. `ruycast run ID --app com.apple.Safari` opens something once in that app.

### Quicklinks from the browser

**Create Quicklink** starts with the address and title of the tab in front in Safari, Google Chrome, Brave, Microsoft Edge or Vivaldi. macOS asks once per browser whether Ruycast may see it. Without a browser in front it takes a copied link; other copied text is never filled in, and a user name or password is taken out of the address. The four Chromium browsers say when a window is private, and then nothing is read. **Safari does not tell this**, so a private Safari window cannot be recognized: its address is filled in like any other. Nothing is saved until you press Save.

## Window layouts

Press Left, Right, Top or Bottom Half again within four seconds and the window steps through 1/2, 1/3 and 2/3 of the display. The first press always gives a half. Moving the window yourself or waiting longer starts at a half again. Quick presses all count, also during a move. An app that cannot be that small stays within the display. Restore returns to the frame from before the first press. Center keeps the window's size.

Run **Save Window Arrangement** in the launcher and type a name to save the open windows. The name becomes a command that puts them back; give it an alias or hotkey like any other command. Saving under an existing name replaces that arrangement. The command holds its windows, so removing it removes the arrangement:

```json
{"id":"arrangement.work","title":"Work","kind":"window","target":"arrangement","windows":[
  {"app":"com.example.editor","title":"Notes","frame":{"x":0,"y":0,"width":0.5,"height":1},"display":0}
]}
```

`frame` is a fraction of the display's usable area. Saving also adds a `displayID`, which keeps the window on the same display when displays change places; without a match, `display` counts from the main display (0), and otherwise the window goes to the main one. For each saved window the launcher takes the open window of that app with the same title, then one with a related title. A window under another title is only used when it is the only one left for the only saved window left. It opens no apps, and says how many windows were not found. Dialogs, minimized and full-screen windows are not saved. A window hotkey pressed during a restore stops it. Window titles are stored in `config.json`; remove `title` if you prefer not to keep them.

## Snippets, inputs and quicklinks (0.2)

`kind: "snippet"` uses `target` for its text and an optional `keyword` for automatic expansion. Keywords are unique, case-sensitive, at most 64 characters, without whitespace. Names and keywords are searchable. Snippet text is excluded from the normalized search haystack. `snippetExpansionEnabled` defaults to false; only this explicit flag enables a keystroke tap. Ruycast suspends expansion while Raycast runs, in secure entry, recognized password fields, excluded apps, or while its palette is visible. It requires Accessibility and possibly Input Monitoring. Turn it on with **Settings → General → Expand Snippets While Typing**, which also shows the permission that is missing. It never grants permission or quits Raycast automatically.

URL quicklinks support `{query}`, `{argument}`, named `{Place}` and `{argument name="Name" options="One,Two" default="One"}` inputs. Values are percent-encoded individually. Snippets support named arguments, `{clipboard}`, `{cursor}`, `{date}`, `{time}`, `{day}`, `{datetime}` and `{date format="yyyyMMdd-HHmm"}`. `{datetime}` renders the current local date and time as `25 October 2025 19:35`, with the month in your system language. Use `{datetime:yyyy-MM-dd HH:mm}` for the previous numeric format. The existing imported token forms are covered. Automatic expansion uses defaults for argument fields; snippets needing a human value remain available in the launcher and prompt there.

### Placeholders

| Placeholder | Result |
|---|---|
| `{date}`, `{time}`, `{datetime}`, `{day}` | Now; add `format="…"` for another form |
| `{date +3d}`, `{time -30m}`, `{date offset="+1M -1d"}` | Now with steps: `m` minutes, `h` hours, `d` days, `w` weeks, `M` months, `y` years. A month ends on the last day of a shorter month |
| `{clipboard}` | Copied text |
| `{clipboard offset=1}` | Text copied before the current one, from clipboard history |
| `{literal-brace}` | An opening brace that starts no placeholder: `{literal-brace}date}` gives `{date}`. Save as Snippet uses it to keep copied text as it is |
| `{selection}` | Text selected in the app in front; needs Accessibility. Never read from apps in `clipboard.excludedApps` or while a password is typed |
| `{snippet name="Signature"}` | Another snippet, by title, keyword, alias or ID, at most 8 levels deep; its own placeholders work as if typed here |
| `{uuid}` | A new random identifier |
| `{cursor}` | Where the cursor ends up, in snippets |

### Arguments

Quicklinks, snippets, the `arguments` of a script and [scripts in the script folder](OUTSIDE.md) ask for values in the same way. Up to three short ones are filled in after the name of the command in the search row: Tab goes to the next, Shift-Tab back, Return runs the command or goes to the first value that is still missing, Escape goes back. ⌘Return opens the form, which also comes by itself for more or longer values. A command name with a space behind it starts filling in at once; a name can have spaces of its own, and a shorter one then waits until the longer one cannot follow any more. Text behind a command that asks for a password first is not used: the field starts empty, and nothing offers to search for that text.

| In a quicklink, snippet or script argument | In a script header | Meaning |
|---|---|---|
| `{argument name="Name"}` | `argument = Name` | Text that has to be filled in |
| `… options="One, Two"` | `…; type=choice; options=One, Two` | One of these: Up and Down, a first letter, or Space for the list |
| `… default="One"` | `…; default=One` | Filled in beforehand |
| `… optional` | `…; optional` | May stay empty, also when it has a default: choose None or clear the text |
| `… remember` | `…; remember` | Starts with the value of the last run that succeeded |
| `… type="password"` | `…; type=password` | Shown as dots; never remembered, logged or shown in a question. It cannot have options, a default or `remember` |

The last values are in the private `argument-values.json` in the profile on this Mac, never in the configuration folder. `ruycast arguments list` names the commands that have them, `ruycast arguments clear [ID]` forgets them, and so does removing the command or its `remember`. While the script folder has a problem they are kept.

A password goes into the address or text of a quicklink or snippet; a script [reads it from standard input](OUTSIDE.md#passwords). On the clipboard it is marked as confidential, so clipboard histories that respect that mark, such as the one in Ruycast, skip it. A snippet that asks for a password does not expand by its keyword. A type that Ruycast does not know is treated as a password.

The editors of snippets, quicklinks and scripts offer the placeholders under **Insert Placeholder**; in a script it fills the argument box you were in. Below the text they show which values will be asked for, or what is wrong with a placeholder: an unknown name such as `{clipbord}`, an unknown modifier, a missing `}` or quote. It is a warning; the text can still be saved.

In the text of a snippet, Tab types a tab; press **Control–Tab** to go to the next field. In a script argument Tab goes to the next field and **Option–Tab** types a tab.

Add modifiers after a `|`, applied from left to right: `{clipboard | trim | uppercase}`. They are `uppercase`, `lowercase`, `trim`, `percent-encode`, `json` (a quoted JSON string) and `raw`. With `{snippet}` only `raw` can be used, in a quicklink.

**In a quicklink**, `{clipboard}` and `{selection}` after a `?` or `#` are one value and are percent-encoded like typed text. Earlier in the address, characters that are valid there stay as they are. So `https://web.archive.org/web/{clipboard}` works with a copied address and `https://github.com/{clipboard}` with `owner/name`. The text of a nested snippet is encoded in the same way. Use `raw` to insert the text unchanged.

**In the `arguments` of a script**, `{argument name="…"}` may stand anywhere, also inside a longer argument, with the same options and modifiers. Ruycast passes the value on as text, without a shell of its own. When the program is a shell or a language, keep the value out of its code: `sh -c "say {argument name=\"Text\"}"` runs whatever is typed. Links and assistants cannot use such a script; [this is how to write it](OUTSIDE.md#assistants-mcp):

```json
{"id":"script.resize","title":"Resize image","kind":"script","target":"~/bin/resize","aliases":[],
 "arguments":["--width={argument name=\"Width\" default=\"1200\"}", "{argument name=\"Format\" options=\"png, jpeg\"}", "{selection}"]}
```

`{selection}`, `{clipboard}` (also with `offset`) and `{snippet name="…"}`, with modifiers, are filled in when they are the whole argument (put `--` before one if the program has options, because copied text can start with `-`), and so are `{input}`, `{uuid}` and a date with a step, format or modifier such as `{date +1d}`. The snippet may not ask for anything itself. Everything else in braces reaches the script as it is: `awk '{print $1}'`, JSON and format texts have braces of their own, and a bare `{date}` or `{time}` is such a format text for some programs. Write `{date | trim}` when you do want today's date.

A `type="password"` argument has to be a whole argument. The script does not get it there but as a line on standard input, [like a script in the folder](OUTSIDE.md#passwords). A link or an assistant gets the same questions and checks. It cannot run a script that reads the selection, the clipboard or a snippet.

**With a keyword**, typing replaces the selection and history is not read, so snippets with `{selection}` or `{clipboard offset=1}` run from the launcher only. Selected and copied text is never logged.

Script commands can declare `inputPrompt`, whose text comes first when there are other arguments, and include exact `{input}` or `{uuid}` argument tokens. Tokens substitute whole argv elements, with no shell expansion. `ruycast run ID --input '123'` preserves literal text; a JSON object supplies named fields, e.g. `--input '{"Query":"coffee & tea"}'`. Missing required values fail before execution. A password is refused in `--input`, because other processes and the shell history can read it; [`--secrets`](OUTSIDE.md#passwords) asks for it or reads it from standard input. `--dry-run` resolves the definition without executing it.

Manage them from the command line with plain options or a complete JSON object:

```sh
ruycast snippets add --name 'Best regards' --keyword ';br' --text 'Best regards,'
pbpaste | ruycast snippets add --name 'Meeting notes'
ruycast quicklinks add --name 'Search maps' --url 'https://example.com/maps?q={query}' --alias maps
ruycast snippets add '{"id":"snippet.hi","title":"Hi","kind":"snippet","target":"Hi {cursor}"}'
```

Without `--text`, the text comes from standard input; the newline that ends it is dropped. Without `--id`, the ID is made from the name and returned as `id`. `snippets list [QUERY]` and `quicklinks list [QUERY]` return every enabled match, without a result limit; System Settings panes are not quicklinks. `show ID` and `remove ID` refuse an item of another kind; `config remove ID` removes any command. The SHA-guarded `config` commands remain available. GUI editors use the same locked CLI with an expected SHA; conflicts preserve external edits.

## Settings and configuration keys

Settings → General changes `launcherHotkey`, `clipboardHotkey`, `hyperKeyEnabled`, `separateCommandKeys`, `snippetExpansionEnabled`, `pausedShortcutsNotice`, `calculator`, `showSuggestions`, `fallbacks`, `theme` and `menuBarVisible`. **When Nothing Matches** lists the [fallbacks](#fallbacks) in order; it offers only commands that take one text, and leaves IDs that it does not show in the file. Settings → Clipboard changes `clipboard`: `enabled`, `limit`, `retentionDays`, `maxTextBytes`, the optional `maxAssetBytes` (default 15 MB per image, at most 100 MB) and `maxTotalAssetBytes` (default 100 MB for all images, at most 1 GB), `excludedApps`, `recognizeText` as **Find Text in Images**, and `joinCopies` as **Join Copies**. Settings → Advanced changes `scriptFolder`: **Script Folder** shows and opens it, and Use Default goes back to `scripts` next to `config.json`; **Weekly Notice** is `weeklyErrors` and **Error Text in Notice** is `weeklyErrorText`. The size fields show whole units; a value you do not change stays exactly as it is.

**More Commands** in General adds built-in commands that a new configuration does not have: `kill-process`, `lock-screen`, `utility-set-text`, `utility-paste-text`, `utility-text-history`, `utility-generate-password`, `utility-generate-username`, `utility-generate-credentials`, `utility-password-history` and `utility-username-history`. Turning one off removes it again. A command that you changed, for example with a hotkey, is disabled instead and keeps your changes.

These have no control in Settings, on purpose:

| Key | Where it is changed instead |
|---|---|
| `version` | Nowhere: it names the format of the file |
| `favorites` | In the launcher, on the command itself: Add to Favorites and the move actions |
| `autoQuit` | Per app, in Settings → Applications or with Auto Quit… in the launcher |
| `commands` | The Commands, Snippets, Quicklinks and Applications pages and the editors |
| `confirm` of a command, `windows` of an arrangement | The file. An arrangement is saved from the open windows |

Settings → Advanced → **Keep Failures** is the same as `ruycast logs retention`; it belongs to the command log, not to `config.json`.

## Appearance and launcher input

Settings → General offers System, Light, Dark and Graphite themes and a Menu Bar Icon toggle. CLI equivalents are `ruycast config set theme '"graphite"'` and `ruycast config set menuBarVisible false`. Old configurations default to the system theme and a visible icon.

Search Settings, Open Configuration, Reload Configuration, Restart Ruycast, System Monitor or Open Webcam in the launcher. Open Webcam (aliases `webcam`, `camera`, `open-webcam`) shows a live, mirrored preview of the default camera in a floating window that stays on top; Escape or closing the window stops the camera. The first run asks macOS for camera access and opens the window once it is granted; when access is off or declined, a dialog explains it and offers to open System Settings → Privacy & Security → Camera; a camera that cannot start is named in the window's title bar, and without a camera it reports that none was found. It needs the app interface, so a headless profile refuses it. Restart Ruycast (aliases `restart`, `reload-ruycast`, `herstart`) runs `ruycast restart` for the running profile in a detached helper that logs to the profile's `launcher.log` and restarts the same host binary, so the restart completes after the launcher itself stops; Reload Configuration only re-reads `config.json`. Each of them can have a hotkey and other aliases, with **Set Hotkey…** and **Set Alias…** in its Actions menu (⌘K). The menu bar contains only Open Launcher, Settings and Quit; its orange icon indicates a reported runtime problem.

Commands with one free-text input stay in the launcher: select one and press Return or Tab, or type its exact alias followed by a space and input. Return runs it; Escape returns to search. Shift–Return or Actions → Expand Input opens the larger editor and preserves the text. Commands with multiple fields or options retain their forms. Technical script fields are under Advanced when editing a command.

Missing focused-field accessibility metadata (for example in Electron or web-backed editors) does not by itself disable snippets. OS secure input and recognized password fields still block expansion; Accessibility permission and excluded-app settings remain required. Unknown fields cannot provide the extra password-subrole check, so use excluded apps for editors that do not expose their password fields or enable macOS secure input.

## Left and right Command

Enable **Settings → General → Separate Left and Right Command** to bind the
Command keys independently. Then assign `right-cmd+s` or `left-cmd+s`, or record a hotkey while holding the desired Command key. Its
badge shows `R⌘` or `L⌘`. Right-click a recorded sided hotkey and choose
**Use Either Command** for a generic binding. Hyper recording stays generic.

Turning the switch off pauses saved `left-cmd`/`right-cmd` bindings without
removing them; recording then produces generic `cmd` hotkeys. Turning it on
reactivates them. The CLI equivalent is `ruycast config set separateCommandKeys true`
(or `false`). `ruycast status` reports the effective setting and Input Monitoring.
New profiles start off; older files without this field keep their prior enabled
behavior, so existing sided bindings continue working.

Existing `cmd+s` bindings accept either Command key. A matching sided hotkey
takes priority over a generic binding for the same key. Unbound keys keep their
normal behavior. Both Command keys together do not match a single-side binding;
key repeat launches the app once per press. Extra modifiers must match exactly.

Sided hotkeys require Accessibility and Input Monitoring; keyboard status
appears in Settings. They pause during [secure input](#when-another-app-pauses-shortcuts) and while Raycast is running.
Quit another hotkey manager (such as rcmd) before using overlapping bindings.
Configure and test your replacement bindings before removing it. Ruycast opens
or activates configured apps; it does not import rcmd bindings or assign letters.


### When another app pauses shortcuts

While you type a password, macOS turns on secure input. Caps Lock as Hyper, L⌘ and R⌘ hotkeys and taps on a modifier key then pause in every app, because no app may follow the keyboard. Normally that ends with the password field, but an app can forget to end it.

- Ruycast then shows one notice, such as “Caps Lock shortcuts are paused by “Example”. Leave its password field, or quit and reopen the app.” It comes after about 30 seconds when that app has a Dock icon and is not in front. It takes about a minute when the app is in front, has no Dock icon or has no name, because then you may still be typing a password, for instance in the panel of a password manager. A part of macOS itself, such as the login window or a password question, gets five minutes with the screen unlocked; the notice then says to answer the question, or to log out and back in.
- There is one notice per pause. The next one can only come after the shortcuts have worked for a minute. The notice stays for 10 seconds, or until the shortcuts work again, and does not take the keyboard from the app that you use.
- It does not come while the screen is locked, during sleep, while Raycast is running, or when none of these shortcuts is switched on. It waits until somebody is at the Mac, with the display on and the keyboard, mouse or trackpad used in the last ten seconds, and while an app has the whole screen, the launcher is open or another notice is there.
- Settings → General → Keyboard shows **Paused during secure input** with the same app, and `ruycast status` has its name in `secureInputHolder`. That is `null` when nothing is paused or macOS does not name an app; the notice then says so too.
- Some apps keep secure input on by choice, such as Terminal with Secure Keyboard Entry. Settings → General → **Paused Shortcuts Notice** (`pausedShortcutsNotice`) turns the notice off.

Ruycast only asks which app has secure input while it is on. It never quits or activates that app, and does not see or keep what you type or the title of a window.

### Snippet choices

A keyword can open a choice menu using the existing Raycast-compatible syntax:

```json
{"id":"snippet.contact","title":"Choose a contact","kind":"snippet","keyword":";contact","target":"{argument name=\"Contact\" options=\"Example A, Example B, Example C\"}"}
```

Type the keyword, use Up/Left for the previous option or Down/Right for the next, then press Return (or keypad Enter) to insert it. The arrow keys work immediately without opening the dropdown; selection stops at the first/last option. Mouse selection remains available. In forms with multiple fields, Tab changes focus and arrows keep their normal behavior in text fields. Escape cancels and leaves the keyword unchanged. Choices are trimmed, empty entries removed and duplicates collapsed. A choice with a default still asks before inserting. Existing imported templates and configuration remain usable without conversion.

The choice is tied to the original app. Switching apps, clicking outside or typing into the editor while the menu is pending cancels it. When Accessibility exposes the field, selection and text, they are checked again before replacement. Editors without that metadata use the app and input guards; a background programmatic field change in such an editor cannot be verified. Secure input, known password fields and excluded apps remain blocked. The menu stays local and choice values are not logged.

### Natural dates for script inputs

Script commands whose `inputPrompt` includes the existing `YYYY-MM-DD` hint accept natural dates in the launcher. The launcher previews the date in English and passes its corresponding ISO value to the script on Enter. Examples include `tomorrow`, `next month`, `in 3 days`, `Friday`, `5 November` and `2026-11-05`. Dutch date inputs are also accepted. `clear` or `wissen` removes a date. Partial or unrecognized dates keep the input open without running the command. Relative dates use your Mac's time zone; “next month” means the same day next month, clipped to the last day when needed. Weekdays select the next occurrence.

### Interactive script choices

A script adapter can return `{"ok":true,"choices":{"title":"Choose","placeholder":"Search…","items":[{"id":"one","title":"Example","subtitle":"Group","value":"pinned-value"}]}}`. Ruycast opens a searchable keyboard list. Enter runs the same command with the selected opaque value as `{input}`, and with the values that you gave for its other [arguments](#arguments); passwords among them are only kept in memory until the result closes; Escape leaves without running a selection. Failed selections keep the list and offer Reload. Scripts own validation and must reject stale context before changing data. A failed response can include `detail` to retain its report alongside the error.

This works for every script, without configuration. Two older conventions make the reading stricter and remain for saved configurations: a script with an argument ending in `personal_bridge.py` must return such an object, and a command whose ID starts with `capture.` must return a JSON object, where a `daily_error` text reports a saved item with a failed follow-up. `capture.quick-note` also opens the returned `note_path` in Obsidian.

Interaction durations are available through `ruycast performance`; `performance reset --confirm` clears the bounded in-memory samples. `performance check` compares opening, typing, start, memory and idle processor use of the running app with the [budgets](PERFORMANCE.md) and says `pass`, `over budget` or `too few samples` for each; it exits 1 only when something is over budget. `unfinished` counts slow openings and queries that were closed or replaced before they finished. It opens no window. With `--json`, `withinBudget` holds the outcome and `result` the lines. These contain no command IDs, queries or clipboard contents and are not persisted.


### Search ranking

Search supports title word starts (`mic tea` → Microsoft Teams), initials (`mt`) and ordered title subsequences (`mft`). Exact IDs, aliases and snippet keywords keep first priority, followed by exact titles. With no exact, prefix, word-start/initial or literal substring match, one alphanumeric query term of 4–64 Unicode scalars can recover a substituted, inserted, deleted or adjacent-transposed character in a title word. A corrected full single-word title precedes a corrected word inside a longer title; both precede weak ordered subsequences (`fnider` → Finder before Find Reminders). Any stronger existing match preserves the whole established result list. Queries containing punctuation or multiple terms, and shorter/longer tokens, keep ordinary matching. Execution IDs, aliases and argument text remain literal. Recent successful choices from the launcher break ties only within the same relevance tier. `ruycast search` without a query keeps its usage ordering.

`ruycast search-ranking` shows the local entry count and bounds; `ruycast search-ranking reset --confirm` clears these choice timestamps, including copies of a damaged file that were set aside. This does not reset existing usage counters. At most 512 IDs/timestamps are stored in the runtime profile's private `search-ranking.json`; 90-day retention is applied at load/save. CLI/hotkey execution, dry runs and failed actions do not add entries. Query and argument text are never recorded here. The configuration file does not change.

Search also learns per query. The item you open after typing a query, once it has run or opened, rises for that query and for longer versions of it. An exact alias stays first, and an exact title too until you have chosen the other item twice. For a longer version, the choice only decides between items that match equally well. Choosing another item twice is enough to change the order. A choice loses half its weight in 30 days and is dropped after 90; at most 512 queries are kept, of at most 64 characters.

Typed queries are not stored as text. `search-queries.json` holds an HMAC-SHA-256 hash of each query with the chosen command IDs, and the random key is in `search-queries.key`; both are private files in the runtime profile. This keeps your text out of the file and its copies. Someone with both files could still test guesses. `ruycast search-ranking` reports the number of learned queries under `queries`, and the reset removes both files.


Interaction diagnostics use schema 2 from 0.7.16: `input.reconcile` ends when the same native field shows the typed text; `host.drawCallback` counts an optional hosting draw override that normal layer-backed display may skip. Neither is result rendering or physical screen latency. The old input.draw/native.draw stages are retired.

### Set an item's alias or hotkey

Select a result and press **Command–Option–comma** for **Set Alias…**, or **Command–Shift–comma** for **Set Hotkey…**. Both actions also appear in the Actions menu with their shortcuts. Alias input is focused immediately; Return saves the comma-separated aliases. Hotkey recording starts immediately and saves the combination you press. Escape cancels; Delete while recording removes the hotkey. Other command fields are preserved.

#### A hotkey that is already used

The form names the command that uses the hotkey. **Use Here Instead** (**⇧⌘↵**) moves it: that command loses its hotkey and keeps everything else, and this one gets it, in one save. An `importedHotkey` of that command goes too when it is the same hotkey. Nothing changes until you choose that, and Return never does it. If the configuration changed meanwhile, the form shows the new situation instead; if the save fails or macOS refuses the hotkey, both commands keep what they had. In a form with Save the button stands beside it, so Save stays where it was. This works in every place that records a hotkey, also for the launcher and Clipboard History in Settings → General. The hotkeys of the launcher and Clipboard History themselves are named but cannot be taken, and the same goes for a hotkey that macOS or another app holds.

Another app can have a hotkey before Ruycast starts, or take one while you record, because Ruycast lets go of its hotkeys then. Only that hotkey is off; the launcher, `ruycast status` (`hotkeyWarnings`) and `ruycast reload` name it and its command. It comes back by itself within a few seconds after the other app lets go. Every other change is still saved. Only a save that gives a refused hotkey to a command that did not have it, or that turns such a command on, is refused. A change made elsewhere while you record cannot be checked at that moment; its hotkey is then named as off when you are done.

A command that is off does not hold its hotkey. Turning it on is refused while another command uses that hotkey. On the command line, `config` commands name both users and never take a hotkey over.

#### Remove a hotkey

The button beside the recorded keys, **Remove Hotkey**, does the same as Delete while recording. Where it saves at once, it is not shown beside a hotkey that was refused. A form with Save removes the hotkey when you save, and Cancel keeps it; **Set Hotkey…** and a row in Settings save at once. The hotkey is then free for another command and does not come back after a restart: an `importedHotkey` goes with it. The launcher and Clipboard History always have a hotkey, so you can only change theirs.


### App menu actions

Run **Search Menu Actions** (alias `menu-actions`), or your existing menu-search command, to search the app you were using before opening Ruycast. An existing configured command targeting `search-menu-items` is reused. Results show the action, app name, menu path and the shortcut exposed by macOS. Unavailable actions remain visible; Return runs an available action. Refresh reloads the current app menu.

These shortcuts belong to the source app and are shown separately from Ruycast bindings. They do not register global hotkeys or change command configuration. Menu discovery depends on the source app’s Accessibility support; it does not enumerate every macOS shortcut or detect all conflicts.

`ruycast search --mode menus` returns temporary command results with a `menu` object containing `application`, `path`, `title`, `enabled` and an optional `shortcut` (`keys` and accessible `label`). `ruycast run ID` executes that captured result while its source app and menu identity remain valid. Rerun the search after a result expires or changes. Menu text and shortcuts are not persisted; temporary result IDs do not enter usage/recency storage, and analytics groups menu actions under one category.


### Open windows

Run **Search Windows** (alias `windows`), or an existing command targeting `switch-windows`, to find windows by title or application name. Results show the window title and app, with **Minimized** when macOS exposes that state. Return switches to the selected captured window; minimized windows are restored first. Refresh reloads open windows. Existing window layouts and bindings are preserved.

`ruycast search --mode windows` returns temporary results with a `window` object containing `application`, `title` and optional `minimized`. `ruycast run ID` switches to that captured window. Closed, changed, unreadable or expired targets require a new search; a same-title window is never used as a fallback. Temporary IDs do not enter persistent usage/recency; analytics groups switching under one category.

Accessibility permission is required. Search considers up to 200 regular applications, 50 exposed windows per app and 100 results within a cooperative two-second traversal budget, with per-read AX timeouts. Availability across Spaces and keyboard focus depend on the source app and macOS; universal cross-Space/focus behavior is not promised. Windows without readable identity/title are skipped; an empty but readable title appears as **Untitled Window**.


### Safari tabs

Your configured hotkey opens the launcher with an empty search field, your favorites and suggestions. Typing matches tab titles/addresses alongside apps and commands, with at most 50 matching tabs and 100 combined UI results. Local matches appear immediately; optional tab results arrive asynchronously. A navigated selection, Actions menu or editor is not retargeted by late tab or permission results. The first explicit launcher hotkey/menu entry can request Safari Automation permission; typing, background CLI search and generic CLI `show` do not request it.

The main tab group has a separate worker/store and a one-second budget measured from request time, including queue delay. When that budget expires or Safari/access is unavailable, ordinary results remain usable. Data sends use the remaining native timeout; callback delivery depends on the main run loop and is not hard real-time. Failed provider requests are throttled for one second. Hiding the launcher or changing query/mode cancels stale discovery; no startup or idle polling is added. Permission requests still use one shared controller. The two short-lived stores together retain at most 1,024 tab snapshots and 4 MiB of title/address UTF-8 content; per-response allocation remains an OS responsibility.

`ruycast search QUERY` through the normal running app uses the same tabs-first merge and `tab.url` metadata; `--limit` applies to the combined list. A `--headless` host keeps its existing local-only main search so isolated profiles/benchmarks do not read personal tabs implicitly. Explicit `ruycast search --mode tabs` remains available there. The dedicated search below retains its longer budget and useful recovery errors.

Run **Search Safari Tabs** (aliases `tabs`, `safari-tabs`, `tabbladen`) to search existing open tabs by title or address. Results show the address; Return switches to that tab. Refresh reloads Safari. Safari must already be running. The first interactive entry can request macOS Automation permission for Safari. Background/CLI data requests never prompt; if access is denied, allow Safari under Ruycast in System Settings → Privacy & Security → Automation and refresh.

CLI: `ruycast search --mode tabs` returns temporary results with a `tab.url` field; `ruycast run ID` selects the captured result. Discovery is on demand, caches for one second, and retains at most 512 tabs from 64 windows with an eight-second data deadline, 8 KiB per metadata string and 2 MiB retained response/metadata limits. The OS allocates AppleEvent replies before their size is checked. Targets expire after 30 seconds or a newer snapshot; they are not saved as alias/hotkey commands. Tab titles and addresses stay in memory; temporary IDs do not enter usage/recency, and analytics uses one category. No history, private browser files or page scripts are read.

Safari has no immutable tab ID in its automation interface. Ruycast checks the captured process lifetime, window ID, position, title and address before selection, then verifies the selected tab before bringing Safari forward and afterwards. Known closed/moved/changed targets and same-window tabs with identical title and address require a new search or manual selection in Safari; there is no name/address fallback, navigation, new tab or automatic retry. A tab closed and identically recreated at the same position cannot be distinguished, and checks plus selection are not atomic. A timeout or mismatch after selection does not undo a change Safari already processed. Cancelling discovery prevents new reads and ignores late results; it cannot revoke processed browser actions or dismiss an already displayed OS permission dialog. Physical focus/Spaces behavior and actual Safari tab activation remain outside the automated fixture acceptance.


### Apple Shortcuts

Run **Search Apple Shortcuts** (aliases `apple-shortcuts`, `opdrachten`) to list existing macOS shortcuts. Type to filter by name or a saved alias; Return runs the selected shortcut by its fixed UUID. Names do not become shell commands. Use **Set Alias…** or **Set Hotkey…** from its Actions menu to save bindings; disabling a shortcut in Ruycast preserves the original in Shortcuts.

Discovery runs on demand, caches successful lists for 30 seconds, and Refresh reloads them. The list is bounded to 1,000 shortcuts and 64 KiB per output stream, with an eight-second deadline. Unsupported list formatting, including multiline names, gives a recovery error instead of partial results. Equal names remain separate UUID targets. No shortcut is run while searching.

A run uses the existing bounded script runner, with a default five-minute timeout that can be changed through Edit. Shortcuts may display their own input or permission dialogs after you run them. Ruycast discards workflow output; it cannot interpret that output as a report or another action. A timeout ends Ruycast's wait, but does not prove that the underlying workflow or its effects stopped. Check Shortcuts before retrying. No workflow is retried automatically.

CLI: search with `ruycast search --mode shortcuts`, then execute the returned command ID. Saved aliases and hotkeys work after restart without discovery. Removing a saved binding command restores automatic discovery of that original shortcut; it does not delete the shortcut from macOS.


## Raycast import

`ruycast-build import-clipboard [EXPORT] [--max-text-bytes INTEGER] [--apply] [--socket PATH]` defaults to a dry run that prints counts and the input hash, without clipboard text or source paths. If `EXPORT` is omitted, it uses `~/.local/state/raycast-export-trial-20261020/post-import-20261021-083502.json`. Files remain percent-encoded URI references; only existence is checked. Images are counted as missing or unsupported from metadata without reading or importing pixels. Finite numeric metadata uses Python-compatible canonical JSON for stable item IDs; non-finite numbers and integer tokens over Python's 4,300-digit JSON limit are rejected. Timestamp parsing accepts timezone-aware ISO forms; naive timestamps are invalid. `--apply` sends bounded batches through the running host's clipboard writer; `--socket` defaults to `~/.config/ruycast/control.sock`. Host settings control retention, exclusions, size limits and history capacity. Clipboard import is implemented in the Rust CLI; the replaced Python helper has been removed.

`ruycast-build import-raycast EXPORT --cli PATH` reports import counts. Add `--apply` to publish through the CLI's atomic writer using the SHA-256 of the loaded configuration bytes. The temporary command file has mode `0600` and is removed after success or failure.

`--config` selects the read snapshot; the CLI's active configuration remains the write destination. Expected SHA protects bytes, not path identity: if a selector changes to a different file with identical bytes, apply writes that active file while leaving the loaded source unchanged.

## Snippet output

Snippet commands accept optional `snippetOutput`: `plain` (the default), `teams`, or `html`. The editor exposes these as Plain text, Teams and Mail (HTML). Rich modes interpret Markdown links such as `[Guide](https://example.com)`, also in text that `{clipboard}` or `{selection}` fills in, and place HTML plus a plain text fallback on the clipboard. Teams uses ordinary HTML paragraphs with explicit empty paragraphs for blank lines, without table elements; mail uses HTML line breaks. Text and link attributes are escaped, and links support HTTPS, HTTP and mailto. Raw HTML is treated as text. The source, keyword, aliases and hotkey remain editable. Choose Link… with a selection or a caret inside an existing link to add or edit its text and URL.

The receiving app controls paste handling. Rich output requires normal paste into a rich-text composer; plain-text paste intentionally drops formatting. App import fixtures verify links and spacing; live client behavior can differ.
