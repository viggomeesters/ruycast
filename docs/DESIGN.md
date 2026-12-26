# Design

Ruycast should feel quiet, quick and exact. The content is the interface; everything else supports it.

## Where it lives

- `rust-native/src/theme.rs` holds every size and color: text roles, spacing, corners, row and bar heights, and the colors of the light, dark and graphite themes with their increased-contrast versions.
- `rust-native/src/launcher_layout.rs` decides how tall the launcher is and where its parts go. `rust-native/src/action_menu.rs` holds the one list of actions behind the menu, its shortcuts and the check that an action is available.
- `rust-native/src/components.rs` holds the parts that every screen uses: text, key caps, buttons, switches, popups, fields, tabs, grouped rows, tables, list rows, section headers, the action bar, notices, empty states and the window ground. The views share its `rect` and `text`; none has a copy.
- `rust-native/src/form_parts.rs` holds the parts of a form, `form_rules.rs` its grid, the place of a choice list and which field a refused save is about, and `native_form.rs` puts lines and cards on a page.

A screen arranges components. It does not choose a font size, a corner, a color or a fixed height of its own; a test in `theme.rs` counts the ones that are left, also when they go through a helper or a constant, and only lets that number go down.

## Rules

1. **One accent.** The accent marks where the user types or acts: the caret, keyboard focus and the one primary button. The selected row is a soft fill.
2. **One left edge.** Icons sit in a square of fixed size, so all titles start at the same place. Text on one line shares a baseline.
3. **Title, then the rest.** A row reads title, muted subtitle, accessories on the right. The kind of a result is its subtitle; the right side is for its alias and hotkey. A result with a detail of its own, such as the address of a tab, the app of a window or the folder of a file, has that as its subtitle instead, on a second line, and its kind stands first on the right. In a list that holds one kind, the name of the list says it and the rows do not. Nothing is said twice.
4. **One bar at the bottom.** Feedback on the left, what Return does and Actions on the right, on every launcher screen. Anything else that can be done is an action in the menu, with a shortcut, not a button.
5. **As tall as the content.** The launcher keeps one width and grows down with its results up to its maximum. No empty space below a short list. An open actions menu makes just enough room for itself, and so does its submenu: the window changes once when it opens, not while you type in it.
6. **No waiting.** Opening, typing and moving the selection are not animated.
7. **Every empty list helps.** It says why it is empty and has one button for the next step, which ⌘Return presses too. Plain Return does not: it may be held down or meant for rows that are still on their way. A list is empty only when every source has answered; until then it says Loading…. One list says what it waits for: Password History, with Waiting for the Keychain after two seconds, because a question of macOS may be open and only the person can answer it; it has no button. The words and actions are in `empty_states.rs`; a new list adds its case there.
8. **Text never disappears.** It ends in an ellipsis or wraps; it does not overlap or get cut off. The subtitle gives way first.
9. **Accessible by default.** Text has a contrast of at least 4.5 to 1, and 7 to 1 with Increase Contrast. That holds on every surface, also for a key cap on the selected row and with any desktop behind a floating window; `theme.rs` tests the colors and `layout_rules` measures the screens. Reduce Transparency gives solid grounds. Every control has a VoiceOver label.
10. **Same words everywhere.** A button says what happens, in sentence case for text and title case for commands, and its result uses the same verb.

## Forms

- The title and the way back share the top line. The bar at the bottom has the message on the left and Cancel (esc) and the primary button on the right.
- Labels stand beside their fields, in one column; a long text gets the whole width below its label. Fields that belong together share a card. What few people need is behind Advanced.
- A hint says the one thing to know, below its field. When saving is refused, the reason and the repair stand there in the danger color until the field changes, and the bar only points to it.
- The first field has the focus, Tab goes from top to bottom, and the focused control scrolls into view.
- A choice list opens at its field, as tall as its choices, on the raised ground.
- Resizing, a note or a fold moves controls but never replaces them, so typing, composition and undo go on.

## Review

`component-gallery DIRECTORY` draws all components in every theme to PNG files without showing a window, and fails when parts overlap, stick out or cut off text. Look at the pictures when you change a component:

```sh
cargo run --manifest-path rust-native/Cargo.toml --features test-tools --example component-gallery --locked -- /tmp/gallery
```

## Checking a screen

`component-gallery` checks the parts; a hidden window checks the whole screen. `layout_parts::read(content, ground)` lists everything visible in it, through any nesting of containers and including the list rows in view, and `layout_rules::check(layout, &["Search", "Actions"])` fails when a named part is missing, or when anything leaves the window, overlaps, is cut off, is too small to hit or lacks contrast with what is drawn behind it.

- Add `layout_parts::read` to the window's test probe and name in the test what the screen must show in each state.
- Only a view that is meant to cover others may overlap them: give the action menu, a submenu or an inline editor the identifier from `layout_rules::OVERLAYS`. The parts inside it are still checked against each other.
- `tests/look_process.rs` visits every screen in each theme and with Increase Contrast. Add a new screen to it; with `RUYCAST_NATIVE_EVIDENCE_DIR` it also saves the pictures. The ones in the guides are made with [one command](VISUALS.md#make-the-pictures-again).
- The texts of one row in a list that are on one line stand on one baseline.
- Text may end in an ellipsis. Text that is cut off without one fails.
- Check positions as relations: the same left edge, the same line, taller than the empty state, inside `SCREEN_MARGIN`. Do not write down a number from the theme.
