//! A preview of one file in a window of our own, drawn by the Quick Look view
//! of macOS. The shared Quick Look panel wants the keyboard and an active app;
//! the launcher has neither to give, so it keeps the focus and its keys work
//! on. The preview closes together with the launcher.
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
use objc2::{msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const SIZE: NSSize = NSSize { width: 720., height: 540. };

struct Open {
    path: PathBuf,
    panel: Retained<NSPanel>,
    view: Retained<NSView>,
    watch: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}
thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}
fn class() -> Result<&'static AnyClass, String> {
    // Loaded for the first preview only.
    unsafe {
        libc::dlopen(
            c"/System/Library/Frameworks/Quartz.framework/Frameworks/QuickLookUI.framework/QuickLookUI".as_ptr(),
            libc::RTLD_LAZY | libc::RTLD_GLOBAL,
        );
    }
    AnyClass::get(c"QLPreviewView").ok_or_else(|| "Quick Look is unavailable.".into())
}
/// The complete window with the file in it, not shown yet.
fn build(main: MainThreadMarker, path: &Path) -> Result<Open, String> {
    if path.symlink_metadata().is_err() {
        return Err("This file is no longer there.".into());
    }
    let name = path.to_str().ok_or("This file name cannot be used here.")?;
    let frame = NSRect::new(NSPoint::new(0., 0.), SIZE);
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable | NSWindowStyleMask::UtilityWindow | NSWindowStyleMask::NonactivatingPanel;
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(main), frame, style, NSBackingStoreType::Buffered, false);
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setHidesOnDeactivate(false);
    panel.setTitle(&NSString::from_str(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()));
    let url = NSURL::fileURLWithPath(&NSString::from_str(name));
    // SAFETY: the documented initializer and item of QLPreviewView, an NSView;
    // 0 is its normal style and an NSURL is a preview item.
    let view = unsafe {
        let view: Allocated<AnyObject> = msg_send![class()?, alloc];
        let view: Option<Retained<AnyObject>> = msg_send![view, initWithFrame: frame, style: 0usize];
        let view = view.and_then(|view| view.downcast::<NSView>().ok()).ok_or("Quick Look is unavailable.")?;
        let _: () = msg_send![&*view, setPreviewItem: &*url];
        view
    };
    view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    panel.setContentView(Some(&view));
    Ok(Open { path: path.into(), panel, view, watch: None })
}
/// Shows the file, or closes the preview when it already shows this file.
pub fn toggle(main: MainThreadMarker, path: &Path) -> Result<(), String> {
    let showing = OPEN.with(|open| open.borrow().as_ref().is_some_and(|open| open.path == path && open.panel.isVisible()));
    close();
    if showing {
        return Ok(());
    }
    let mut open = build(main, path)?;
    open.panel.center();
    if let Some(launcher) = NSApplication::sharedApplication(main).keyWindow() {
        open.panel.setLevel(launcher.level() + 1);
        open.watch = Some(watch(main, &launcher));
    }
    open.panel.orderFrontRegardless();
    OPEN.with(|slot| *slot.borrow_mut() = Some(open));
    Ok(())
}
/// Closes the preview once the launcher goes, unless the user moved to it.
fn watch(main: MainThreadMarker, launcher: &NSWindow) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let block = RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
        let moved = OPEN.with(|open| open.borrow().as_ref().is_some_and(|open| {
            NSApplication::sharedApplication(main).keyWindow().is_some_and(|key| std::ptr::eq(&*key, &**open.panel))
        }));
        if !moved {
            close();
        }
    });
    unsafe { NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(NSWindowDidResignKeyNotification), Some(launcher), None, &block) }
}
pub fn close() {
    let Some(open) = OPEN.with(|open| open.borrow_mut().take()) else { return };
    if let Some(watch) = &open.watch {
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(watch.as_ref()) };
    }
    // The view lets go of the file here and is not used again.
    unsafe {
        let _: () = msg_send![&*open.view, close];
    }
    open.panel.orderOut(None);
}
/// Builds and closes the real preview of a file without showing it.
#[cfg(any(test, feature = "test-tools"))]
pub fn check(main: MainThreadMarker, path: &Path) -> Result<(), String> {
    let open = build(main, path)?;
    let item: Option<Retained<NSURL>> = unsafe { msg_send![&*open.view, previewItem] };
    let shown = item.and_then(|item| item.path()).map(|path| path.to_string());
    if open.panel.isVisible() || shown.as_deref() != path.to_str() || open.panel.canBecomeMainWindow() {
        return Err(format!("unexpected preview: {shown:?}"));
    }
    OPEN.with(|slot| *slot.borrow_mut() = Some(open));
    close();
    if build(main, Path::new("/nonexistent/own file")).is_ok() {
        return Err("a missing file has a preview".into());
    }
    Ok(())
}
