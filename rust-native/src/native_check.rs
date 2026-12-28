//! Draws a window without showing it, for the checks of the build and the tests.
use super::*;

#[cfg(feature = "test-tools")]
fn check_website_refresh(
    mtm: MainThreadMarker,
    width: f64,
    dark: bool,
) -> Result<serde_json::Value, String> {
    use crate::native_rows::{self, WebsiteWork};
    const SHARED: &str = "https://icon-shared.example.invalid/";
    const MISSING: &str = "https://icon-missing.example.invalid/";
    const OTHER: &str = "https://icon-other.example.invalid/";
    const FIRST: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 144, 95, 240, 250, 63, 8, 51, 192, 24, 0, 90, 0, 10, 165, 171, 104, 240, 85, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];
    const SECOND: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 184, 228, 160, 242, 31, 132, 25, 96, 12, 0, 78, 176, 8, 213, 147, 71, 106, 249, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];
    let verify = |ok, message: &str| if ok { Ok(()) } else { Err(message.to_string()) };
    let mut reports = Vec::new();
    for legacy in [true, false] {
        let (service, publish) = ruycast_native::website_icons::Service::owned_fixture();
        let _probe = native_rows::website_probe(service, legacy);
        let mut commands = fixture(120);
        for (index, command) in commands.iter_mut().enumerate() {
            command.title = format!("Website Fixture {index:03}");
            let origin = [SHARED, SHARED, MISSING, OTHER][index % 4];
            command.target = format!("{origin}{index}");
            command.aliases.clear();
            if index % 4 == 2 {
                command.application_id = Some("owned.website-fallback".into());
            }
        }
        let controller = Controller::new(mtm, width, dark, Session::new(commands));
        let _cleanup = Cleanup(&controller);
        let state = controller.ivars();
        state.session.borrow_mut().set_visible(true);
        state.session.borrow_mut().set_query("Website Fixture");
        controller.reconcile();
        let title_column = state.table.tableColumns().iter()
            .position(|column| column.identifier().to_string() == "title")
            .ok_or("missing website title column")? as isize;
        let visible = || {
            let range = state.table.rowsInRect(state.table.visibleRect());
            range.location..(range.location + range.length).min(state.table.numberOfRows() as usize)
        };
        let rows_for = |origin: &str| -> Vec<usize> {
            let model = state.session.borrow();
            visible().filter(|&row| model.row(row).is_some_and(|entry| {
                matches!(&entry.icon, presentation::Icon::Website { origin: found, .. } if found == origin)
            })).collect()
        };
        let render_visible = || {
            state.table.layoutSubtreeIfNeeded();
            for row in visible() {
                state.table.viewAtColumn_row_makeIfNecessary(title_column, row as isize, true);
            }
        };
        let read = |row: usize| -> Result<Retained<NSImage>, String> {
            let view = state.table.viewAtColumn_row_makeIfNecessary(title_column, row as isize, false)
                .ok_or("website title view was not bound")?;
            let title = state.session.borrow().row(row).ok_or("missing website model row")?.title.to_string();
            verify(view.accessibilityLabel().is_some_and(|label| label.to_string() == title),
                "website title accessibility changed")?;
            let icon = view.subviews().iter().find_map(|child| {
                child.downcast_ref::<NSImageView>().map(|icon| (icon.isAccessibilityHidden(), icon.image()))
            }).ok_or("missing website image view")?;
            verify(icon.0, "decorative website image was exposed to accessibility")?;
            icon.1.ok_or("website row lost its icon and fallback".into())
        };
        let refresh = |origin, bytes: Option<&[u8]>, expected_changed|
            -> Result<WebsiteWork, String> {
            native_rows::take_website_work();
            publish(origin, bytes.map(<[u8]>::to_vec))?;
            let changes = native_rows::poll();
            verify(changes.websites.progressed && changes.websites.contains(origin) == expected_changed,
                "website completion classified incorrectly")?;
            if legacy {
                state.table.reloadData();
                controller.reconcile();
            } else {
                refresh_icon_rows(&controller, &changes);
            }
            render_visible();
            let work = native_rows::take_website_work();
            if legacy {
                verify(work.full_reloads > 0 && work.partial_reloads == 0 && !work.binds.is_empty(),
                    "legacy website completion did not reload the AppKit table")?;
            } else if expected_changed {
                verify(work.full_reloads == 0 && work.partial_reloads == 1 && work.requested_rows >= 2
                    && !work.binds.is_empty() && work.images == 1,
                    &format!("changed website completion work was unexpected: {work:?}"))?;
                let model = state.session.borrow();
                verify(work.binds.iter().all(|&row| model.row(row).is_some_and(|entry| {
                    matches!(&entry.icon, presentation::Icon::Website { origin: actual, .. } if actual == origin)
                })), "website refresh rebound an unrelated title")?;
            } else {
                verify(work.full_reloads == 0 && work.partial_reloads == 0 && work.binds.is_empty() && work.images == 0,
                    &format!("unchanged website completion touched AppKit: {work:?}"))?;
            }
            Ok(work)
        };

        render_visible();
        let shared = rows_for(SHARED);
        verify(shared.len() >= 2, "initial website viewport has no repeated origin")?;
        let fallback_before = read(shared[0])?;
        let initial = refresh(SHARED, Some(FIRST), true)?;
        let first = read(shared[0])?;
        verify(!std::ptr::eq(&*fallback_before, &*first), "website update left the fallback in place")?;
        verify(std::ptr::eq(&*first, &*read(shared[1])?) != legacy, "website image reuse differed from the selected comparison")?;
        let unchanged = refresh(SHARED, Some(FIRST), false)?;

        let clip = state.scroll.contentView();
        let before_scroll = clip.bounds().origin.y;
        state.table.scrollRowToVisible(60);
        render_visible();
        let shared = rows_for(SHARED);
        verify(clip.bounds().origin.y > before_scroll && shared.len() >= 2, "website scrolling did not reach another pair of rows")?;
        for &row in &shared {
            verify(std::ptr::eq(&*read(row)?, &*first) != legacy,
                "scrolled repeated origin did not show the expected shared image")?;
        }
        let missing = *rows_for(MISSING).first().ok_or("missing fallback row not visible")?;
        let unrelated = *rows_for(OTHER).first().ok_or("unrelated fallback row not visible")?;
        let old_fallback = read(missing)?;
        let generic_fallback = read(unrelated)?;
        let select = |row: usize| -> Result<String, String> {
            state.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
            state.session.borrow().selected().map(|row| row.id.to_string())
                .ok_or("website selection not applied".into())
        };
        let selection_preserved = |row: usize, id: &str, scroll: f64| {
            state.table.selectedRow() == row as isize
                && state.table.selectedRowIndexes().count() == 1
                && state.session.borrow().selected().is_some_and(|row| row.id == id)
                && clip.bounds().origin.y == scroll
                && !state.panel.isVisible()
        };
        let selected = select(shared[0])?;
        let scroll = clip.bounds().origin.y;
        let replaced = refresh(SHARED, Some(SECOND), true)?;
        verify(selection_preserved(shared[0], &selected, scroll),
            "changed website completion lost the affected selection or scroll position")?;
        let replacement = read(shared[0])?;
        verify(!std::ptr::eq(&*first, &*replacement), "changed PNG kept the old native image")?;
        verify(std::ptr::eq(&*replacement, &*read(shared[1])?) != legacy,
            "changed PNG did not share one image within its origin")?;
        let selected = select(missing)?;
        let scroll = clip.bounds().origin.y;
        let failed = refresh(MISSING, None, false)?;
        let fallback = read(missing)?;
        if !legacy {
            verify(std::ptr::eq(&*fallback, &*old_fallback), "failed website completion rebound its fallback")?;
            verify(std::ptr::eq(&*generic_fallback, &*read(unrelated)?),
                "website refresh rebound the unrelated generic fallback")?;
        }
        verify(selection_preserved(missing, &selected, scroll),
            &format!("website completion changed selection, scroll, or hidden ordering in legacy={legacy} mode"))?;
        if !legacy {
            if let Some(path) = std::env::var_os("RUYCAST_TEST_WEBSITE_ICON_FRAME").map(std::path::PathBuf::from) {
                verify(path.is_absolute(), "website icon frame path must be absolute")?;
                snapshot(&controller, Some(&path))?;
            }
        }
        reports.push(serde_json::json!({"legacy":legacy,"initial":initial,"unchanged":unchanged,
            "changedAfterScroll":replaced,"failedAfterScroll":failed,"selectionPreserved":true,
            "accessibilityPreserved":true,"panelWidth":state.panel.frame().size.width,
            "applicationFallbackPixels":[fallback.size().width,fallback.size().height]}));
    }
    Ok(serde_json::Value::Array(reports))
}
pub fn check(
    output: Option<&std::path::Path>,
    width: f64,
    dark: bool,
) -> Result<serde_json::Value, String> {
    autoreleasepool(|_| {
        let mtm = MainThreadMarker::new().ok_or("AppKit requires main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        #[cfg(feature = "test-tools")]
        crate::native_rows::check_cache(mtm)?;
        #[cfg(feature = "test-tools")]
        let website_icon_work = check_website_refresh(mtm, width, dark)?;
        let controller = Controller::new(mtm, width, dark, Session::new(fixture(500)));
        let _cleanup = Cleanup(&controller);
        let state = controller.ivars();
        state.panel.prepare_resident();
        if state.panel.isVisible() || state.panel.ivars().resident.get() != ResidentWindow::Unordered {
            return Err("resident launcher must leave hidden fixtures unordered".into());
        }
        if state.panel.animationBehavior() != NSWindowAnimationBehavior::None {
            return Err("launcher must opt out of AppKit window animations".into());
        }
        let chrome = state.chrome.as_ref().ok_or("launcher has no chrome")?;
        if state.table.numberOfRows() != 0 || !chrome.empty_text().is_empty() || !chrome.bar.view.isHidden() || state.input.isHidden() {
            return Err(format!(
                "main launcher did not open as an empty search field (rows={}, empty={:?}, bar={:?}, input_hidden={})",
                state.table.numberOfRows(), chrome.empty_text(), chrome.bar_text(), state.input.isHidden()
            ));
        }
        crate::native_edit::check(
            &state.panel,
            &*state.panel.contentView().ok_or("missing native content")?,
            mtm,
        )?;
        // Attach the native field editor to our offscreen, never-shown panel.
        assert!(!state.panel.isVisible());
        if !state
            .panel
            .initialFirstResponder()
            .is_some_and(|responder| std::ptr::eq(&*responder, &*state.input as &NSView))
        {
            return Err("launcher search is not the initial responder".into());
        }
        if !controller.focus_launcher_search(None) {
            return Err("native first responder failed".into());
        }
        // The prepared window hides its content while a view that opens in it
        // already gives a field the keyboard. The field has to keep it.
        let content = state.panel.contentView().ok_or("missing native content")?;
        state.panel.makeFirstResponder(None);
        content.setHidden(true);
        let hidden_focus = state.panel.makeFirstResponder(Some(&state.input)) && state.input.currentEditor().is_some();
        content.setHidden(false);
        if !hidden_focus || state.input.currentEditor().is_none() {
            return Err(format!("a field in the prepared window lost the keyboard (while hidden: {hidden_focus})"));
        }
        state.session.borrow_mut().set_visible(true);
        controller.reconcile();
        let compact_frame=state.panel.frame();
        let compact_input=state.input.frame();
        let (full_width, full_height) = presentation::palette_size(false);
        if compact_frame.size.height>=full_height/2.
            || compact_input.origin.y<0.
            || compact_input.origin.y+compact_input.size.height>compact_frame.size.height
        {
            return Err("empty launcher search bar does not fit its compact panel".into());
        }
        let compact_editor=state.input.currentEditor().ok_or("compact search field lost its editor")?;
        let compact_text=compact_editor.downcast_ref::<NSTextView>().ok_or("unexpected compact field editor")?;
        if compact_text.string().length() != 0 || compact_text.selectedRange().length != 0 {
            return Err("launcher placeholder must not be selectable text".into());
        }
        let compact_field_position=(compact_frame.origin.x+compact_input.origin.x,compact_frame.origin.y+compact_input.origin.y);
        // #1993 (406120c) keeps the launcher's horizontal center while it
        // resizes. Check never runs layout_for_mode, so hidden_launcher_screen
        // stays unset and no screen margin clamps the resize.
        let compact_center=compact_frame.origin.x+compact_frame.size.width/2.;
        if state.panel.firstResponder().as_deref().is_none_or(|r|!std::ptr::eq(r,compact_text as &NSResponder)) {
            return Err("compacting the launcher changed search focus".into());
        }
        if state.input.focusRingType() != NSFocusRingType::None
            || state.input.cell().is_none_or(|cell| cell.focusRingType() != NSFocusRingType::None)
        {
            return Err("launcher search still draws a focus ring".into());
        }
        state.input.setStringValue(ns_string!("alias42"));
        let note = unsafe {
            NSNotification::notificationWithName_object(
                ns_string!("NSControlTextDidChangeNotification"),
                None,
            )
        };
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        let expanded_frame=state.panel.frame();
        if expanded_frame.size.width>full_width
            || expanded_frame.size.height<=compact_frame.size.height
            || expanded_frame.size.height>full_height
        {
            return Err("typing did not expand the launcher within the small-screen bounds".into());
        }
        let expanded_input=state.input.frame();
        if expanded_frame.origin.x+expanded_frame.size.width/2.!=compact_center
            || expanded_input.origin.x!=compact_input.origin.x
            || expanded_frame.origin.y+expanded_input.origin.y!=compact_field_position.1
        {
            return Err("typing moved the search field".into());
        }
        if state.panel.firstResponder().as_deref().is_none_or(|r|!std::ptr::eq(r,compact_text as &NSResponder)) {
            return Err("expanding the launcher changed search focus".into());
        }
        if state.session.borrow().selected().map(|c| c.id) != Some("fixture.42") {
            return Err("native input did not reconcile".into());
        }
        if chrome.bar.view.isHidden() || state.surface.actions_button.isHidden() {
            return Err("typing did not restore launcher actions".into());
        }
        let editor = state.input.currentEditor().ok_or("no field editor")?;
        let text = editor
            .downcast_ref::<NSTextView>()
            .ok_or("unexpected field editor")?;
        if !text.allowsUndo() {
            return Err("search field editor has no Undo support".into());
        }
        unsafe {
            use objc2_foundation::NSRange;
            let marked = ns_string!("に");
            let _: () = msg_send![text, setMarkedText: marked, selectedRange: NSRange::new(1,0), replacementRange: NSRange::new(usize::MAX,0)];
            let has_marked: bool = msg_send![text, hasMarkedText];
            if !has_marked {
                return Err("native IME composition was not established".into());
            }
            let handled: bool = msg_send![&*controller, control: &*state.input, textView: text, doCommandBySelector: sel!(insertNewline:)];
            if handled
                || state.session.borrow().activated_id().is_some()
                || !state.session.borrow().visible()
            {
                return Err("native IME Return incorrectly activated".into());
            }
            let _: () = msg_send![text, unmarkText];
        }
        state.input.setStringValue(ns_string!("alias42"));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        unsafe {
            let _: bool = msg_send![&*controller, control: &*state.input, textView: text, doCommandBySelector: sel!(insertNewline:)];
        }
        if state.session.borrow().activated_id() != Some("fixture.42") {
            return Err("Return did not select exact item".into());
        }
        let search_label = &NSString::from_str(LAUNCHER_PROMPT);
        unsafe {
            let actual: Option<Retained<NSString>> = msg_send![&*state.input, accessibilityLabel];
            if actual.as_deref() != Some(search_label) {
                return Err("search accessibility name mismatch".into());
            }
        }
        // Verify real native rows/scrolling and selection notifications, not
        // just the Rust model. No mouse/global key event or desktop focus.
        state.session.borrow_mut().set_visible(true);
        state.input.setStringValue(ns_string!(""));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        let empty_frame=state.panel.frame();
        if empty_frame.size!=compact_frame.size {
            return Err("clearing the query did not restore the compact search bar".into());
        }
        let empty_input=state.input.frame();
        if empty_frame.origin.x+empty_input.origin.x!=compact_field_position.0
            || empty_frame.origin.y+empty_input.origin.y!=compact_field_position.1
        {
            return Err("clearing the query moved the search field".into());
        }
        if state.table.numberOfRows() != 0
            || !chrome.empty_text().is_empty()
            || state.session.borrow().selection().is_some()
            || !chrome.bar.view.isHidden()
        {
            return Err("clearing search did not restore the empty launcher".into());
        }
        state.input.setStringValue(ns_string!(" "));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        let typed_frame=state.panel.frame();
        if typed_frame.size.width>full_width
            || typed_frame.size.height<=empty_frame.size.height
            || typed_frame.size.height>full_height
        {
            return Err("typing after clearing did not expand the results panel".into());
        }
        let typed_input=state.input.frame();
        if typed_frame.origin.x+typed_frame.size.width/2.!=compact_center
            || typed_input.origin.x!=compact_input.origin.x
            || typed_frame.origin.y+typed_input.origin.y!=compact_field_position.1
        {
            return Err("typing moved the search field instead of extending results below it".into());
        }
        if let Some(path)=std::env::var_os("RUYCAST_NATIVE_EXPANDED_SCREENSHOT") {
            let path=std::path::PathBuf::from(path);
            if !path.is_absolute() {
                return Err("expanded launcher screenshot path must be absolute".into());
            }
            snapshot(&controller,Some(&path))?;
        }
        state.result_panel.layout(&ruycast_native::launcher_layout::parts(592., 252., None, None));
        if state.result_panel.scroll.frame().origin.y+state.result_panel.scroll.frame().size.height>252. {
            return Err("script details do not fit a screen-clamped panel".into());
        }
        controller.layout_launcher();
        if state.table.numberOfRows() != 100 {
            return Err("native result cap mismatch after typing".into());
        }
        for _ in 0..24 {
            unsafe {
                let _: bool = msg_send![&*controller, control: &*state.input, textView: text, doCommandBySelector: sel!(moveDown:)];
            }
        }
        let visible = state.table.rowsInRect(state.table.visibleRect());
        if state.table.selectedRow() != 24
            || visible.location > 24
            || visible.location + visible.length <= 24
        {
            return Err("keyboard selection did not scroll into view".into());
        }
        let clip = state.scroll.contentView();
        let before_scroll = clip.bounds().origin.y;
        state.table.scrollRowToVisible(60);
        let manual_y = clip.bounds().origin.y;
        if manual_y <= before_scroll {
            return Err("manual scroll fixture did not move the viewport".into());
        }
        controller.reconcile();
        if clip.bounds().origin.y != manual_y {
            return Err("refresh moved the manually scrolled launcher viewport".into());
        }
        state.rendered_revision.set(u64::MAX);
        controller.reconcile();
        if clip.bounds().origin.y != manual_y {
            return Err("row reload moved the manually scrolled launcher viewport".into());
        }
        state.session.borrow_mut().move_selection(1);
        state.rendered_revision.set(u64::MAX);
        controller.reconcile();
        let visible = state.table.rowsInRect(state.table.visibleRect());
        if visible.location > 25 || visible.location + visible.length <= 25 {
            return Err("keyboard selection was lost during a row reload".into());
        }
        state
            .table
            .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(42), false);
        if state.session.borrow().selection() != Some(42) {
            return Err("native selection notification did not reach model".into());
        }
        let revision = state.rendered_revision.get();
        state.session.borrow_mut().move_selection(1);
        controller.reconcile();
        if state.rendered_revision.get() != revision {
            return Err("navigation reloaded native rows".into());
        }
        // Exact selected identity survives updates, but a removed selected row
        // does not activate a replacement at the same offset.
        let selected = state
            .session
            .borrow()
            .selected()
            .ok_or("missing selection")?
            .id
            .to_string();
        let mut commands = fixture(500);
        commands.rotate_left(10);
        state
            .session
            .borrow_mut()
            .replace_commands(commands.clone());
        controller.reconcile();
        if state.session.borrow().selected().map(|c| c.id) != Some(selected.as_str()) {
            return Err("native selection identity changed on reload".into());
        }
        commands.retain(|c| c.id != selected);
        state.session.borrow_mut().replace_commands(commands);
        controller.reconcile();
        if state.table.selectedRow() != -1 || state.session.borrow().selected().is_some() {
            return Err("removed native selection was substituted".into());
        }
        state.session.borrow_mut().key("insertNewline:", false);
        if state.session.borrow().activated_id().is_some() {
            return Err("removed native selection activated".into());
        }
        state
            .input
            .setStringValue(ns_string!("no matching command Ω"));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        if state.table.numberOfRows() != 0
            || chrome.empty_text().is_empty()
            || !chrome.bar.primary.isHidden()
        {
            return Err("native empty state has stale results/action".into());
        }
        state
            .session
            .borrow_mut()
            .replace_commands(vec![fixture(43).remove(42)]);
        state.input.setStringValue(ns_string!("alias42"));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        if state.table.numberOfRows() != 1 {
            return Err("mouse fixture must contain one native row".into());
        }
        state.session.borrow_mut().set_visible(true);
        let click = |point: NSPoint| -> Result<(), String> {
            let event=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                NSEventType::LeftMouseDown,state.table.convertPoint_toView(point,None),NSEventModifierFlags::empty(),0.,state.panel.windowNumber(),None,1,1,1.).ok_or("local mouse event allocation failed")?;
            unsafe {
                let _: () = msg_send![&*state.table,mouseDown:&*event];
            }
            Ok(())
        };
        click(NSPoint::new(10., 420.))?;
        if state.session.borrow().activated_id().is_some() || !state.session.borrow().visible() {
            return Err("empty-space click activated selected command".into());
        }
        click(NSPoint::new(10., 15.))?;
        if state.session.borrow().activated_id() != Some("fixture.42") {
            return Err("local mouse click did not activate exact selected row".into());
        }
        if state
            .panel
            .firstResponder()
            .as_deref()
            .is_none_or(|r| !std::ptr::eq(r, &**text as &NSResponder))
        {
            return Err("row click stole text editor focus".into());
        }
        // Return to the empty launcher for the native preview screenshot.
        state.session.borrow_mut().set_visible(true);
        state.session.borrow_mut().replace_commands(fixture(500));
        state.input.setStringValue(ns_string!(""));
        unsafe {
            let _: () = msg_send![&*controller, controlTextDidChange: &*note];
        }
        state.session.borrow_mut().move_selection(24);
        controller.reconcile();
        if state.scroll.hasVerticalScroller() {
            return Err("the launcher list shows a scrollbar".into());
        }
        let screenshot_frame=state.panel.frame();
        if screenshot_frame.size!=compact_frame.size {
            return Err("compact launcher screenshot has the wrong frame".into());
        }
        snapshot(&controller, output)?;
        let screen_text = screen_text(&controller);
        if state.failed.get() {
            return Err("native callback failed".into());
        }
        // Separate fault owner: exercise recovery without making the normal
        // controller's partially changed state usable after a panic.
        let failed = Controller::new(mtm, width, dark, Session::new(fixture(500)));
        let _failed_cleanup = Cleanup(&failed);
        let caught = failed.guard_callback(|| panic!("isolated callback failure fixture"));
        if caught.is_some() || !failed.ivars().failed.get() {
            return Err("callback panic not recorded".into());
        }
        let mut ran_again = false;
        failed.guard_callback(|| {
            ran_again = true;
        });
        if ran_again {
            return Err("failed callback owner was reused".into());
        }
        let report =
            serde_json::json!({"ok":true,"rustNativeAppKit":true,"nativeTextDelegate":true,
            "returnIntent":"fixture.42","externalExecution":false,"windowShown":false,"nativeIMEGuard":true,
            "width":width,"dark":dark,"searchAccessibilityLabel":"Search apps, tabs or commands…",
            "nativeMouseIntentAndEmptyClick":true,"nativeEditingAndUndoRedo":true,"nativeScrollableRows":true,"nativeSelectionNotifications":true,"reloadKeepsIdentity":true,"emptyActionHidden":true,
            "callbackFailureQuarantined":true,"cleanupOnEveryReturn":true,
            "screenText":screen_text,
            "scope":"isolated first native slice; complete product parity not implemented"});
        #[cfg(feature = "test-tools")]
        let report = {
            let mut report = report;
            report["websiteIconWork"] = website_icon_work;
            report
        };
        Ok(report)
    })
}
pub fn check_profile(
    paths: ruycast_native::profile::ProfilePaths,
    output: &std::path::Path,
    width: f64,
    dark: bool,
    query: &str,
) -> Result<serde_json::Value, String> {
    // Secure instance ownership before configuration initialization, exactly as
    // the headless owner does. A running profile is never borrowed by a probe.
    let (tx, _rx) = std::sync::mpsc::sync_channel(32);
    let _lease =
        ruycast_native::control::ControlServer::start(&paths.root, tx, Default::default())?;
    let host = ruycast_native::state::HostState::open(paths)?;
    let commands = host.configuration.current().commands.len();
    autoreleasepool(|_| {
        let mtm = MainThreadMarker::new().ok_or("AppKit requires main thread")?;
        NSApplication::sharedApplication(mtm)
            .setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        #[cfg(feature = "test-tools")]
        crate::native_rows::check_cache(mtm)?;
        let controller = Controller::new(mtm, width, dark, host.session);
        let _cleanup = Cleanup(&controller);
        let state = controller.ivars();
        state.input.setStringValue(&NSString::from_str(query));
        state.session.borrow_mut().set_query(query);
        controller.reconcile();
        snapshot(&controller, Some(output))?;
        if state.failed.get() || state.panel.isVisible() {
            return Err("profile native probe failed".into());
        }
        let session = state.session.borrow();
        Ok(
            serde_json::json!({"ok":true,"productionReady":false,"windowShown":false,"externalExecution":false,
            "configuredCommands":commands,"nativeRows":state.table.numberOfRows(),"selectedId":session.selected().map(|c|c.id),
            "screenText":screen_text(&controller),"accessibilityText":accessibility_text(&controller),
            "width":width,"dark":dark,"scope":"configured Rust launcher list; production actions/runtime remain incomplete"}),
        )
    })
}
pub(super) fn snapshot(controller: &Controller, output: Option<&std::path::Path>) -> Result<(), String> {
    match output {
        Some(path) => snapshot_view(&*controller.ivars().panel.contentView().ok_or("missing content")?, path),
        None => Ok(()),
    }
}
pub(super) fn snapshot_view(view: &NSView, path: &std::path::Path) -> Result<(), String> {
    view.layoutSubtreeIfNeeded();
    let bitmap = view
        .bitmapImageRepForCachingDisplayInRect(view.bounds())
        .ok_or("render allocation failed")?;
    view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &bitmap);
    let data = unsafe {
        bitmap.representationUsingType_properties(
            NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    }
    .ok_or("PNG encode failed")?;
    std::fs::write(path, unsafe { data.as_bytes_unchecked() }).map_err(|e| e.to_string())
}
pub(super) fn screen_text(controller: &Controller) -> Vec<String> {
    let state = controller.ivars();
    if state.settings.visible(){let mut text=state.toolbar.as_ref().map(|t|t.text()).unwrap_or_default();text.extend(state.settings.text_values());return text;}
    if !state.clipboard_preferences.root.isHidden(){let mut text=state.toolbar.as_ref().map(|t|t.text()).unwrap_or_default();text.extend(state.clipboard_preferences.text());return text;}
    if state.session.borrow().clipboard().is_some(){let model=state.session.borrow();let mut text=state.clipboard_panel.text();text.extend((0..model.row_count()).filter_map(|i|model.row(i).map(|r|r.title.to_owned())));text.push(state.input.accessibilityLabel().map(|s|s.to_string()).unwrap_or_default());if let Some(chrome)=&state.chrome{text.push(chrome.back.title().to_string());text.extend(chrome.empty_text());text.extend(chrome.bar_text());}
        if !state.notice.isHidden(){text.push(state.notice.stringValue().to_string());}return text;}
    if !state.dashboard.scroll.isHidden() {let mut text=state.toolbar.as_ref().map(|t|t.text()).unwrap_or_default();text.extend(state.dashboard.text_values());return text;}
    if !state.surface.form.isHidden() {
        let mut text = state.toolbar.as_ref().map(|t| t.text()).unwrap_or_default();
        text.extend([
            state.surface.heading.stringValue().to_string(),
            state.surface.field_label.stringValue().to_string(),
        ]);
        text.extend(state.surface.note_text());
        if !state.surface.command.scroll.isHidden() {
            text.extend(state.surface.command.screen_text());
        }
        text.extend(state.surface.template.visible_text());
        if !state.surface.alias.isHidden() {
            text.push(state.surface.alias.stringValue().to_string());
        }
        if !state.surface.record.isHidden() && state.surface.command.scroll.isHidden() {
            text.push(state.surface.record.title().to_string());
        }
        text.push(state.surface.cancel.title().to_string());
        for button in [&state.surface.bar.offer, &state.surface.save] {
            if !button.isHidden() {
                text.push(button.title().to_string());
            }
        }
        if !state.notice.isHidden() {
            text.push(state.notice.stringValue().to_string());
        }
        return text;
    }
    let mut screen_text = state.toolbar.as_ref().map(|t| t.text()).unwrap_or_default();
    if let Some(chrome) = state.chrome.as_ref().filter(|chrome| !chrome.back.isHidden()) {
        screen_text.extend(["Back".into(), chrome.back.title().to_string()]);
    }
    if state.toolbar.is_some() {
        screen_text.extend(
            state
                .table
                .tableColumns()
                .iter()
                .map(|column| column.title().to_string()),
        );
    }
    if state.surface.inline_visible.get() {
        if !state.surface.alias.isHidden() && {
            let r = objc2_foundation::NSIntersectionRect(
                state.surface.alias.visibleRect(),
                state.surface.alias.bounds(),
            );
            r.size.width > 0. && r.size.height > 0.
        } {
            screen_text.push(state.surface.alias.stringValue().to_string());
        }
        if !state.surface.record.isHidden() && {
            let r = objc2_foundation::NSIntersectionRect(
                state.surface.record.visibleRect(),
                state.surface.record.bounds(),
            );
            r.size.width > 0. && r.size.height > 0.
        } {
            screen_text.push(state.surface.record.title().to_string());
        }
    }
    screen_text.extend([
        if state.input.isHidden() {
            String::new()
        } else {
            state.input.stringValue().to_string()
        },
        if state.heading.isHidden() { String::new() } else { state.heading.stringValue().to_string() },
    ]);
    screen_text.extend(state.surface.arguments.text());
    let shown = state.table.rowsInRect(state.table.visibleRect());
    for row in
        shown.location..(shown.location + shown.length).min(state.table.numberOfRows() as usize)
    {
        for column in 0..state.table.numberOfColumns() {
            if let Some(view) =
                state
                    .table
                    .viewAtColumn_row_makeIfNecessary(column, row as isize, true)
            {
                if view.isHidden() {
                    continue;
                }
                if let Some(button) = view.downcast_ref::<NSButton>() {
                    let title = button.title().to_string();
                    if !title.is_empty() {
                        screen_text.push(title);
                    }
                }
                if view.downcast_ref::<NSTextField>().is_none() && view.downcast_ref::<NSButton>().is_none() {
                    for child in view.subviews().iter(){if !child.isHidden(){if let Some(field)=child.downcast_ref::<NSTextField>(){let value=field.stringValue().to_string();if !value.is_empty(){screen_text.push(value);}}}}
                }
                if let Some(field) = view.downcast_ref::<NSTextField>() {
                    let value = field.stringValue().to_string();
                    if !value.is_empty() {
                        screen_text.push(value);
                    }
                } else if view.downcast_ref::<NSButton>().is_none() {
                    screen_text.extend(crate::native_rows::texts(&view));
                }
            }
        }
    }
    if !state.notice.isHidden() {
        screen_text.push(state.notice.stringValue().to_string());
    }
    if !state.empty.isHidden() {
        screen_text.push(state.empty.stringValue().to_string());
    }
    screen_text.extend(state.surface.template.visible_text());
    screen_text.extend(state.result_panel.screen_text());
    if !state.footer.isHidden() && !state.footer.stringValue().is_empty() {
        screen_text.push(state.footer.stringValue().to_string());
    }
    if let Some(chrome) = &state.chrome {
        screen_text.extend(chrome.empty_text());
        screen_text.extend(chrome.bar_text());
    } else if !state.surface.actions_button.isHidden() {
        screen_text.push(state.surface.actions_button.title().to_string());
    }
    if !state.surface.actions.view.isHidden() {
        screen_text.extend(state.surface.actions.labels());
        for button in state.surface.actions.buttons() {
            if !button.isHidden() {
                screen_text.push(button.title().to_string());
            }
        }
    }
    screen_text
}
pub(super) fn accessibility_text(controller: &Controller) -> Vec<String> {
    let state = controller.ivars();
    if state.settings.visible(){let mut text=state.toolbar.as_ref().map(|t|t.accessibility_text()).unwrap_or_default();text.extend(state.settings.text_values());return text;}
    if !state.clipboard_preferences.root.isHidden(){let mut text=state.toolbar.as_ref().map(|t|t.accessibility_text()).unwrap_or_default();text.extend(state.clipboard_preferences.accessibility());return text;}
    if state.session.borrow().clipboard().is_some(){let mut text=state.clipboard_panel.accessibility();if let Some(label)=state.input.accessibilityLabel(){text.push(label.to_string());}
        if let Some(chrome)=&state.chrome{text.push(chrome.back.title().to_string());text.extend(chrome.empty_text());text.extend(chrome.bar_text());}return text;}
    if !state.dashboard.scroll.isHidden() {let mut text=state.toolbar.as_ref().map(|t|t.accessibility_text()).unwrap_or_default();text.extend(state.dashboard.accessibility_values());return text;}
    if !state.surface.form.isHidden() {
        let mut result = state
            .toolbar
            .as_ref()
            .map(|t| t.accessibility_text())
            .unwrap_or_default();
        result.extend([
            state.surface.heading.stringValue().to_string(),
            state.surface.field_label.stringValue().to_string(),
        ]);
        result.extend(state.surface.note_text());
        if !state.surface.command.scroll.isHidden() {
            result.extend(state.surface.command.accessibility_text());
        }
        result.extend(state.surface.template.accessibility_text());
        for view in [
            &*state.surface.alias as &NSView,
            &*state.surface.record as &NSView,
            &**state.surface.save as &NSView,
            &**state.surface.bar.offer as &NSView,
            &**state.surface.cancel as &NSView,
            &*state.surface.back as &NSView,
        ] {
            let hidden_by_picker = state.surface.command.app_list.is_open()
                && std::ptr::eq(view, &*state.surface.record as &NSView);
            if !view.isHidden() && !hidden_by_picker {
                if let Some(label) = view.accessibilityLabel() {
                    result.push(label.to_string());
                }
            }
        }
        if !state.notice.isHidden() {
            result.push(state.notice.stringValue().to_string());
        }
        return result;
    }
    let mut result = state
        .toolbar
        .as_ref()
        .map(|t| t.accessibility_text())
        .unwrap_or_default();
    if state.toolbar.is_some() {
        result.extend(
            state
                .table
                .tableColumns()
                .iter()
                .map(|column| column.title().to_string()),
        );
    }
    if state.surface.inline_visible.get() {
        for view in [
            &*state.surface.alias as &NSView,
            &*state.surface.record as &NSView,
        ] {
            if !view.isHidden() {
                if let Some(label) = view.accessibilityLabel() {
                    result.push(label.to_string());
                }
            }
        }
    }
    result.extend(state.surface.arguments.text());
    for view in [&*state.input as &NSView, &*state.table as &NSView] {
        if view.isHidden() {
            continue;
        }
        if let Some(label) = view.accessibilityLabel() {
            result.push(label.to_string());
        }
    }
    for view in [
        &*state.heading as &NSView,
        &*state.footer as &NSView,
        &*state.surface.actions_button as &NSView,
    ].into_iter().chain(state.chrome.as_ref().map(|chrome| &*chrome.back as &NSView)) {
        if !view.isHidden() {
            if let Some(label) = view.accessibilityLabel() {
                if !label.is_empty() {
                    result.push(label.to_string());
                }
            }
        }
    }
    if !state.surface.actions.view.isHidden() {
        for button in state.surface.actions.buttons() {
            if !button.isHidden() {
                if let Some(label) = (&*button as &NSView).accessibilityLabel() {
                    result.push(label.to_string());
                }
            }
        }
    }
    let rows = state.table.rowsInRect(state.table.visibleRect());
    for row in rows.location..(rows.location + rows.length).min(state.table.numberOfRows() as usize)
    {
        for column in 0..state.table.numberOfColumns() {
            if let Some(view) =
                state
                    .table
                    .viewAtColumn_row_makeIfNecessary(column, row as isize, true)
            {
                if view.isHidden() {
                    continue;
                }
                if let Some(label) = view.accessibilityLabel() {
                    if !label.is_empty() {
                        result.push(label.to_string());
                    }
                }
            }
        }
    }
    result.extend(state.surface.template.visible_text());
    result.extend(state.result_panel.accessibility_text());
    if let Some(chrome) = &state.chrome {
        result.extend(chrome.empty_text());
        result.extend(chrome.bar_text());
    }
    result
}
