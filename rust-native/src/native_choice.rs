//! A virtual, contained choice list. Never creates an AppKit popup window.
use crate::{native::Controller, native_template::Form};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{
    ns_string, NSIndexSet, NSObject, NSObjectProtocol, NSRect, NSSize, NSString,
};
#[cfg(feature = "test-tools")]
use objc2_foundation::NSPoint;
use ruycast_native::components::{self as ui, rect, Role};
use ruycast_native::form_parts as parts;
use ruycast_native::form_rules::choice_frame;
use ruycast_native::template_form::Fields;
use ruycast_native::theme::{radius, size, space};
use std::cell::{Cell, RefCell};
define_class!(
    #[unsafe(super=NSTableView)] #[thread_kind=MainThreadOnly] #[ivars=Cell<u64>]
    pub(crate) struct List;
    impl List {
        #[unsafe(method(mouseDown:))]
        fn mouse(&self,event:&NSEvent){
            let _lease=self.retain();
            if let Some(owner)=self.target().and_then(|o|o.downcast::<Widget>().ok()){
                owner.guard(||{if owner.valid(self){unsafe{let _:()=msg_send![super(self),mouseDown:event];}}});
            }
        }
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent) {
            let _lease=self.retain();
            if let Some(owner)=self.target().and_then(|o|o.downcast::<Widget>().ok()) {
                owner.guard(|| {if owner.valid(self) && !owner.key(event) {unsafe{let _:()=msg_send![super(self),keyDown:event];}}});
            }
        }
    }
);
define_class!(
    #[unsafe(super=NSView)] #[thread_kind=MainThreadOnly] #[ivars=RefCell<Option<Weak<Widget>>>]
    struct Cover;
    impl Cover {
        #[unsafe(method(mouseDown:))]
        fn mouse(&self,_:&NSEvent) {
            let owner=self.ivars().borrow().as_ref().and_then(Weak::load);
            if let Some(owner)=owner {owner.guard(||owner.dismiss(true));}
        }
    }
);
#[derive(Clone)]
enum Owner {
    Template(Weak<Form>),
    Editor(Weak<Controller>),
}
enum Options {
    Template(Fields, usize),
    Apps {
        choices: ruycast_native::app_choice::Choices,
        missing: Option<(String, String)>,
        hidden: bool,
    },
}
impl Options {
    /// The icon of an app, without which no choice has one.
    fn icon(&self, i: usize) -> Option<Retained<NSImage>> {
        match self {
            Self::Template(..) => None,
            Self::Apps { hidden, .. } => crate::native_rows::app_icon(self.value(i)?, *hidden),
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Template(f, i) => f.0[*i].options.len(),
            Self::Apps { choices, missing, .. } => 1 + usize::from(missing.is_some()) + choices.0.len(),
        }
    }
    fn label(&self, i: usize) -> Option<&str> {
        match self {
            Self::Template(f, field) => f.0[*field].options.get(i).map(|value| if value.is_empty() { parts::NONE } else { value }),
            Self::Apps { choices, missing, .. } => {
                if i == 0 {
                    return Some("Default app");
                }
                if let Some((_, label)) = missing {
                    if i == 1 {
                        return Some(label);
                    }
                }
                choices
                    .0
                    .get(i - 1 - usize::from(missing.is_some()))
                    .map(|e| e.label.as_str())
            }
        }
    }
    fn value(&self, i: usize) -> Option<&str> {
        match self {
            Self::Template(..) => self.label(i),
            Self::Apps { choices, missing, .. } => {
                if i == 0 {
                    return Some("");
                }
                if let Some((id, _)) = missing {
                    if i == 1 {
                        return Some(id);
                    }
                }
                choices
                    .0
                    .get(i - 1 - usize::from(missing.is_some()))
                    .map(|e| e.id.as_str())
            }
        }
    }
    fn heading(&self) -> &str {
        match self {
            Self::Template(f, i) => &f.0[*i].label,
            Self::Apps { .. } => "Open with",
        }
    }
}
struct Open {
    token: u64,
    field: usize,
    generation: u64,
    options: Options,
    button: Weak<NSView>,
}
pub(crate) struct State {
    /// Takes the clicks beside the list.
    cover: Retained<Cover>,
    menu: Retained<NSView>,
    scroll: Retained<NSScrollView>,
    table: RefCell<Option<Retained<List>>>,
    owner: RefCell<Option<Owner>>,
    open: RefCell<Option<Open>>,
    generation: Cell<u64>,
    #[cfg(feature = "test-tools")]
    reads: Cell<u64>,
    #[cfg(feature = "test-tools")]
    stale: RefCell<Option<Retained<List>>>,
}
define_class!(
    #[unsafe(super=NSObject)] #[thread_kind=MainThreadOnly] #[ivars=State]
    pub(crate) struct Widget;
    unsafe impl NSObjectProtocol for Widget {}
    unsafe impl NSControlTextEditingDelegate for Widget {}
    unsafe impl NSTableViewDataSource for Widget {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self,table:&NSTableView)->isize {
            self.guard(||if self.valid(table){self.ivars().open.borrow().as_ref().map(|o|o.options.len() as isize).unwrap_or(0)}else{0}).unwrap_or(0)
        }
    }
    unsafe impl NSTableViewDelegate for Widget {
        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn background(&self,table:&NSTableView,_:isize)->Option<Retained<NSTableRowView>> {
            self.guard(||{
                if !self.valid(table){return None;}
                Some(parts::option_row(self.mtm()).into_super())
            }).flatten()
        }
        #[unsafe(method_id(tableView:typeSelectStringForTableColumn:row:))]
        fn type_text(&self,table:&NSTableView,_:Option<&NSTableColumn>,index:isize)->Option<Retained<NSString>>{
            self.guard(||{
                if !self.valid(table){return None;}
                let open=self.ivars().open.borrow();let o=open.as_ref()?;
                o.options.label(usize::try_from(index).ok()?).map(NSString::from_str)
            }).flatten()
        }
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn row(&self,table:&NSTableView,_:Option<&NSTableColumn>,index:isize)->Option<Retained<NSView>> {
            self.guard(|| {
                if !self.valid(table){return None;}
                let (text,icon,icons)={let open=self.ivars().open.borrow();let o=open.as_ref()?;let index=usize::try_from(index).ok()?;(o.options.label(index)?.to_string(),o.options.icon(index),matches!(o.options,Options::Apps{..}))};
                #[cfg(feature="test-tools")] self.ivars().reads.set(self.ivars().reads.get()+1);
                Some(parts::option_cell(self.mtm(),&text,icon.as_deref(),icons,table.tableColumns().objectAtIndex(0).width()).into_super())
            }).flatten()
        }
    }
    impl Widget {
        #[unsafe(method(choose:))]
        fn clicked(&self,sender:&AnyObject) {self.guard(||{
            let lease=self.ivars().table.borrow().clone();
            if let (Some(table),Some(sender))=(lease,sender.downcast_ref::<List>()) {
                if std::ptr::eq(&*table,sender){let row=table.clickedRow();if row>=0{self.commit_for(&table,row as usize);}}
            }
        });}
    }
);
impl Widget {
    /// The part of the form that the list may cover.
    pub fn set_frame(&self, frame: NSRect) {
        self.ivars().cover.setFrame(frame);
        self.place();
    }
    /// Puts the list at its button.
    fn place(&self) {
        let (button, count) = {
            let open = self.ivars().open.borrow();
            let Some(open) = open.as_ref() else { return };
            let Some(button) = open.button.load() else { return };
            (button, open.options.len())
        };
        let cover = &self.ivars().cover;
        let anchor = button.convertRect_toView(button.bounds(), Some(cover));
        let bounds = cover.bounds();
        let flat = |r: NSRect| [r.origin.x, r.origin.y, r.size.width, r.size.height];
        let margin = rect(space::S, space::XS, bounds.size.width - 2. * space::S, bounds.size.height - 2. * space::XS);
        let [x, y, width, height] = choice_frame(flat(anchor), flat(margin), count);
        self.ivars().menu.setFrame(rect(x, y, width, height));
        let inner = rect(space::XS, space::XS, width - 2. * space::XS, height - 2. * space::XS);
        self.ivars().scroll.setFrame(inner);
        if let Some(table) = self.ivars().table.borrow().as_ref() {
            table.tableColumns().objectAtIndex(0).setWidth(self.ivars().scroll.contentSize().width);
        }
    }
    pub fn new(main: MainThreadMarker, parent: &NSView, frame: NSRect) -> Retained<Self> {
        let cover = Cover::alloc(main).set_ivars(RefCell::new(None));
        let cover: Retained<Cover> = unsafe { msg_send![super(cover),initWithFrame:frame] };
        cover.setHidden(true);
        // `layout_rules` knows it as a view that may cover the form.
        cover.setIdentifier(Some(ns_string!("submenu")));
        let menu = ui::backdrop(main, rect(0., 0., size::MENU_WIDTH, size::MENU_ROW), Role::Raised, radius::MENU);
        menu.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
        cover.addSubview(&menu);
        let scroll = NSScrollView::new(main);
        parts::dress_scroll(&scroll);
        menu.addSubview(&scroll);
        parent.addSubview(&cover);
        let value = Self::alloc(main).set_ivars(State {
            cover,
            menu,
            scroll,
            table: RefCell::new(None),
            owner: RefCell::new(None),
            open: RefCell::new(None),
            generation: Cell::new(0),
            #[cfg(feature = "test-tools")]
            reads: Cell::new(0),
            #[cfg(feature = "test-tools")]
            stale: RefCell::new(None),
        });
        let value: Retained<Self> = unsafe { msg_send![super(value), init] };
        *value.ivars().cover.ivars().borrow_mut() = Some(Weak::new(&*value));
        value
    }
    pub fn bind(&self, owner: &Form) {
        *self.ivars().owner.borrow_mut() = Some(Owner::Template(Weak::new(owner)));
    }
    pub fn bind_editor(&self, owner: &Controller) {
        *self.ivars().owner.borrow_mut() = Some(Owner::Editor(Weak::new(owner)));
    }
    pub fn guard<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let owner = self.ivars().owner.borrow().clone();
        match owner {
            Some(Owner::Template(w)) => w.load().and_then(|o| o.guard(f)),
            Some(Owner::Editor(w)) => w.load().and_then(|o| o.guard_callback(f)),
            None => None,
        }
    }
    fn owner_valid(&self, token: u64, field: usize) -> bool {
        let owner = self.ivars().owner.borrow().clone();
        match owner {
            Some(Owner::Template(w)) => w.load().is_some_and(|o| o.choice_valid(token, field)),
            Some(Owner::Editor(w)) => w.load().is_some_and(|o| o.app_choice_valid(token)),
            None => false,
        }
    }
    fn closed(&self, token: u64, field: usize, restore: bool) {
        let owner = self.ivars().owner.borrow().clone();
        match owner {
            Some(Owner::Template(w)) => {
                if let Some(o) = w.load() {
                    o.choice_closed(token, field, restore);
                }
            }
            Some(Owner::Editor(w)) => {
                if let Some(o) = w.load() {
                    o.app_choice_closed(token, restore);
                }
            }
            None => {}
        }
    }
    fn committed(&self, token: u64, field: usize, value: String) {
        let owner = self.ivars().owner.borrow().clone();
        match owner {
            Some(Owner::Template(w)) => {
                if let Some(o) = w.load() {
                    o.choice_committed(token, field, value);
                }
            }
            Some(Owner::Editor(w)) => {
                if let Some(o) = w.load() {
                    o.app_choice_committed(token, value);
                }
            }
            None => {}
        }
    }
    fn tab(&self, field: usize, back: bool) {
        let owner = self.ivars().owner.borrow().clone();
        match owner {
            Some(Owner::Template(w)) => {
                if let Some(o) = w.load() {
                    o.choice_tab(field, back);
                }
            }
            Some(Owner::Editor(w)) => {
                if let Some(o) = w.load() {
                    o.app_choice_tab(back);
                }
            }
            None => {}
        }
    }
    pub fn is_open(&self) -> bool {
        !self.ivars().cover.isHidden() && self.ivars().open.borrow().is_some()
    }
    fn valid(&self, table: &NSTableView) -> bool {
        let Some(table) = table.downcast_ref::<List>() else {
            return false;
        };
        if !self.is_open() {
            return false;
        }
        let open = self.ivars().open.borrow();
        let Some(o) = open.as_ref() else {
            return false;
        };
        table.ivars().get() == o.generation
            && self
                .ivars()
                .table
                .borrow()
                .as_ref()
                .is_some_and(|t| std::ptr::eq(&**t, table))
            && self.owner_valid(o.token, o.field)
    }
    pub fn open(&self, token: u64, field: usize, fields: Fields, selected: Option<usize>, button: &NSView) -> bool {
        self.open_options(token, field, Options::Template(fields, field), selected, button)
    }
    pub fn open_apps(
        &self,
        token: u64,
        choices: ruycast_native::app_choice::Choices,
        saved: &str,
        button: &NSView,
        hidden: bool,
    ) -> bool {
        let known = choices.index(saved);
        let missing = if saved.is_empty() || known.is_some() {
            None
        } else {
            Some((saved.to_string(), format!("Saved app — {saved}")))
        };
        let selected = if saved.is_empty() {
            0
        } else {
            known.map(|i| i + 1).unwrap_or(1)
        };
        self.open_options(token, 0, Options::Apps { choices, missing, hidden }, Some(selected), button)
    }
    fn open_options(
        &self,
        token: u64,
        field: usize,
        options: Options,
        selected: Option<usize>,
        button: &NSView,
    ) -> bool {
        self.dismiss(false);
        let Some(generation) = self.ivars().generation.get().checked_add(1) else {
            return false;
        };
        if !self.owner_valid(token, field) {
            return false;
        }
        self.ivars().generation.set(generation);
        let label = options.heading().to_string();
        *self.ivars().open.borrow_mut() = Some(Open {
            token,
            field,
            generation,
            options,
            button: Weak::new(button),
        });
        let table = List::alloc(self.mtm()).set_ivars(Cell::new(generation));
        let frame = self.ivars().scroll.contentView().bounds();
        let table: Retained<List> = unsafe { msg_send![super(table),initWithFrame:frame] };
        ui::dress_table(&table);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setRowHeight(size::MENU_ROW);
        table.setAllowsEmptySelection(true);
        table.setAllowsMultipleSelection(false);
        table.setIntercellSpacing(NSSize::new(0., 0.));
        table.setAccessibilityLabel(Some(&NSString::from_str(&label)));
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(self.mtm()),
            ns_string!("option"),
        );
        table.addTableColumn(&column);
        unsafe {
            table.setTarget(Some(self));
            table.setAction(Some(sel!(choose:)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
        }
        *self.ivars().table.borrow_mut() = Some(table.clone());
        self.ivars().scroll.setDocumentView(Some(&table));
        self.ivars().cover.setHidden(false);
        self.place();
        table.reloadData();
        if let Some(index) = selected {
            table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
            table.scrollRowToVisible(index as isize);
        } else {
            unsafe {
                table.deselectAll(None);
            }
        }
        if let Some(window) = table.window() {
            window.makeFirstResponder(Some(&table));
        }
        self.ivars().scroll.flashScrollers();
        true
    }
    pub fn dismiss(&self, restore: bool) {
        let old = self.ivars().open.borrow_mut().take();
        self.ivars().cover.setHidden(true);
        if let Some(table) = self.ivars().table.borrow_mut().take() {
            unsafe {
                table.setTarget(None);
                table.setAction(None);
                table.setDelegate(None);
                table.setDataSource(None);
            }
            table.ivars().set(0);
        }
        self.ivars().scroll.setDocumentView(None);
        if let Some(o) = old {
            self.closed(o.token, o.field, restore);
        }
    }
    pub fn cleanup(&self) {
        self.dismiss(false);
        *self.ivars().owner.borrow_mut() = None;
        *self.ivars().cover.ivars().borrow_mut() = None;
    }
    pub fn commit(&self, index: usize) {
        let value = {
            let open = self.ivars().open.borrow();
            let Some(o) = open.as_ref() else {
                return;
            };
            if !self.owner_valid(o.token, o.field) {
                return;
            }
            o.options
                .value(index)
                .map(str::to_string)
                .map(|v| (o.token, o.field, v))
        };
        if let Some((token, field, value)) = value {
            self.dismiss(false);
            self.committed(token, field, value);
        }
    }
    fn commit_for(&self, table: &List, index: usize) {
        if self.valid(table) {
            self.commit(index);
        }
    }
    pub fn key(&self, event: &NSEvent) -> bool {
        if !self.is_open() {
            return false;
        }
        let table = self.ivars().table.borrow().clone();
        let Some(table) = table else {
            return true;
        };
        if !self.valid(&table) {
            self.dismiss(false);
            return true;
        }
        let flags = event
            .modifierFlags()
            .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask);
        if flags.contains(NSEventModifierFlags::Command) {
            return true;
        }
        match event.keyCode() {
            53 => self.dismiss(true),
            36 | 76 | 49 => {
                let row = table.selectedRow();
                if row >= 0 {
                    self.commit(row as usize);
                }
            }
            48 => {
                let field = self.ivars().open.borrow().as_ref().map(|o| o.field);
                self.dismiss(false);
                if let Some(field) = field {
                    self.tab(field, flags.contains(NSEventModifierFlags::Shift));
                }
            }
            125 | 126 | 115 | 119 => {
                let count = table.numberOfRows();
                if count > 0 {
                    let row = match event.keyCode() {
                        115 => 0,
                        119 => count - 1,
                        125 => (table.selectedRow() + 1).clamp(0, count - 1),
                        _ => (table.selectedRow() - 1).clamp(0, count - 1),
                    };
                    table.selectRowIndexes_byExtendingSelection(
                        &NSIndexSet::indexSetWithIndex(row as usize),
                        false,
                    );
                    table.scrollRowToVisible(row);
                }
            }
            _ => {
                return false;
            }
        }
        true
    }
    pub fn visible_text(&self) -> Vec<String> {
        if !self.is_open() {
            return vec![];
        }
        let table = self.ivars().table.borrow().clone();
        let Some(table) = table else {
            return vec![];
        };
        self.labels(&table)
    }
    fn labels(&self, table: &NSTableView) -> Vec<String> {
        let rows = table.rowsInRect(table.visibleRect());
        (rows.location..rows.location + rows.length)
            .filter_map(|index| table.viewAtColumn_row_makeIfNecessary(0, index as isize, false))
            .filter_map(|view| view.accessibilityLabel())
            .map(|label| label.to_string())
            .collect()
    }
    pub fn accessibility_text(&self) -> Vec<String> {
        if !self.is_open() {
            return vec![];
        }
        let Some(table) = self.ivars().table.borrow().clone() else {
            return vec![];
        };
        let mut result: Vec<_> = (&*table as &NSView).accessibilityLabel().iter().map(|label| label.to_string()).collect();
        result.extend(self.labels(&table));
        result
    }
    /// Draws the icons that a worker has read in the meantime.
    pub fn icons_changed(&self) {
        let table = self.ivars().table.borrow().clone();
        if let Some(table) = table.filter(|_| self.is_open()) {
            let rows = table.rowsInRect(table.visibleRect());
            table.reloadDataForRowIndexes_columnIndexes(&NSIndexSet::indexSetWithIndexesInRange(rows), &NSIndexSet::indexSetWithIndex(0));
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn inspect(&self) -> serde_json::Value {
        let table = self.ivars().table.borrow();
        serde_json::json!({"open":self.is_open(),"generation":self.ivars().generation.get(),"field":self.ivars().open.borrow().as_ref().map(|o|o.field),"selected":table.as_ref().map(|t|t.selectedRow()),"rows":table.as_ref().map(|t|t.numberOfRows()),"visibleRows":table.as_ref().map(|t|t.rowsInRect(t.visibleRect()).length),"reads":self.ivars().reads.get()})
    }
    #[cfg(feature = "test-tools")]
    pub fn reads(&self) -> u64 {
        self.ivars().reads.get()
    }
    #[cfg(feature = "test-tools")]
    pub fn retain(&self) {
        *self.ivars().stale.borrow_mut() = self.ivars().table.borrow().clone();
    }
    #[cfg(feature = "test-tools")]
    pub fn stale(&self, index: usize) {
        if let Some(table) = self.ivars().stale.borrow().clone() {
            self.commit_for(&table, index);
        }
    }
    #[cfg(feature = "test-tools")]
    pub fn select(&self, index: usize) -> bool {
        let table = self.ivars().table.borrow().clone();
        let Some(table) = table else {
            return false;
        };
        if index >= table.numberOfRows() as usize {
            return false;
        }
        table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(index), false);
        table.scrollRowToVisible(index as isize);
        true
    }
    #[cfg(feature = "test-tools")]
    pub fn click(&self, index: usize) -> Result<(), String> {
        let table = self
            .ivars()
            .table
            .borrow()
            .clone()
            .ok_or("Choice unavailable")?;
        if !self.valid(&table) || index >= table.numberOfRows() as usize {
            return Err("Choice unavailable".into());
        }
        table.scrollRowToVisible(index as isize);
        table.layoutSubtreeIfNeeded();
        let r = table.rectOfRow(index as isize);
        let point = table.convertPoint_toView(
            NSPoint::new(r.origin.x + 8., r.origin.y + r.size.height / 2.),
            None,
        );
        let window = table.window().ok_or("Choice window unavailable")?;
        let event = |kind, pressure| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind,point,NSEventModifierFlags::empty(),0.,window.windowNumber(),None,1,1,pressure).ok_or("Choice event unavailable")
        };
        let up = event(NSEventType::LeftMouseUp, 0.)?;
        let down = event(NSEventType::LeftMouseDown, 1.)?;
        let receiver = &*table as *const List;
        // The widget owns the current table at dispatch. Do not let a fixture
        // lease mask the product's whole-event lifetime guard during retirement.
        drop(table);
        NSApplication::sharedApplication(self.mtm()).postEvent_atStart(&up, true);
        unsafe {
            let _: () = msg_send![receiver,mouseDown:&*down];
        }
        Ok(())
    }
}
