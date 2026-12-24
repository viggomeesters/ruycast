//! Draws the shared components to PNG files, for review by eye, and checks
//! their layout. Shows no window: `component-gallery DIRECTORY`.
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::NSString;
use ruycast_native::components::*;
use ruycast_native::form_parts as parts;
use ruycast_native::form_rules;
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
/// The parts of a form: every control, a hint, a refused field and the bar.
fn form(main: MainThreadMarker, problems: &mut Vec<String>) -> Retained<Shape> {
    let (width, height) = (size::FORM_PANEL + 40., 420.);
    let root = Shape::new(main, rect(0., 0., width, height), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
    let title = text(main, "New Quicklink", Type::Title, Role::Ink);
    title.setFrameOrigin(rect(space::GUTTER, space::L, 0., 0.).origin);
    root.addSubview(&title);
    let column = width - 2. * space::GUTTER;
    let grid = form_rules::grid(column, 0., space::L);
    let card = Shape::new(main, rect(space::GUTTER, size::SEARCH_BAR, column, height - size::SEARCH_BAR - size::ACTION_BAR - space::L), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
    let mut y = space::M;
    let named = parts::field(main, "Name", "Issue tracker", None);
    let link = parts::field(main, "Link", "", Some("https://example.org/{query}"));
    let opens = drawn(main, "choice", "Default app", false, 100.);
    let enabled = parts::toggle(main, "Enabled");
    enabled.setState(NSControlStateValueOn);
    let area = parts::area(main, rect(0., 0., grid.field, 2. * form_rules::LINE));
    let lines: [(&str, &NSView, &str, Role); 5] = [
        ("Name", &named, "", Role::Muted),
        ("Link", &link, "Enter an address, such as https://example.com.", Role::Danger),
        ("Open with", &opens, "", Role::Muted),
        ("Enabled", &enabled, "Off keeps it without showing it.", Role::Muted),
        ("Notes", &area, "", Role::Muted),
    ];
    for (name, control, hint, role) in lines {
        let label = parts::label(main, name);
        parts::place_label(&label, space::L, y, grid.label);
        card.addSubview(&label);
        let own = control.frame().size;
        control.setFrame(rect(grid.field_x, y, if own.width < size::FORM_LABEL { own.width } else { grid.field }, own.height));
        card.addSubview(control);
        y += own.height;
        if !hint.is_empty() {
            let note = parts::note(main);
            parts::write_note(&note, hint, role);
            let tall = parts::note_height(&note, grid.field);
            note.setFrame(rect(grid.field_x - form_rules::INK, y + space::XS, grid.field + form_rules::INK, tall));
            card.addSubview(&note);
            y += space::XS + tall;
        }
        y += space::S;
    }
    problems.extend(layout_problems(&card).into_iter().map(|problem| format!("form card: {problem}")));
    root.addSubview(&card);
    let bar = parts::FormBar::new(main, width);
    let message = parts::note(main);
    parts::write_note(&message, form_rules::MARKED, Role::Danger);
    message.setFrame(bar.message_frame(&message, width));
    bar.view.addSubview(&message);
    bar.view.setFrameOrigin(rect(0., height - size::ACTION_BAR, 0., 0.).origin);
    problems.extend(layout_problems(&bar.view).into_iter().map(|problem| format!("form bar: {problem}")));
    root.addSubview(&bar.view);
    problems.extend(layout_problems(&root).into_iter().map(|problem| format!("form: {problem}")));
    root
}
/// Every kind of button, in one row.
fn buttons(main: MainThreadMarker, problems: &mut Vec<String>) -> Retained<Shape> {
    let root = Shape::new(main, rect(0., 0., 560., size::SEARCH_BAR), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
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
        button.setFrameSize(objc2_foundation::NSSize::new(button.fitting_width(), size::CONTROL));
        center(&button, x, size::SEARCH_BAR);
        x += button.fitting_width() + space::S;
        root.addSubview(&button);
    }
    problems.extend(layout_problems(&root).into_iter().map(|problem| format!("buttons: {problem}")));
    root
}
/// Notices: a short one, one to undo, and more than fits.
fn toasts(main: MainThreadMarker, problems: &mut Vec<String>) -> Retained<Shape> {
    let nothing: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(|| {});
    let long = "The export could not be written to the folder of the bookkeeper, because the disk is full. ".repeat(4);
    let all = [
        Toast::new(main, "Link copied", true, None),
        Toast::new(main, "Removed Team calendar", true, Some(("Undo", nothing))),
        Toast::new(main, &long, false, None),
    ];
    let height = all.iter().map(|toast| toast.view.frame().size.height + space::M).sum::<f64>() + space::M;
    let root = Shape::new(main, rect(0., 0., size::TOAST + 2. * space::M, height), Paint { fill: Some(Role::Window), line: None, radius: 0. });
    let mut y = space::M;
    for toast in &all {
        problems.extend(layout_problems(&toast.view).into_iter().map(|problem| format!("toast: {problem}")));
        let read = ruycast_native::layout_parts::read(&toast.view, None);
        problems.extend(read["parts"].as_array().unwrap().iter().filter(|part| part["clipped"] == true).map(|part| format!("toast: {} is cut off", part["name"])));
        toast.view.setFrameOrigin(rect(space::M, y, 0., 0.).origin);
        root.addSubview(&toast.view);
        y += toast.view.frame().size.height + space::M;
    }
    root
}
objc2::define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = &'static str]
    struct Drawn;
    impl Drawn {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: objc2_foundation::NSRect) {
            let on = self.state() == NSControlStateValueOn;
            match *objc2::DefinedClass::ivars(self) {
                "switch" => draw_switch(self),
                "choice" => parts::draw_choice(self, symbol("app.dashed").as_deref(), "Choose…"),
                "cell" => draw_cell_button(self, !on),
                icon => draw_side_button(self, icon, "40%", on),
            }
        }
    }
);
fn drawn(main: MainThreadMarker, look: &'static str, title: &str, on: bool, width: f64) -> Retained<Drawn> {
    let button = <Drawn as MainThreadOnly>::alloc(main).set_ivars(look);
    let button: Retained<Drawn> = unsafe { objc2::msg_send![super(button), initWithFrame: rect(0., 0., width, size::CONTROL)] };
    button.setButtonType(NSButtonType::Switch);
    button.setTitle(&NSString::from_str(title));
    button.setAccessibilityLabel(Some(&NSString::from_str(title)));
    button.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    button
}
/// Tabs, grouped rows with every kind of control, a list with column names,
/// and the list at the side of a window.
fn settings(main: MainThreadMarker, problems: &mut Vec<String>) -> Retained<Shape> {
    let (window, width) = (680., 640.);
    let root = Shape::new(main, rect(0., 0., window, 560.), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
    let bar = TabBar::new(main, &["Dashboard", "General", "Commands", "Snippets", "Quicklinks", "Clipboard", "Advanced"], window);
    bar.select(Some(1));
    problems.extend(layout_problems(&bar.view).into_iter().filter(|p| !p.contains("unnamed")).map(|p| format!("tabs: {p}")));
    root.addSubview(&bar.view);
    let mut y = size::TAB_BAR + space::XL;
    let heading = group_heading(main, "Keyboard");
    heading.setFrameOrigin(rect(space::GUTTER, y, 0., 0.).origin);
    root.addSubview(&heading);
    y += heading.frame().size.height + space::S;
    let theme = Popup::new(main, "Theme", &["Graphite", "Light"], false);
    let add = Popup::new(main, "Add command", &["Add", "Snippet"], true);
    let long = "A name that is far too long for one row and has to give way to the control beside it, whatever happens";
    let rows = [
        form_row(main, "Caps Lock as Hyper", "Hold Caps Lock instead of Control, Option, Shift and Command together.", Some(&drawn(main, "switch", "Caps Lock as Hyper", true, size::SWITCH)), width),
        form_row(main, long, "An explanation that takes more than one line when the window is as small as it can be, and that stays readable then.", Some(&drawn(main, "switch", "Off", false, size::SWITCH)), width),
        form_row(main, "Theme", "", Some(&theme), width),
        form_row(main, "Another Command", "", Some(&add), width),
    ];
    for (index, row) in rows.iter().enumerate() {
        problems.extend(layout_problems(row).into_iter().map(|p| format!("form row {index}: {p}")));
    }
    let card = card(main, &rows, space::GUTTER, y, width);
    root.addSubview(&card);
    y += card.frame().size.height + space::XL;
    let mut x = space::GUTTER;
    for (look, title, on, own) in [("cpu", "CPU", true, 180.), ("memorychip", "Memory", false, 180.), ("cell", "terminal", true, 90.), ("cell", "Add alias", false, 90.)] {
        let button = drawn(main, look, title, on, own);
        button.setFrameOrigin(rect(x, y, 0., 0.).origin);
        root.addSubview(&button);
        x += own + space::S;
    }
    y += size::CONTROL + space::L;
    let table = NSTableView::new(main);
    for (index, own) in [300., 112., 90.].into_iter().enumerate() {
        let column = NSTableColumn::initWithIdentifier(<NSTableColumn as MainThreadOnly>::alloc(main), &NSString::from_str(&index.to_string()));
        column.setWidth(own);
        table.addTableColumn(&column);
    }
    dress_table(&table);
    let names = ColumnNames::new(main, &["Name", "Aliases", "Enabled"]);
    names.layout(&table, width);
    problems.extend(layout_problems(&names.view).into_iter().filter(|p| !p.contains("unnamed")).map(|p| format!("columns: {p}")));
    names.view.setFrameOrigin(rect(space::GUTTER, y, 0., 0.).origin);
    root.addSubview(&names.view);
    problems.extend(layout_problems(&root).into_iter().map(|p| format!("settings: {p}")));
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
        action.setFrameSize(objc2_foundation::NSSize::new(action.fitting_width(), size::CONTROL));
        let empty = empty_state(main, "link", "No quicklinks yet", "Save a link once and open it from anywhere with a few letters.", Some(&action), rect(0., 0., 520., 260.));
        let ground = Shape::new(main, rect(0., 0., 520., 260.), Paint { fill: Some(Role::Window), line: Some(Role::Line), radius: radius::WINDOW });
        problems.extend(layout_problems(&empty).into_iter().map(|problem| format!("empty: {problem}")));
        ground.addSubview(&empty);
        for (part, view) in [
            ("launcher", launcher(main, size::LAUNCHER_WIDTH, &mut problems)),
            ("narrow", launcher(main, 480., &mut problems)),
            ("form", form(main, &mut problems)),
            ("buttons", buttons(main, &mut problems)),
            ("toasts", toasts(main, &mut problems)),
            ("settings", settings(main, &mut problems)),
            ("empty", ground),
        ] {
            std::fs::write(directory.join(format!("{part}-{name}.png")), png(&view, appearance).expect("render")).unwrap();
        }
    }
    if let Err(error) = ruycast_native::quick_look::check(main, &directory.join("form-light.png")) {
        problems.push(format!("quick look: {error}"));
    }
    problems.sort();
    problems.dedup();
    println!("{}", serde_json::json!({"ok": problems.is_empty(), "problems": problems}));
    assert!(problems.is_empty());
}
