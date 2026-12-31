# Getting started

After [installing Ruycast](INSTALLATION.md), a short guide opens: your hotkey, the permissions and clipboard history. You can skip each step or all of it, and open it again with **Settings → Advanced → Open Guide** or `ruycast welcome`.

Then press **Control–Option–Space** (or your own hotkey), search for an app and press Return. Ruycast discovers installed apps and displays their native icons.

## Make a command yours

Open Settings from the menu bar or launcher. Choose a command, add an alias or record a hotkey. Command–K in the launcher opens actions for the selected item; arrow keys move inside that menu and Escape returns to search.

Pin what you use most with **Add to Favorites** (⇧⌘F). Favorites are there before you type, ⌘1 to ⌘9 open the first nine rows, and ⌥⌘↑ and ⌥⌘↓ move them.

Add a quicklink, snippet or script in Settings. **Create Quicklink** in the launcher starts with the page in front in Safari, Chrome, Brave, Edge or Vivaldi, after you allow it. A private window of the last four is skipped; Safari does not say whether a window is private, so check the address there.

## Fill in values

Write `{argument name="City"}` in the address, text or script argument where a value belongs; **Insert Placeholder** in the editor does it for you. In the launcher the fields appear after the name, in the search row: type, press Tab for the next one and Return to run. A field can be a list, have a default, be optional, start with the last value or be a password. [All options](CONFIG.md#arguments)

## Files and other apps

Search for **Search Files** and type parts of a name. Return opens the file, ⌘Y previews it, ⌘Return shows it in Finder and ⌘K has the rest, such as copying its path or moving it to the Trash. **Open With…** (⌘O) opens a file, folder or quicklink in another app once. **Always Open With…** (⇧⌘O) remembers the app for a command of your own.

## The configuration file

Configuration changes are saved to `~/.config/ruycast/config.json` by default. Choose another folder in Settings → Advanced or use `ruycast config directory /absolute/folder`; the app and CLI remember it. Clipboard history and logs stay local. The same commands are available through the CLI:

```sh
ruycast status
ruycast commands
ruycast config get
ruycast search safari
ruycast run safari --dry-run
```

## Clipboard

Press **Control–Option–V**. Search or select an item; Return pastes into the previous app, and Command–Return copies. Image and local image-file previews appear beside the list. Command–K provides copy, paste and delete actions.

Press ⌘K for what you can do with an item: pin it (⌘P), edit it (⌘E), save it as a snippet (⌘N) or choose it with others for one paste (⌘S). ⌘F shows one kind of item at a time.

Choose history limits, retention and excluded apps in Settings. Pause or resume recording with ⇧⌘P in the clipboard view. Ruycast also finds text in copied images, on this Mac; **Find Text in Images** in Settings → Clipboard switches that off. To collect several texts, turn on **Join Copies** there: press ⌘C twice and the copy is added to the one before it. A clipboard watcher samples changes; it does not promise to capture every transition during rapid copying or app switches.

## Hyper and snippets

Enable Caps Lock as Hyper in Settings, then record a command hotkey with Caps held. Hotkeys appear as a compact Hyper symbol plus the letter or arrow.

Create a snippet with a keyword, then enable automatic expansion. Keyword expansion uses Accessibility, resets when focus/security conditions change and pauses while Raycast is running to avoid duplicate input. Snippet text can include a cursor marker and supported template fields; see the [configuration reference](CONFIG.md).

## Input forms

A command with more than three fields, or long ones, opens a focused form; ⌘Return opens it for any command that asks. In multiline capture/text forms, Return saves/runs and Shift–Return adds a line. Command–Return also submits. Confirming composed text with an input method commits the text before submission.

## Dashboard and system monitor

Open Dashboard from search or the menu bar for local command usage, errors and recent timing summaries. Pause collection, reset it or export an aggregate diagnostic summary there.

System Monitor opens a separate native window for CPU, memory, disk, power and network information. Sampling stops when the monitor closes or minimizes.

[Full configuration and CLI reference](CONFIG.md) · [Security](../SECURITY.md)
