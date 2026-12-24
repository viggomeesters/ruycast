//! Independent native Monitor window. AppKit objects remain on the main thread.
use crate::native::Controller;
use objc2::rc::{Retained, Weak};
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{
    NSDateFormatter, NSDateFormatterStyle, NSISO8601DateFormatter, NSNotification, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use ruycast_native::components::{self as ui, rect};
use ruycast_native::form_rules::INK;
use ruycast_native::theme::{size, space, Type};
use ruycast_native::monitor::{Operation, Surface, Tab};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};
/// The bars above and below the page, and where it starts beside its list.
const TOP: f64 = size::SEARCH_BAR + space::M;
const BOTTOM: f64 = size::CONTROL + 2. * space::L;
const LIST_X: f64 = space::GUTTER - space::S;
const PAGE_X: f64 = LIST_X + size::SIDE_LIST + space::L;
/// The names in a page share this width, so the values line up.
const NAMES: f64 = 150.;
struct GraphData {
    points: Vec<(f64, f64)>,
    disk: Option<f64>,
    /// The top of the graph, when the whole is known.
    whole: Option<f64>,
}
define_class!(#[unsafe(super=NSView)]#[thread_kind=MainThreadOnly]#[ivars=RefCell<GraphData>]struct Graph;
    impl Graph{#[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){let data=self.ivars().borrow();let bounds=self.bounds();let path=NSBezierPath::bezierPath();ui::color(ui::Role::Ink).setStroke();path.setLineWidth(size::FOCUS);
        if let Some(value)=data.disk{let y=(bounds.size.height-size::METER)/2.;let bar=|width:f64,role|ui::paint(rect(0.,y,width,size::METER),ui::Paint{fill:Some(role),line:None,radius:size::METER/2.});bar(bounds.size.width,ui::Role::Fill);bar(bounds.size.width*value.clamp(0.,1.),ui::Role::Ink);return;}
        let Some(first)=data.points.first()else{return;};let min_x=first.0;let max_x=data.points.last().map(|p|p.0).unwrap_or(min_x);let max_y=data.points.iter().map(|p|p.1).fold(data.whole.unwrap_or(1.),f64::max);
        for (index,(time,value)) in data.points.iter().enumerate(){let x=if max_x>min_x{(time-min_x)/(max_x-min_x)*(bounds.size.width-4.)+2.}else{2.};let y=2.+value.max(0.)/max_y*(bounds.size.height-4.);if index==0{path.moveToPoint(NSPoint::new(x,y));}else{path.lineToPoint(NSPoint::new(x,y));}}path.stroke();}}
);
struct WindowState {
    allowed: bool,
    blocked: Cell<u64>,
}
define_class!(#[unsafe(super=NSWindow)]#[thread_kind=MainThreadOnly]#[ivars=WindowState]struct Window;
    impl Window{
        #[unsafe(method(makeKeyAndOrderFront:))]fn key_front(&self,sender:Option<&NSObject>){if !self.ivars().allowed{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),makeKeyAndOrderFront:sender];}}
        #[unsafe(method(orderFront:))]fn front(&self,sender:Option<&NSObject>){if !self.ivars().allowed{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderFront:sender];}}
        #[unsafe(method(orderBack:))]fn back(&self,sender:Option<&NSObject>){if !self.ivars().allowed{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderBack:sender];}}
        #[unsafe(method(orderWindow:relativeTo:))]fn order(&self,place:NSWindowOrderingMode,relative:isize){if !self.ivars().allowed&&place!=NSWindowOrderingMode::Out{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderWindow:place,relativeTo:relative];}}
        #[unsafe(method(orderFrontRegardless))]fn regardless(&self){if !self.ivars().allowed{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderFrontRegardless];}}
        #[unsafe(method(makeKeyWindow))]fn key(&self){if !self.ivars().allowed{self.ivars().blocked.set(self.ivars().blocked.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),makeKeyWindow];}}
    }
);
struct Binding {
    owner: Weak<Controller>,
    token: u64,
    operation: Operation,
    selected: bool,
    value: String,
}
define_class!(#[unsafe(super=ui::FocusButton)]#[thread_kind=MainThreadOnly]#[ivars=RefCell<Option<Binding>>]struct Button;
    impl Button{#[unsafe(method(invoke:))]fn invoke(&self,_:Option<&NSObject>){let binding=self.ivars().borrow().as_ref().map(|b|(b.owner.clone(),b.token,b.operation));if let Some((owner,token,operation))=binding{if let Some(owner)=owner.load(){owner.monitor_control(token,operation);}}}
        #[unsafe(method(drawRect:))]fn draw(&self,_:NSRect){
            match self.ivars().borrow().as_ref() {
                Some(Binding{operation:Operation::Tab(tab),selected,value,..})=>ui::draw_side_button(self,icon(*tab),value,*selected),
                _=>ui::draw_button(self,ui::Emphasis::Normal,""),
            }}
    }
);
struct DelegateState {
    owner: Weak<Controller>,
    token: Cell<u64>,
}
define_class!(
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=DelegateState]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn closing(&self, _: &NSNotification) {
            if let Some(owner) = self.ivars().owner.load() {
                owner.monitor_control(self.ivars().token.get(), Operation::Close);
            }
        }
        #[unsafe(method(windowDidMiniaturize:))]
        fn minimized(&self, _: &NSNotification) {
            if let Some(owner) = self.ivars().owner.load() {
                owner.monitor_control(self.ivars().token.get(), Operation::Pause);
            }
        }
        #[unsafe(method(windowDidDeminiaturize:))]
        fn restored(&self, _: &NSNotification) {
            if let Some(owner) = self.ivars().owner.load() {
                owner.monitor_control(self.ivars().token.get(), Operation::Resume);
            }
        }
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &NSNotification) {
            if let Some(owner) = self.ivars().owner.load() {
                owner.monitor_layout();
            }
        }
    }
);
pub struct Monitor {
    main: MainThreadMarker,
    window: Retained<Window>,
    root: Retained<ui::Shape>,
    document: Retained<ui::Shape>,
    scroll: Retained<NSScrollView>,
    delegate: Retained<Delegate>,
    heading: Retained<NSTextField>,
    time: Retained<NSTextField>,
    footer: Retained<NSTextField>,
    buttons: Vec<Retained<Button>>,
    labels: RefCell<Vec<Retained<NSTextField>>>,
    graph: Retained<Graph>,
    surface: RefCell<Option<Arc<Surface>>>,
    serial: Cell<u64>,
    tab: Cell<Tab>,
    hidden: bool,
}
fn background(main: MainThreadMarker, frame: NSRect) -> Retained<ui::Shape> {
    ui::Shape::new(main, frame, ui::Paint { fill: Some(ui::Role::Window), line: None, radius: 0. })
}
fn icon(tab: Tab) -> &'static str {
    match tab {
        Tab::System => "info.circle",
        Tab::Cpu => "cpu",
        Tab::Memory => "memorychip",
        Tab::Disk => "internaldrive",
        Tab::Power => "battery.100",
        Tab::Network => "network",
    }
}
fn tone(muted: bool) -> Retained<NSColor> {
    ui::color(if muted { ui::Role::Muted } else { ui::Role::Ink })
}
impl Monitor {
    pub fn new(owner: &Controller, main: MainThreadMarker, hidden: bool) -> Self {
        let window = Window::alloc(main).set_ivars(WindowState {
            allowed: !hidden,
            blocked: Cell::new(0),
        });
        let frame = rect(0., 0., 900., 640.);
        let window: Retained<Window> = unsafe {
            msg_send![super(window),initWithContentRect:frame,styleMask:NSWindowStyleMask::Titled|NSWindowStyleMask::Closable|NSWindowStyleMask::Miniaturizable|NSWindowStyleMask::Resizable,backing:NSBackingStoreType::Buffered,defer:false]
        };
        window.setTitle(&NSString::from_str("System Monitor"));
        window.setMinSize(NSSize::new(740., 500.));
        unsafe {
            window.setReleasedWhenClosed(false);
        }
        let root = background(main, frame);
        window.setContentView(Some(&root));
        let delegate = Delegate::alloc(main).set_ivars(DelegateState {
            owner: Weak::new(owner),
            token: Cell::new(0),
        });
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let heading = ui::text(main, "System Monitor", Type::Title, ui::Role::Ink);
        let time = ui::text(main, "", Type::Secondary, ui::Role::Muted);
        time.setAlignment(NSTextAlignment::Right);
        let footer = ui::text(main, "Ruycast", Type::Secondary, ui::Role::Muted);
        for line in [&heading, &time, &footer] {
            line.setSelectable(true);
            root.addSubview(line);
        }
        let scroll = NSScrollView::new(main);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        let document = background(main, rect(0., 0., 1., 1.));
        scroll.setDocumentView(Some(&document));
        root.addSubview(&scroll);
        let mut buttons = vec![];
        for (title, operation) in Tab::ALL
            .into_iter()
            .map(|tab| (tab.title(), Operation::Tab(tab)))
            .chain(std::iter::once((
                "Open Activity Monitor",
                Operation::ActivityMonitor,
            )))
        {
            let button = Button::alloc(main).set_ivars(RefCell::new(None));
            let button: Retained<Button> =
                unsafe { msg_send![super(button),initWithFrame:rect(0.,0.,size::SIDE_LIST,size::ROW)] };
            button.setTitle(&NSString::from_str(title));
            button.setBordered(false);
            button.setFocusRingType(NSFocusRingType::None);
            button.setAccessibilityLabel(Some(&NSString::from_str(title)));
            unsafe {
                button.setTarget(Some(&*button));
                button.setAction(Some(sel!(invoke:)));
            }
            *button.ivars().borrow_mut() = Some(Binding {
                owner: Weak::new(owner),
                token: 0,
                operation,
                selected: false,
                value: String::new(),
            });
            root.addSubview(&button);
            buttons.push(button);
        }
        let graph = Graph::alloc(main).set_ivars(RefCell::new(GraphData {
            points: vec![],
            disk: None,
            whole: None,
        }));
        let graph: Retained<Graph> =
            unsafe { msg_send![super(graph),initWithFrame:rect(0.,0.,1.,size::GRAPH)] };
        graph.setAccessibilityElement(true);
        document.addSubview(&graph);
        graph.setHidden(true);
        Self {
            main,
            window,
            root,
            document,
            scroll,
            delegate,
            heading,
            time,
            footer,
            buttons,
            labels: Default::default(),
            graph,
            surface: Default::default(),
            serial: Cell::new(0),
            tab: Cell::new(Tab::System),
            hidden,
        }
    }
    pub fn apply(&self, owner: &Controller, surface: Arc<Surface>, theme: Option<&str>) {
        let appearance = match theme {
            Some("dark" | "graphite") => {
                NSAppearance::appearanceNamed(&NSString::from_str("NSAppearanceNameDarkAqua"))
            }
            Some("light") => {
                NSAppearance::appearanceNamed(&NSString::from_str("NSAppearanceNameAqua"))
            }
            _ => None,
        };
        self.window.setAppearance(appearance.as_deref());
        self.delegate.ivars().token.set(surface.token);
        for button in &self.buttons {
            if let Some(binding) = button.ivars().borrow_mut().as_mut() {
                binding.owner = Weak::new(owner);
                binding.token = surface.token;
            }
        }
        let shown = surface.shown;
        let serial = surface.show_serial;
        *self.surface.borrow_mut() = Some(surface);
        self.layout();
        if !shown {
            self.window.orderOut(None);
        } else if self.serial.replace(serial) != serial && !self.hidden {
            if !self.window.isVisible() {
                self.window.center();
            }
            self.window.deminiaturize(None);
            self.window.makeKeyAndOrderFront(None);
            NSApplication::sharedApplication(self.main).activate();
        }
    }
    pub fn layout(&self) {
        let Some(surface) = self.surface.borrow().clone() else {
            return;
        };
        let bounds = self.root.bounds();
        let (width, height) = (bounds.size.width, bounds.size.height);
        self.root.setNeedsDisplay(true);
        self.document.setNeedsDisplay(true);
        ui::center(&self.heading, space::GUTTER - INK, size::SEARCH_BAR);
        let time = surface
            .snapshot
            .as_ref()
            .and_then(|s| {
                NSISO8601DateFormatter::new().dateFromString(&NSString::from_str(&s.sampled_at))
            })
            .map(|date| {
                let formatter = NSDateFormatter::new();
                formatter.setDateStyle(NSDateFormatterStyle::NoStyle);
                formatter.setTimeStyle(NSDateFormatterStyle::MediumStyle);
                formatter.stringFromDate(&date).to_string()
            })
            .unwrap_or_default();
        self.time.setStringValue(&NSString::from_str(&time));
        self.time.setAccessibilityLabel(Some(&NSString::from_str(&time)));
        self.time.sizeToFit();
        self.time.setFrameOrigin(NSPoint::new(width - space::GUTTER + INK - self.time.frame().size.width, 0.));
        ui::share_baseline(&self.time, &self.heading);
        let below = height - BOTTOM;
        let middle = |own: f64| below + ((BOTTOM - own) / 2.).round();
        self.footer.setFrameOrigin(NSPoint::new(space::GUTTER - INK, middle(self.footer.frame().size.height)));
        for (index, button) in self.buttons.iter().enumerate() {
            button.setFrame(if index == 6 {
                let own = ui::button_width(&button.title().to_string(), "");
                rect(width - space::GUTTER - own, middle(size::CONTROL), own, size::CONTROL)
            } else {
                rect(LIST_X, TOP + index as f64 * size::ROW, size::SIDE_LIST, size::ROW)
            });
            if index < 6 {
                button.setAlignment(NSTextAlignment::Left);
                button.setFont(Some(&ui::font(Type::Body)));
                button.setContentTintColor(Some(&tone(false)));
                if let Some(binding) = button.ivars().borrow_mut().as_mut() {
                    binding.selected = Tab::ALL[index] == surface.tab;
                }
                NSView::setNeedsDisplay(button, true);
                button.setState(if Tab::ALL[index] == surface.tab {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                let value = surface
                    .snapshot
                    .as_ref()
                    .map(|s| match Tab::ALL[index] {
                        Tab::Cpu => ruycast_native::monitor::percent(s.cpu_percent),
                        Tab::Memory => {
                            if s.memory_available && s.memory_total > 0 {
                                format!(
                                    "{}%",
                                    (s.memory_used as f64 * 100. / s.memory_total as f64) as u64
                                )
                            } else {
                                "—".into()
                            }
                        }
                        Tab::Disk => {
                            if s.disk_total > 0 {
                                format!(
                                    "{}%",
                                    (s.disk_total.saturating_sub(s.disk_available) as f64 * 100.
                                        / s.disk_total as f64)
                                        as u64
                                )
                            } else {
                                "—".into()
                            }
                        }
                        Tab::Power => s
                            .battery_percent
                            .map(|n| format!("{n}%"))
                            .unwrap_or_else(|| "—".into()),
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                let spoken = NSString::from_str(&value);
                // SAFETY: the value of a button may be a string.
                unsafe { button.setAccessibilityValue((!value.is_empty()).then_some(&*spoken as &objc2::runtime::AnyObject)) };
                if let Some(binding) = button.ivars().borrow_mut().as_mut() {
                    binding.value = value;
                }
            }
        }
        self.scroll
            .setFrame(rect(PAGE_X, TOP, width - PAGE_X - space::GUTTER + space::M, height - TOP - BOTTOM));
        let document_width = self.scroll.contentView().bounds().size.width;
        let keep_scroll = self.tab.replace(surface.tab) == surface.tab;
        let scroll_y = if keep_scroll {
            self.scroll.contentView().bounds().origin.y
        } else {
            0.
        };
        let mut fields = vec![(surface.tab.title().to_string(), Type::Title, false)];
        let mut metric = None;
        let mut rows = vec![];
        if !surface.error.is_empty() {
            fields.push((surface.error.clone(), Type::Body, false));
        } else if let Some(snapshot) = &surface.snapshot {
            metric = ruycast_native::monitor::metric(snapshot, surface.tab);
            rows = ruycast_native::monitor::rows(snapshot, surface.tab);
        } else {
            fields.push(("Loading…".into(), Type::Body, true));
        }
        if let Some((value, name)) = &metric {
            fields.push((value.clone(), Type::Figure, false));
            fields.push((name.to_string(), Type::Secondary, true));
        }
        let mut labels = self.labels.borrow_mut();
        while labels.len() < fields.len() + rows.len() * 2 {
            let field = ui::text(self.main, "", Type::Body, ui::Role::Ink);
            field.setSelectable(true);
            self.document.addSubview(&field);
            labels.push(field);
        }
        for field in labels.iter() {
            field.setHidden(true);
        }
        // A label draws its text a little in from its edge.
        let (inset, room) = (space::M - INK, document_width - 2. * (space::M - INK));
        let mut y = space::S;
        let mut index = 0;
        for (text, role, muted) in fields {
            let field = &labels[index];
            field.setHidden(false);
            field.setStringValue(&NSString::from_str(&text));
            field.setAccessibilityLabel(Some(&NSString::from_str(&text)));
            field.setFont(Some(&ui::font(role)));
            field.setAlignment(NSTextAlignment::Left);
            field.setTextColor(Some(&tone(muted)));
            field.setFrame(rect(
                inset,
                y,
                room,
                role.line(),
            ));
            y += role.line() + space::S;
            index += 1;
        }
        let graph_visible = surface.error.is_empty()
            && surface.snapshot.is_some()
            && matches!(
                surface.tab,
                Tab::Cpu | Tab::Memory | Tab::Disk | Tab::Network
            );
        self.graph.setHidden(!graph_visible);
        if graph_visible {
            let points = surface
                .history
                .iter()
                .filter_map(|s| {
                    ruycast_native::monitor::graph(s, surface.tab).map(|v| (s.timestamp, v))
                })
                .collect::<Vec<_>>();
            let disk = surface
                .snapshot
                .as_ref()
                .filter(|_| surface.tab == Tab::Disk)
                .map(|s| {
                    s.disk_total.saturating_sub(s.disk_available) as f64
                        / s.disk_total.max(1) as f64
                });
            let whole = surface.snapshot.as_ref().and_then(|s| ruycast_native::monitor::whole(s, surface.tab));
            *self.graph.ivars().borrow_mut() = GraphData {
                points,
                disk,
                whole,
            };
            let tall = if surface.tab == Tab::Disk { size::CAP } else { size::GRAPH };
            self.graph.setFrame(rect(space::M, y, document_width - 2. * space::M, tall));
            self.graph
                .setAccessibilityLabel(Some(&NSString::from_str(&format!(
                    "Recent {} usage",
                    surface.tab.title()
                ))));
            self.graph.setNeedsDisplay(true);
            y += tall + space::GUTTER;
        } else {
            y += space::M;
        }
        for (key, value) in rows {
            let value_x = inset + NAMES + space::M;
            let mut tall = Type::Body.line();
            for (text, x, w, muted) in [(key, inset, NAMES, true), (value, value_x, (inset + room - value_x).max(1.), false)] {
                let field = &labels[index];
                field.setHidden(false);
                field.setStringValue(&NSString::from_str(&text));
                field.setAccessibilityLabel(Some(&NSString::from_str(&text)));
                field.setTextColor(Some(&tone(muted)));
                field.setFont(Some(&ui::font(Type::Body)));
                field.setUsesSingleLineMode(false);
                field.setMaximumNumberOfLines(0);
                field.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
                if let Some(cell) = field.cell() {
                    cell.setWraps(true);
                    cell.setScrollable(false);
                }
                let own = field.sizeThatFits(NSSize::new(w, f64::MAX)).height.ceil();
                field.setFrame(rect(x, y, w, own));
                tall = tall.max(own);
                field.setAlignment(if muted {
                    NSTextAlignment::Left
                } else {
                    NSTextAlignment::Right
                });
                index += 1;
            }
            y += tall + space::XL;
        }
        self.document.setFrame(rect(
            0.,
            0.,
            document_width,
            y.max(self.scroll.contentView().bounds().size.height),
        ));
        self.scroll.contentView().scrollToPoint(NSPoint::new(
            0.,
            scroll_y.min((y - self.scroll.contentView().bounds().size.height).max(0.)),
        ));
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
    }
    pub fn cleanup(&self) {
        for button in &self.buttons {
            *button.ivars().borrow_mut() = None;
            unsafe {
                button.setTarget(None);
                button.setAction(None);
            }
        }
        self.window.setDelegate(None);
        self.window.orderOut(None);
    }
    #[cfg(feature = "test-tools")]
    pub fn click(&self, index: usize) -> bool {
        let Some(button) = self.buttons.get(index) else {
            return false;
        };
        unsafe {
            let _: () = msg_send![&**button,invoke:Option::<&NSObject>::None];
        }
        true
    }
    /// A key as the window itself gets it.
    #[cfg(feature = "test-tools")]
    pub fn press(&self, event: &NSEvent) {
        let handled: bool = unsafe { msg_send![&*self.window, performKeyEquivalent: event] };
        if let Some(responder) = self.window.firstResponder().filter(|_| !handled) {
            unsafe { let _: () = msg_send![&*responder, keyDown: event]; }
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn lifecycle(&self, event: &str) -> bool {
        let notification = unsafe {
            NSNotification::notificationWithName_object(
                &NSString::from_str("Owned Monitor Lifecycle"),
                None,
            )
        };
        match event {
            "pause" => unsafe {
                let _: () = msg_send![&*self.delegate,windowDidMiniaturize:&*notification];
            },
            "resume" => unsafe {
                let _: () = msg_send![&*self.delegate,windowDidDeminiaturize:&*notification];
            },
            "close" => unsafe {
                let _: () = msg_send![&*self.delegate,windowWillClose:&*notification];
            },
            _ => return false,
        }
        true
    }
    #[cfg(feature = "test-tools")]
    pub fn resize(&self, width: f64, height: f64) {
        self.window.setContentSize(NSSize::new(width, height));
        self.layout();
    }
    #[cfg(feature = "test-tools")]
    pub fn render_state(
        &self,
        state: &str,
        path: &std::path::Path,
    ) -> Result<serde_json::Value, String> {
        let original = self.surface.borrow().clone().ok_or("Monitor unavailable")?;
        let mut owned = (*original).clone();
        match state {
            "loading" => {
                owned.snapshot = None;
                owned.history.clear();
                owned.error.clear();
            }
            "error" => owned.error = "Could not sample system resources. Try again.".into(),
            "memory-unavailable" => {
                owned.tab = Tab::Memory;
                if let Some(s) = owned.snapshot.as_mut() {
                    s.memory_available = false;
                }
            }
            "long" => {
                owned.tab = Tab::System;
                if let Some(s) = owned.snapshot.as_mut() {
                    s.hostname = "owned-host-with-a-long-readable-name.invalid".repeat(3);
                    s.model = "Owned model ".repeat(15);
                }
            }
            "no-battery" => {
                owned.tab = Tab::Power;
                if let Some(s) = owned.snapshot.as_mut() {
                    s.battery_percent = None;
                    s.charging = None;
                    s.power_source = None;
                }
            }
            _ => return Err("Unknown owned render state".into()),
        }
        *self.surface.borrow_mut() = Some(Arc::new(owned));
        self.layout();
        let result = self.snapshot(path).map(|_| self.probe());
        *self.surface.borrow_mut() = Some(original);
        self.layout();
        result
    }
    #[cfg(feature = "test-tools")]
    pub fn snapshot(&self, path: &std::path::Path) -> Result<(), String> {
        self.root.layoutSubtreeIfNeeded();
        let bitmap = self
            .root
            .bitmapImageRepForCachingDisplayInRect(self.root.bounds())
            .ok_or("Monitor render allocation failed")?;
        self.root
            .cacheDisplayInRect_toBitmapImageRep(self.root.bounds(), &bitmap);
        let bytes = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        }
        .ok_or("Monitor PNG encoding failed")?;
        std::fs::write(path, unsafe { bytes.as_bytes_unchecked() }).map_err(|e| e.to_string())
    }
    #[cfg(feature = "test-tools")]
    fn values(&self) -> Vec<String> {
        self.buttons.iter().filter_map(|b| b.ivars().borrow().as_ref().map(|b| b.value.clone())).filter(|v| !v.is_empty()).collect()
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self) -> serde_json::Value {
        let mut text = self
            .labels
            .borrow()
            .iter()
            .filter(|f| !f.isHidden())
            .map(|f| f.stringValue().to_string())
            .collect::<Vec<_>>();
        text.extend(
            [&self.heading, &self.time, &self.footer]
                .into_iter()
                .map(|f| f.stringValue().to_string()),
        );
        text.extend(self.buttons.iter().map(|b| b.title().to_string()));
        text.extend(self.values());
        let mut ax = self
            .labels
            .borrow()
            .iter()
            .filter(|f| !f.isHidden())
            .filter_map(|f| f.accessibilityLabel().map(|s| s.to_string()))
            .collect::<Vec<_>>();
        ax.extend(
            self.buttons
                .iter()
                .filter_map(|b| NSAccessibility::accessibilityLabel(&***b).map(|s| s.to_string())),
        );
        ax.extend(self.values());
        serde_json::json!({"layouts":[crate::native_settings::page_layout(&self.root),crate::native_settings::page_layout(&self.document)],"windowShown":self.window.isVisible(),"windowKey":self.window.isKeyWindow(),"windowMain":self.window.isMainWindow(),"orderingAllowed":self.window.ivars().allowed,"blockedOrders":self.window.ivars().blocked.get(),"width":self.root.bounds().size.width,"height":self.root.bounds().size.height,"appearance":self.window.effectiveAppearance().name().to_string(),"tab":self.surface.borrow().as_ref().map(|s|s.tab.title()),"token":self.surface.borrow().as_ref().map(|s|s.token),"shown":self.surface.borrow().as_ref().map(|s|s.shown),"active":self.surface.borrow().as_ref().map(|s|s.active),"history":self.surface.borrow().as_ref().map(|s|s.history.len()),"screenText":text,"accessibilityText":ax,"graphAccessibility":(!self.graph.isHidden()).then(||self.graph.accessibilityLabel().map(|s|s.to_string()))})
    }
}
