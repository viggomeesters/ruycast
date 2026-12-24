//! Main-thread owner of the background services. Their errors end here and
//! never reach the run-loop callback that carries the launcher.
use crate::{native_auto_quit::Monitor, native_services::ClipboardMonitor};
use objc2::MainThreadMarker;
use ruycast_native::{
    background::{Board, Service},
    profile::ProfilePaths,
};
use std::sync::Arc;
type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Owner {
    main: MainThreadMarker,
    board: Board,
    clipboard: Option<ClipboardMonitor>,
    auto_quit: Option<(ProfilePaths, Option<Monitor>)>,
    wake: Option<Wake>,
    changed: Wake,
}
impl Owner {
    pub fn new(
        main: MainThreadMarker,
        board: Board,
        clipboard: Option<ClipboardMonitor>,
        auto_quit: Option<ProfilePaths>,
        changed: Wake,
    ) -> Self {
        Self {
            main,
            board,
            clipboard,
            auto_quit: auto_quit.map(|paths| (paths, None)),
            wake: None,
            changed,
        }
    }
    pub fn start(&mut self, wake: Wake) {
        self.board.attach_wake(wake.clone());
        self.wake = Some(wake);
        self.step(Service::ClipboardCapture, true);
        self.step(Service::AutoQuit, true);
    }
    pub fn pump(&mut self) {
        let restarted = self.board.take_restart();
        for service in &restarted {
            self.step(*service, true);
        }
        if !restarted.is_empty() {
            (self.changed)();
        }
        self.step(Service::ClipboardCapture, false);
        self.step(Service::AutoQuit, false);
    }
    fn step(&mut self, service: Service, start: bool) {
        let Some(wake) = self.wake.clone() else { return };
        let (main, board, clipboard, auto_quit) = (self.main, &self.board, &mut self.clipboard, &mut self.auto_quit);
        let failed = self.board.failed_step(service, || match service {
            Service::ClipboardCapture => match clipboard {
                Some(monitor) if start => monitor.start(wake),
                Some(monitor) => monitor.pump(),
                None => Ok(()),
            },
            Service::AutoQuit => match auto_quit {
                Some((paths, monitor)) if start => {
                    monitor.insert(Monitor::new(main, paths.clone(), board.clone())).start(wake)
                }
                Some((_, Some(monitor))) => monitor.pump(),
                _ => Ok(()),
            },
        });
        if failed {
            self.retire(service);
            (self.changed)();
        }
    }
    fn retire(&mut self, service: Service) {
        match service {
            Service::ClipboardCapture => {
                if let Some(monitor) = &mut self.clipboard {
                    monitor.stop();
                }
            }
            Service::AutoQuit => {
                if let Some((_, monitor)) = &mut self.auto_quit {
                    monitor.take();
                }
            }
        }
    }
    pub fn stop(&mut self) {
        self.wake = None;
        self.retire(Service::ClipboardCapture);
        self.retire(Service::AutoQuit);
    }
}
