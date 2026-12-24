//! Draws the shared components to PNG files, for review by eye, and checks
//! their layout. Shows no window: `component-gallery DIRECTORY`.
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::*;
use objc2_foundation::NSString;
use ruycast_native::components::*;
use ruycast_native::theme::{radius, size, space, Type};

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}
fn launcher(main: MainThreadMarker, width: f64, problems: &mut Vec<String>) -> Retained<Shape> {
    let note = |value: &str| Accessory::Note(value.into());
    let keys = |keys: &str| Accessory::Keys(keys.into(), keys.into());
    let rows = [
        ("safari", "Issue tracker", Some("Quicklink"), false, vec![Accessory::Tag("it".into()), keys("⌥ I")]),
        ("rectangle.lefthalf.filled", "Left Half", Some("Windows"), false, vec![keys("⌃ ⌥ ←")]),
        ("text.quote", "Short signature with a name that is far too long for one row of the launcher", Some("Snippet"), false, vec![Accessory::Tag(";sig".into())]),
        ("macwindow", "Project notes", Some("Editor · Minimized"), true, vec![note("Window")]),
        ("terminal", "Open today's note", Some("Script"), false, vec![note("Disabled")]),
    ];
    let height = size::SEARCH_BAR + 2. * size::SECTION + 4. * size::ROW + size::ROW_TWO_LINES + space::S + size::ACTION_BAR;
    let root = Shape::new(main, rect(0., 0., width, height), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
    let query = text(main, "issue", Type::Search, Role::Ink);
    center(&query, space::GUTTER, size::SEARCH_BAR);
    root.addSubview(&query);
    root.addSubview(&divider(main, 0., size::SEARCH_BAR, width));
    let mut y = size::SEARCH_BAR + 1.;
    for (index, (icon, title, subtitle, two_lines, accessories)) in rows.into_iter().enumerate() {
        if index < 2 {
            let header = section_header(main, ["Best result", "Favorites"][index], width - 2. * space::S);
            header.setFrameOrigin(rect(space::S, y, 0., 0.).origin);
            root.addSubview(&header);
            y += size::SECTION;
        }
        let icon = symbol(icon);
        let row = Row { icon: icon.as_deref(), title, subtitle, two_lines, enabled: index != 4, accessories };
        let inner = width - 2. * space::S;
        let view = list_row(main, &row, inner);
        problems.extend(layout_problems(&view).into_iter().map(|problem| format!("row {index} at {width}: {problem}")));
        let ground = Shape::new(main, rect(space::S, y, inner, row.height()), Paint { fill: (index == 0).then_some(Role::Selected), line: None, radius: radius::ROW });
        ground.addSubview(&view);
        root.addSubview(&ground);
        y += row.height();
    }
    let bar = ActionBar::new(main, width);
    bar.set("Link copied", Tone::Success, Some(("Open in Safari", "↵")), true);
    bar.view.setFrameOrigin(rect(0., height - size::ACTION_BAR, 0., 0.).origin);
    problems.extend(layout_problems(&bar.view).into_iter().map(|problem| format!("bar at {width}: {problem}")));
    root.addSubview(&bar.view);
    problems.extend(layout_problems(&root).into_iter().map(|problem| format!("launcher at {width}: {problem}")));
    root
}
fn form(main: MainThreadMarker, problems: &mut Vec<String>) -> Retained<Shape> {
    let root = Shape::new(main, rect(0., 0., 520., 330.), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
    let title = text(main, "New quicklink", Type::Title, Role::Ink);
    title.setFrameOrigin(rect(space::GUTTER, space::L, 0., 0.).origin);
    root.addSubview(&title);
    let mut y = 56.;
    for (name, value, hint) in [("Name", "Issue tracker", ""), ("Link", "", "https://example.org/{query}")] {
        let label = text(main, name, Type::Secondary, Role::Muted);
        label.setFrameOrigin(rect(space::GUTTER, y, 0., 0.).origin);
        root.addSubview(&label);
        let field = NSTextField::textFieldWithString(&NSString::from_str(value), main);
        if !hint.is_empty() {
            field.setPlaceholderString(Some(&NSString::from_str(hint)));
        }
        field.setAccessibilityLabel(Some(&NSString::from_str(name)));
        dress_field(main, &field);
        field.setFrame(rect(space::GUTTER, y + 20., 480., size::CONTROL));
        root.addSubview(&field);
        y += 20. + size::CONTROL + space::L;
    }
    let mut x = space::GUTTER;
    for (title, keys, emphasis, enabled) in [
        ("Save", "⌘↵", Emphasis::Primary, true),
        ("Cancel", "esc", Emphasis::Normal, true),
        ("Remove", "", Emphasis::Destructive, true),
        ("Test", "", Emphasis::Normal, false),
        ("Learn more", "", Emphasis::Quiet, true),
    ] {
        let button = PushButton::new(main, title, keys, emphasis);
        button.setEnabled(enabled);
        button.setFrame(rect(x, y + space::S, button.fitting_width(), size::CONTROL));
        x += button.fitting_width() + space::S;
        root.addSubview(&button);
    }
    let note = paragraph(main, "The link opens in the app you choose. Use {query} where your text should go; it is asked for when you open the link.", Type::Secondary, Role::Muted, 480.);
    note.setFrameOrigin(rect(space::GUTTER, y + 60., 0., 0.).origin);
    root.addSubview(&note);
    problems.extend(layout_problems(&root).into_iter().map(|problem| format!("form: {problem}")));
    root
}
fn main() {
    let directory = std::path::PathBuf::from(std::env::args().nth(1).expect("component-gallery DIRECTORY"));
    std::fs::create_dir_all(&directory).unwrap();
    let main = MainThreadMarker::new().unwrap();
    let _application = NSApplication::sharedApplication(main);
    let mut problems = vec![];
    for (name, appearance, graphite) in [
        ("light", "NSAppearanceNameAqua", false),
        ("dark", "NSAppearanceNameDarkAqua", false),
        ("graphite", "NSAppearanceNameDarkAqua", true),
        ("contrast", "NSAppearanceNameDarkAqua", false),
    ] {
        set_graphite(graphite);
        MORE_CONTRAST.store(name == "contrast", std::sync::atomic::Ordering::Relaxed);
        let action = PushButton::new(main, "Create quicklink", "⌘N", Emphasis::Primary);
        let empty = empty_state(main, "link", "No quicklinks yet", "Save a link once and open it from anywhere with a few letters.", Some(&action), rect(0., 0., 520., 260.));
        let ground = Shape::new(main, rect(0., 0., 520., 260.), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
        problems.extend(layout_problems(&empty).into_iter().map(|problem| format!("empty: {problem}")));
        ground.addSubview(&empty);
        for (part, view) in [
            ("launcher", launcher(main, size::LAUNCHER_WIDTH, &mut problems)),
            ("narrow", launcher(main, 480., &mut problems)),
            ("form", form(main, &mut problems)),
            ("empty", ground),
        ] {
            std::fs::write(directory.join(format!("{part}-{name}.png")), png(&view, appearance).expect("render")).unwrap();
        }
    }
    problems.sort();
    problems.dedup();
    println!("{}", serde_json::json!({"ok": problems.is_empty(), "problems": problems}));
    assert!(problems.is_empty());
}
