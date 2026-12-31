//! Main-owned AppKit service adapter, shared by GUI and headless entrypoints.
use objc2::{rc::{autoreleasepool, Retained}, MainThreadMarker};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString, NSRunningApplication};
use ruycast_native::{clipboard_pace::Pace, main_services, profile::ProfilePaths};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Timer callbacks only mark work and wake the source. The source retires the
/// completed timer and rearms outside its callback stack, including common modes.
pub struct ClipboardMonitor {
    main:crate::native_thread_boundary::MainThreadState,
    clipboard:Rc<Clipboard>,
    port:ruycast_native::clipboard_history::CapturePort,
    events:mpsc::SyncSender<ruycast_native::control::HostEvent>,
    due:Rc<std::cell::Cell<bool>>,
    timer:Option<crate::main_loop::Timer>,
    wake:Option<Arc<dyn Fn()+Send+Sync>>,
    /// Sees ⌘C in other apps, only while Join Copies is on.
    keys:Option<CopyKeys>,
    /// Gives the app time for its second copy.
    settle:Option<crate::main_loop::Timer>,
    settled:Rc<std::cell::Cell<bool>>,
    tries:u8,
}
#[link(name="ApplicationServices",kind="framework")]
unsafe extern "C" {fn AXIsProcessTrusted()->u8;}
fn uptime()->f64{objc2_foundation::NSProcessInfo::processInfo().systemUptime()}
/// A passive monitor: macOS hands it key presses in other apps, never those in
/// a password field. Everything but ⌘C is dropped at once.
struct CopyKeys(Retained<objc2::runtime::AnyObject>);
impl CopyKeys {
    fn new(clipboard:&Rc<Clipboard>,wake:Arc<dyn Fn()+Send+Sync>)->Option<Self>{
        use objc2_app_kit::{NSEvent,NSEventMask,NSEventModifierFlags as Flags};
        let clipboard=Rc::downgrade(clipboard);
        let block=block2::RcBlock::new(move|event:std::ptr::NonNull<NSEvent>|{
            if MainThreadMarker::new().is_none(){return}
            // AppKit owns this event for the callback's duration.
            let event=unsafe{event.as_ref()};
            let held=event.modifierFlags()&(Flags::Command|Flags::Shift|Flags::Control|Flags::Option);
            if held!=Flags::Command||event.isARepeat(){return}
            // On a keyboard without Latin letters ⌘C is the key where C is.
            const C:u16=8;
            let copies=event.charactersIgnoringModifiers().is_some_and(|key|{let key=key.to_string();key.eq_ignore_ascii_case("c")||!key.is_ascii()&&event.keyCode()==C});
            if !copies{return}
            if let Some(clipboard)=clipboard.upgrade(){
                let app=clipboard.front().map_or(0,|app|app.processIdentifier());
                if clipboard.joining.borrow_mut().pressed(event.timestamp(),app,clipboard.count()){wake();}
            }
        });
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown,&block).map(Self)
    }
}
impl Drop for CopyKeys {fn drop(&mut self){unsafe{objc2_app_kit::NSEvent::removeMonitor(&self.0);}}}
impl ClipboardMonitor {
    pub fn new(main:MainThreadMarker,clipboard:Rc<Clipboard>,port:ruycast_native::clipboard_history::CapturePort,events:mpsc::SyncSender<ruycast_native::control::HostEvent>)->Self{
        Self{main:crate::native_thread_boundary::MainThreadState::new(main),clipboard,port,events,due:Rc::new(std::cell::Cell::new(false)),timer:None,wake:None,keys:None,settle:None,settled:Default::default(),tries:0}
    }
    pub fn start(&mut self,wake:Arc<dyn Fn()+Send+Sync>)->Result<(),String>{
        self.wake=Some(wake.clone());
        // Attached before the first look at the policy, so no switch is missed.
        self.port.on_switch(Some(wake));
        self.pump()
    }
    fn arm(&mut self)->Result<(),String>{
        let due=self.due.clone();let wake=self.wake.clone().ok_or("Clipboard observer source unavailable.")?;
        let seconds=self.clipboard.pace().seconds();
        self.timer=Some(crate::main_loop::Timer::new_common(self.main.marker(),seconds,move||{due.set(true);wake();})?.tolerant(seconds));Ok(())
    }
    pub fn pump(&mut self)->Result<(),String>{
        let Some(wake)=&self.wake else{return Ok(())};
        if self.clipboard.switched_app.borrow().is_none(){
            let due=self.due.clone();let wake=wake.clone();
            *self.clipboard.switched_app.borrow_mut()=Some(Rc::new(move||{due.set(true);wake();}));
        }
        if let Some((text,piece))=self.port.take_put_back(){self.clipboard.put_back(&text,&piece);}
        if !self.port.wanted(){
            self.leave_copies();
            self.timer.take();self.due.set(false);
            self.clipboard.last_look(&self.port,&self.events);
            return Ok(())
        }
        let asked=self.port.take_asked();
        if self.due.replace(false)||asked||self.timer.is_none()||self.clipboard.recording.get()!=self.port.switches().0.count{
            self.timer.take();self.clipboard.poll(&self.port,&self.events);self.arm()?;
        }
        if self.port.policy().is_some_and(|policy|joins(&policy)){self.join_copies()}else{self.leave_copies();Ok(())}
    }
    fn leave_copies(&mut self){
        self.keys.take();self.settle.take();self.settled.set(false);self.clipboard.joining.borrow_mut().forget();
    }
    fn join_copies(&mut self)->Result<(),String>{
        let Some(wake)=self.wake.clone()else{return Ok(())};
        // Without Accessibility macOS would ask for another permission here.
        // Fixtures name their presses themselves.
        // A monitor from before the permission was taken away stays deaf.
        if self.clipboard.fixture{}else if unsafe{AXIsProcessTrusted()==0}{self.keys.take();}
        else if self.keys.is_none(){self.keys=CopyKeys::new(&self.clipboard,wake.clone());}
        if !self.clipboard.joining.borrow().waiting(){self.settle.take();self.settled.set(false);return Ok(())}
        let pause=if self.settle.is_none(){self.tries=6;ruycast_native::clipboard_join::SETTLE}
        else if !self.settled.replace(false){return Ok(())}
        else{
            self.settle.take();self.tries-=1;
            if self.clipboard.finish_join(&self.port,&self.events,self.tries==0)||self.tries==0{self.clipboard.joining.borrow_mut().done();return Ok(())}
            0.1
        };
        let settled=self.settled.clone();
        self.settle=Some(crate::main_loop::Timer::new_common(self.main.marker(),pause,move||{settled.set(true);wake();})?);
        Ok(())
    }
    pub fn stop(&mut self){self.leave_copies();self.timer.take();self.wake=None;self.due.set(false);self.port.on_switch(None);self.clipboard.switched_app.borrow_mut().take();}
}
impl Drop for ClipboardMonitor {fn drop(&mut self){self.stop();}}

#[cfg(feature="test-tools")]
pub fn shared_fixture_board()->Option<objc2::rc::Retained<NSPasteboard>>{unsafe{let symbol=libc::dlsym(libc::RTLD_DEFAULT,c"ruycast_clipboard_history_fixture_board".as_ptr());if symbol.is_null(){return None}let provider:unsafe extern "C" fn()->*mut NSPasteboard=std::mem::transmute(symbol);let board=objc2::rc::Retained::retain(provider())?;if !board.name().to_string().starts_with("ruycast-clipboard-history-fixture-"){return None}Some(board)}}
fn joins(policy:&ruycast_native::clipboard_history::Policy)->bool{policy.settings.join_copies==Some(true)}
pub struct Clipboard {
    joining:std::cell::RefCell<ruycast_native::clipboard_join::Joining>,
    attribution_uncertain:std::cell::Cell<bool>,
    /// Asks the monitor for a look, right after an app switch.
    switched_app:std::cell::RefCell<Option<Rc<dyn Fn()>>>,
    /// A copy found at that switch, with the app that was in front until then.
    left:std::cell::RefCell<Option<(isize,Retained<NSRunningApplication>)>>,
    /// The app of `observation`.
    in_front:std::cell::RefCell<Option<Retained<NSRunningApplication>>>,
    /// The app that came forward, until the first look after it.
    arriving:std::cell::Cell<Option<i32>>,
    looked:std::cell::Cell<Option<Instant>>,
    presence:ruycast_native::clipboard_pace::Presence,
    /// The recording period the observation belongs to.
    recording:std::cell::Cell<u64>,
    observation: std::cell::RefCell<(Option<isize>,Option<i32>)>,
    history_board: std::cell::RefCell<Option<objc2::rc::Retained<NSPasteboard>>>,
    _main: crate::native_thread_boundary::MainThreadState,
    fixture: bool,
    own_write: Rc<ruycast_native::clipboard_ownership::OwnWrites>,
    #[cfg(feature = "test-tools")]
    home: std::path::PathBuf,
}
impl Clipboard {
    pub fn new(
        main: MainThreadMarker,
        paths: &ProfilePaths,
        fixture: bool,
    ) -> Result<Self, String> {
        if fixture {
            #[cfg(feature = "test-tools")]
            {
                ruycast_native::applications::fixture_roots(paths)?;
            }
            #[cfg(not(feature = "test-tools"))]
            {
                return Err("Clipboard fixtures require test tools.".into());
            }
        }
        #[cfg(not(feature = "test-tools"))]
        let _ = paths;
        Ok(Self {
            attribution_uncertain:std::cell::Cell::new(false),
            joining: Default::default(),
            switched_app: Default::default(),
            left: Default::default(),
            in_front: Default::default(),
            arriving: Default::default(),
            looked: Default::default(),
            presence: Default::default(),
            recording: Default::default(),
            observation: Default::default(),
            history_board: Default::default(),
            _main: crate::native_thread_boundary::MainThreadState::new(main),
            fixture,
            own_write: Rc::new(ruycast_native::clipboard_ownership::OwnWrites::default()),
            #[cfg(feature = "test-tools")]
            home: paths.home.clone(),
        })
    }
    fn new_history_board(&self)->objc2::rc::Retained<NSPasteboard>{
        if self.fixture {
            #[cfg(feature="test-tools")]
            if let Some(board)=shared_fixture_board(){return board}
            NSPasteboard::pasteboardWithUniqueName()
        }else{NSPasteboard::generalPasteboard()}
    }
    pub fn watch(self:&Rc<Self>)->ruycast_native::workspace_activation::Watch {
        let center=if self.fixture{objc2_foundation::NSNotificationCenter::new()}else{objc2_app_kit::NSWorkspace::sharedWorkspace().notificationCenter()};
        let weak=Rc::downgrade(self);let failed=Rc::downgrade(self);
        ruycast_native::workspace_activation::Watch::new(self._main.marker(),center,Rc::new(||Some(1)),Rc::new(move|event|{if let Some(owner)=weak.upgrade(){owner.app_switched(event.application().map(|app|app.processIdentifier()));}}),Rc::new(move||{if let Some(owner)=failed.upgrade(){owner.attribution_uncertain.set(true);}}))
    }
    /// A copy and an app switch can both fall between two looks. No other app
    /// came forward since the last look, so what is new was copied in the app
    /// in front then. After a longer silence, such as a busy main thread, that
    /// is no longer certain and the copy is left alone.
    fn app_switched(&self,arriving:Option<i32>){
        let recent=self.looked.get().is_some_and(|at|at.elapsed()<Duration::from_secs(1));
        if recent&&!self.attribution_uncertain.get(){
            let (count,_)=*self.observation.borrow();
            let now=self.history_board.borrow().as_ref().map(|board|board.changeCount());
            if let (Some(now),true,Some(app))=(now,count.is_some()&&count!=now,self.in_front.borrow().clone()){*self.left.borrow_mut()=Some((now,app));}
        }
        self.arriving.set(arriving);
        self.attribution_uncertain.set(true);
        let look=self.switched_app.borrow().clone();if let Some(look)=look{look();}
    }
    /// Fixtures never ask about the real user; they name the pace they need.
    fn pace(&self)->Pace{
        if !self.fixture{return self.presence.pace()}
        if std::env::var("RUYCAST_NATIVE_TEST_CLIPBOARD_PACE").as_deref()==Ok("away"){Pace::Away}else{Pace::Active}
    }
    /// Main-only bounded snapshot. Hidden tests must own their board and source;
    /// they never consult the real foreground process or the general pasteboard.
    pub fn poll(&self,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>){
        self.look(port,events,||self.front(),false);
    }
    fn front(&self)->Option<Retained<NSRunningApplication>>{
        if self.fixture{None}else{objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication()}
    }
    /// Once, right after a pause began, for what was copied just before it.
    fn last_look(&self,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>){
        let (switches,_)=port.switches();
        if switches.count==self.recording.get(){return}
        if switches.count==self.recording.get()+1&&switches.last.is_some_and(|at|at.elapsed()<ruycast_native::clipboard_history::LAST_LOOK){
            self.look(port,events,||self.front(),true);
        }
        self.recording.set(switches.count);
    }
    #[cfg(feature="test-tools")]
    fn poll_with_application(&self,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>,application:impl Fn()->Option<Retained<NSRunningApplication>>){
        self.look(port,events,application,false);
    }
    fn look(&self,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>,application:impl Fn()->Option<Retained<NSRunningApplication>>,last:bool){
        use ruycast_native::clipboard_history::{Payload,Policy,Capture};
        let taken=Instant::now();
        let refused=|policy:&Policy|!policy.settings.enabled||policy.paused&&!last;
        let (switches,Some(policy))=port.switches() else{return};
        if refused(&policy){return}
        if !last&&self.recording.replace(switches.count)!=switches.count{
            // Copied while nothing was recorded: only note where the clipboard
            // stands, however short the pause was.
            *self.observation.borrow_mut()=(None,None);self.left.borrow_mut().take();self.joining.borrow_mut().forget();
        }
        if port.admission_busy()||self.own_write.active(){return}
        if self.fixture {
            #[cfg(feature="test-tools")]
            if std::env::var("RUYCAST_NATIVE_TEST_CLIPBOARD").as_deref()!=Ok("named")||!ruycast_native::workspace::fixture_installed(&self.home){return}
            #[cfg(not(feature="test-tools"))]
            return;
        }
        let board=self.history_board.borrow_mut().get_or_insert_with(||self.new_history_board()).clone();
        let count=board.changeCount();let mut observed=self.observation.borrow_mut();
        self.looked.set(Some(taken));
        // Settle activation uncertainty once, but unchanged ordinary polls need
        // neither foreground attribution nor clipboard payload reads.
        if observed.0==Some(count)&&!self.attribution_uncertain.get(){return}
        let front=application();
        let front_pid=front.as_ref().map(|a|a.processIdentifier());
        let old_app=self.in_front.replace(front.clone());
        let left=self.left.take().filter(|(copied,_)|*copied==count);
        // Right after a switch macOS can still name the previous app.
        let arriving=self.arriving.take();
        let uncertain=self.attribution_uncertain.replace(arriving.is_some()&&arriving!=front_pid);
        let joins=joins(&policy);
        if joins{self.joining.borrow_mut().saw(count,uptime(),None);}
        let previous=observed.0.replace(count);let old_pid=std::mem::replace(&mut observed.1,front_pid);
        if left.is_none()&&(uncertain||old_pid!=front_pid)||previous.is_none()||previous==Some(count)||!self.own_write.allows_capture(count){return}
        if marked_private(&board){return}
        let named=|app:&Option<Retained<NSRunningApplication>>|app.as_ref().and_then(|a|a.bundleIdentifier()).map(|s|s.to_string());
        // An excluded app now in front could have copied this itself.
        if left.is_some()&&named(&front).is_some_and(|app|policy.settings.excluded_apps.contains(&app)){return}
        let app=left.as_ref().map(|(_,app)|app.clone()).or(front);
        let source=named(&app).unwrap_or_else(||if self.fixture{"fixture".into()}else{"unknown".into()});
        if policy.settings.excluded_apps.contains(&source){return}
        let Some(lease)=port.acquire()else{observed.0=previous;observed.1=old_pid;*self.in_front.borrow_mut()=old_app;*self.left.borrow_mut()=left;return};
        // The first policy clone may precede a complete settings adoption.
        // The admitted lease now excludes the next writer's metadata phase.
        let (now,Some(policy))=port.switches()else{return};
        if now.count!=switches.count||refused(&policy)||policy.settings.excluded_apps.contains(&source){return}
        let payload=(||->Result<Option<Payload>,String>{
            use objc2::{ClassType,runtime::AnyObject};
            use objc2_foundation::{NSArray,NSDictionary,NSNumber,NSURL};
            let classes=NSArray::from_slice(&[NSURL::class()]);
            let only_files=NSNumber::numberWithBool(true);
            let options=NSDictionary::<objc2_foundation::NSString,AnyObject>::from_slices(&[unsafe{objc2_app_kit::NSPasteboardURLReadingFileURLsOnlyKey}],&[only_files.as_ref()]);
            let mut urls=vec![];
            if let Some(values)=unsafe{board.readObjectsForClasses_options(&classes,Some(&options))}{
                if values.count()>1000{return Err("Clipboard file list exceeds the supported size.".into())}
                for value in values {let url=value.downcast::<NSURL>().map_err(|_|"Invalid clipboard file reference.")?;let raw=url.absoluteString().ok_or("Invalid clipboard file reference.")?;if raw.length()>16384{return Err("Clipboard file list exceeds the supported size.".into())}urls.push(ruycast_native::native_text::repaired(&raw));}
            }
            if !urls.is_empty(){ruycast_native::clipboard_history::validate_files(&urls)?;return Ok(Some(Payload::Files(urls)))}
            for kind in ["public.png","public.tiff"] {if let Some(data)=board.dataForType(&objc2_foundation::NSString::from_str(kind)){if data.is_empty()||data.length()>policy.settings.max_asset_bytes.unwrap_or(15_000_000){return Err("Clipboard image exceeds its storage limit.".into())}return Ok(Some(Payload::Image(data.to_vec())))}}
            Ok(board.stringForType(unsafe{NSPasteboardTypeString}).filter(|s|s.length()<=policy.settings.max_text_bytes).map(|s|ruycast_native::native_text::repaired(&s)).filter(|s|!s.is_empty()&&s.len()<=policy.settings.max_text_bytes).map(Payload::Text))
        })();
        let moved=left.is_none()&&application().map(|a|a.processIdentifier())!=front_pid;
        if board.changeCount()!=count||moved{return}
        match payload {
            Ok(Some(payload))=>{
                if let (true,Payload::Text(text))=(joins,&payload){self.joining.borrow_mut().saw(count,uptime(),Some(ruycast_native::clipboard_join::Copied{text:text.clone(),app:app.as_ref().map_or(0,|app|app.processIdentifier()),source:source.clone()}));}
                let _=events.try_send(ruycast_native::control::HostEvent::ClipboardCapture(Capture{payload,source,at:ruycast_native::clipboard_history::now(),taken,_lease:lease}));},
            Err(error)=>{let _=events.try_send(ruycast_native::control::HostEvent::ClipboardCaptureError(error));},
            Ok(None)=>{}
        }
    }
    /// Where the clipboard stands.
    fn count(&self)->isize{self.history_board.borrow().as_ref().map_or(0,|board|board.changeCount())}
    /// Joins the copy of two presses with the one before them. False when the
    /// newest copy could not be looked at yet.
    fn finish_join(&self,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>,last_try:bool)->bool{
        use ruycast_native::clipboard_join::Outcome;
        self.poll(port,events);
        if self.own_write.active(){return false}
        let Some(board)=self.history_board.borrow().clone()else{return true};
        let Some(policy)=port.policy().filter(|policy|policy.settings.enabled&&!policy.paused&&joins(policy))else{return true};
        let outcome=self.joining.borrow().outcome(board.changeCount(),policy.settings.max_text_bytes,last_try);
        let joined=match outcome{Outcome::Later=>return false,Outcome::Nothing=>return true,Outcome::Join(joined)=>joined};
        if self.write_own(&board,&joined.text){let _=events.try_send(ruycast_native::control::HostEvent::ClipboardJoined(joined));}
        true
    }
    fn write_own(&self,board:&NSPasteboard,text:&str)->bool{
        let payload=ruycast_native::clipboard_history::Payload::Text(text.into());
        let Some(item)=ruycast_native::snippet_clipboard::PreparedItem::history(self._main.marker(),&payload)else{return false};
        let Some(_writing)=self.own_write.begin()else{return false};
        board.clearContents();
        let written=item.write_to(board);
        let count=board.changeCount();
        self.own_write.set(Some(count));
        // A third piece can follow.
        self.joining.borrow_mut().saw(count,uptime(),written.then(||ruycast_native::clipboard_join::Copied{text:text.into(),app:0,source:String::new()}));
        written
    }
    fn put_back(&self,text:&str,piece:&str){
        let Some(board)=self.history_board.borrow().clone()else{return};
        if self.own_write.active(){return}
        let now=board.stringForType(unsafe{NSPasteboardTypeString}).map(|now|ruycast_native::native_text::repaired(&now));
        if now.as_deref()==Some(text){self.write_own(&board,piece);}
    }
    #[cfg(feature="test-tools")]
    pub fn fixture(&self,value:&serde_json::Value,port:&ruycast_native::clipboard_history::CapturePort,events:&mpsc::SyncSender<ruycast_native::control::HostEvent>)->Result<serde_json::Value,String>{
        if !self.fixture||std::env::var("RUYCAST_NATIVE_TEST_CLIPBOARD").as_deref()!=Ok("named")||!ruycast_native::workspace::fixture_installed(&self.home){return Err("Owned clipboard fixture boundary required.".into())}
        if value["checkPerformancePoll"]==true{check_owned_poll(&self.home)?;return Ok(serde_json::json!({"ok":true,"ownedPerformancePoll":true}))}
        if value["pressCopy"] == true {
            let second=self.joining.borrow_mut().pressed(uptime(),0,self.count());
            if second{port.look_now();}
            return Ok(serde_json::json!({"second":second}));
        }
        if value["readHistoryText"] == true {
            let board = self
                .history_board
                .borrow()
                .clone()
                .ok_or("Owned capture board unavailable.")?;
            let text = board
                .stringForType(unsafe { NSPasteboardTypeString })
                .map(|value| ruycast_native::native_text::repaired(&value));
            return Ok(serde_json::json!({"namedBoard": true, "text": text}));
        }
        if value["clearBoard"]==true {
            let board=shared_fixture_board().ok_or("Owned named clipboard board unavailable.")?;
            board.clearContents();
            return Ok(serde_json::json!({"cleared":true}));
        }
        if value["readCopiedFileURLs"]==true {
            use objc2::{ClassType,runtime::AnyObject};
            use objc2_foundation::{NSArray,NSDictionary,NSNumber,NSURL};
            let board=shared_fixture_board().ok_or("Owned named copy board unavailable.")?;
            let classes=NSArray::from_slice(&[NSURL::class()]);
            let only_files=NSNumber::numberWithBool(true);
            let options=NSDictionary::<objc2_foundation::NSString,AnyObject>::from_slices(&[unsafe{objc2_app_kit::NSPasteboardURLReadingFileURLsOnlyKey}],&[only_files.as_ref()]);
            let mut urls=vec![];
            if let Some(values)=unsafe{board.readObjectsForClasses_options(&classes,Some(&options))} {
                for value in values {
                    let url=value.downcast::<NSURL>().map_err(|_|"Invalid copied file URL.")?;
                    urls.push(url.absoluteString().ok_or("Copied file URL has no absolute string.")?.to_string());
                }
            }
            return Ok(serde_json::json!({"fileURLs":urls}));
        }
        if value["readCopiedPNG"] == true {
            let board = shared_fixture_board().ok_or("Owned named copy board unavailable.")?;
            let png = board.dataForType(&objc2_foundation::NSString::from_str("public.png"));
            return Ok(serde_json::json!({"png": png.map(|data| data.to_vec())}));
        }
        if value["readCopiedText"] == true {
            let board = shared_fixture_board().ok_or("Owned named copy board unavailable.")?;
            let text = board
                .stringForType(unsafe { NSPasteboardTypeString })
                .map(|value| ruycast_native::native_text::repaired(&value));
            return Ok(serde_json::json!({"text": text}));
        }
        if let Some(operation)=value["creationBoard"].as_str(){
            if std::env::var("RUYCAST_NATIVE_TEST_CREATION_BOARD").as_deref()!=Ok("shared"){return Err("Explicit shared creation board fixture required.".into())}
            if !["read","clear","nontext"].contains(&operation){return Err("Unknown owned creation board operation.".into())}
            let board=self.creation_fixture_board();
            if operation!="read"{board.clearContents();}
            let binary_type=objc2_foundation::NSString::from_str("org.example.quicklink-fixture");
            if operation=="nontext"&&!board.setData_forType(Some(&objc2_foundation::NSData::with_bytes(&[0,1,2])),&binary_type){return Err("Owned nontext board write failed.".into())}
            return Ok(serde_json::json!({"namedBoard":true,"name":board.name().to_string(),"count":board.changeCount(),"text":board.stringForType(unsafe{NSPasteboardTypeString}).map(|s|ruycast_native::native_text::repaired(&s)),"types":board.types().map(|types|types.iter().map(|s|s.to_string()).collect::<Vec<_>>()).unwrap_or_default(),"nontextData":board.dataForType(&binary_type).map(|data|data.to_vec())}));
        }
        let board=self.history_board.borrow_mut().get_or_insert_with(||self.new_history_board()).clone();
        self.poll(port,events);
        let payload:ruycast_native::clipboard_history::Payload=serde_json::from_value(value["payload"].clone()).map_err(|e|e.to_string())?;
        let item=ruycast_native::snippet_clipboard::PreparedItem::history(self._main.marker(),&payload).ok_or("Owned fixture item invalid.")?;
        board.clearContents();if !item.write_to(&board){return Err("Owned fixture write failed.".into())}
        if let Some(private)=value["private"].as_str(){if !["org.nspasteboard.ConcealedType","org.nspasteboard.TransientType","org.nspasteboard.AutoGeneratedType"].contains(&private){return Err("Unknown fixture private type.".into())}board.setString_forType(&objc2_foundation::NSString::from_str("1"),&objc2_foundation::NSString::from_str(private));}
        if value["own"]==true{self.own_write.set(Some(board.changeCount()));}
        if value["activation"]==true{self.attribution_uncertain.set(true);}
        let before=board.changeCount();if value["defer"]!=true{self.poll(port,events);}Ok(serde_json::json!({"namedBoard":true,"count":before,"busy":port.busy.load(std::sync::atomic::Ordering::Acquire)}))
    }
    #[cfg(feature="test-tools")]
    fn creation_fixture_board(&self)->objc2::rc::Retained<NSPasteboard>{
        let cached=self.history_board.borrow().clone();
        if let Some(board)=cached{return board}
        let board=self.new_history_board();
        self.history_board.replace(Some(board.clone()));
        board
    }
    pub fn own_writes(&self) -> Rc<ruycast_native::clipboard_ownership::OwnWrites> {
        self.own_write.clone()
    }
    pub fn read(&self) -> Result<Option<String>, String> {
        self.read_with(read_board, "clipboard-read")
    }
    pub fn prefill(&self) -> Result<Option<String>, String> {
        self.read_with(
            |board| {
                Ok((!marked_private(board)).then(|| ruycast_native::creation::prefill(board)).flatten())
            },
            "creation-prefill-read",
        )
    }
    fn read_with(
        &self,
        reader: impl Fn(&NSPasteboard) -> Result<Option<String>, String>,
        marker: &str,
    ) -> Result<Option<String>, String> {
        #[cfg(not(feature = "test-tools"))]
        let _ = marker;
        autoreleasepool(|_| {
            if self.fixture {
                #[cfg(feature = "test-tools")]
                {
                    if std::env::var("RUYCAST_NATIVE_TEST_CLIPBOARD").as_deref() != Ok("named")
                        || !ruycast_native::workspace::fixture_installed(&self.home)
                    {
                        return Err("Clipboard fixture boundary is not available; general pasteboard access is disabled.".into());
                    }
                    if std::env::var("RUYCAST_NATIVE_TEST_CREATION_BOARD").as_deref()==Ok("shared") {
                        let board=self.creation_fixture_board();
                        let result=reader(&board);
                        std::fs::write(self.home.join(marker),b"own-shared-named-main-thread\n").map_err(|e|e.to_string())?;
                        return result;
                    }
                    // An actual private named AppKit pasteboard; never fall
                    // back to the user's general pasteboard, even if empty.
                    let board = NSPasteboard::pasteboardWithUniqueName();
                    board.clearContents();
                    struct Release<'a>(&'a NSPasteboard);
                    impl Drop for Release<'_> {
                        fn drop(&mut self) {
                            // SDK NSPasteboard.h declares this selector; generated
                            // bindings omit the legacy oneway method.
                            unsafe {
                                let _: () = objc2::msg_send![self.0, releaseGlobally];
                            }
                        }
                    }
                    let _release = Release(&board);
                    if let Ok(text) = std::env::var("RUYCAST_NATIVE_TEST_CLIPBOARD_TEXT") {
                        if text.len() > 1_048_576 {
                            return Err("Clipboard text exceeds the supported size.".into());
                        }
                        if !board.setString_forType(
                            &objc2_foundation::NSString::from_str(&text),
                            unsafe { NSPasteboardTypeString },
                        ) {
                            return Err("Could not prepare own named pasteboard fixture.".into());
                        }
                    }
                    let result = reader(&board);
                    std::fs::write(self.home.join(marker), b"own-named-main-thread\n")
                        .map_err(|e| e.to_string())?;
                    return result;
                }
                #[cfg(not(feature = "test-tools"))]
                return Err("Clipboard fixture is unavailable.".into());
            }
            // Production ignores all test injection variables.
            reader(&NSPasteboard::generalPasteboard())
        })
    }
}
fn marked_private(board: &NSPasteboard) -> bool {
    board.types().is_some_and(|types| types.iter().any(|kind| ruycast_native::clipboard_history::PRIVATE_TYPES.contains(&kind.to_string().as_str())))
}
fn read_board(board: &NSPasteboard) -> Result<Option<String>, String> {
    let Some(text) = board.stringForType(unsafe { NSPasteboardTypeString }) else {
        return Ok(None);
    };
    let text = ruycast_native::native_text::repaired(&text);
    Ok(Some(text))
}

/// Actual production reader/prefill functions, exclusively an own named board.
/// Fault provider symbols are required before native board creation.
#[cfg(feature = "test-tools")]
pub fn check_owned_clipboard(reader: &str, mode: &str) -> Result<serde_json::Value, String> {
    let _main = MainThreadMarker::new().ok_or("Main fixture required")?;
    let mode: i32 = mode.parse().map_err(|_| "Own mode required")?;
    if !(0..=17).contains(&mode) || !matches!(reader, "read" | "prefill") {
        return Err("Unknown own clipboard case".into());
    }
    unsafe fn symbol<T: Copy>(name: &std::ffi::CStr) -> Result<T, String> {
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        if ptr.is_null() {
            return Err("Complete owned clipboard provider required".into());
        }
        assert_eq!(
            std::mem::size_of::<T>(),
            std::mem::size_of::<*mut libc::c_void>()
        );
        Ok(unsafe { std::mem::transmute_copy(&ptr) })
    }
    let guard: unsafe extern "C" fn() -> bool =
        unsafe { symbol(c"ruycast_owned_board_general_guard")? };
    let attach: unsafe extern "C" fn(*const NSPasteboard, i32) -> bool =
        unsafe { symbol(c"ruycast_owned_board_attach")? };
    let detach: unsafe extern "C" fn() = unsafe { symbol(c"ruycast_owned_board_detach")? };
    if !unsafe { guard() } {
        return Err("General clipboard abortguard required".into());
    }
    autoreleasepool(|_| {
        let board = NSPasteboard::pasteboardWithUniqueName();
        struct Release<'a> {
            board: &'a NSPasteboard,
            detach: unsafe extern "C" fn(),
        }
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                unsafe {
                    (self.detach)();
                }
                self.board.clearContents();
                unsafe {
                    let _: () = objc2::msg_send![self.board, releaseGlobally];
                }
            }
        }
        let _release = Release {
            board: &board,
            detach,
        };
        board.clearContents();
        assert!(board.setString_forType(
            &objc2_foundation::NSString::from_str("OWN ORIGINAL"),
            unsafe { NSPasteboardTypeString }
        ));
        if !unsafe { attach(&*board, mode) } {
            return Err("Own provider attach failed".into());
        }
        let value = if reader == "read" {
            read_board(&board)?
        } else {
            ruycast_native::creation::prefill(&board)
        };
        unsafe {
            detach();
        }
        let restored = read_board(&board)? == Some("OWN ORIGINAL".into());
        Ok(
            serde_json::json!({"ok":true,"value":value,"restored":restored,"generalBoardAbortGuard":true}),
        )
    })
}

/// The headless owner runs on a worker too. Main waits in CF with no periodic
/// timer; service submissions and final owner completion are its wake sources.
pub fn headless(paths: ProfilePaths, fixture: bool) -> Result<serde_json::Value, String> {
    use objc2_core_foundation::{kCFRunLoopDefaultMode, CFRunLoop};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let main = MainThreadMarker::new().ok_or("Native services require the main thread")?;
    let clipboard = Clipboard::new(main, &paths, fixture)?;
    let (client, services) = main_services::channel();
    services.system.fixture(fixture);
    let paste_client = client.paste();
    let mut paste = crate::native_paste::Service::new(
        main,
        &paths,
        true,
        fixture,
        Arc::new(move || paste_client.notify()),
        clipboard.own_writes(),
    );
    let (tx, rx) = mpsc::sync_channel(32);
    let background_events = tx.clone();
    let background = Rc::new(RefCell::new(crate::native_background::Owner::new(
        main,
        client.background.clone(),
        None,
        (!fixture).then(|| paths.clone()),
        Arc::new(move || {
            let _ = background_events.try_send(ruycast_native::control::HostEvent::UiWake);
        }),
    )));
    let source_background = background.clone();
    let (finish, finished) = mpsc::sync_channel(1);
    let done = Rc::new(Cell::new(false));
    let observed = done.clone();
    let outcome = Rc::new(RefCell::new(None));
    let output = outcome.clone();
    let source = crate::main_loop::Source::new(
        main,
        move || {
            source_background.borrow_mut().pump();
            services.drain_with_prefill(
                || clipboard.read(),
                |_| Err("No native window is available.".into()),
                || clipboard.prefill(),
            );
            if let Err(error) = paste.pump(services.take_pastes(), |_| {
                Err("No native window is available.".into())
            }) {
                paste.stop();
                panic!("{error}");
            }
            if let Ok(result) = finished.try_recv() {
                source_background.borrow_mut().stop();
                paste.stop();
                observed.set(true);
                *output.borrow_mut() = Some(result);
            }
        },
        || {},
    )?;
    let signal = source.signal();
    // Attach before starting workers so neither startup nor a quick exit can
    // lose its wake. Client and server share only the thread-safe signal.
    let wake_signal = signal.clone();
    client.attach_wake(Arc::new(move || wake_signal.wake()));
    let background_signal = signal.clone();
    background.borrow_mut().start(Arc::new(move || background_signal.wake()));
    let stop = tx.clone();
    let worker = crate::native_thread_boundary::spawn_runtime(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ruycast_native::runtime::run_with_services(
                    paths,
                    tx,
                    rx,
                    None,
                    fixture,
                    Some(client),
                )
            }))
            .unwrap_or_else(|_| Err("Rust runtime worker failed.".into()));
            let _ = finish.send(result);
            signal.wake();
        })
        .map_err(|e| e.to_string())?;
    while !done.get() && !source.failed() {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 1.0e12, true);
    }
    if source.failed() {
        let _ = stop.send(ruycast_native::control::HostEvent::ServerStopped);
    }
    worker
        .join()
        .map_err(|_| "Rust runtime worker failed.".to_string())?;
    if source.failed() {
        return Err("Main-thread service callback failed.".into());
    }
    let result = outcome
        .borrow_mut()
        .take()
        .ok_or("Missing runtime outcome")?;
    result
}

impl Drop for Clipboard {fn drop(&mut self){if self.fixture {if let Some(board)=self.history_board.get_mut().take(){unsafe{let _:()=objc2::msg_send![&*board,releaseGlobally];}}}}}

#[cfg(feature="test-tools")]
pub fn check_owned_poll(root:&std::path::Path)->Result<(),String>{
    use std::cell::{Cell,RefCell};
    use objc2_foundation::NSString;
    let main=MainThreadMarker::new().ok_or("Owned polling test requires the real main thread")?;
    if !root.is_absolute()||!ruycast_native::workspace::fixture_installed(root){return Err("Explicit attested owned root required".into())}
    let board=NSPasteboard::pasteboardWithUniqueName();
    let clipboard=Clipboard{attribution_uncertain:Cell::new(false),switched_app:Default::default(),left:Default::default(),in_front:Default::default(),arriving:Default::default(),joining:Default::default(),looked:Default::default(),presence:Default::default(),recording:Default::default(),observation:Default::default(),history_board:RefCell::new(Some(board.clone())),_main:crate::native_thread_boundary::MainThreadState::new(main),fixture:true,own_write:Rc::new(Default::default()),home:root.into()};
    let default:serde_json::Value=serde_json::from_str(include_str!("../../config/default.json")).map_err(|e|e.to_string())?;
    let settings=serde_json::from_value(default["clipboard"].clone()).map_err(|e|e.to_string())?;
    let port=ruycast_native::clipboard_history::CapturePort::default();port.publish(&settings,false);
    let (tx,rx)=mpsc::sync_channel(8);
    let reads=Cell::new(0usize);
    let application=||{reads.set(reads.get()+1);Some(objc2_app_kit::NSRunningApplication::currentApplication())};
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own initial"),unsafe{NSPasteboardTypeString}));
    clipboard.poll_with_application(&port,&tx,application);assert!(!port.busy.load(std::sync::atomic::Ordering::Acquire));
    reads.set(0);for _ in 0..1000{clipboard.poll_with_application(&port,&tx,application)}
    assert_eq!(reads.get(),0,"1000 unchanged production polls must not consult attribution");
    assert!(rx.try_recv().is_err());
    clipboard.attribution_uncertain.set(true);clipboard.poll_with_application(&port,&tx,application);
    assert_eq!(reads.get(),1,"activation uncertainty must settle on unchanged poll");
    clipboard.poll_with_application(&port,&tx,application);assert_eq!(reads.get(),1,"settled attribution repeats work");
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own stable"),unsafe{NSPasteboardTypeString}));
    clipboard.poll_with_application(&port,&tx,application);
    let capture=rx.try_recv().map_err(|_|"Stable owned payload was lost")?;
    match capture {ruycast_native::control::HostEvent::ClipboardCapture(c)=>assert!(matches!(c.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own stable")),_=>return Err("Unexpected own event".into())}
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own uncertain transition"),unsafe{NSPasteboardTypeString}));
    clipboard.attribution_uncertain.set(true);
    clipboard.poll_with_application(&port,&tx,application);
    assert!(!port.admission_busy()&&rx.try_recv().is_err(),"Uncertain changed source must not capture its text");
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own settled again"),unsafe{NSPasteboardTypeString}));
    clipboard.poll_with_application(&port,&tx,application);
    match rx.try_recv().map_err(|_|"Text capture did not resume after uncertain transition")? {ruycast_native::control::HostEvent::ClipboardCapture(c)=>assert!(matches!(c.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own settled again")),_=>return Err("Unexpected own event".into())}
    assert!(!port.busy.load(std::sync::atomic::Ordering::Acquire));
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own before attribution mutation"),unsafe{NSPasteboardTypeString}));
    let mutations=Cell::new(0);clipboard.poll_with_application(&port,&tx,||{mutations.set(mutations.get()+1);if mutations.get()==1{board.clearContents();assert!(board.setString_forType(&NSString::from_str("own after attribution mutation"),unsafe{NSPasteboardTypeString}));}Some(objc2_app_kit::NSRunningApplication::currentApplication())});
    assert!(rx.try_recv().is_err(),"Mutation during attribution was captured");assert!(!port.busy.load(std::sync::atomic::Ordering::Acquire));
    clipboard.poll_with_application(&port,&tx,application);
    let capture=rx.try_recv().map_err(|_|"Next poll lost the changed owned board count")?;
    match capture {ruycast_native::control::HostEvent::ClipboardCapture(c)=>assert!(matches!(c.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own after attribution mutation")),_=>return Err("Unexpected own event".into())}
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own source changed"),unsafe{NSPasteboardTypeString}));
    let source_reads=Cell::new(0);clipboard.poll_with_application(&port,&tx,||{source_reads.set(source_reads.get()+1);if source_reads.get()==1{Some(objc2_app_kit::NSRunningApplication::currentApplication())}else{None}});
    assert_eq!(source_reads.get(),2);assert!(rx.try_recv().is_err(),"Source change during snapshot was accepted");
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own capture admission raced"),unsafe{NSPasteboardTypeString}));
    let prior=*clipboard.observation.borrow();
    clipboard.poll_with_application(&port,&tx,||{port.busy.store(true,std::sync::atomic::Ordering::SeqCst);Some(objc2_app_kit::NSRunningApplication::currentApplication())});
    assert!(rx.try_recv().is_err());assert_eq!(*clipboard.observation.borrow(),prior,"refused admission must preserve the full prior board/source observation");
    port.busy.store(false,std::sync::atomic::Ordering::SeqCst);
    clipboard.poll_with_application(&port,&tx,application);
    match rx.try_recv().map_err(|_|"Next poll lost an admission-refused owned board")? {ruycast_native::control::HostEvent::ClipboardCapture(c)=>assert!(matches!(c.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own capture admission raced")),_=>return Err("Unexpected own event".into())}
    let copy=|text:&str|{board.clearContents();assert!(board.setString_forType(&NSString::from_str(text),unsafe{NSPasteboardTypeString}));};
    let took=|expected:Option<&str>,why:&str|{
        let text=rx.try_recv().ok().map(|event|match event {ruycast_native::control::HostEvent::ClipboardCapture(c)=>match c.payload{ruycast_native::clipboard_history::Payload::Text(text)=>text,_=>"another kind".into()},_=>"another event".into()});
        assert_eq!(text.as_deref(),expected,"{why}");
    };
    let me=objc2_app_kit::NSRunningApplication::currentApplication();
    let own=Some(me.processIdentifier());
    copy("copied, then switched");clipboard.app_switched(own);clipboard.poll_with_application(&port,&tx,application);
    took(Some("copied, then switched"),"a copy followed at once by an app switch");
    copy("busy at the switch");clipboard.app_switched(own);port.busy.store(true,std::sync::atomic::Ordering::SeqCst);
    clipboard.poll_with_application(&port,&tx,application);took(None,"history is busy");
    port.busy.store(false,std::sync::atomic::Ordering::SeqCst);
    clipboard.poll_with_application(&port,&tx,application);took(Some("busy at the switch"),"kept until history is free");
    clipboard.app_switched(own);clipboard.poll_with_application(&port,&tx,application);
    copy("copied after the switch");clipboard.poll_with_application(&port,&tx,application);
    took(Some("copied after the switch"),"the look at the switch settles the new app");
    copy("first");clipboard.app_switched(own);copy("second");clipboard.poll_with_application(&port,&tx,application);
    took(None,"copied by an unknown app after the switch");
    clipboard.looked.set(Instant::now().checked_sub(Duration::from_secs(2)));
    copy("long silence");clipboard.app_switched(own);clipboard.poll_with_application(&port,&tx,application);
    took(None,"too long ago to know the app");
    clipboard.app_switched(Some(1));clipboard.poll_with_application(&port,&tx,application);
    copy("front still names the old app");clipboard.poll_with_application(&port,&tx,application);took(None,"the source is not settled");
    if let Some(bundle)=me.bundleIdentifier(){
        let mut excluding=settings.clone();excluding.excluded_apps=vec![bundle.to_string()];port.publish(&excluding,false);
        copy("an excluded app is in front");clipboard.app_switched(own);clipboard.poll_with_application(&port,&tx,application);took(None,"excluded");
        port.publish(&settings,false);
    }
    copy("settle");clipboard.poll_with_application(&port,&tx,application);let _=rx.try_recv();
    // A pause that began and ended between two looks, such as behind a busy
    // main thread or while the service was stopped.
    port.publish(&settings,true);copy("copied during a short pause");port.publish(&settings,false);
    clipboard.poll_with_application(&port,&tx,application);took(None,"copied during a pause");
    copy("after the pause");clipboard.poll_with_application(&port,&tx,application);took(Some("after the pause"),"recording again");
    port.publish(&settings,true);std::thread::sleep(ruycast_native::clipboard_history::LAST_LOOK);copy("late");
    clipboard.last_look(&port,&tx);took(None,"a last look that came too late");
    for lane in 0..4 {
        port.publish(&settings,false);clipboard.poll_with_application(&port,&tx,application);
        board.clearContents();assert!(board.setString_forType(&NSString::from_str("own policy changed before admission"),unsafe{NSPasteboardTypeString}));
        let mut newer=settings.clone();
        if lane==0{newer.enabled=false;}
        if lane==2{newer.excluded_apps=vec![objc2_app_kit::NSRunningApplication::currentApplication().bundleIdentifier().map(|s|s.to_string()).unwrap_or_else(||"fixture".into())];}
        if lane==3{newer.max_text_bytes=1;}
        clipboard.poll_with_application(&port,&tx,||{port.publish(&newer,lane==1);Some(objc2_app_kit::NSRunningApplication::currentApplication())});
        if rx.try_recv().is_ok(){return Err(format!("New active capture policy was ignored after lease admission, owned lane {lane}"));}
        assert!(!port.busy.load(std::sync::atomic::Ordering::SeqCst));
    }
    port.publish(&settings,false);
    // Keep the actual accepted event and its lease unpublished while the board
    // changes. Persist through the same Store::capture used by the owner loop;
    // the private helper never reads or writes the general pasteboard.
    let history=root.join("owned-poll-history");
    {use std::os::unix::fs::DirBuilderExt;std::fs::DirBuilder::new().mode(0o700).create(&history).map_err(|e|e.to_string())?;}
    let mut store=ruycast_native::clipboard_history::Store::open(&history,&settings)?;
    assert!(store.items.is_empty(),"Owned poll fixture must begin with fresh history");
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own already in flight"),unsafe{NSPasteboardTypeString}));
    clipboard.poll_with_application(&port,&tx,application);
    let accepted=match rx.try_recv().map_err(|_|"Own accepted capture did not enter its real event queue")? {ruycast_native::control::HostEvent::ClipboardCapture(c)=>c,_=>return Err("Unexpected own event".into())};
    assert!(port.admission_busy());
    assert!(matches!(accepted.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own already in flight"));
    board.clearContents();assert!(board.setString_forType(&NSString::from_str("own after in flight"),unsafe{NSPasteboardTypeString}));
    reads.set(0);clipboard.poll_with_application(&port,&tx,application);
    assert_eq!(reads.get(),0,"in-flight poll consulted attribution");
    assert!(rx.try_recv().is_err(),"In-flight poll queued a replacement capture");
    let ruycast_native::clipboard_history::Capture{payload,source,at,_lease,..}=accepted;
    assert!(store.capture(payload,source,at,&settings,||true)?.durable);
    assert!(port.admission_busy(),"Accepted capture retains its lease through persistence");
    assert_eq!(store.items.len(),1);assert_eq!(store.items[0].text,"own already in flight");
    let disk:serde_json::Value=serde_json::from_slice(&std::fs::read(history.join("clipboard.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    assert_eq!(disk,serde_json::to_value(&store.items).map_err(|e|e.to_string())?);
    drop(_lease);assert!(!port.admission_busy());
    clipboard.poll_with_application(&port,&tx,application);
    let next=match rx.try_recv().map_err(|_|"Poll lost the changed board after accepted capture completed")? {ruycast_native::control::HostEvent::ClipboardCapture(c)=>c,_=>return Err("Unexpected own event".into())};
    assert!(matches!(next.payload,ruycast_native::clipboard_history::Payload::Text(ref s) if s=="own after in flight"));
    let ruycast_native::clipboard_history::Capture{payload,source,at,_lease,..}=next;
    assert!(store.capture(payload,source,at,&settings,||true)?.durable);
    drop(_lease);assert!(!port.admission_busy());
    assert_eq!(store.items.iter().map(|clip|clip.text.as_str()).collect::<Vec<_>>(),["own after in flight","own already in flight"]);
    let disk:serde_json::Value=serde_json::from_slice(&std::fs::read(history.join("clipboard.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    assert_eq!(disk,serde_json::to_value(&store.items).map_err(|e|e.to_string())?);
    assert!(!history.join("clipboard-assets").exists());
    reads.set(0);
    port.publish(&settings,true);clipboard.poll_with_application(&port,&tx,application);assert_eq!(reads.get(),0,"paused poll consulted attribution");
    let mut disabled=settings;disabled.enabled=false;port.publish(&disabled,false);clipboard.poll_with_application(&port,&tx,application);assert_eq!(reads.get(),0,"disabled poll consulted attribution");
    Ok(())
}

#[cfg(feature = "test-tools")]
pub fn benchmark_clipboard_poll(args: &[String]) -> Result<serde_json::Value, String> {
    use objc2_foundation::NSString;
    use std::{
        cell::Cell,
        collections::HashSet,
        os::unix::fs::DirBuilderExt,
        time::{Instant, SystemTime, UNIX_EPOCH},
    };
    if std::env::var_os("RUYCAST_CONFIG_DIR").is_some() {
        return Err("Unset RUYCAST_CONFIG_DIR before running the isolated polling fixture.".into());
    }
    if args.len() > 3 {
        return Err("Expected optional tick count, active|unchanged and current.".into());
    }
    let ticks = args
        .first()
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "Expected 1–100000 polls".to_owned())
        })
        .transpose()?
        .unwrap_or(10_000);
    if !(1..=100_000).contains(&ticks) {
        return Err("Expected 1–100000 polls".into());
    }
    let active = match args.get(1).map(String::as_str) {
        None | Some("unchanged") => false,
        Some("active") => true,
        _ => return Err("Expected active or unchanged polling mode.".into()),
    };
    let current = match args.get(2).map(String::as_str) {
        None => false,
        Some("current") => true,
        _ => return Err("Expected current as the deterministic application provider.".into()),
    };
    let main =
        MainThreadMarker::new().ok_or("Clipboard polling benchmark requires the main thread.")?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("ruycast-poll-bench-{}-{stamp}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .map_err(|e| e.to_string())?;
    struct RemoveRoot(std::path::PathBuf);
    impl Drop for RemoveRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _remove = RemoveRoot(root.clone());
    let history = root.join("history");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&history)
        .map_err(|e| e.to_string())?;
    let default: serde_json::Value =
        serde_json::from_str(include_str!("../../config/default.json"))
            .map_err(|e| e.to_string())?;
    let settings: rustcast_core::ClipboardSettings =
        serde_json::from_value(default["clipboard"].clone()).map_err(|e| e.to_string())?;
    let paths = ProfilePaths::new(root.clone(), root.clone(), None);
    let clipboard = Clipboard::new(main, &paths, false)?;
    let board = NSPasteboard::pasteboardWithUniqueName();
    clipboard.history_board.replace(Some(board.clone()));
    struct ReleaseBoard(objc2::rc::Retained<NSPasteboard>);
    impl Drop for ReleaseBoard {
        fn drop(&mut self) {
            unsafe {
                let _: () = objc2::msg_send![&*self.0, releaseGlobally];
            }
        }
    }
    let _release = ReleaseBoard(board.clone());
    let port = ruycast_native::clipboard_history::CapturePort::default();
    port.publish(&settings, false);
    let (tx, rx) = mpsc::sync_channel(2);
    let mut store = ruycast_native::clipboard_history::Store::open(&history, &settings)?;
    let reads = Cell::new(0usize);
    let pids = std::cell::RefCell::new(HashSet::new());
    let application = || {
        reads.set(reads.get() + 1);
        let app = if current {
            Some(objc2_app_kit::NSRunningApplication::currentApplication())
        } else {
            objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication()
        };
        if let Some(app) = app.as_ref() {
            pids.borrow_mut().insert(app.processIdentifier());
        }
        app
    };
    fn board_text(board: &NSPasteboard, text: &str) -> Result<(), String> {
        board.clearContents();
        if !board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
            return Err("Could not write the named polling pasteboard.".into());
        }
        Ok(())
    }
    fn commit(
        clipboard: &Clipboard,
        port: &ruycast_native::clipboard_history::CapturePort,
        tx: &mpsc::SyncSender<ruycast_native::control::HostEvent>,
        rx: &mpsc::Receiver<ruycast_native::control::HostEvent>,
        store: &mut ruycast_native::clipboard_history::Store,
        settings: &rustcast_core::ClipboardSettings,
        application: &impl Fn() -> Option<objc2::rc::Retained<objc2_app_kit::NSRunningApplication>>,
    ) -> Result<(), String> {
        clipboard.poll_with_application(port, tx, application);
        match rx.try_recv() {
            Ok(ruycast_native::control::HostEvent::ClipboardCapture(capture)) => {
                let ruycast_native::clipboard_history::Capture {
                    payload,
                    source,
                    at,
                    _lease,
                    ..
                } = capture;
                let result = store.capture(payload, source, at, settings, || true)?;
                drop(_lease);
                if !result.durable {
                    return Err("Polling benchmark capture was not durable.".into());
                }
                Ok(())
            }
            Ok(ruycast_native::control::HostEvent::ClipboardCaptureError(error)) => Err(error),
            Ok(_) => Err("Unexpected event during clipboard polling benchmark.".into()),
            Err(mpsc::TryRecvError::Empty) => Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("Clipboard benchmark event queue disconnected.".into())
            }
        }
    }
    board_text(&board, "warm")?;
    commit(
        &clipboard,
        &port,
        &tx,
        &rx,
        &mut store,
        &settings,
        &application,
    )?;
    board_text(&board, "settled")?;
    commit(
        &clipboard,
        &port,
        &tx,
        &rx,
        &mut store,
        &settings,
        &application,
    )?;
    reads.set(0);
    pids.borrow_mut().clear();
    fn cpu_seconds() -> Result<f64, String> {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let usage = unsafe { usage.assume_init() };
        Ok((usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) as f64
            + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) as f64 / 1_000_000.0)
    }
    let began = Instant::now();
    let initial_cpu = cpu_seconds()?;
    for index in 0..ticks {
        autoreleasepool(|_| {
            if active && index % 4 == 0 {
                board_text(&board, &format!("Fixture {}", index % 64))?;
            }
            commit(
                &clipboard,
                &port,
                &tx,
                &rx,
                &mut store,
                &settings,
                &application,
            )
        })?;
    }
    let elapsed = began.elapsed().as_secs_f64();
    let used_cpu = cpu_seconds()? - initial_cpu;
    Ok(serde_json::json!({
        "ok": true,
        "schema": 1,
        "mode": if active { "changed-every-fourth-poll" } else { "unchanged" },
        "ticks": ticks,
        "applicationReads": reads.get(),
        "distinctForegroundPIDs": pids.borrow().len(),
        "elapsedSeconds": elapsed,
        "cpuSeconds": used_cpu,
        "retainedClips": store.items.len(),
        "scope": "Current Rust Clipboard poll plus synchronous Store::capture on a named synthetic pasteboard; no general clipboard, user configuration, visible UI, app action, physical energy or battery claim. Not directly comparable to the historical Swift AppState worker measurement.",
    }))
}
