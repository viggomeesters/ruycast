# Changelog

## 0.9.0 — current development

- Record a double tap as a hotkey, in every form and in Settings: press ⌃, ⌥, ⌘, ⇧ or Fn twice quickly. Before, this was only possible in the configuration file. A single tap of ⌃, ⌥ or Fn still works; it is saved a moment later. In a narrow row the recorder no longer cuts off its text.

- Collect several texts in one copy. Copy the first, then press ⌘C twice for each next one: it is added on a new line, on the clipboard and in the history. Undo takes the last one off again. Turn it on with **Settings → Clipboard → Join Copies**; it needs Accessibility.

- When macOS or another app has one of your hotkeys, only that hotkey is off. Before, all hotkeys stopped, and when it was already taken at the start no change could be saved. The launcher and `ruycast status` name the hotkey and its command, and it comes back by itself when it is free. Turning on a command whose hotkey is taken names that command too, instead of a number.

- The form of a snippet that asks for values no longer closes, with what you typed in it, when Ruycast saves a change at that moment.

- Links, assistants and other programs get less room. Copying an earlier password from Password History outside the launcher now always asks on screen, also with `--confirm`. A script that would run a value from a link or an assistant as code, such as `sh -c "say {argument …}"`, is refused for them; from the launcher it works as before. Website icons are not fetched from your local network when a website points there.

- The installer keeps the newest three backups and permanently deletes its older ones after a successful update. They took space and held old configurations.

- `ruycast config import-commands` lists what each new command opens or runs, also with `--dry-run`. An internal error no longer writes its message to `launcher.log`, only the place in the code.

- System Settings pages such as Displays, Wi‑Fi and Sound open from the launcher. Choosing one did nothing and said nothing. When a chosen link or snippet cannot open because it or the configuration changed meanwhile, Ruycast now says so.

- The JSON library is updated to a version without known vulnerabilities. Ruycast did not use the parts that were affected.

- A hotkey that is already used names its command, and you can take it over. The form says for example “R⌘ V is used by “Sketchpad””, and Use Here Instead (⇧⌘↵) gives the hotkey to this command and takes it from the other in one save. Nothing changes until you choose that. The hotkeys of the launcher and Clipboard History, and those that macOS or another app holds, are named too, but cannot be taken. It works the same in every form and in Settings; `ruycast config` names both users.

- When macOS refuses a hotkey after recording, the form now says so and nothing is saved. Before, it could be saved without working. When another app takes a hotkey that you already had, Ruycast names the command, and everything else can still be saved.

- Every form with a hotkey has a button to remove it, beside the recorded keys. While recording, the form says that Delete removes the hotkey and Escape cancels. With Save, the hotkey goes when you save. Tab now leaves the recorder.

- A command that was already answered no longer reports an incomplete reply when Ruycast stops at that moment. The answer is sent first.

- When another app keeps your shortcuts paused, Ruycast says which one. Some apps leave secure input on after a password, and Caps Lock shortcuts, L⌘ and R⌘ hotkeys and modifier taps then stop in every app. One short notice names the app and what helps; it leaves you time to type a password, also in the panel of a password manager, waits until you are at the Mac, and goes when the shortcuts work again. A login window that stays on after unlocking is named too. Settings → General and `ruycast status` (`secureInputHolder`) name the app too. Settings → General → Paused Shortcuts Notice turns the notice off.

- Once a week a short notice says how many commands failed and which ones fail most, and Show Errors opens them in the Dashboard. A week without failures stays silent. It comes just after you used Ruycast, never in front of the launcher or an app in full screen, without sound and without a new permission. What you interrupted yourself does not count. Error texts are left out unless you turn on Error Text in Notice; Settings → Advanced → Weekly Notice turns it off.

- Auto Quit no longer reads through the whole configuration at every app switch and every two seconds of a countdown, which could hold up opening the launcher.

- Generate Credentials and Generate Password no longer fail when macOS asks for access to the password history. The value is copied and the launcher closes at once; the history is saved when you have answered, and other commands go on meanwhile. When a value could not be kept, a notice and Password History say so. For `ruycast run` and assistants, `ok: true` now means that the password was copied, no longer that it was kept: `utilitiesStorageOutcome` and `durabilityWarning` say that. Before, clicking an answer counted as a click outside the launcher and cancelled the command.

- Name, mask and delete a text in Text History. Its ⌘K menu has Name… (⌘E), Mask (⇧⌘M) and Delete (⌃X, with undo). A masked text shows its name, or •••• and its length, and typing it still works. A text with a name or a mask stays when newer texts arrive. An older version of Ruycast shows masked texts again and drops names and masks when it saves.

- Keys work after a click in the clipboard preview. Escape closes the launcher, the arrows and Return work on the list, and typing goes to the search field. Selecting, ⌘A and ⌘C stay with the preview.

- A quicklink with a letter such as é or a space in its address no longer encodes the search text twice.

- The launcher looks new. Rows show the icon, title, kind, alias and hotkey in one line, the selection is a soft fill, and the window keeps one width and is exactly as tall as its results, also with a message. Inside Snippets, Windows, Files or another list, its name is in front of the search field; click it to go back.

- One bar at the bottom of every launcher screen. Messages and errors are on the left; what Return does and Actions (⌘K) are on the right. The extra buttons of script results and snippets are now in that menu, with the same shortcuts.

- Find an action by typing. The ⌘K menu has a search field, groups, and submenus (Right Arrow or Return opens one, Left Arrow or Escape goes back). Remove and Delete come last, in red. Every shortcut also works while the menu is closed. The window is as tall as the menu that is open, also for a short submenu.

- Favorites and suggestions before you type. Pin a command with ⇧⌘F, move it with ⌥⌘↑ and ⌥⌘↓, and open the first nine rows with ⌘1 to ⌘9; below them are the commands you opened last. Turn it off in Settings → General to open the launcher as a search field only. `ruycast favorites` does the same from the command line.

- Search Files says when Spotlight finds no new files any more, although macOS calls the index enabled, and what may help. It is only said where the index worked before. It also says when the index is still being built. `ruycast status` names it too.

- ⌘Z brings back what you just removed, also after you typed to find it: a file, a command or a clipboard item. Text that you typed after the removal is undone first.

- Fill in arguments in the search row. Quicklinks, snippets and scripts from the script folder show up to three fields after their name: text, a choice, a password or an optional value. Tab goes to the next field, Return runs the command or goes to the value that is missing. `remember` starts with the last value, kept on this Mac only; a password is never remembered, logged or shown. A script reads it from standard input, not from its arguments, and `ruycast run --secrets` asks for it. While you fill in, other results are out of the way.

- Open a quicklink, file or folder with another app. Open With… (⌘O) lists the apps that can open it and opens it once; Always Open With… saves the app on the quicklink. `ruycast run ID --app com.apple.Safari` does the same from the command line.

- Edit in one clear form. Every editor, question and input form has the same layout: labels beside their fields, a bar with Cancel and Save, and an explanation at the field when something cannot be saved. The window that asks for the fields of a snippet now follows your theme too, graphite included.

- Scripts you made in Settings or in `config.json` ask for values too. Put `{argument name="Width"}` anywhere in an argument, with options, a default, `optional`, `remember` or a password, and fill it in after the name in the search row. An argument can also be `{selection}`, `{clipboard}` or `{snippet name="…"}`. All other braces stay as they are, so existing scripts work as before. A password goes to standard input, not into the arguments.

- Insert Placeholder in the snippet, quicklink and script editors lists every placeholder. While you type, the editor says which values it will ask for and names a placeholder that is unknown or not complete.

- Open with shows the icons of your apps.

- Forms are clearer about what is wrong. A refused save is explained every time and the mark goes as soon as you repair the field, VoiceOver reads the reason with the field, and only inputs that a script needs are marked. A question about removing or force quitting shows the whole name, and the process number. Return presses the button that has the focus.

- One word for keys that work in any app: hotkey.

- Text is easier to read, most of all in the dark and graphite themes: on the selected row, in key caps and above a bright desktop. Increase Contrast in macOS now gives every text the stronger contrast. The CPU and memory graphs of System Monitor go from nothing to all of it, so 40% is no longer drawn at the top.

- A short guide at the first start: choose your hotkey (it says when macOS or another command already uses it), see what each permission is for and whether it is on, decide about clipboard history, and try it. Skip a step or all of it. macOS only asks for a permission after you click, except for Safari: that question comes the first time the launcher opens while Safari runs, after the guide. Nothing you copy is kept until you pass the clipboard step or close the guide. Users who already have Ruycast do not get it; open it with **Settings → Advanced → Open Guide**, the command Welcome Guide or `ruycast welcome`.

- An empty list says why it is empty and has one button that helps, such as New Snippet, Clear Search or Clipboard Settings. ⌘Return does the same.

- Clipboard Settings in the clipboard view opens the Clipboard page of Settings instead of the page you saw last.

- Do more with the clipboard history. Pin items so they outlive the limits, show only text, links, images, files or colors, edit a text, save it as a snippet, choose several items and paste them in that order, and delete the last hour or day. Clearing keeps pinned items and says so. Pause or resume recording with ⇧⌘P.

- Find text in copied images. Ruycast reads it on this Mac in the background; search finds it and Copy Text from Image copies it. Switch it off with **Settings → Clipboard → Find Text in Images**.

- Search Files is in the launcher by default. Every word may appear anywhere in the name, and the best names come first. Files and folders can be shown in Finder, previewed with Quick Look, copied, and moved to the Trash.

- A new quicklink starts with the address and title of the browser tab in front (Safari, Chrome, Brave, Edge and Vivaldi, with the permission macOS asks for), or else with a copied link. Other copied text is no longer filled in.

- Undo a removal. Removing a command, clipboard items or a file shows Undo for a moment, and ⌘Z in the launcher brings the last one back within a minute.

- Put a script in the `scripts` folder next to your configuration and it is a command. A few comment lines at its top give the title, icon, aliases, arguments and how to show the output. New and changed scripts ask once before they run. Try `ruycast scripts new 'Say hello'`. An existing command that uses a file in this folder keeps its registration and asks once as well; IDs that start with `scripts/` now belong to this folder.

- Open Ruycast, search or run a command from a `ruycast://` link. A link asks before it runs anything, unless you allow links for that command. After a link opened the launcher, Return does nothing until you type or choose a row. ⌘K has Copy Ruycast Link.

- What a link started waits for you in every shape: a choice list, a report, a failure or a row that asks for a password. Return does nothing there until you moved, typed or clicked, and a page in Settings waits the same way. What you start yourself never waits. A script with a choice list that you allowed for links therefore no longer asks first.

- A script in the configuration that asks for values can show a choice list and goes on with the same values.

- Always Open With… opens on the app that is saved, also when it is no longer installed, and a second Return changes nothing.

- An alias of more words, such as "sign in", opens its row like any other name.

- `ruycast config set` takes every setting, also one that is not in the file yet, and names the closest one after a typing mistake.

- `ruycast mcp allow` and `ruycast links allow` say so when a command can never run that way, and `deny` reports an unknown ID.

- Let an assistant use commands you choose. `ruycast mcp allow ID` allows one, and `claude mcp add ruycast -- ruycast mcp` connects Claude Code. Nothing is offered by default. See [Scripts, links and assistants](docs/OUTSIDE.md).

- `ruycast run --confirm` now answers yes for a script that is set to ask before it runs.

- Open faster. The clipboard history, Search Snippets, Search Files and other views that open with a shortcut of their own appear first and write their log and usage afterwards, opening the launcher after the clipboard history no longer prepares all commands again, and a long copied text no longer holds up the window.

- `ruycast performance summary` shows the phases of every opening, also of the clipboard history and other views.

- Check speed and memory use yourself. `ruycast performance check` compares opening, typing, start, memory and idle processor use of the running app with fixed budgets, and exits 1 when something is over budget.

- Do less in the background. macOS now reports new and changed apps, so Ruycast no longer looks through the app folders every three seconds. Auto Quit rests while no app uses it, the clipboard is checked less often behind the lock screen or a sleeping display and not at all while history is paused, and an edit to `config.json` in place loads at once instead of within five seconds.

- Text copied while clipboard history was paused is no longer recorded when you resume.

- Clipboard history no longer misses a text that you copy just before you switch to another app or pause the history.

- Read the command line without JSON. In a terminal `ruycast` prints readable text and short tables; pipes, scripts and `--json` get the same single JSON line as before. `ruycast help COMMAND` and `--help` explain each command, `ruycast completion zsh|bash|fish` prints the lines that turn on completion, and mistyped names get a suggestion. Write `--` before text that starts with two dashes, such as `ruycast search -- --json`. Wrong usage, including unknown options that used to be ignored, now exits with code 2; other failures keep code 1.

- Add snippets and quicklinks with plain options, such as `ruycast snippets add --name 'Best regards' --keyword ';br' --text 'Best regards,'`, or pipe the text in. `snippets show ID` and `quicklinks show ID` print one item. `add` and `remove` refuse an item of another kind.

- List everything. `ruycast quicklinks list` is no longer cut off at 100 search results and leaves out System Settings panes, `ruycast commands --all` adds the standard commands and discovered apps, and `ruycast search --limit N` works.

- Say what happens. Reload Ruycast is now Restart Ruycast (its aliases stay), files and folders offer Copy Path instead of Copy Link, and a script is called Script everywhere.

- Use the Mac's own time zone for natural dates in script inputs instead of Amsterdam's.

- Get answers while you type. Sums (`20% of 80`, `100 + 19%`, `sqrt(2)`), units (`10 km in miles`), number bases (`255 in hex`), dates (`today + 45 days`, `dagen tot 1 maart`) and time zones (`15:00 in Tokyo`, `time in New York`) appear as the first result, and Return copies the answer. Everything is worked out on this Mac. Names, versions, phone numbers and dates you search for get no answer. Set `calculator` to false to turn it off.

- Search learns what you choose. The item you open after typing a query rises for that query and longer versions of it; an exact alias stays first. Typed queries are stored only as keyed hashes on this Mac. `ruycast search-ranking` shows the count and `ruycast search-ranking reset --confirm` clears it.

- Search the web when nothing matches. The typed text is offered as a web search below weak results, and nothing is sent until you press Return. Choose other commands or another order with `fallbacks`, or save your own quicklink with the ID `quicklink.web-search`.

- Do more with placeholders in snippets and quicklinks: date steps (`{date +3d}`, `{date offset="-1M"}`), `{selection}`, `{snippet name="…"}`, `{uuid}`, older clipboard text (`{clipboard offset=1}`) and modifiers such as `{clipboard | trim | uppercase}`. Script arguments take dates and modifiers on `{input}`. In a quicklink, clipboard and selected text are now encoded as one value in the query part of the address; add `| raw` to insert them unchanged.

- Place windows in more ways. Press Left, Right, Top or Bottom Half again within four seconds to step through 1/2, 1/3 and 2/3. Quarters, Top Half, Bottom Half, Center and Almost Maximize are new. Save Window Arrangement stores where your windows are under a name, and that name becomes a command that puts them back, also on more than one display.

- Older versions reject a configuration that uses the new keys `calculator`, `fallbacks` or `windows`. Remove those keys before you go back to an earlier version.

- Fix a crash in the menu bar health check and in Search Windows: the list of running apps is no longer read outside the main thread.

- Start with damaged files. An unreadable `config.json` stays in place and Ruycast runs on your last working settings, or on defaults with clipboard history off, until you fix the file; it then loads by itself. An unreadable `clipboard.json` is kept unchanged, with its images, under a dated name beside the original and history starts empty; the same goes for damaged usage counts, utilities history and search ranking. A notice, the clipboard view and `ruycast status` say what happened; `ruycast clipboard restore` merges a repaired copy back with its images.

- An error in clipboard capture or Auto Quit stops only that service. The launcher keeps working and says so, Ruycast tries again twice, and after that the menu bar menu or `ruycast services restart` starts it.

- `ruycast status` tells when and why Ruycast last restarted unexpectedly. Only time, build and code location are kept, on this Mac.

- Quit and Force Quit replace Kill in the process list. Return asks the process to quit, so an app can still ask to save; Force Quit… (⌃X, or `ruycast run ID --force-quit --confirm`) asks for confirmation first.

- The title of a script choice list no longer disappears behind the first row.

- Settings look and work the same on every page: one row of tabs, one column with groups and switches, one list style and one line for messages at the bottom. New in Settings: expand snippets while typing, answers while you type, which commands to offer when nothing matches and in which order, ten extra commands such as Quit Process, Lock Screen and the generators, the limits for text and images in clipboard history, finding text in copied images, the script folder, and how long the command log keeps failures.

- The Dashboard starts with what helps you: this week against the week before, your most used commands, how you start them, an estimate of the time saved with its assumption, and suggestions for shortcuts and commands you never use. Errors, timings, export, retention and reset are below it under Technical Details. `ruycast analytics summary` gives the same figures under `insights`, and Commands has a Never Used filter.

- Type an older text from Set Text's history. Paste Text's ⌘K menu has Type from History… (⌘Y). In Text History, Type Text (⌘Return) types the selected entry character by character without touching the clipboard, and Return still makes it the text Paste Text types. Long entries show their length.

- See what went wrong over the past weeks. Failures are now kept for 30 days (configurable up to 90 with `ruycast logs retention`) in their own file next to the command log, so busy hotkeys no longer push them out and `ruycast logs --errors` reaches back that far. `ruycast logs summary --since 7d` gives per command the runs, failures, failure rate, first and last failure and the last error, and the analytics dashboard shows the same in a new "Errors this week" block.

- Auto Quit tries again when an app keeps running. After the first quit request it asks again after 1, 5 and 15 minutes, at most five times per idle period, and never while the app shows a dialog, such as "Save changes?". The row then shows "Quit requested" instead of a countdown. It never force-quits.

- App titles ignore invisible direction marks. WhatsApp's title starts with a hidden left-to-right mark, so it did not match or sort as "WhatsApp". Search, discovered apps, app rows and Rename now drop such invisible bidi and format characters. Emoji keep their joiners.
- Generate readable usernames and passwords. The `utility-generate-username` target gives gamer tags of letters and digits only, like `ShadowViper42`. `utility-generate-password` gives four words and two digits, like `Cedar-River-Moss-Atlas-47`; the character password is the stronger choice. `utility-generate-password-characters` gives four groups without confusable characters, like `k7pm-x3rt-9vqd-h2wn`. `utility-generate-credentials` copies a username and a password on two lines. All use unbiased secure randomness. Everything is copied concealed, so nothing lands in clipboard history. Passwords are kept in the Keychain password history, and a username generated on its own goes to the username history. The older `utility-password` and `utility-username` targets are unchanged.

- Explain failures more clearly. A script that exits with an error and gives no message of its own now shows the last line it wrote to stderr, such as a Python exception; that text appears only in the launcher, not in CLI output. Moving a window no longer fails when the app keeps its own minimum or maximum size: once the window is in place and stops moving, the move counts as done. Messages about a "development build" name the actual problem instead, and `ruycast search --mode clipboard` searches clipboard history.

- Open Webcam (aliases `webcam`, `camera`, `open-webcam`) shows a live, mirrored preview of the default camera in a floating window. The first use asks for camera access; when access is off or declined, a dialog says so and offers to open the Camera privacy settings. Without a camera it reports that none was found, and a camera that cannot start is named in the window's title bar. Closing the window or pressing Escape turns the camera off.

- Explain each field of the command editor, such as Keyword, Aliases, Output and Shortcut. Hover a field or its heading for a short explanation; VoiceOver reads the same text, and the snippet Keyword and Aliases fields show an example while empty. The snippet and quicklink editors no longer show the Input prompt field, which has no effect there; a saved value is kept.

- Restart Ruycast with `ruycast restart` or the new Reload Ruycast launcher command (aliases `restart`, `reload-ruycast`, `herstart`), for example after installing a new build or when discovered apps look stale. A host owned by the login agent restarts through launchd; other profiles quit and start again, and a headless profile stays headless. The command replies with the new status and fails clearly when Ruycast does not come back. Reload Configuration still only re-reads the configuration.

- Group Search Snippets by the day each snippet was last used or changed, under Today, Yesterday and dated headings, with unused snippets under Other Snippets. The headings are labels only; arrow keys, clicks and Return skip them.

- Show recently used or changed snippets first in Search Snippets. Keyword expansions now count as use, and creating or editing a snippet counts as a change; snippets without either stay in alphabetical order.

- Find and open macOS System Settings panes such as Displays, Wi-Fi, Bluetooth and Sound from the launcher. Ruycast reads the panes the running macOS version provides, so renamed or missing panes follow the system; plain spellings like "WiFi" and "Displays Settings" match too.

- Register the login agent as an interactive process so macOS no longer throttles Ruycast while it waits for the hotkey; reopening after idle no longer stalls for hundreds of milliseconds. Existing installations pick this up on their next install or update.

- Open the launcher at one stable position per screen: the compact search bar and the full launcher share the same top edge and stay horizontally centered while they resize.

- Outline the selected launcher result so the item that Enter will open is easy to spot.

- Place launcher matches closer to the search field and remove the redundant Results heading.

- Size the launcher to short result lists and keep the search field in place while the panel grows or shrinks.

- Fit command search, filters and Add on one row in Settings. Give command names more room and show the keyboard shortcuts for changing aliases and hotkeys.

- Check for a running Raycast app in the background. The Ruycast menu bar icon shows a pending status while the result is refreshed and keeps any confirmed conflict visible.

- Open the selected editable item with Command-E directly from its list or Actions menu.

- Recover Rust Preview updates with a separate persistent signing identity while preserving the original keychain, stable app, profile and signed rollback; report renewed macOS privacy grants explicitly.

- Connect Auto Quit background timers to native app observation and normal termination, with a separate per-app acknowledgement of incomplete recording/helper detection.
- Block observed active audio, failed reads and stale/foreground processes; reset timers on foreground use, sleep/wake and session changes, and preserve save prompts without repeated requests.

- Find the paired script helper when building the host and CLI in one shared developer target, with the existing trust checks.
- Keep Caps Lock off after a successful Hyper start, including delayed latch changes, pauses and shutdown.
- Move the native app, command-line interface, configuration and local storage to Rust, preserving the existing launcher, editors and macOS integration routes.
- Build and package the app through Rust tooling. The Swift package was retired. Historical source and reference outputs remain available for provenance.
- Verify the locally signed Apple silicon installation and rollback. Public notarized distribution is deferred.
- Document setup from a fresh checkout and use English for natural-date prompts, previews and errors. English and Dutch date inputs still parse to the same ISO values.

## 0.8.26 — native editing shortcuts

- Restore Command-V/C/X/A and Undo/Redo in native capture and text fields, with a standard Edit menu for ordinary windows.
- Preserve the focused text responder, exact multiline input, shortcut recording and existing command bindings; enable capture Undo.
- Check real panel and menu key dispatch offscreen using a private fixture pasteboard.

## 0.8.25 — Teams paragraphs without a table

- Replace Teams snippet tables with ordinary paragraphs, preserving links and explicit blank lines without a visible grid.
- Keep existing snippets, bindings, plain-text and mail output unchanged; reject table structure in rich clipboard/import regressions.

## 0.8.24 — snippet editing and rich output

- Add logical line numbers with wrapping and scrolling, plus a link form for inserting and editing snippet hyperlinks.
- Add per-snippet Plain text, Teams and Mail (HTML) output. Rich modes preserve labeled links and line breaks through manual insertion and keyword/choice expansion; old snippets remain plain text.
- Keep source text escaped in HTML, accept only web/mail links, and retain native editing, undo and existing bindings.

## 0.8.23 — quicklink clipboard prefill

- Prefill New Quicklink from the current text clipboard in the launcher and Settings using one shared form factory.
- Keep the address editable and save/cancel explicit; preserve the clipboard and the existing empty/non-text fallback.

## 0.8.22 — visible snippet hotkey action

- Add Set Hotkey… directly to the footer for selected snippets, reusing the existing recorder and validated save flow.
- Preserve snippet text, keywords and aliases; keep cancellation and conflicting bindings safe.

## 0.8.21 — snippet keyword values

- Show the configured snippet keyword under its name without repeating the Keyword label. Preserve aliases and hotkey badges.

## 0.8.20 — show creation forms from global hotkeys

- Present the launcher before opening New Quicklink or New Snippet from a global hotkey when it was closed.
- Keep an already open launcher visible when creating another item; preserve the existing keyboard bindings.

## 0.8.19 — Safari tabs in the main search

- Show a Safari Tabs group first when opening the main launcher; match tab titles and addresses alongside existing apps and commands.
- Keep local results immediate, with a separate one-second tab lookup and a local-only fallback when Safari is slow, unavailable or not permitted.
- Preserve navigated selections and open Actions/editors when late tab results or consent replies arrive; cancel hidden and superseded work.
- Reuse checked tab execution and explicit interactive consent. No background polling or prompts; dedicated tab search remains available.

## 0.8.18 — search existing Safari tabs

- Add Search Safari Tabs with title/address filtering, address subtitles, refresh and CLI parity.
- Use native PID-addressed AppleEvents with no-prompt data sends, short-lived metadata and checked existing-tab selection. Do not collect browser history or open replacement tabs.
- Reject known changed/closed/ambiguous targets and verify selection before and after app activation. Safari exposes no immutable tab IDs: identical replacement and non-atomic selection remain documented limitations.
- Isolate interactive consent from data deadlines, cancel queued requests, discard late callbacks and expire queued app activation before it can run.

## 0.8.17 — discover and run Apple Shortcuts

- Add Search Apple Shortcuts with on-demand discovery, fixed UUID execution, alias and hotkey actions, and preserved configuration overrides.
- Bound list output, deadlines and cancellation; cache only successful snapshots and refresh explicitly.
- Discard workflow output before Ruycast UI processing and logs. Keep native input dialogs in Shortcuts and report uncertain timeout outcomes without automatic retries.
- Verify discovery, execution routing, private-output handling and native Return with isolated fixtures; no personal workflow is executed by checks.

## 0.8.16 — search and switch existing windows

- Find open windows by title or app, with app origin, untitled-window fallback and exposed minimized state. Reuse existing configured Switch Windows commands.
- Recheck the exact captured window and original app before and after activation; verify minimized restoration before raising. Reject closed, changed, unreadable or reused targets. Bound native reads and traversal.
- Add native window search, loading, empty and recovery states; refresh and cancel stale results. Keep temporary window results out of persistent usage/recency and aggregate their analytics.

## 0.8.15 — app menu actions and shortcuts

- Search the original app’s menu actions with their menu path, app name and available shortcut; keep unavailable items visible.
- Decode native menu modifiers, special keys and literal characters separately from Ruycast hotkeys. Recheck captured app/item identity and availability before and after activation.
- Refresh menu results when reopening or using Refresh; expose Search Menu Actions without adding a duplicate configured command. Keep ephemeral menu actions out of permanent usage/recency and aggregate their analytics.

## 0.8.14 — edit item bindings directly

- Add Set Alias… (Command–Option–comma) and Set Hotkey… (Command–Shift–comma) to Actions and directly from a selected result.
- Focus alias input immediately; record and save a hotkey without opening Settings. Preserve cancellation, validation and other command fields.
- Keep recorder shortcuts ahead of palette shortcuts and end active or queued recording when hiding the palette.

## 0.8.13 — primary actions match their result

- Show Open, Run, Insert Snippet, Save… or Save for the selected primary action in the palette footer and Actions menu.
- Hide the primary-action hint when no result is selected; retain existing keyboard dispatch, busy handling and direct identity-guarded Kill behavior.

## 0.8.12 — truthful duration-probe results

- Bound measurement child operations and complete socket responses; verify the post-idle endpoint and graceful shutdown before reporting success.
- Retain collected resource samples and completed-request counts on failure, distinguish incomplete phases, and record forced cleanup without treating a zero exit as success.

## 0.8.11 — one checked product version

- Compile status, analytics and Settings from one product-version declaration; installer and source export read the same checked declaration.
- Reject missing, ambiguous or malformed version source before export/install staging, and roll installation back if the running host reports another version.

## 0.8.10 — 2026-10-27

- Recover direct title typos before weak subsequences: `fnider` now finds Finder even when a longer title also matches its letters. Any exact, prefix, word-start/initial or literal match preserves the existing complete result list.
- Prefer a corrected full single-word title over a corrected word inside a longer title. Keep recency within relevance tiers, stable ties, disabled filtering and literal execution IDs/arguments.

## 0.8.9 — 2026-10-27

- Recover a single title-word typo when normal search finds no matches, including adjacent transpositions such as `fnider`. Existing result lists and their ranking remain unchanged; IDs, aliases and argument text stay literal.
- Cover bounded Unicode/length behavior, ambiguous suggestions, exact alias priority, disabled filtering and native/CLI parity. No query history or dependency is added.

## 0.8.8 — 2026-10-27

- Keep private JSON, analytics exports and icon cache writes private before any content is written. Secure an empty staging directory, create a 0600 payload without inherited ACLs, then atomically replace the destination. Preserve selected folder permissions and old contents on pre-commit failure.
- Apply the private policy to CLI configuration writes and no-replace initialization/relocation, retaining synchronization and profile aliases. Secure the local profile before state reads or IPC.
- Remove inherited ACL access from the private clipboard asset directory before creating image data. Add real inherited-ACL, umask, symlink-target and failed-write regression coverage.

## 0.8.7 — 2026-10-27

- Preserve existing files, symlinks and active control endpoints during startup; recover only verified stale sockets. Remove only the socket identity created by this instance when stopping or rolling back.
- Reject linked or nonregular instance locks without blocking, clean up failed startup and return a failure exit status. Add eight real headless-process recovery tests with disposable profiles.

## 0.8.6 — 2026-10-27

- Skip foreground-app attribution lookups for unchanged clipboard polls, while preserving activation settling, capture cadence, excluded/concealed sources and snapshot validation.
- Add named-pasteboard regression coverage for app/pasteboard transitions, in-flight capture and paused/disabled polling. Keep the polling cost benchmark behind an opt-in compiler flag. No energy or battery improvement is claimed.

## 0.8.5 — 2026-10-27

- Keep build artifacts protected through all local test, Settings and performance consumers, including controller interruption. Concurrent builds wait instead of removing a running check's executable.
- Bind successful pipeline receipts to current source, test/export inputs and consumed binaries/modules; reject stale proof and remove old passes when a new attempt fails. Preserve all existing checks.

## 0.8.4 — 2026-10-27

- Size-optimize only the Rust CLI adapter while retaining speed optimization for the shared search kernel.

- Prepare stable title/catalog ordering once per immutable search index; avoid repeated Unicode-length scans and eager title comparisons per query. Preserve relevance, recency and tied-result order.
- Roll back instance locks and socket descriptors when control-server startup fails, allowing the same instance to retry without an explicit stop. Preserve active-owner socket handling.

## 0.8.3 — 2026-10-27

- Strip local/debug symbols from release executables after verifying identical code/data sections and UUIDs. Keep the matching host dSYM and unstripped binaries privately in `.build/symbols/`; bind compiler options, toolchains and prepared artifacts in the build receipt.
- Optimize native UI code for size while keeping pure search projection in the speed-optimized core. Preserve stable usage ordering, scope filtering and result limits.
- Use Rust thin LTO and one codegen unit, preserving unwind/panic containment.
- Let the headless host wake for maintenance once per minute instead of polling UI/clipboard work it cannot perform. Native UI polling cadence is unchanged.

## 0.8.2 — 2026-10-27

- Compile the entire native host in Swift 6 mode, with explicit MainActor UI ownership and checked Sendable worker boundaries. Building requires Swift 6.2 or later.
- Give interactive and CLI system searches separate cancellation sessions, with bounded pending work and fair scheduling.
- Keep search collection predicates independent of UI isolation using immutable Sendable snapshots, and skip the redundant ordinary-mode filtering pass.
- Keep bulk clipboard reply encoding off the main thread and retain listening descriptors until their accept worker exits.
- Fix the completed clipboard-filter benchmark after observable-state extraction; earlier completion timings from 0.8.1 are invalid. The separate enqueue metric remains valid.

## 0.8.1 — 2026-10-27

- Give palette, clipboard, settings and command catalog separate observable owners; SwiftUI tracks the properties each consumer reads.
- Keep clipboard query and selection independent from command typing/navigation, preserving persistent native hosts and selected clipboard identity.
- Remove the broad Combine invalidation gate and keep appearance-only changes from rebuilding the search catalog.
- Preserve command generation/cancellation rules and update menu health through explicit Observation dependencies.

## 0.8.0 — 2026-10-27

- Compile portable command models as a separate Swift 6 module and import the Rust ABI through a checked C header.
- Align recency scores only when catalog or persisted ranking changes; repeated typing reuses the immutable snapshot. Reset, reload and failed-save behavior are checked.
- Add real linked-ABI, architecture-boundary and production search invalidation checks. Keep per-query output buffers local after a prototype found no worthwhile reuse benefit.
- This is the first architecture migration step for Issue #33. Feature-state isolation and the complete native concurrency migration remain separate work; no total UI-speed or physical-frame claim.

## 0.7.16 — 2026-10-26

- Correct interaction diagnostics: schema 2 measures owner-scoped input-to-field reconciliation through the actual NSViewRepresentable update, independently of offscreen capture. Field teardown cancels pending spans.
- Rename the optional NSHostingView draw counter to host.drawCallback and explicitly exclude result drawing and physical display latency; normal layer-backed display may not invoke this callback.

## 0.7.15 — 2026-10-26

- Match title word starts, initials and subsequences. Exact command identifiers and aliases stay first, followed by exact titles. Recent successful launcher choices break ties within the same relevance tier.
- Keep at most 512 local choice timestamps, bounded to 90 days at load/save, with `ruycast search-ranking reset --confirm`. Queries and argument text are never stored in ranking metadata.

## 0.7.14

- Transfer indexed search results through a catalog-bounded native integer buffer, removing JSON serialization and decoding from each query. Existing matching, ordering, scope and limits remain unchanged.

## 0.7.13 — 2026-10-26

- Add bounded, privacy-safe interaction stage timings, Instruments signposts and a hidden native interaction benchmark.

## 0.7.12 — 2026-10-26

- Show snippet keywords, every alias and configured keyboard shortcuts directly in launcher results. Long bindings wrap without truncation.

## 0.7.11 — 2026-10-26 · Script replies and project choices

- Add searchable keyboard selection for script-provided choices, retaining failed selections and provider reports.
- Allow a local adapter update to be staged directly before signing, without entering public source.

## 0.7.9 — 2026-10-26 · Snippet keyboard controls

- Switch snippet choices immediately with Up/Down or Left/Right after typing the keyword.
- Insert with Return or keypad Enter and cancel with Escape, without opening the dropdown first.
- Preserve free-text editing, IME composition and modifier shortcuts; suppress repeated insertion.

## 0.7.8 — 2026-10-26 · Natural dates

- Accept English and Dutch natural dates in existing ISO date script inputs, with a live date preview before Enter. Invalid or incomplete dates keep the input open.

## 0.7.6 — 2026-10-26 · Accessibility read recovery

- Retry temporary Accessibility read failures when selecting a window and reading its frame, so a transient response can recover within the same shortcut.
- Distinguish an unresponsive app from a genuinely unavailable window attribute; persistent and hard failures remain visible.

## 0.7.5 — 2026-10-26 · Window placement

- Reapply window size after moving so half-screen layouts fill the available height on the first shortcut.
- Retry transient Accessibility write failures with bounded frame verification; report persistent constraints accurately.

## 0.7.4 — 2026-10-26 · Command key settings

- Add a General Settings switch for separate Left and Right Command shortcuts. Off pauses retained sided shortcuts and records generic Command; existing configurations keep their behavior.
- Report missing Input Monitoring for keyboard features and offer its permission settings.

## 0.7.3 — 2026-10-25 · Command-side shortcuts

- Bind left and right Command independently, record and display their side, and keep generic Command shortcuts through “Use Either Command”.

## 0.7.2 — 2026-10-25 · Native lifecycle stability

- Keep command and clipboard hosting views attached across mode changes to avoid growing AppKit dependency bookkeeping.
- Skip hidden clipboard redraws during command typing while reconciling deletions and clear operations.
- Cancel image previews on mode exit and reject stale deliveries, including reopening the same item.
- Restore search focus after mode changes; strengthen native lifecycle and clipboard correctness checks.

## 0.7.1 — 2026-10-25 · Snippet expansion

- Expand snippet keywords in editors that do not expose their focused accessibility element, including Codex and Obsidian.
- Keep OS secure input, recognized password fields, permission and excluded-app guards; bound accessibility waits and recover disabled event taps.
- Render `{datetime}` with a written month and local 24-hour time; retain explicit numeric formats.

## 0.7.0 — 2026-10-25 · Launcher polish

- Enter one-field command input directly in the launcher; expand to a form when needed.
- Choose System, Light, Dark or Graphite appearance and hide the menu bar icon.
- New app and menu bar identity, with an attention indicator for runtime problems.
- Larger clipboard previews, a quieter command editor and hourly Dashboard activity.
- Open Settings, configuration and System Monitor from the launcher; assign Settings a shortcut.

## 0.6.3 — 2026-10-25 · First public source preview

- Retain command errors locally with trace IDs, timings, provider details and original exit status.
- Inspect recent failures with `ruycast logs`; keep private inputs and successful script output out of logs.
- Choose a persistent configuration folder through Settings or `ruycast config directory`, independently of private local history and runtime files.
- Preserve configuration bytes when changing folders, refuse existing destination configs, and keep the app’s live configuration observer connected to the selected folder.
- Publish a clean MIT-licensed source repository, source release, public-safe native visuals and issue/pull-request templates.

## 0.6.2

- Neutral first-run commands, portable source installation and optional personal integrations.
- Product-first documentation, native visual examples and a clean source export.
- Build receipts prevent installing binaries from changed or incomplete builds.

## 0.6.1 — Responsive clipboard and background work

- Ordinary command typing no longer scans clipboard history. Clipboard searches run on a coalescing background worker and discard stale results.
- Clipboard image conversion, retention and persistence run on one bounded worker; imports, deletion and settings changes preserve accepted captures.
- Cache process ordering, observe configuration changes without rereading unchanged files, and avoid unchanged startup/history/asset writes.
- Bound website-icon requests/retry bookkeeping and CLI connection workers; move bulk clipboard CLI reads off the main thread.
- Reproducible release benchmarks, hidden lifecycle fixtures and passive resource sampling. Measurement boundaries are documented in docs/PERFORMANCE.md.

## 0.6.0 — Local Dashboard and diagnostics

- Command use, sources, success/failure and recent latency summaries in a native Dashboard; prior successful uses are preserved separately.
- Bounded private local storage with pause, retention, reset and a summary-only diagnostic export. No query/input/URL/clipboard payloads or remote telemetry.
- Real runner and CLI checks, corrupt-data preservation, concurrent aggregation and native light/dark renders.

## 0.5.1 — Quick capture keyboard flow

- Enter saves Quick Note, Quick Task and text-capture forms; Shift–Enter adds a line. Command–Enter remains available.
- IME confirmation commits composed text before submission; busy saves ignore duplicate submissions.

## 0.5.0 — Processes, System Monitor and clipboard previews

- Kill Process displays native app icons, CPU, memory and PID with stable selection across sorting and refresh. Kill executes immediately; PID/start-time/owner checks remain enforced.
- Separate native System Monitor with six pages, bounded history and background sampling that stops when closed or minimized. Read-only monitor/processes JSON CLI operations.
- Clipboard text/image/local image-file previews and metadata, serial background decoding, and fixed copied timestamps.
- Native fixture checks cover direct Kill without real termination, selection changes, previews, monitor lifecycle, all six pages in both themes and CLI integration.

## 0.4.1 — Capture and binding feedback

- Quick Note/Quick Task open a focused native multiline editor; Return adds a line, Command–Return saves.
- Command–K adds Alias & Shortcut and Disable. Creation moves to a global footer menu and never inherits the selected command.
- Quick binding saves merge only changed fields, preserving concurrent definition edits and refusing resurrection of removed commands.
- Raycast RAYCFG3 JSON binding audit/repair maps stable extension identities and stages reassignment before collision checks. Existing content and approved modifier taps remain intact.
- Native checks cover editor focus/newlines, quick binding saves, disable, independent creation and process adapter behavior.

## 0.4.0 — Classic Settings

- Six icon tabs above a compact grouped command table; Commands opens first.
- Viggo navy/cream palette, inline aliases, focused shortcut recording and contextual editors, including script arguments.
- Disable commands without losing data; release their hotkeys and prevent search, execution and snippet expansion. App discovery cannot reintroduce disabled applications.
- Clipboard retention/exclusions and general shortcut controls use guarded CLI writes. Failed runtime activation rolls back an unchanged proposed configuration.
- Native offscreen light/dark and minimum-size checks exercise recorder cancellation, modifier taps, conflicts, CLI saves and independent navigation.

## 0.3.2 — Actions keyboard navigation

- Command–K gives Actions its own highlighted keyboard selection; arrows and Return stay inside the menu.
- Escape and Command–K close Actions and return focus to search; background results stay selected.
- Mouse and keyboard share actions, with stable payloads for removal confirmation.

## 0.3.1 — Shortcut badges and website icons

- Compact native keycaps, with one Hyper symbol and clear arrow/letter keys.
- Website favicon/touch-icon discovery and bounded background loading, with a persistent local cache and native fallbacks.
- Full quicklink paths, queries, credentials and cookies are excluded from origin icon requests.

## 0.3.0 — Personal Raycast transition

- Native physical Caps Hyper and solo modifier gestures, with permission/sleep recovery.
- Personal command migration: preserved snippet/link content, preferred apps, aliases and hotkeys.
- Existing native app and Obsidian task providers connected through a checked bridge.
- Native file, menu, window and process search; explicit process termination confirmation.
- Text/image/file clipboard storage and bounded history migration.
- Saved text, generators and histories, with existing Keychain password history preserved.
- Persistent certificate installation; update permission continuity checked separately.

## 0.2.3 — 2026-10-24

Persistent app-specific local certificate signing replaces ad-hoc releases. Pin bundle identifier and certificate in the designated requirement, preserve the private identity outside the repository, and reject missing/changed signing state before stopping the installed host. Native two-build proof and installer-failure tests prevent silent identity changes. Transitioning from the old ad-hoc identity requires one final OS enrollment.

## 0.2.2 — 2026-10-24

Fix stale rendered search/library rows by using stable command and clipboard IDs throughout list rendering and scrolling. Remove footer category tabs. Keep one launcher with searchable actions and a separate reusable Settings window for browsing/editing commands and controlling snippet expansion/clipboard history. Add persistent native rendering regression with OCR, including management navigation and editor views.

## 0.2.1 — 2026-10-24

Rename app, CLI, login identity and canonical profile/repository to Ruycast. Preserve private data and old CLI/environment/path aliases. Installer checks owned destinations, migrates under the exclusive profile lock, verifies data hashes and restores previous app/links/service if startup fails. Permissions are handled separately after the rename.

## 0.2.0 — 2026-10-24

Native field-editor search and arrow navigation, selected-item Command–K actions, input forms for existing Quick Note/Quick Task providers, editable quicklinks and snippets, complete library CLI operations, named quicklink/template arguments, and guarded automatic keyword expansion. Raycast import now supports enabled parameterized/custom-scheme links and all existing snippets without modifying Raycast. Config edits reject concurrent changes. Rust archive changes invalidate Swift artifacts to prevent stale links.

## 0.1.2 — 2026-10-24

Persistent normalized Rust search index; query-only bridging returns indices instead of retransmitting whole commands. Published search results are reused during navigation and unrelated renders. CLI search leaves palette state untouched. Config reload, discovered apps and usage ranking refresh cached results. Consistent neutral command glyphs with distinct halves, thirds, maximize/restore and display directions; genuine app icons retained.

## 0.1.1 — 2026-10-24

Real macOS application icons with cached lookup and missing-app fallback. Centered palette placement on the cursor display, including smaller and offset displays. Raycast-inspired compact neutral rows, inline alias badges and action kinds; commands/clipboard switching remains in the footer.

## 0.1.0 — 2026-10-24

Initial Rustcast MVP: Rust domain core and JSON CLI; native Mac launcher; configurable aliases/hotkeys and app/link/script actions; bounded text clipboard history; Accessibility window layouts; read-only Raycast export importer; silent login startup and local usage counters.
