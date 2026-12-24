# Design

Ruycast should feel quiet, quick and exact. The content is the interface; everything else supports it.

## Where it lives

- `rust-native/src/theme.rs` holds every size and color: text roles, spacing, corners, row and bar heights, and the colors of the light, dark and graphite themes with their increased-contrast versions.
- `rust-native/src/components.rs` holds the parts that every screen uses: text, key caps, buttons, switches, popups, fields, tabs, grouped rows, tables, list rows, section headers, the action bar, empty states and the window ground.

A screen arranges components. It does not choose a font size, a corner or a color of its own; a test counts the ones that are left and only lets that number go down.

## Rules

1. **One accent.** The accent marks where the user types or acts: the caret, keyboard focus and the one primary button. The selected row is a soft fill.
2. **One left edge.** Icons sit in a square of fixed size, so all titles start at the same place. Text on one line shares a baseline.
3. **Title, then the rest.** A row reads title, muted subtitle, accessories on the right. The kind of a result is its subtitle; the right side is for its alias and shortcut. Nothing is said twice.
4. **One bar at the bottom.** Feedback on the left, what Return does and Actions on the right, on every launcher screen.
5. **As tall as the content.** The launcher grows with its results up to its maximum. No empty space below a short list.
6. **No waiting.** Opening, typing and moving the selection are not animated.
7. **Every empty list helps.** It says why it is empty and offers the next step.
8. **Text never disappears.** It ends in an ellipsis or wraps; it does not overlap or get cut off. The subtitle gives way first.
9. **Accessible by default.** Text has a contrast of at least 4.5 to 1, and 7 to 1 with Increase Contrast. Reduce Transparency gives solid grounds. Every control has a VoiceOver label.
10. **Same words everywhere.** A button says what happens, in sentence case for text and title case for commands, and its result uses the same verb.

## Review

`component-gallery DIRECTORY` draws all components in every theme to PNG files without showing a window, and fails when parts overlap, stick out or cut off text. Look at the pictures when you change a component:

```sh
cargo run --manifest-path rust-native/Cargo.toml --features test-tools --example component-gallery --locked -- /tmp/gallery
```

## Checking a screen

`component-gallery` checks the parts; a hidden window checks the whole screen. `layout_parts::read(content, ground)` lists everything visible in it, through any nesting of containers and including the list rows in view, and `layout_rules::check(layout, &["Search", "Actions"])` fails when a named part is missing, or when anything leaves the window, overlaps, is cut off, is too small to hit or lacks contrast with what is drawn behind it.

- Add `layout_parts::read` to the window's test probe and name in the test what the screen must show in each state.
- Only a view that is meant to cover others may overlap them: give the action menu, a submenu or an inline editor the identifier from `layout_rules::OVERLAYS`. The parts inside it are still checked against each other.
- Text may end in an ellipsis. Text that is cut off without one fails.
- Check positions as relations: the same left edge, the same line, taller than the empty state, inside `SCREEN_MARGIN`. Do not write down a number from the theme.
