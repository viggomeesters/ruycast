//! Native display-only rows; no command payload or activation authority.
use crate::native_model::RowRef;
use objc2::{rc::Retained, AnyThread, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{
    ns_string, NSBundle, NSDate, NSDateFormatter, NSDateFormatterStyle, NSPoint, NSRect, NSSize, NSString,
};
use ruycast_native::components::{self as ui, rect};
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
    drop(FIXED_ICONS.with(|icons| std::mem::take(&mut *icons.borrow_mut())));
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
                let folder = std::path::Path::new(&expanded.to_string()).is_dir();
                // A package, such as an app, is one file to its user.
                let package = folder && NSWorkspace::sharedWorkspace().isFilePackageAtPath(&expanded);
                (image, if folder && !package { FOLDER } else { FILE }.into())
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
/// The window drawings are made on this grid.
const WINDOW_GRID: f64 = 24.;
fn draw_window(layout: &str, scale: f64) {
    let black = NSColor::blackColor();
    black.setStroke();
    black.setFill();
    // At row size a line of the grid would be thinner than the symbols' lines.
    let weight = (1.4 * scale).max(1.1);
    let shape = |x: f64, y: f64, w: f64, h: f64, corner: f64| {
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(x * scale, y * scale, w * scale, h * scale), corner * scale, corner * scale)
    };
    let line = |points: &[(f64, f64)]| {
        let path = NSBezierPath::bezierPath();
        path.setLineWidth(weight);
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        for (index, (x, y)) in points.iter().enumerate() {
            let point = NSPoint::new(x * scale, y * scale);
            if index == 0 { path.moveToPoint(point) } else { path.lineToPoint(point) }
        }
        path.stroke();
    };
    let window = if layout == "restore" { shape(2.5, 8.5, 14., 11., 2.) } else { shape(2.5, 4.5, 19., 15., 2.) };
    window.setLineWidth(weight);
    window.stroke();
    let region = match layout {
        "left-half" => Some((0., 0., 0.5, 1.)),
        "right-half" => Some((0.5, 0., 0.5, 1.)),
        "first-third" => Some((0., 0., 1. / 3., 1.)),
        "center-third" => Some((1. / 3., 0., 1. / 3., 1.)),
        "last-third" => Some((2. / 3., 0., 1. / 3., 1.)),
        "first-two-thirds" => Some((0., 0., 2. / 3., 1.)),
        "last-two-thirds" => Some((1. / 3., 0., 2. / 3., 1.)),
        "top-half" => Some((0., 0., 1., 0.5)),
        "bottom-half" => Some((0., 0.5, 1., 0.5)),
        "top-left-quarter" => Some((0., 0., 0.5, 0.5)),
        "top-right-quarter" => Some((0.5, 0., 0.5, 0.5)),
        "bottom-left-quarter" => Some((0., 0.5, 0.5, 0.5)),
        "bottom-right-quarter" => Some((0.5, 0.5, 0.5, 0.5)),
        "center" => Some((0.25, 0.25, 0.5, 0.5)),
        "almost-maximize" => Some((0.1, 0.1, 0.8, 0.8)),
        _ => None,
    };
    if let Some((x, y, w, h)) = region {
        shape(4.5 + 15. * x, 6.5 + 11. * y, 15. * w, 11. * h, 0.8).fill();
        return;
    }
    match layout {
        "restore" => line(&[(7.5, 6.), (7.5, 4.5), (21.5, 4.5), (21.5, 15.5), (19., 15.5)]),
        "maximize" => {
            line(&[(7., 10.), (7., 8.), (10., 8.)]);
            line(&[(14., 8.), (17., 8.), (17., 10.)]);
            line(&[(7., 14.), (7., 16.), (10., 16.)]);
            line(&[(14., 16.), (17., 16.), (17., 14.)]);
        }
        "next-screen" | "previous-screen" => {
            let right = layout == "next-screen";
            let (back, tip) = if right { (14., 17.) } else { (10., 7.) };
            line(&[(7., 12.), (17., 12.)]);
            line(&[(back, 9.), (tip, 12.), (back, 15.)]);
            line(&[(12., 20.), (12., 22.)]);
            line(&[(8., 22.), (16., 22.)]);
        }
        _ => {}
    }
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
/// The icon of an app, or its placeholder until a worker has read it.
pub fn app_icon(id: &str, hidden: bool) -> Option<Retained<NSImage>> {
    if id.is_empty() {
        return NSImage::imageWithSystemSymbolName_accessibilityDescription(objc2_foundation::ns_string!("app.dashed"), None);
    }
    application(id, hidden).0.or_else(|| NSImage::imageWithSystemSymbolName_accessibilityDescription(objc2_foundation::ns_string!("app"), None))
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
const FOLDER: &str = "Folder";
const FILE: &str = "File";
/// What is at a path, once its icon has been looked up.
pub fn path_kind(path: &str) -> Option<String> {
    cached_at(&format!("path:{path}"), Instant::now()).filter(|entry| entry.image.is_some()).map(|entry| entry.name.clone())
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
pub fn check_cache(main: objc2::MainThreadMarker) -> Result<(), String> {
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
    // The worker waits with its first saturated key until the queue is full.
    let held = std::sync::Arc::new((std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false)));
    let resolver_held = held.clone();
    LOCAL_ICONS.with(|s| *s.borrow_mut() = Some(ruycast_native::local_icons::Service::new(
        std::sync::Arc::new(move |key| { std::thread::sleep(Duration::from_millis(100));
            if matches!(key, ruycast_native::local_icons::Key::Path(path) if path.starts_with("owned-saturated-")) {
                let (entered, full) = &*resolver_held;
                entered.store(true, std::sync::atomic::Ordering::SeqCst);
                let end = Instant::now() + Duration::from_secs(5);
                while !full.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < end { std::thread::sleep(Duration::from_millis(1)); }
            }
            objc2::rc::autoreleasepool(|_| {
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
    let _ = path_image("owned-saturated-0", false);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !held.0.load(std::sync::atomic::Ordering::SeqCst) {
        require(Instant::now() < deadline, "The worker did not take the first saturated key")?;
        std::thread::sleep(Duration::from_millis(1));
    }
    for i in 1..50 { let _ = path_image(&format!("owned-saturated-{i}"), false); }
    let dropped = ruycast_native::local_icons::Key::Path("owned-saturated-49".into());
    require(needs_retry(&dropped), "Saturation did not leave the later visible key retryable")?;
    held.1.store(true, std::sync::atomic::Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        std::thread::sleep(Duration::from_millis(5));
        let changed = poll();
        if changed.keys.iter().any(|key| matches!(key, ruycast_native::local_icons::Key::Path(path) if path.starts_with("owned-saturated-"))) { break; }
        require(Instant::now() < deadline, "Saturated worker did not release capacity")?;
    }
    // The worker tells that it is done before it takes the next key.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let _ = path_image("owned-saturated-49", false);
        if LOCAL_ICONS.with(|s| s.borrow().as_ref().is_some_and(|s| s.is_pending(&dropped))) { break; }
        require(Instant::now() < deadline, "Visible saturated key was not retried")?;
        std::thread::sleep(Duration::from_millis(5));
    }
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
    for (value, expected) in [("shift+ctrl+alt+cmd+left", "✦ ←"), ("cmd+alt+n", "⌥ ⌘ N")] {
        let (keys, label) = ruycast_native::presentation::shortcut(value);
        let caps = ruycast_native::components::key_caps(main, &keys, &label);
        require(texts(&caps) == [expected], "Native keycap readback lost its logical group")?;
        require(caps.accessibilityLabel().is_some_and(|spoken| spoken.to_string() == label), "Native keycap accessibility label changed")?;
        caps.setHidden(true);
        require(texts(&caps).is_empty(), "Hidden keycaps leaked into readback")?;
    }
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
thread_local! {
    /// Symbols and window drawings, which are the same for every row.
    static FIXED_ICONS: RefCell<std::collections::HashMap<String, Retained<NSImage>>> = RefCell::new(Default::default());
}
fn fixed(key: String, draw: impl FnOnce() -> Option<Retained<NSImage>>) -> Option<Retained<NSImage>> {
    if let Some(image) = FIXED_ICONS.with(|icons| icons.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let image = draw()?;
    FIXED_ICONS.with(|icons| icons.borrow_mut().insert(key, image.clone()));
    Some(image)
}
fn symbol(name: &str) -> Option<Retained<NSImage>> {
    fixed(name.into(), || NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None))
}
/// The icon of a row or an action; a symbol while its own icon is loading.
pub fn icon(icon: &Icon, hidden: bool) -> Option<Retained<NSImage>> {
    let (image, fallback) = match icon {
        Icon::Application(id) => (application(id, hidden).0, "app"),
        // Until macOS gives the icon, a name with an extension is a document.
        Icon::Path(path) => (path_image(path, hidden), if std::path::Path::new(path).extension().is_some() { "doc" } else { "folder" }),
        Icon::Symbol(name) => (None, *name),
        Icon::Named(name) => (symbol(name), "terminal"),
        Icon::Website { origin, application: app } => {
            let use_service = !hidden;
            // The owned hidden probe only installs a channel, with no worker.
            #[cfg(feature = "test-tools")]
            let use_service = use_service || WEBSITE_PROBE.with(|probe| probe.borrow().is_some());
            let png = use_service
                .then(|| WEBSITES.with(|s| s.borrow_mut().as_mut().and_then(|s| s.image(origin))))
                .flatten();
            let image = png.and_then(decoded_website).or_else(|| app.as_ref().and_then(|id| application(id, hidden).0));
            #[cfg(feature = "test-tools")]
            let image = if hidden { fixture(&format!("website:{origin}")).and_then(|v| v.0).or(image) } else { image };
            (image, "link")
        }
        Icon::Window(layout) => (window_image(layout), "macwindow"),
    };
    image.or_else(|| symbol(fallback))
}
fn window_image(layout: &str) -> Option<Retained<NSImage>> {
    fixed(format!("window:{layout}"), || {
        let layout = layout.to_owned();
        let draw = block2::RcBlock::new(move |bounds: NSRect| -> objc2::runtime::Bool {
            draw_window(&layout, bounds.size.width / WINDOW_GRID);
            true.into()
        });
        let side = ruycast_native::theme::size::GLYPH;
        let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), true, &draw);
        image.setTemplate(true);
        Some(image)
    })
}
/// The height of a row in the settings lists.
pub fn library_height(row: &RowRef<'_>) -> f64 {
    if row.is_group { LIBRARY_GROUP } else { size::ROW }
}
/// The heading of a group in the settings lists, close to its own rows.
const LIBRARY_GROUP: f64 = size::SECTION + space::S;
pub fn library_group(table: &NSTableView, title: &str, width: f64) -> Retained<NSView> {
    let kind = ns_string!("groupCell");
    let root = crate::native_library::reused::<NSView>(table, kind).unwrap_or_else(|| {
        let main = table.mtm();
        let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, LIBRARY_GROUP));
        root.setIdentifier(Some(kind));
        root.setAccessibilityElement(true);
        root.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
        root.addSubview(&ui::text(main, "", Type::Caption, ui::Role::Muted));
        root
    });
    let text = NSString::from_str(title);
    root.setFrameSize(NSSize::new(width, LIBRARY_GROUP));
    root.setAccessibilityLabel(Some(&text));
    if let Some(label) = root.subviews().firstObject().and_then(|view| view.downcast::<NSTextField>().ok()) {
        label.setStringValue(&text);
        label.setTextColor(Some(&ui::color(ui::Role::Muted)));
        label.setAccessibilityLabel(Some(&text));
        label.setFrame(rect(ui::TABLE_INSET - ui::TABLE_GAP / 2. - 2., space::S, (width - space::S).max(1.), Type::Caption.line()));
    }
    root
}
/// The first cell of a settings list: the shared row, its icon in the gutter.
pub fn library_title(table: &NSTableView, row: &RowRef<'_>, width: f64, hidden: bool) -> Retained<NSView> {
    // A row starts its icon after its own inset.
    let shift = space::M - (ui::TABLE_INSET - ui::TABLE_GAP / 2.);
    let kind = ns_string!("titleCell");
    let root = crate::native_library::reused::<NSView>(table, kind).unwrap_or_else(|| {
        let main = table.mtm();
        let root = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, size::ROW));
        root.setIdentifier(Some(kind));
        root.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
        let content = ui::name_row(main);
        content.setFrameOrigin(NSPoint::new(-shift, 0.));
        root.addSubview(&content);
        root
    });
    root.setFrameSize(NSSize::new(width, size::ROW));
    if let Some(content) = root.subviews().firstObject().and_then(|view| view.downcast::<ui::Shape>().ok()) {
        ui::fill_name_row(&content, icon(&row.icon, hidden).as_deref(), row.title, row.enabled, width + shift);
    }
    root.setAccessibilityLabel(Some(&NSString::from_str(row.title)));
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
        .is_some_and(|id| id.to_string() == ruycast_native::components::KEY_CAPS)
    {
        // One shortcut remains one logical readback value even though each
        // visible native keycap has its own text field.
        vec![values.join(" ")]
    } else {
        values
    }
}
