//! Local responder editing. No process-wide key monitor or clipboard reads.
use objc2::{runtime::Sel, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags as Flags, NSEventType, NSResponder, NSTextView};

/// The letter of a shortcut, as the menus of macOS see it: what the key gives
/// while Command is down. A Cyrillic or Greek layout then gives the Latin
/// letter, and without it another one. A layout that gives no Latin letter
/// there leaves what the key gives alone.
fn letter(with_command: &str, alone: &str) -> String {
    let latin = |text: &str| text.len() == 1 && text.as_bytes()[0].is_ascii_graphic();
    if latin(with_command) { with_command } else { alone }.to_lowercase()
}
pub fn shortcut(event: &NSEvent) -> String {
    let read = |text: Option<objc2::rc::Retained<objc2_foundation::NSString>>| text.map(|text| crate::native_text::repaired(&text)).unwrap_or_default();
    letter(&read(event.characters()), &read(event.charactersIgnoringModifiers()))
}
pub fn perform(event: &NSEvent, responder: Option<&NSResponder>) -> bool {
    if event.r#type() != NSEventType::KeyDown {
        return false;
    }
    let Some(editor) = responder.and_then(|r| r.downcast_ref::<NSTextView>()) else {
        return false;
    };
    let flags =
        event.modifierFlags() & (Flags::Command | Flags::Shift | Flags::Control | Flags::Option);
    if !flags.contains(Flags::Command) {
        return false;
    }
    let key = shortcut(event);
    if key == "z"
        && (flags == Flags::Command || flags == (Flags::Command | Flags::Shift))
    {
        if !editor.isEditable() {
            return false;
        }
        if let Some(manager) = editor.undoManager() {
            if flags.contains(Flags::Shift) {
                if manager.canRedo() {
                    manager.redo();
                }
            } else if manager.canUndo() {
                manager.undo();
            }
        }
        return true;
    }
    if flags != Flags::Command {
        return false;
    }
    let action: Sel = match key.as_str() {
        "v" if editor.isEditable() => sel!(paste:),
        "x" if editor.isEditable() => sel!(cut:),
        "c" => sel!(copy:),
        "a" => sel!(selectAll:),
        _ => return false,
    };
    unsafe { editor.tryToPerform_with(action, None) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::{NSPoint, NSString};
    #[test]
    fn a_shortcut_is_the_letter_that_the_key_gives_with_command() {
        for (with_command, alone, expected) in [
            ("c", "c", "c"),
            ("A", "A", "a"),
            // Russian and Greek.
            ("c", "с", "c"),
            ("a", "ф", "a"),
            ("c", "ψ", "c"),
            // Dvorak with the shortcuts of QWERTY.
            ("c", "j", "c"),
            ("i", "c", "i"),
            // No Latin letter with Command, or a control character.
            ("с", "c", "c"),
            ("\u{3}", "c", "c"),
            ("", "c", "c"),
            ("", "", ""),
        ] {
            assert_eq!(letter(with_command, alone), expected, "{with_command:?} {alone:?}");
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::new(0., 0.), Flags::Command, 0., 0, None, &NSString::from_str(with_command), &NSString::from_str(alone), false, 8,
            )
            .unwrap();
            assert_eq!(shortcut(&event), expected, "{with_command:?} {alone:?}");
        }
    }
}
