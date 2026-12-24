//! Native display-only rows; no command payload or activation authority.
use crate::native_model::RowRef;
use objc2::{
    define_class, msg_send, rc::Retained, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSBundle, NSDate, NSDateFormatter, NSDateFormatterStyle, NSPoint, NSRect, NSSize, NSString,
};
use ruycast_native::components as ui;
use ruycast_native::presentation::Icon;
use ruycast_native::theme::{size, space, Type};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
struct Cached {
    key: String,
    at: Instant,
    ttl: Duration,
    image: Option<Retained<NSImage>>,
    name: String,
}
thread_local! {static CACHE:RefCell<Vec<Rc<Cached>>>=const {RefCell::new(Vec::new())};}
thread_local! {static WEBSITES:RefCell<Option<ruycast_native::website_icons::Service>>=const {RefCell::new(None)};}
thread_local! {static LOCAL_ICONS:RefCell<Option<ruycast_native::local_icons::Service>>=const {RefCell::new(None)};}
// A small main-thread cache of decoded icons. Retaining the encoded Arc
// identifies a specific publication, including after a worker replaces it.
const DECODED_WEBSITE_LIMIT: usize = 32;
type WebsiteBytes = std::sync::Arc<Vec<u8>>;
struct DecodedWebsite {
    bytes: WebsiteBytes,
    image: Option<Retained<NSImage>>,
}
thread_local! {
    static DECODED_WEBSITES: RefCell<std::collections::VecDeque<Rc<DecodedWebsite>>> = const {
        RefCell::new(std::collections::VecDeque::new())
    };
}

fn website_image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    #[cfg(feature = "test-tools")]
    record_website_work(|work| work.images += 1);
    NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(bytes))
}

fn decoded_website(bytes: WebsiteBytes) -> Option<Retained<NSImage>> {
    #[cfg(feature = "test-tools")]
    if WEBSITE_PROBE.with(|probe| probe.borrow().as_ref().is_some_and(|(legacy, _)| *legacy)) {
        return website_image(&bytes);
    }
    let hit = DECODED_WEBSITES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = cache.iter().position(|entry| std::sync::Arc::ptr_eq(&entry.bytes, &bytes))?;
        let entry = cache.remove(index).expect("cached website icon");
        cache.push_front(entry.clone());
        Some(entry)
    });
    if let Some(entry) = hit {
        return entry.image.clone();
    }
    // Keep AppKit construction, retain and release outside the RefCell borrow.
    let image = website_image(&bytes);
    let entry = Rc::new(DecodedWebsite { bytes, image: image.clone() });
    let retired = DECODED_WEBSITES.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.push_front(entry);
        if cache.len() > DECODED_WEBSITE_LIMIT { cache.pop_back() } else { None }
    });
    drop(retired);
    image
}

fn clear_decoded_websites() {
    drop(DECODED_WEBSITES.with(|cache| std::mem::take(&mut *cache.borrow_mut())));
}

#[cfg(feature = "test-tools")]
#[derive(Default, Debug, serde::Serialize)]
pub struct WebsiteWork {
    pub full_reloads: usize,
    pub partial_reloads: usize,
    pub requested_rows: usize,
    pub binds: Vec<usize>,
    pub images: usize,
}
#[cfg(feature = "test-tools")]
thread_local! {
    static WEBSITE_PROBE: RefCell<Option<(bool, WebsiteWork)>> = const { RefCell::new(None) };
}
#[cfg(feature = "test-tools")]
pub fn record_website_work(record: impl FnOnce(&mut WebsiteWork)) {
    WEBSITE_PROBE.with(|probe| {
        if let Some((_, work)) = probe.borrow_mut().as_mut() {
            record(work);
        }
    });
}
#[cfg(feature = "test-tools")]
pub fn take_website_work() -> WebsiteWork {
    let mut measured = WebsiteWork::default();
    record_website_work(|work| measured = std::mem::take(work));
    measured
}
#[cfg(feature = "test-tools")]
pub struct WebsiteProbe;
#[cfg(feature = "test-tools")]
impl Drop for WebsiteProbe {
    fn drop(&mut self) {
        WEBSITE_PROBE.with(|probe| { probe.borrow_mut().take(); });
        drop(WEBSITES.with(|service| service.borrow_mut().take()));
        clear_decoded_websites();
    }
}
#[cfg(feature = "test-tools")]
pub fn website_probe(service: ruycast_native::website_icons::Service, legacy: bool) -> WebsiteProbe {
    WEBSITES.with(|slot| {
        assert!(slot.borrow().is_none(), "website fixture must own its worker");
        *slot.borrow_mut() = Some(service);
    });
    clear_decoded_websites();
    WEBSITE_PROBE.with(|probe| *probe.borrow_mut() = Some((legacy, WebsiteWork::default())));
    WebsiteProbe
}

pub struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        stop();
    }
}
pub fn start(wake: std::sync::Arc<dyn Fn() + Send + Sync>, hidden: bool) {
    if hidden {
        return;
    }
    LOCAL_ICONS.with(|s| *s.borrow_mut() = Some(ruycast_native::local_icons::Service::new(std::sync::Arc::new(resolve_local_icon), wake.clone())));
    use objc2_foundation::{
        NSSearchPathDirectory, NSSearchPathDomainMask, NSSearchPathForDirectoriesInDomains,
    };
    if let Some(path) = NSSearchPathForDirectoriesInDomains(
        NSSearchPathDirectory::CachesDirectory,
        NSSearchPathDomainMask::UserDomainMask,
        true,
    )
    .iter()
    .next()
    {
        let cache = std::path::PathBuf::from(path.to_string())
            .join("nl.viggomeesters.ruycast/website-icons");
        WEBSITES.with(|s| {
            *s.borrow_mut() = ruycast_native::website_icons::Service::new(cache, wake).ok()
        });
    }
}
pub struct Changes { pub websites: ruycast_native::website_icons::Changes, pub keys: Vec<ruycast_native::local_icons::Key>, pub progress: bool }
pub fn poll() -> Changes {
    let websites = WEBSITES.with(|s| s.borrow_mut().as_mut().map(|s| s.poll_changes()).unwrap_or_default());
    let mut keys = Vec::new();
    let completed = LOCAL_ICONS.with(|s| s.borrow_mut().as_mut().map(|s| s.poll()).unwrap_or_default());
    let progress = !completed.is_empty();
    for item in completed {
        use ruycast_native::local_icons::Key;
        let key = match &item.key { Key::App(id) => format!("app:{id}"), Key::Path(path) => format!("path:{path}") };
        let negative = matches!(item.key, Key::Path(_)) && item.value.image.is_none();
        let ttl = if negative { Duration::from_secs(2) } else { Duration::from_secs(30) };
        if negative || item.started.elapsed() < ttl {
            let image = item.value.image.as_ref().and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(bytes)));
            publish_cache(&key, Some(Rc::new(Cached { key: key.clone(), at: if negative { Instant::now() } else { item.started }, ttl, image, name: item.value.name })));
            keys.push(item.key);
        } else {
            LOCAL_ICONS.with(|s| if let Some(service) = s.borrow_mut().as_mut() { service.mark_retry(item.key); });
        }
    }
    Changes { websites, keys, progress }
}
fn needs_retry(key: &ruycast_native::local_icons::Key) -> bool {
    use ruycast_native::local_icons::Key;
    let cache_key = match key { Key::App(id) => format!("app:{id}"), Key::Path(path) => format!("path:{path}") };
    cached_at(&cache_key, Instant::now()).is_none() && LOCAL_ICONS.with(|s| s.borrow().as_ref().is_some_and(|s| s.needs_retry(key)))
}
pub fn visible_indices(model: &crate::native_model::Model, range: objc2_foundation::NSRange, changes: &Changes) -> Vec<usize> {
    use ruycast_native::local_icons::Key;
    let start = range.location.min(model.row_count());
    let end = start.saturating_add(range.length).min(model.row_count());
    (start..end).filter(|&i| model.row(i).is_some_and(|row| {
        if let Icon::Website { origin, .. } = &row.icon {
            if website_changed(origin, &changes.websites) {
                return true;
            }
        }
        let key = match row.icon {
            Icon::Application(id) | Icon::Website { application: Some(id), .. } => Some(Key::App(id)),
            Icon::Path(path) => Some(Key::Path(path)), _ => None,
        };
        key.is_some_and(|key| changes.keys.contains(&key) || (changes.progress && needs_retry(&key)))
    })).collect()
}
fn website_changed(origin: &str, changes: &ruycast_native::website_icons::Changes) -> bool {
    if changes.contains(origin) {
        return true;
    }
    if changes.progressed {
        // Worker progress may free queue capacity for an earlier fallback.
        WEBSITES.with(|service| {
            if let Some(service) = service.borrow_mut().as_mut() {
                service.image(origin);
            }
        });
    }
    false
}

pub fn affected_indices(table: &NSTableView, model: &crate::native_model::Model, changes: &Changes) -> Vec<usize> {
    let range = table.rowsInRect(table.visibleRect());
    let mut indices = visible_indices(model, range, changes);
    if changes.websites.progressed {
        // An already rendered row can be outside the visible rectangle while
        // AppKit is preparing content for scrolling. It also needs admission
        // retries when an earlier request could not enter the worker queue.
        let visible = range.location..range.location.saturating_add(range.length);
        let prepared = RefCell::new(Vec::new());
        let collect = block2::RcBlock::new(|_: std::ptr::NonNull<NSTableRowView>, row: isize| {
            if let Ok(index) = usize::try_from(row) {
                if !visible.contains(&index) && model.row(index).is_some_and(|row| {
                    matches!(&row.icon, Icon::Website { origin, .. } if website_changed(origin, &changes.websites))
                }) {
                    prepared.borrow_mut().push(index);
                }
            }
        });
        table.enumerateAvailableRowViewsUsingBlock(&collect);
        drop(collect);
        indices.extend(prepared.into_inner());
        indices.sort_unstable();
        indices.dedup();
    }
    indices
}

pub fn clipboard_changed(source: &str, changes: &Changes) -> bool {
    let key = ruycast_native::local_icons::Key::App(source.into());
    changes.keys.contains(&key) || (changes.progress && needs_retry(&key))
}
pub fn stop() {
    let websites = WEBSITES.with(|s| s.borrow_mut().take());
    clear_decoded_websites();
    let local = LOCAL_ICONS.with(|s| s.borrow_mut().take());
    let cache = CACHE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(websites);
    drop(local);
    drop(cache);
}
fn resolve_local_icon(key: &ruycast_native::local_icons::Key) -> ruycast_native::local_icons::Resolved {
    use ruycast_native::local_icons::{Key, Resolved};
    objc2::rc::autoreleasepool(|_| {
        let (image, name) = match key {
            Key::App(id) => {
                let url = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(id));
                let name = url.as_ref().and_then(|url| NSBundle::bundleWithURL(url)).and_then(|bundle| ["CFBundleDisplayName", "CFBundleName"].iter().find_map(|key| bundle.objectForInfoDictionaryKey(&NSString::from_str(key)).and_then(|v| v.downcast::<NSString>().ok()).map(|s| s.to_string()))).unwrap_or_else(|| id.clone());
                let image = url.and_then(|u| u.path()).map(|p| NSWorkspace::sharedWorkspace().iconForFile(&p));
                (image, name)
            }
            Key::Path(path) => {
                let expanded = NSString::from_str(path).stringByExpandingTildeInPath();
                let image = std::path::Path::new(&expanded.to_string()).exists().then(|| NSWorkspace::sharedWorkspace().iconForFile(&expanded));
                (image, String::new())
            }
        };
        let image = image.and_then(|image| raster_icon(&image));
        Resolved { image, name }
    })
}
fn raster_icon(image: &NSImage) -> Option<Vec<u8>> {
    let size = image.size();
    if !size.width.is_finite() || !size.height.is_finite() || size.width <= 0. || size.height <= 0. { return None; }
    let bitmap = unsafe { NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
        NSBitmapImageRep::alloc(), std::ptr::null_mut(), 64, 64, 8, 4, true, false, NSDeviceRGBColorSpace, 256, 32,
    ) }?;
    let data = bitmap.bitmapData();
    if data.is_null() || bitmap.bytesPerRow() != 256 { return None; }
    unsafe { std::ptr::write_bytes(data, 0, 64 * 256) };
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    struct RestoreGraphics;
    impl Drop for RestoreGraphics { fn drop(&mut self) { NSGraphicsContext::restoreGraphicsState_class(); } }
    let _restore = RestoreGraphics;
    NSGraphicsContext::setCurrentContext(Some(&context));
    let scale = (64. / size.width).min(64. / size.height);
    let (width, height) = (size.width * scale, size.height * scale);
    image.drawInRect_fromRect_operation_fraction(rect((64. - width) / 2., (64. - height) / 2., width, height), NSRect::ZERO, NSCompositingOperation::SourceOver, 1.);
    context.flushGraphics();
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &objc2_foundation::NSDictionary::new()) }?;
    (data.length() <= 131_072).then(|| unsafe { data.as_bytes_unchecked() }.to_vec())
}
define_class!(
 #[unsafe(super=NSView)] #[thread_kind=MainThreadOnly] #[ivars=bool]
 struct Keycap;
 impl Keycap {
  #[unsafe(method(drawRect:))] fn draw(&self,_:NSRect){
   if *self.ivars() {
    NSColor::labelColor().colorWithAlphaComponent(0.08).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(self.bounds(),4.,4.).fill();
    return;
   }
   NSColor::labelColor().colorWithAlphaComponent(0.045).setFill();
   let p=NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(self.bounds(),5.,5.);p.fill();
   NSColor::labelColor().colorWithAlphaComponent(0.15).setStroke();p.setLineWidth(0.7);p.stroke();
  }
 }
);
define_class!(
 #[unsafe(super=NSView)] #[thread_kind=MainThreadOnly] #[ivars=String]
 struct WindowGlyph;
 impl WindowGlyph {
  #[unsafe(method(isFlipped))] fn flipped(&self)->bool{true}
  #[unsafe(method(drawRect:))] fn draw(&self,_:NSRect){
   NSColor::secondaryLabelColor().setStroke();NSColor::secondaryLabelColor().setFill();
   let line=|points:&[(f64,f64)]|{let p=NSBezierPath::bezierPath();p.setLineWidth(1.4);p.setLineCapStyle(NSLineCapStyle::Round);p.setLineJoinStyle(NSLineJoinStyle::Round);for(i,(x,y))in points.iter().enumerate(){if i==0{p.moveToPoint(NSPoint::new(*x,*y));}else{p.lineToPoint(NSPoint::new(*x,*y));}}p.stroke();};
   let bounds=if self.ivars()=="restore"{rect(2.5,8.5,14.,11.)}else{rect(2.5,4.5,19.,15.)};
   let p=NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds,2.,2.);p.setLineWidth(1.4);p.stroke();
   let region=match self.ivars().as_str(){"left-half"=>Some((0.,0.5)),"right-half"=>Some((0.5,0.5)),"first-third"=>Some((0.,1./3.)),"center-third"=>Some((1./3.,1./3.)),"last-third"=>Some((2./3.,1./3.)),"first-two-thirds"=>Some((0.,2./3.)),"last-two-thirds"=>Some((1./3.,2./3.)),_=>None}.map(|(x,w)|(x,0.,w,1.)).or(match self.ivars().as_str(){"top-half"=>Some((0.,0.,1.,0.5)),"bottom-half"=>Some((0.,0.5,1.,0.5)),"top-left-quarter"=>Some((0.,0.,0.5,0.5)),"top-right-quarter"=>Some((0.5,0.,0.5,0.5)),"bottom-left-quarter"=>Some((0.,0.5,0.5,0.5)),"bottom-right-quarter"=>Some((0.5,0.5,0.5,0.5)),"center"=>Some((0.25,0.25,0.5,0.5)),"almost-maximize"=>Some((0.1,0.1,0.8,0.8)),_=>None});
   if let Some((x,y,w,h))=region{NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(4.5+15.*x,6.5+11.*y,15.*w,11.*h),0.8,0.8).fill();}
   else{match self.ivars().as_str(){
    "restore"=>line(&[(7.5,6.),(7.5,4.5),(21.5,4.5),(21.5,15.5),(19.,15.5)]),
    "maximize"=>{line(&[(7.,10.),(7.,8.),(10.,8.)]);line(&[(14.,8.),(17.,8.),(17.,10.)]);line(&[(7.,14.),(7.,16.),(10.,16.)]);line(&[(14.,16.),(17.,16.),(17.,14.)]);},
    "next-screen"|"previous-screen"=>{let right=self.ivars()=="next-screen";line(&[(7.,12.),(17.,12.)]);line(&[(if right{14.}else{10.},9.),(if right{17.}else{7.},12.),(if right{14.}else{10.},15.)]);line(&[(12.,20.),(12.,22.)]);line(&[(8.,22.),(16.,22.)]);},_=>()
   }}
  }
 }
);
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(1.), h))
}
fn application(id: &str, hidden: bool) -> (Option<Retained<NSImage>>, String) {
    if hidden {
        #[cfg(feature = "test-tools")]
        if let Some((image, name)) = fixture(&format!("app:{id}")) {
            return (image, name.unwrap_or_else(|| id.into()));
        }
        return (None, id.into());
    }
    let key = format!("app:{id}");
    if let Some(entry) = cached_at(&key, Instant::now()) { return (entry.image.clone(), entry.name.clone()); }
    LOCAL_ICONS.with(|s| if let Some(service) = s.borrow_mut().as_mut() { service.request(ruycast_native::local_icons::Key::App(id.into())); });
    (None, id.into())
}
fn cached_at(key: &str, at: Instant) -> Option<Rc<Cached>> {
    CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|e| e.key == key && at.saturating_duration_since(e.at) < e.ttl)
            .cloned()
    })
}
// Only Rust Rc bookkeeping runs under the borrow. NSImage retain/release and
// metadata resolution may reenter row rendering, so they stay outside it.
fn publish_cache(key: &str, entry: Option<Rc<Cached>>) {
    let retired = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let mut retired = Vec::new();
        for index in (0..cache.len()).rev() {
            if cache[index].key == key {
                retired.push(cache.remove(index));
            }
        }
        if let Some(entry) = entry {
            if cache.len() >= 512 {
                retired.push(cache.remove(0));
            }
            cache.push(entry);
        }
        retired
    });
    drop(retired);
}
#[cfg(feature = "test-tools")]
fn application_at(
    id: &str,
    now: impl Fn() -> Instant,
    resolve: impl FnOnce(&str) -> (Option<Retained<NSImage>>, String),
) -> (Option<Retained<NSImage>>, String) {
    let at = now();
    let key = format!("app:{id}");
    if let Some(entry) = cached_at(&key, at) {
        return (entry.image.clone(), entry.name.clone());
    }
    let (image, name) = resolve(id);
    publish_cache(
        &key,
        Some(Rc::new(Cached {
            key: key.clone(),
            at,
            ttl: Duration::from_secs(30),
            image: image.clone(),
            name: name.clone(),
        })),
    );
    (image, name)
}
fn path_image(path: &str, hidden: bool) -> Option<Retained<NSImage>> {
    if hidden {
        #[cfg(feature = "test-tools")]
        {
            return fixture(&format!("path:{path}")).and_then(|v| v.0);
        }
        #[cfg(not(feature = "test-tools"))]
        {
            return None;
        }
    }
    let key = format!("path:{path}");
    if let Some(entry) = cached_at(&key, Instant::now()) { return entry.image.clone(); }
    LOCAL_ICONS.with(|s| if let Some(service) = s.borrow_mut().as_mut() { service.request(ruycast_native::local_icons::Key::Path(path.into())); });
    None
}
#[cfg(feature = "test-tools")]
fn path_image_at(
    path: &str,
    now: impl Fn() -> Instant,
    resolve: impl FnOnce(&str) -> Option<Retained<NSImage>>,
) -> Option<Retained<NSImage>> {
    let at = now();
    let key = format!("path:{path}");
    if let Some(entry) = cached_at(&key, at) {
        return entry.image.clone();
    }
    let image = resolve(path);
    publish_cache(
        &key,
        image.as_ref().map(|image| {
            Rc::new(Cached {
                key: key.clone(),
                at,
                ttl: Duration::from_secs(30),
                image: Some(image.clone()),
                name: String::new(),
            })
        }),
    );
    image
}
#[cfg(feature = "test-tools")]
pub fn check_cache(main: MainThreadMarker) -> Result<(), String> {
    use std::{cell::Cell, fs, os::unix::fs::PermissionsExt, path::PathBuf};
    let parent = PathBuf::from(
        std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR")
            .ok_or("Native icon check requires an explicit fixture parent")?,
    );
    if !parent.is_absolute()
        || !fs::symlink_metadata(&parent).is_ok_and(|m| m.is_dir())
        || !fs::symlink_metadata(parent.join(".ruycast-ui-fixture-parent"))
            .is_ok_and(|m| m.is_file())
    {
        return Err("Native icon check requires an existing marked fixture parent".into());
    }
    let dir = parent.join(format!(
        "row-icons-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _fixture = Fixture(dir.clone());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    struct Restore(Vec<Rc<Cached>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let own = CACHE
                .with(|c| std::mem::replace(&mut *c.borrow_mut(), std::mem::take(&mut self.0)));
            drop(own);
        }
    }
    let _restore = Restore(CACHE.with(|c| std::mem::take(&mut *c.borrow_mut())));
    let require = |ok: bool, message: &str| if ok { Ok(()) } else { Err(message.to_string()) };
    let png = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6,
        0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 104, 112, 80, 248,
        15, 194, 12, 48, 6, 0, 64, 180, 7, 125, 193, 185, 247, 76, 0, 0, 0, 0, 73, 69, 78, 68, 174,
        66, 96, 130,
    ];
    let original_png = std::sync::Arc::new(png.to_vec());
    let first_image = decoded_website(original_png.clone()).ok_or("Decode website test icon")?;
    let reused = decoded_website(original_png).ok_or("Reuse website test icon")?;
    require(std::ptr::eq(&*first_image, &*reused), "Published website image was rebuilt")?;
    for _ in 0..DECODED_WEBSITE_LIMIT {
        decoded_website(std::sync::Arc::new(png.to_vec())).ok_or("Decode fresh website test icon")?;
    }
    require(DECODED_WEBSITES.with(|cache| cache.borrow().len()) == DECODED_WEBSITE_LIMIT,
        "Decoded website images exceeded their bound")?;
    clear_decoded_websites();
    let image = NSImage::initWithData(
        NSImage::alloc(),
        &objc2_foundation::NSData::with_bytes(&png),
    )
    .ok_or("Owned native icon image failed")?;
    // Exercise the real row-facing asynchronous route with an owned slow
    // resolver; never query the contributor's apps or filesystem here.
    struct RestoreLocal(Option<ruycast_native::local_icons::Service>);
    impl Drop for RestoreLocal {
        fn drop(&mut self) {
            let service = LOCAL_ICONS.with(|s| std::mem::replace(&mut *s.borrow_mut(), self.0.take()));
            drop(service);
        }
    }
    let _local_restore = RestoreLocal(LOCAL_ICONS.with(|s| s.borrow_mut().take()));
    let bytes = png.to_vec();
    let path_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let resolver_calls = path_calls.clone();
    LOCAL_ICONS.with(|s| *s.borrow_mut() = Some(ruycast_native::local_icons::Service::new(
        std::sync::Arc::new(move |key| { std::thread::sleep(Duration::from_millis(100)); objc2::rc::autoreleasepool(|_| {
            if matches!(key, ruycast_native::local_icons::Key::Path(path) if path == "owned-retry")
                && resolver_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                return ruycast_native::local_icons::Resolved { image: None, name: String::new() };
            }
            let image = NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(&bytes)).and_then(|image| raster_icon(&image)).filter(|png| {
                NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &objc2_foundation::NSData::with_bytes(png)).is_some_and(|rep| {
                    rep.pixelsWide() == 64 && rep.pixelsHigh() == 64 && !rep.bitmapData().is_null()
                        && unsafe { std::slice::from_raw_parts(rep.bitmapData(), (rep.bytesPerRow() * rep.pixelsHigh()) as usize) }.iter().any(|byte| *byte != 0)
                })
            });
            ruycast_native::local_icons::Resolved { image, name: "Owned async app".into() }
        }) }),
        std::sync::Arc::new(|| {}),
    )));
    let begun = Instant::now();
    let (placeholder, name) = application("owned-async", false);
    require(placeholder.is_none() && name == "owned-async", "Async icon did not return the placeholder")?;
    require(begun.elapsed() < Duration::from_millis(80), "Row blocked on the slow icon resolver")?;
    let mut pending_times = Vec::new();
    for _ in 0..30 {
        let at = Instant::now();
        let _ = application("owned-async", false);
        pending_times.push(at.elapsed().as_micros());
    }
    let mut cold_times = Vec::new();
    for i in 0..30 {
        let at = Instant::now();
        let _ = application(&format!("owned-cold-{i}"), false);
        cold_times.push(at.elapsed().as_micros());
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && application("owned-async", false).1 != "Owned async app" {
        std::thread::sleep(Duration::from_millis(5));
        poll();
    }
    let (resolved, name) = application("owned-async", false);
    require(resolved.is_some() && name == "Owned async app", "Async icon was not published")?;
    let _ = path_image("owned-retry", false);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && cached_at("path:owned-retry", Instant::now()).is_none() {
        std::thread::sleep(Duration::from_millis(5)); poll();
    }
    require(cached_at("path:owned-retry", Instant::now()).is_some_and(|v| v.image.is_none()), "Missing icon was not negatively cached")?;
    publish_cache("path:owned-retry", Some(Rc::new(Cached { key: "path:owned-retry".into(), at: Instant::now() - Duration::from_secs(3), ttl: Duration::from_secs(2), image: None, name: String::new() })));
    let _ = path_image("owned-retry", false);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && path_image("owned-retry", false).is_none() {
        std::thread::sleep(Duration::from_millis(5)); poll();
    }
    require(path_image("owned-retry", false).is_some() && path_calls.load(std::sync::atomic::Ordering::SeqCst) == 2, "Recreated icon did not recover after the retry interval")?;
    for i in 0..50 { let _ = path_image(&format!("owned-saturated-{i}"), false); }
    let dropped = ruycast_native::local_icons::Key::Path("owned-saturated-49".into());
    require(needs_retry(&dropped), "Saturation did not leave the later visible key retryable")?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        std::thread::sleep(Duration::from_millis(5));
        let changed = poll();
        if changed.keys.iter().any(|key| matches!(key, ruycast_native::local_icons::Key::Path(path) if path.starts_with("owned-saturated-"))) { break; }
        require(Instant::now() < deadline, "Saturated worker did not release capacity")?;
    }
    let _ = path_image("owned-saturated-49", false);
    require(LOCAL_ICONS.with(|s| s.borrow().as_ref().is_some_and(|s| s.is_pending(&dropped))), "Visible saturated key was not retried")?;
    let mut commands = ruycast_native::session::fixture(2);
    commands[0].title = "Alpha Owned".into(); commands[0].kind = "app".into(); commands[0].target = "owned.alpha".into();
    commands[1].title = "Beta Owned".into(); commands[1].kind = "app".into(); commands[1].target = "owned.beta".into();
    let changes = Changes { websites: Default::default(), keys: vec![ruycast_native::local_icons::Key::App("owned.beta".into())], progress: true };
    let mut alpha = ruycast_native::session::Session::new(commands.clone()); alpha.set_query("Alpha");
    let mut beta = ruycast_native::session::Session::new(commands); beta.set_query("Beta");
    let alpha = crate::native_model::Model::from(alpha);
    let beta = crate::native_model::Model::from(beta);
    let range = objc2_foundation::NSRange::new(0, 10);
    require(visible_indices(&alpha, range, &changes).is_empty(), "Stale icon changed another query")?;
    require(visible_indices(&beta, range, &changes) == vec![0], "Current icon did not target the visible row")?;
    let mut warm_times = Vec::new();
    for _ in 0..30 {
        let at = Instant::now();
        let _ = application("owned-async", false);
        warm_times.push(at.elapsed().as_micros());
    }
    pending_times.sort_unstable(); warm_times.sort_unstable(); cold_times.sort_unstable();
    eprintln!("Owned 100ms resolver: cold row p50={}us p95={}us; pending row p50={}us p95={}us; warm row p50={}us p95={}us", cold_times[15], cold_times[28], pending_times[15], pending_times[28], warm_times[15], warm_times[28]);
    let start = Instant::now();
    let clock = Cell::new(start);
    let calls = Cell::new(0usize);
    let resolve = |id: &str| {
        calls.set(calls.get() + 1);
        if id == "found" {
            (Some(image.clone()), "Found App".into())
        } else {
            (None, id.into())
        }
    };
    for _ in 0..1000 {
        require(
            application_at("found", || clock.get(), resolve).1 == "Found App",
            "Cached application name changed",
        )?;
        let (missing, name) = application_at("missing", || clock.get(), resolve);
        require(
            missing.is_none() && name == "missing",
            "Missing application fallback changed",
        )?;
    }
    require(
        calls.get() == 2,
        "Repeated rows resolved application metadata again",
    )?;
    clock.set(start + Duration::from_secs(31));
    let _ = application_at("missing", || clock.get(), resolve);
    require(
        calls.get() == 3,
        "Missing application metadata did not refresh",
    )?;
    let slow_calls = Cell::new(0);
    let slow = |id: &str| {
        slow_calls.set(slow_calls.get() + 1);
        clock.set(clock.get() + Duration::from_secs(31));
        (None, id.to_string())
    };
    let _ = application_at("slow", || clock.get(), slow);
    let _ = application_at("slow", || clock.get(), slow);
    require(
        slow_calls.get() == 2,
        "Application cache lifetime started after resolution",
    )?;
    let file = dir.join("owned-file.txt");
    fs::write(&file, b"own fixture").map_err(|e| e.to_string())?;
    let path = file.to_str().ok_or("Invalid owned icon path")?;
    let file_calls = Cell::new(0);
    let file_resolve = |path: &str| {
        file_calls.set(file_calls.get() + 1);
        let key = ruycast_native::local_icons::Key::Path(path.to_owned());
        resolve_local_icon(&key).image.and_then(|png| {
            NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(&png))
        })
    };
    require(
        path_image_at(path, || clock.get(), file_resolve).is_some(),
        "Owned file icon missing",
    )?;
    fs::remove_file(&file).map_err(|e| e.to_string())?;
    clock.set(clock.get() + Duration::from_secs(31));
    require(
        path_image_at(path, || clock.get(), file_resolve).is_none(),
        "Expired icon concealed a deleted file",
    )?;
    fs::write(&file, b"own recreated fixture").map_err(|e| e.to_string())?;
    require(
        path_image_at(path, || clock.get(), file_resolve).is_some(),
        "Owned file icon failed to recover",
    )?;
    require(
        file_calls.get() == 3,
        "Deleted file was cached as a permanent miss",
    )?;
    let slow_file = dir.join("slow-owned-file.txt");
    fs::write(&slow_file, b"own slow fixture").map_err(|e| e.to_string())?;
    let slow_path = slow_file.to_str().ok_or("Invalid owned slow icon path")?;
    let slow_file_calls = Cell::new(0);
    let slow_file_resolve = |path: &str| {
        slow_file_calls.set(slow_file_calls.get() + 1);
        clock.set(clock.get() + Duration::from_secs(31));
        std::path::Path::new(path).is_file().then(|| image.clone())
    };
    let _ = path_image_at(slow_path, || clock.get(), slow_file_resolve);
    let _ = path_image_at(slow_path, || clock.get(), slow_file_resolve);
    require(
        slow_file_calls.get() == 2,
        "File icon cache lifetime started after resolution",
    )?;
    let _ = application_at(
        "reentrant",
        || clock.get(),
        |id| {
            let _ = application_at("nested", || clock.get(), resolve);
            (Some(image.clone()), id.to_string())
        },
    );
    for i in 0..513 {
        let _ = application_at(&format!("bounded-{i}"), || clock.get(), resolve);
    }
    require(
        CACHE.with(|c| c.borrow().len()) == 512,
        "Native row icon cache exceeds its bound",
    )?;
    for (value, expected) in [
        ("shift+ctrl+alt+cmd+left", "✦ ←"),
        ("cmd+alt+n", "⌥ ⌘ N"),
        ("ctrl+left-control", "⌃"),
        ("ctrl+alt+delete", "⌃ ⌥ ⌫"),
        ("right-cmd+a", "R⌘ A"),
    ] {
        let caps = shortcut(main, value, 160., false);
        require(
            texts(&caps) == [expected],
            "Native keycap readback lost its logical group",
        )?;
        caps.setHidden(true);
        require(
            texts(&caps).is_empty(),
            "Hidden keycaps leaked into readback",
        )?;
    }
    let caps = shortcut(main, "left-cmd+a", 160., false);
    require(
        caps.accessibilityLabel()
            .is_some_and(|label| label.to_string() == "Left Command + a"),
        "Native sided keycap accessibility label changed",
    )?;
    Ok(())
}
#[cfg(feature = "test-tools")]
fn fixture(key: &str) -> Option<(Option<Retained<NSImage>>, Option<String>)> {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Read, os::unix::fs::OpenOptionsExt};
    if std::env::var("RUYCAST_NATIVE_TEST_ICON_FIXTURES").as_deref() != Ok("owned") {
        return None;
    }
    let root = fs::canonicalize(std::env::var_os("RUYCAST_HOME")?).ok()?;
    if fs::read_to_string(root.parent()?.join(".ruycast-test-fixture"))
        .ok()?
        .trim()
        != "own-disposable-fixture-v1"
    {
        return None;
    }
    let dir = root.join("icon-fixtures");
    if fs::symlink_metadata(&dir).ok()?.file_type().is_symlink() {
        return None;
    }
    let key = format!("{:x}", Sha256::digest(key.as_bytes()));
    let read = |extension: &str, max: u64| -> Option<Vec<u8>> {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(format!("{key}.{extension}")))
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > max {
            return None;
        }
        let mut bytes = vec![];
        file.take(max + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > max {
            return None;
        }
        (bytes.len() as u64 <= max).then_some(bytes)
    };
    let image = read("png", 131072)
        .and_then(|b| ruycast_native::clipboard_image::website_icon(&b).ok())
        .and_then(|b| {
            NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(&b))
        });
    let name = read("name", 1024).and_then(|b| String::from_utf8(b).ok());
    Some((image, name))
}
pub fn source_name(id: &str, hidden: bool) -> String {
    application(id, hidden).1
}
pub fn time(raw: &str, date: bool) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|date_time| {
            let formatter = NSDateFormatter::new();
            formatter.setDateStyle(if date {
                NSDateFormatterStyle::MediumStyle
            } else {
                NSDateFormatterStyle::NoStyle
            });
            formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
            formatter
                .stringFromDate(&NSDate::dateWithTimeIntervalSince1970(
                    date_time.timestamp() as f64,
                ))
                .to_string()
        })
        .unwrap_or_else(|| raw.into())
}
pub fn height(row: &RowRef<'_>, library: bool) -> f64 {
    if library {
        return if row.is_group { LIBRARY_GROUP } else { size::ROW };
    }
    if !library && row.kind == "snippet" && row.aliases.len() > 1 {
        return 74.;
    }
    if !library
        && (row.detail.is_some()
            || (row.kind == "snippet"
                && (row.keyword.is_some_and(|s| !s.is_empty()) || !row.aliases.is_empty())))
    {
        58.
    } else {
        39.
    }
}
fn icon_image(row: &RowRef<'_>, hidden: bool) -> Option<Retained<NSImage>> {
    let symbol_image = |name: &str| NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None);
    let (image, symbol) = match &row.icon {
        Icon::Application(id) => (application(id, hidden).0, "app"),
        Icon::Path(path) => {
            let image = path_image(path, hidden);
            (image, "folder")
        }
        Icon::Symbol(symbol) => (None, *symbol),
        Icon::Named(name) => (symbol_image(name), "terminal"),
        Icon::Website {
            origin,
            application: app,
        } => {
            let use_service = !hidden;
            // The owned hidden probe only installs a channel, with no worker.
            #[cfg(feature = "test-tools")]
            let use_service = use_service || WEBSITE_PROBE.with(|probe| probe.borrow().is_some());
            let png = use_service
                .then(|| WEBSITES.with(|s| s.borrow_mut().as_mut().and_then(|s| s.image(origin))))
                .flatten();
                let image = png.and_then(decoded_website)
                .or_else(|| app.as_ref().and_then(|id| application(id, hidden).0));
            #[cfg(feature = "test-tools")]
            let image = if hidden {
                fixture(&format!("website:{origin}"))
                    .and_then(|v| v.0)
                    .or(image)
            } else {
                image
            };
            (image, "link")
        }
        Icon::Window(_) => (None, "macwindow"),
    };
    image.or_else(|| symbol_image(symbol))
}
/// The heading of a group in the settings lists, close to its own rows.
const LIBRARY_GROUP: f64 = size::SECTION + space::S;
pub fn library_group(main: MainThreadMarker, title: &str, width: f64) -> Retained<NSView> {
    let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, LIBRARY_GROUP));
    let label = ui::text(main, title, Type::Caption, ui::Role::Muted);
    label.setFrame(rect(ui::TABLE_INSET - ui::TABLE_GAP / 2. - 2., space::S, width - space::S, Type::Caption.line()));
    root.setAccessibilityElement(true);
    root.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
    root.setAccessibilityLabel(Some(&NSString::from_str(title)));
    root.addSubview(&label);
    root
}
/// The first cell of a settings list: the shared row, its icon in the gutter.
pub fn library_title(main: MainThreadMarker, row: &RowRef<'_>, width: f64, hidden: bool) -> Retained<NSView> {
    // `list_row` starts its icon after its own inset.
    let shift = space::M - (ui::TABLE_INSET - ui::TABLE_GAP / 2.);
    let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, size::ROW));
    let window = matches!(row.icon, Icon::Window(_));
    let image = (!window).then(|| icon_image(row, hidden)).flatten();
    let content = ui::list_row(main, &ui::Row { icon: image.as_deref(), title: row.title, subtitle: None, two_lines: false, enabled: row.enabled, accessories: vec![] }, width + shift);
    content.setFrameOrigin(NSPoint::new(-shift, 0.));
    if let Icon::Window(layout) = &row.icon {
        let icon = WindowGlyph::alloc(main).set_ivars(layout.clone());
        let icon: Retained<WindowGlyph> = unsafe { msg_send![super(icon),initWithFrame:rect(space::M,(size::ROW-size::ICON)/2.,size::ICON,size::ICON)] };
        icon.setAccessibilityHidden(true);
        content.addSubview(&icon);
    }
    root.addSubview(&content);
    root.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
    root.setAccessibilityLabel(Some(&NSString::from_str(row.title)));
    root
}
pub fn title(
    main: MainThreadMarker,
    row: &RowRef<'_>,
    width: f64,
    hidden: bool,
    library: bool,
) -> Retained<NSView> {
    let height = height(row, library);
    let subtitle = row
        .system
        .then_some(row.subtitle)
        .flatten()
        .filter(|s| !s.is_empty());
    let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, height));
    let image = icon_image(row, hidden);
    if let Icon::Window(layout) = &row.icon {
        let icon = WindowGlyph::alloc(main).set_ivars(layout.clone());
        let icon: Retained<WindowGlyph> =
            unsafe { msg_send![super(icon),initWithFrame:rect(2.,7.,24.,24.)] };
        icon.setAccessibilityHidden(true);
        root.addSubview(&icon);
    } else {
        let icon = NSImageView::initWithFrame(NSImageView::alloc(main), rect(2., 7., 24., 24.));
        icon.setImage(image.as_deref());
        icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        icon.setAccessibilityHidden(true);
        root.addSubview(&icon);
    }
    let field = NSTextField::labelWithString(&NSString::from_str(row.title), main);
    field.setFrame(if subtitle.is_some() {
        rect(38., 18., width - 42., 19.)
    } else {
        rect(38., height - 30., width - 42., 22.)
    });
    field.setFont(Some(&NSFont::systemFontOfSize_weight(13., unsafe {
        NSFontWeightSemibold
    })));
    if subtitle.is_none() && height == 39. {
        let text_height = field.intrinsicContentSize().height.ceil();
        field.setFrame(rect(38., (height - text_height) / 2., width - 42., text_height));
    }
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    if row.system && !row.enabled {
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    root.addSubview(&field);
    if let Some(subtitle) = subtitle {
        let label = NSTextField::labelWithString(&NSString::from_str(subtitle), main);
        label.setFont(Some(&NSFont::systemFontOfSize(11.)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label.setFrame(rect(38., 1., width - 42., 16.));
        label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        root.addSubview(&label);
    } else if let Some(date) = row.detail {
        let label = NSTextField::labelWithString(&NSString::from_str(&time(date, false)), main);
        label.setFont(Some(&NSFont::systemFontOfSize(11.)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label.setFrame(rect(38., 7., width - 42., 18.));
        label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        root.addSubview(&label);
    } else if !library && row.kind == "snippet" && height > 39. {
        let mut parts = vec![];
        if let Some(keyword) = row.keyword.filter(|s| !s.is_empty()) {
            parts.push(keyword.into());
        }
        if !row.aliases.is_empty() {
            parts.push(format!("Aliases {}", row.aliases.join(", ")));
        }
        let text = NSTextField::labelWithString(&NSString::from_str(&parts.join(" · ")), main);
        text.setFont(Some(&NSFont::systemFontOfSize(11.)));
        text.setTextColor(Some(&NSColor::secondaryLabelColor()));
        if row.aliases.len() > 1 {
            text.setUsesSingleLineMode(false);
            text.setMaximumNumberOfLines(2);
            text.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            if let Some(cell) = text.cell() {
                cell.setWraps(true);
                cell.setScrollable(false);
            }
        } else {
            text.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        text.setFrame(rect(38., 7., width - 42., if row.aliases.len() > 1 { 34. } else { 18. }));
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        root.addSubview(&text);
    } else if !library {
        if let Some(alias) = row.aliases.first() {
            let badge = NSTextField::labelWithString(&NSString::from_str(alias), main);
            badge.setFont(Some(&NSFont::systemFontOfSize_weight(11., unsafe {
                NSFontWeightMedium
            })));
            badge.setTextColor(Some(&NSColor::secondaryLabelColor()));
            badge.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            badge.setAlignment(NSTextAlignment::Center);
            let text_size = badge.intrinsicContentSize();
            // AppKit's text cell needs room for its own side bearings as well
            // as the visible padding between the label and the badge edge.
            let badge_width = (text_size.width.ceil() + 18.)
                .min(120.)
                .min((width - 100.).max(1.));
            let title_width = (field.intrinsicContentSize().width.ceil() + 8.)
                .min((width - 50. - badge_width).max(1.));
            field.setFrameSize(NSSize::new(title_width, field.frame().size.height));
            let text_height = text_size.height.ceil();
            let badge_height = text_height + 4.;
            let container = Keycap::alloc(main).set_ivars(true);
            let container: Retained<Keycap> = unsafe {
                msg_send![super(container), initWithFrame: rect(46. + title_width, (height - badge_height) / 2., badge_width, badge_height)]
            };
            let inset = 5_f64.min((badge_width - 1.) / 2.);
            badge.setFrame(rect(inset, 2., badge_width - 2. * inset, text_height));
            container.addSubview(&badge);
            root.addSubview(&container);
        }
    }
    root.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
    root.setAccessibilityLabel(Some(&NSString::from_str(&texts(&root).join(" "))));
    root
}
/// Room for the name of one key: a symbol, a sided symbol or up to F20.
fn cap_width(key: &str) -> f64 {
    match key.chars().count() {
        0 | 1 => 19.,
        2 => 27.,
        count => 27. + (count - 2) as f64 * 7.,
    }
}
pub fn shortcut(main: MainThreadMarker, value: &str, width: f64, imported: bool) -> Retained<NSView> {
    let (keys, label) = ruycast_native::presentation::shortcut(value);
    let label = if imported { format!("{label} (from previous profile, inactive here)") } else { label };
    let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, 39.));
    root.setIdentifier(Some(&NSString::from_str("shortcut-keycaps")));
    root.setAccessibilityLabel(Some(&NSString::from_str(&label)));
    root.setToolTip(Some(&NSString::from_str(&label)));
    if imported {
        root.setAlphaValue(0.65);
    }
    let keys = keys.split(' ').collect::<Vec<_>>();
    let total = keys
        .iter()
        .map(|key| cap_width(key))
        .sum::<f64>()
        + (keys.len().saturating_sub(1) as f64) * 3.;
    let mut x = (width - total).max(0.);
    for key in keys {
        let w = cap_width(key);
        let cap = Keycap::alloc(main).set_ivars(false);
        let cap: Retained<Keycap> = unsafe { msg_send![super(cap),initWithFrame:rect(x,9.,w,21.)] };
        cap.setAccessibilityHidden(true);
        cap.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        let text = NSTextField::labelWithString(&NSString::from_str(key), main);
        text.setFont(Some(&NSFont::systemFontOfSize_weight(12., unsafe {
            NSFontWeightMedium
        })));
        text.setTextColor(Some(&NSColor::secondaryLabelColor()));
        text.setAlignment(NSTextAlignment::Center);
        text.setFrame(rect(0., 2., w, 17.));
        cap.addSubview(&text);
        root.addSubview(&cap);
        x += w + 3.;
    }
    root
}
pub fn texts(view: &NSView) -> Vec<String> {
    if view.isHidden() {
        return vec![];
    }
    if let Some(field) = view.downcast_ref::<NSTextField>() {
        return vec![field.stringValue().to_string()];
    }
    let values: Vec<String> = view.subviews().iter().flat_map(|v| texts(&v)).collect();
    if view
        .identifier()
        .is_some_and(|id| id.to_string() == "shortcut-keycaps")
    {
        // One shortcut remains one logical readback value even though each
        // visible native keycap has its own text field.
        vec![values.join(" ")]
    } else {
        values
    }
}
