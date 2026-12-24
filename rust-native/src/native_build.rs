//! Makes a window with everything in it.
use super::*;

impl Controller {
    pub(super) fn new(
        mtm: MainThreadMarker,
        width: f64,
        dark: bool,
        session: impl Into<Model>,
    ) -> Retained<Self> {
        let session: Model = session.into();
        let management = session.management();
        let height = if management { 650. } else { ruycast_native::theme::size::LAUNCHER_HEIGHT };
        let style = if management {
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
        } else {
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel
        };
        let panel = unsafe {
            let panel = PalettePanel::alloc(mtm).set_ivars(PanelState {
                failed: Cell::new(false),
                owner: RefCell::new(None),
                management,
                ordering_allowed: matches!(&session,Model::Live{connection,..} if !connection.hidden_tests),
                resident: Cell::new(ResidentWindow::Unordered),
                blocked_orders: Cell::new(0),
                #[cfg(feature = "test-tools")]
                hidden_repairs: Cell::new(0),
                #[cfg(feature = "test-tools")]
                last_hidden_repair: RefCell::new(None),
            });
            let panel: Retained<PalettePanel> = msg_send![super(panel),
                initWithContentRect: NSRect::new(NSPoint::new(-20000., -20000.), NSSize::new(width, height)),
                styleMask: style,
                backing: NSBackingStoreType::Buffered, defer: false];
            panel.setReleasedWhenClosed(false);
            panel
        };
        panel.setTitle(if management {
            ns_string!("Ruycast Settings")
        } else {
            ns_string!("Ruycast")
        });
        panel.setHidesOnDeactivate(false);
        if !management {
            panel.setLevel(NSFloatingWindowLevel);
            panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
            panel.setMovableByWindowBackground(true);
            panel.setOpaque(false);
            panel.setHasShadow(true);
            panel.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary);
        }
        if management { panel.setContentMinSize(NSSize::new(680.,480.)); }
        let background = if management {
            NSColor::windowBackgroundColor()
        } else { NSColor::clearColor() };
        panel.setBackgroundColor(Some(&background));
        panel.setAppearance(
            NSAppearance::appearanceNamed(if dark {
                ns_string!("NSAppearanceNameDarkAqua")
            } else {
                ns_string!("NSAppearanceNameAqua")
            })
            .as_deref(),
        );
        let view: Retained<PaletteContent> = unsafe {
            let view = PaletteContent::alloc(mtm).set_ivars(PaletteStyle {
                graphite: Cell::new(false),
                launcher: !management,
            });
            msg_send![super(view), initWithFrame: rect(0., 0., width, height)]
        };
        panel.setContentView(Some(&view));
        let chrome = (!management).then(|| crate::native_results::Chrome::new(mtm, &view, width));
        let input = NSTextField::textFieldWithString(ns_string!(""), mtm);
        input.setFrame(if management {
            crate::native_library::search_frame(NSSize::new(width, height), true)
        } else {
            rect(0., 0., width, 26.)
        });
        if management {
            ui::dress_field(mtm, &input);
            ui::set_hint(&input, COMMANDS_SEARCH_PROMPT);
        } else {
            crate::native_results::dress_search(&input, LAUNCHER_PROMPT);
        }
        view.addSubview(&input);
        let heading = label(
            mtm,
            "Results",
            rect(24., height - 180., width - 48., 20.),
            11.,
        );
        heading.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&heading);
        let scroll = NSScrollView::new(mtm);
        scroll.setFrame(rect(16., 50., width - 32., 430.));
        scroll.setHasVerticalScroller(management);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        let table: Retained<ResultTable> = unsafe {
            let table = ResultTable::alloc(mtm).set_ivars(Cell::new(false));
            msg_send![super(table), initWithFrame: rect(0.,0.,width-32.,430.)]
        };
        table.setFrame(rect(0., 0., width - 32., 430.));
        table.setHeaderView(None);
        table.setRowHeight(ruycast_native::theme::size::ROW);
        table.setIntercellSpacing(NSSize::new(0., 0.));
        if !management {
            table.setStyle(NSTableViewStyle::Plain);
        }
        table.setAllowsMultipleSelection(false);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setAllowsEmptySelection(true);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle,
        );
        let columns = if management {
            vec![
                ("title", crate::native_library::list_frame(NSSize::new(width, height), "").size.width - 5. * ui::TABLE_GAP - 366.),
                ("aliases", 112.),
                ("shortcut", 112.),
                ("kind", 86.),
                ("enabled", 56.),
            ]
        } else {
            vec![("title", width - 16.)]
        };
        for (name, column_width) in columns {
            let column = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(mtm),
                &NSString::from_str(name),
            );
            if management {
                column.setTitle(&NSString::from_str(match name {
                    "title" => "Name",
                    "aliases" => "Aliases",
                    "shortcut" => "Hotkey",
                    "kind" => "Type",
                    _ => "Enabled",
                }));
            }
            column.setWidth(column_width);
            column.setMinWidth(if name == "title" { 120. } else { column_width });
            table.addTableColumn(&column);
        }
        if management { ui::dress_table(&table); }
        unsafe {
            let _: () = msg_send![&*table, setAccessibilityLabel: ns_string!("Results")];
        }
        scroll.setDocumentView(Some(&table));
        view.addSubview(&scroll);
        let empty = label(
            mtm,
            "No commands found",
            rect(24., 330., width - 48., 24.),
            13.,
        );
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&empty);
        let footer = label(mtm, "", rect(24., 14., width - 48., 22.), 11.);
        footer.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&footer);
        let notice = label(mtm, "", rect(24., 42., width - 48., 24.), 11.);
        notice.setTextColor(Some(&NSColor::systemRedColor()));
        view.addSubview(&notice);
        let bar_button = chrome.as_ref().map(|chrome| chrome.bar.actions.clone().into_super().into_super());
        let surface = crate::native_surface::Surface::new(mtm, &view, width, height - 490., bar_button);
        let result_panel = crate::native_result::ResultPanel::new(mtm, &view, width, height);
        let toolbar =
            management.then(|| crate::native_library::Toolbar::new(mtm, &view, width, height));
        let this = Self::alloc(mtm).set_ivars(State {
            outside: RefCell::new(None),
            outside_generation: Cell::new(0),
            outside_stopped: Cell::new(false),
            monitor:RefCell::new(None),
            process_controls:crate::native_os_controls::Controls::new(mtm,&view),
            failed: Cell::new(false),
            peer: RefCell::new(None),
            toolbar,
            clipboard_preferences:crate::native_clipboard_preferences::Preferences::new(mtm,&view,width,height),
            clipboard_panel: crate::native_clipboard::Panel::new(mtm,&view,width,height),
            dashboard: crate::native_dashboard::Dashboard::new(mtm,&view,width,height),
            settings:crate::native_settings::Settings::new(mtm,&view,width,height),
            menu_bar:Default::default(),
            handled_dashboard_request:Cell::new(0),
            undo_seen: Cell::new(None),
            surface,
            result_panel,
            session: RefCell::new(session),
            panel,
            launcher_height: Cell::new(height),
            placed: Cell::new(None),
            chrome,
            source_callback_started: Cell::new(None),
            #[cfg(feature = "test-tools")]
            typing_layout_time: Cell::new(std::time::Duration::ZERO),
            #[cfg(feature = "test-tools")]
            typing_rows_time: Cell::new(std::time::Duration::ZERO),
            #[cfg(feature = "test-tools")]
            typing_full_reloads: Cell::new(0),
            #[cfg(feature = "test-tools")]
            last_opening_geometry: Cell::new(None),
            hidden_launcher_screen: Cell::new(None),
            input,
            table,
            heading,
            empty,
            footer,
            #[cfg(feature = "test-tools")]
            held_record_menu: RefCell::new(None),
            notice,
            #[cfg(feature = "test-tools")]
            stale_text: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            stale_enabled: RefCell::new(None),
            #[cfg(feature = "test-tools")]
            stale_input_menu: RefCell::new(None),
            toast: RefCell::new(Some(crate::native_notice::Service::new(mtm))),
            timers: RefCell::new(vec![]),
            #[cfg(feature = "test-tools")]
            clipboard_fixture:RefCell::new(None),
            #[cfg(feature = "test-tools")]
            source_failure: Cell::new(false),
            #[cfg(feature = "test-tools")]
            stop_before_keyboard_pump: Cell::new(false),
            #[cfg(feature = "test-tools")]
            shutdown_witness: RefCell::new(None),
            probe_output: RefCell::new(None),
            scroll,
            reconciling: Cell::new(false),
            restore_result_focus: Cell::new(false),
            resident_timer: RefCell::new(None),
            held: RefCell::new(None),
            held_timer: RefCell::new(None),
            spoken: RefCell::new(Default::default()),
            argument_hint: RefCell::new(String::new()),
            #[cfg(feature = "test-tools")]
            announced: RefCell::new(vec![]),
            resident_due: Cell::new(None),
            keyboard: RefCell::new(None),
            run_inline_token: Cell::new(0),
            #[cfg(feature = "test-tools")]
            defer_input_child: Cell::new(false),
            #[cfg(feature = "test-tools")]
            recorder_acquire_starts: Cell::new(0),
            #[cfg(feature = "test-tools")]
            key_event_handled: Cell::new(None),
            #[cfg(feature = "test-tools")]
            key_event_repeats: Cell::new(false),
            run_inline_disabled: Cell::new(false),
            run_inline_selection: Cell::new(None),
            pending_input_menu: Cell::new(None),
            inline_autosave_allowed: Cell::new(true),
            inline_autosave: RefCell::new(None),
            graphite: Cell::new(false),
            shown_tab: RefCell::default(),
            rendered_revision: Cell::new(u64::MAX),
            rendered_navigation: RefCell::new(None),
            rendered_bindings: Cell::new(None),
            rendered_title_width: Cell::new(None),
            search_layout: Cell::new(None),
            opening_for_input: Cell::new(None),
        });
        let controller: Retained<Self> = unsafe { msg_send![super(this), init] };
        unsafe {
            controller
                .ivars()
                .input
                .setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        }
        unsafe {
            controller
                .ivars()
                .table
                .setDataSource(Some(ProtocolObject::from_ref(&*controller)));
            controller
                .ivars()
                .table
                .setDelegate(Some(ProtocolObject::from_ref(&*controller)));
            controller.ivars().table.setTarget(Some(&controller));
            controller.ivars().table.setAction(Some(sel!(activateRow:)));
            if let Some(chrome) = &controller.ivars().chrome {
                chrome.back.setTarget(Some(&controller));
                chrome.back.setAction(Some(sel!(launcherBack:)));
                chrome.bar.primary.setTarget(Some(&controller));
                chrome.bar.primary.setAction(Some(sel!(runPrimary:)));
            }
        }
        if let Some(toolbar) = &controller.ivars().toolbar {
            toolbar.bind(&controller);
        }
        *controller.ivars().panel.ivars().owner.borrow_mut() = Some(Weak::new(&*controller));
        controller.ivars().surface.bind(&controller);
        if !management {
            // Allocate the standard field editor and its input context while
            // the panel is still hidden. AppKit activates it on real focus.
            let state = controller.ivars();
            state.panel.setInitialFirstResponder(Some(&state.input));
            let editor = unsafe { state.panel.fieldEditor_forObject(true, Some(&state.input)) };
            if let Some(editor) = editor {
                let _ = editor.inputContext();
                if let Some(text) = editor.downcast_ref::<NSTextView>() {
                    text.setInsertionPointColor(Some(&ruycast_native::components::color(ruycast_native::components::Role::Accent)));
                }
            }
        }
        if management {
            unsafe { NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&controller,sel!(managementResized:),Some(ns_string!("NSWindowDidResizeNotification")),Some(&*controller.ivars().panel)); }
            unsafe { NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&controller,sel!(guideUncovered:),Some(ns_string!("NSWindowDidChangeOcclusionStateNotification")),Some(&*controller.ivars().panel)); }
        }

        controller
            .ivars()
            .scroll
            .contentView()
            .setPostsBoundsChangedNotifications(true);
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &controller,
                sel!(inlineScrolled:),
                Some(ns_string!("NSViewBoundsDidChangeNotification")),
                Some(&controller.ivars().scroll.contentView()),
            );
        }

        unsafe {
            controller
                .ivars()
                .surface
                .alias
                .setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        }
        controller.reconcile();
        controller
    }
}
