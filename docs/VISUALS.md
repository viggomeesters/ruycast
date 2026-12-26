# Ruycast in use

The pictures follow the light or dark theme of your browser or GitHub. The commands and texts in them are invented.

## Before you type

The launcher opens with your favorites and suggestions. You can turn this list off in **Settings → General**.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/launcher-home-dark.png">
  <img src="screenshots/launcher-home.png" alt="The launcher before typing, with two favorites and five suggestions">
</picture>

## Search

Each row shows the title, the kind, and the alias and hotkey if there are any. The bar at the bottom says what Return does.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/launcher-results-dark.png">
  <img src="screenshots/launcher-results.png" alt="The launcher with the results for the word meeting">
</picture>

## Actions

Command–K opens everything you can do with the selected row. Type to find an action, or use its shortcut without opening the menu.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/launcher-actions-dark.png">
  <img src="screenshots/launcher-actions.png" alt="The actions menu of a snippet, with a shortcut behind each action">
</picture>

## Fill in a command

A quicklink or snippet can ask for values. Tab goes to the next field and Return runs the command.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/launcher-arguments-dark.png">
  <img src="screenshots/launcher-arguments.png" alt="Three fields in the search row: from, to and class of a train trip">
</picture>

## Clipboard history

What you copied is on the left, and a preview with its details on the right. Return pastes the selected item.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/clipboard-dark.png">
  <img src="screenshots/clipboard.png" alt="Clipboard history with eight items and the preview of a color">
</picture>

## Settings

Add, change and turn off your commands, and set their aliases and hotkeys.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/settings-dark.png">
  <img src="screenshots/settings.png" alt="The Quicklinks tab of Settings, with aliases, hotkeys and switches">
</picture>

## Make the pictures again

Run this on a Mac with a Retina display after a change to one of these screens. Follow the [setup steps](INSTALLATION.md) first.

```sh
cargo run --quiet --locked --offline --manifest-path rust-native/Cargo.toml --target-dir .build/delivery-tools --bin ruycast-build -- pictures --repo "$PWD"
```

It draws the app's own views in a hidden window with a temporary profile. It does not capture the screen, show a window, ask for a permission or read your commands and clipboard. It replaces the files in `docs/screenshots` and updates their fingerprints in `PUBLIC-SOURCE.json`. On a display that is not Retina it stops and leaves the files as they are. The Settings picture leaves out the title bar and gets the border and corners of the launcher, because macOS draws those of that window itself. Look at every picture before you commit it.

The commands in the pictures are in `the_pictures_in_the_guides_follow_the_design` in `rust-native/tests/look_process.rs`. The list of pictures is in `rust-native/src/bin/ruycast-build/pictures.rs`. A picture that a Markdown file asks for and that does not exist fails the [source policy check](../CONTRIBUTING.md#rust-only-source-policy).
