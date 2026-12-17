//! Open Webcam: a floating window with a live preview of the default camera.
//! AppKit and capture objects stay on the main thread. Starting and stopping
//! the capture session blocks, so a short-lived worker does that under a gate
//! that keeps a late start from turning the camera on after the window closed.
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityImageRole, NSAlert, NSAlertFirstButtonReturn, NSApplication, NSBackingStoreType, NSFloatingWindowLevel, NSPanel, NSView, NSWindowDelegate,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureSession,
    AVCaptureVideoPreviewLayer, AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo,
};
use objc2_foundation::{
    NSBundle, NSNotification, NSObject, NSObjectProtocol, NSOperationQueue, NSPoint, NSRect, NSSize,
    NSString, NSURL,
};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

pub const DENIED: &str =
    "Camera access is off for Ruycast. Turn it on in System Settings → Privacy & Security → Camera.";
pub const RESTRICTED: &str = "Camera access is restricted on this Mac.";
pub const NO_CAMERA: &str = "No camera found. Connect a camera and try again.";
pub const UNAVAILABLE: &str = "The camera is unavailable. It may be in use by another app.";
pub const NOT_BUNDLED: &str = "Open Webcam needs the installed Ruycast app.";
const PRIVACY_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera";

/// What Open Webcam does for a camera permission and device state.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Open,
    /// Ask macOS for permission; the window opens once access is granted.
    Ask,
    Refuse(&'static str),
}
pub fn decide(status: AVAuthorizationStatus, has_camera: bool) -> Decision {
    if !has_camera {
        return Decision::Refuse(NO_CAMERA);
    }
    match status {
        AVAuthorizationStatus::Authorized => Decision::Open,
        AVAuthorizationStatus::NotDetermined => Decision::Ask,
        AVAuthorizationStatus::Restricted => Decision::Refuse(RESTRICTED),
        _ => Decision::Refuse(DENIED),
    }
}

/// Serializes start and stop; `true` once the window closed.
type Gate = Arc<Mutex<bool>>;
struct Session(Retained<AVCaptureSession>);
// AVCaptureSession may be started and stopped from any thread; the worker only
// calls startRunning/stopRunning while it holds the gate.
unsafe impl Send for Session {}

pub struct State {
    session: Retained<AVCaptureSession>,
    gate: Gate,
}
define_class!(
    #[unsafe(super = NSPanel)]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    pub struct WebcamWindow;
    impl WebcamWindow {
        #[unsafe(method(cancelOperation:))]
        fn cancel(&self, _: Option<&NSObject>) {
            self.performClose(None);
        }
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
    unsafe impl NSObjectProtocol for WebcamWindow {}
    unsafe impl NSWindowDelegate for WebcamWindow {
        #[unsafe(method(windowWillClose:))]
        fn closing(&self, _: &NSNotification) {
            self.stop();
        }
    }
);
impl WebcamWindow {
    fn stop(&self) {
        let gate = self.ivars().gate.clone();
        let session = Session(self.ivars().session.clone());
        std::thread::spawn(move || {
            let session = session;
            let mut closed = gate.lock().unwrap_or_else(|p| p.into_inner());
            *closed = true;
            unsafe { session.0.stopRunning() };
        });
    }
    pub fn is_running(&self) -> bool {
        unsafe { self.ivars().session.isRunning() }
    }
}
thread_local! {
    // The last window stays here after closing, so AppKit never releases it
    // while it is still delivering the close; the next open replaces it.
    static WINDOW: RefCell<Option<Retained<WebcamWindow>>> = const { RefCell::new(None) };
}

/// Opens the preview, asks for permission, or explains why it cannot.
pub fn open(main: MainThreadMarker) -> Result<(), String> {
    // Without a camera usage description macOS terminates the process on the
    // first camera access, so a host running outside the app bundle refuses.
    if NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&NSString::from_str("NSCameraUsageDescription"))
        .is_none()
    {
        return Err(NOT_BUNDLED.into());
    }
    let video = unsafe { AVMediaTypeVideo }.ok_or(UNAVAILABLE)?;
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) };
    let camera = unsafe { AVCaptureDevice::defaultDeviceWithMediaType(video) };
    match decide(status, camera.is_some()) {
        Decision::Open => {
            let camera = camera.ok_or(NO_CAMERA)?;
            show(main, &camera)
        }
        Decision::Ask => {
            let granted = RcBlock::new(|granted: Bool| {
                let granted = granted.as_bool();
                let later = RcBlock::new(move || {
                    if let Some(main) = MainThreadMarker::new() {
                        if granted {
                            if let Err(message) = open(main) {
                                alert(main, &message, false);
                            }
                        } else {
                            alert(main, DENIED, true);
                        }
                    }
                });
                unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&later) };
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &granted) };
            Ok(())
        }
        // Explained in a dialog after the launcher has closed: a launcher
        // message would disappear with the launcher.
        Decision::Refuse(DENIED) => {
            later(move |main| alert(main, DENIED, true));
            Ok(())
        }
        Decision::Refuse(message) => Err(message.into()),
    }
}

/// Runs `work` on the main thread after the current action has returned.
fn later(work: impl Fn(MainThreadMarker) + 'static) {
    let block = RcBlock::new(move || {
        if let Some(main) = MainThreadMarker::new() {
            work(main);
        }
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}
fn alert(main: MainThreadMarker, message: &str, offer_settings: bool) {
    let alert = NSAlert::new(main);
    alert.setMessageText(&NSString::from_str("Open Webcam"));
    alert.setInformativeText(&NSString::from_str(message));
    if offer_settings {
        alert.addButtonWithTitle(&NSString::from_str("Open Privacy Settings"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    }
    NSApplication::sharedApplication(main).activate();
    if alert.runModal() == NSAlertFirstButtonReturn && offer_settings {
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(PRIVACY_PANE)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }
}

fn show(main: MainThreadMarker, camera: &AVCaptureDevice) -> Result<(), String> {
    let open = WINDOW.with(|w| {
        w.borrow()
            .as_ref()
            .filter(|window| window.isVisible() || window.isMiniaturized())
            .cloned()
    });
    if let Some(window) = open {
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        window.orderFrontRegardless();
        window.makeKeyAndOrderFront(None);
        NSApplication::sharedApplication(main).activate();
        return Ok(());
    }
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(camera) }
        .map_err(|_| UNAVAILABLE.to_string())?;
    let session = unsafe { AVCaptureSession::new() };
    if !unsafe { session.canAddInput(&input) } {
        return Err(UNAVAILABLE.into());
    }
    unsafe { session.addInput(&input) };
    let layer = unsafe { AVCaptureVideoPreviewLayer::layerWithSession(&session) };
    if let Some(gravity) = unsafe { AVLayerVideoGravityResizeAspectFill } {
        unsafe { layer.setVideoGravity(gravity) };
    }
    // Show the picture like a mirror, as other camera previews on macOS do.
    if let Some(connection) = unsafe { layer.connection() } {
        if unsafe { connection.isVideoMirroringSupported() } {
            unsafe {
                connection.setAutomaticallyAdjustsVideoMirroring(false);
                connection.setVideoMirrored(true);
            }
        }
    }
    let gate: Gate = Arc::new(Mutex::new(false));
    let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(640., 360.));
    let window = WebcamWindow::alloc(main).set_ivars(State {
        session: session.clone(),
        gate: gate.clone(),
    });
    let window: Retained<WebcamWindow> = unsafe {
        msg_send![super(window), initWithContentRect: frame, styleMask: NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable | NSWindowStyleMask::Miniaturizable, backing: NSBackingStoreType::Buffered, defer: false]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("Webcam"));
    window.setHidesOnDeactivate(false);
    window.setLevel(NSFloatingWindowLevel);
    window.setContentMinSize(NSSize::new(320., 180.));
    window.setDelegate(Some(ProtocolObject::from_ref(&*window)));
    let view = NSView::initWithFrame(NSView::alloc(main), frame);
    // A layer-hosting view: the preview layer is the view's own layer, so it
    // follows every resize of the window.
    unsafe {
        let _: () = msg_send![&*view, setLayer: &*layer];
    }
    view.setWantsLayer(true);
    view.setAccessibilityElement(true);
    view.setAccessibilityRole(Some(unsafe { NSAccessibilityImageRole }));
    view.setAccessibilityLabel(Some(&NSString::from_str("Live camera preview")));
    window.setContentView(Some(&view));
    window.center();
    let running = Session(session);
    std::thread::spawn(move || {
        let running = running;
        let closed = gate.lock().unwrap_or_else(|p| p.into_inner());
        if !*closed {
            unsafe { running.0.startRunning() };
            if !unsafe { running.0.isRunning() } {
                // Say so in the window instead of showing a black picture.
                later(|_| {
                    if let Some(window) = current().filter(|w| w.isVisible() && !w.is_running()) {
                        window.setSubtitle(&NSString::from_str(UNAVAILABLE));
                    }
                });
            }
        }
    });
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(main).activate();
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
    Ok(())
}

/// The open preview window, for owned tests.
pub fn current() -> Option<Retained<WebcamWindow>> {
    WINDOW.with(|w| w.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_and_camera_states_choose_one_outcome() {
        assert_eq!(decide(AVAuthorizationStatus::Authorized, true), Decision::Open);
        assert_eq!(decide(AVAuthorizationStatus::NotDetermined, true), Decision::Ask);
        assert_eq!(decide(AVAuthorizationStatus::Denied, true), Decision::Refuse(DENIED));
        assert_eq!(decide(AVAuthorizationStatus::Restricted, true), Decision::Refuse(RESTRICTED));
        // Without a camera nothing is asked or opened, whatever the permission.
        for status in [
            AVAuthorizationStatus::Authorized,
            AVAuthorizationStatus::NotDetermined,
            AVAuthorizationStatus::Denied,
        ] {
            assert_eq!(decide(status, false), Decision::Refuse(NO_CAMERA));
        }
    }
}
