//! Desktop overlay surface hide/restore bridge for screenshot capture.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::thread;

use super::*;
use crate::sticker::StickerSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DesktopSurface {
    MainWindow,
    Island,
    Editor,
    Stickers,
}

/// A request sent by the capture worker and completed by the Rune UI thread.
pub struct DesktopSurfaceRequest {
    pub(super) capture: fb_core::CaptureId,
    pub(super) surface: DesktopSurface,
    pub(super) visible: bool,
    pub(super) reply: SyncSender<Result<(), String>>,
}

impl DesktopSurfaceRequest {
    pub fn surface(&self) -> DesktopSurface {
        self.surface
    }

    pub const fn visible(&self) -> bool {
        self.visible
    }

    pub fn respond(self, result: Result<(), String>) {
        let _ = self.reply.send(result);
    }
}

/// Thread-safe queue bridging the capture worker to Rune's UI thread. Rune handles are never
/// touched from the worker. Each request waits for an explicit UI-thread acknowledgement.
#[derive(Clone)]
pub struct DesktopSurfaceBridge {
    pub(super) stickers: Arc<Mutex<std::collections::VecDeque<Event>>>,
    queue: Arc<Mutex<std::collections::VecDeque<DesktopSurfaceRequest>>>,
    wake: Arc<Mutex<Option<DesktopWake>>>,
    pub(super) main_visible: Arc<Mutex<Option<VisibilityProbe>>>,
}

impl std::fmt::Debug for DesktopSurfaceBridge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopSurfaceBridge")
            .field(
                "queued",
                &self.queue.lock().map(|queue| queue.len()).unwrap_or(0),
            )
            .finish()
    }
}

impl DesktopSurfaceBridge {
    pub fn new() -> Self {
        Self {
            stickers: Default::default(),
            queue: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            wake: Arc::new(Mutex::new(None)),
            main_visible: Default::default(),
        }
    }

    pub fn set_waker(&self, waker: DesktopWake) {
        *self.wake.lock().expect("surface bridge wake lock poisoned") = Some(waker);
    }

    pub(crate) fn sticker_event(&self, event: Event) {
        self.stickers.lock().unwrap().push_back(event);
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake()
        }
    }

    pub fn present_sticker(
        &self,
        image: Arc<dyn StickerSource>,
        valid: Arc<AtomicBool>,
    ) -> Option<u64> {
        if !valid.load(Ordering::Acquire) || self.wake.lock().unwrap().is_none() {
            return None;
        }
        // A rendezvous prevents a late presentation from outliving an abandoned submission.
        let (reply, rx) = mpsc::sync_channel(0);
        self.sticker_event(Event::Open(sticker::Request {
            image,
            valid: valid.clone(),
            reply,
        }));
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(id) => Some(id),
            Err(_) => {
                valid.store(false, Ordering::Release);
                None
            }
        }
    }

    pub fn request(&self, surface: DesktopSurface, visible: bool) -> Result<(), String> {
        self.request_for(fb_core::CaptureId::default(), surface, visible)
    }

    pub fn request_for(
        &self,
        capture: fb_core::CaptureId,
        surface: DesktopSurface,
        visible: bool,
    ) -> Result<(), String> {
        let started = std::time::Instant::now();
        let (reply, response) = mpsc::sync_channel(1);
        self.queue
            .lock()
            .expect("surface bridge queue lock poisoned")
            .push_back(DesktopSurfaceRequest {
                capture,
                surface,
                visible,
                reply,
            });
        if let Some(waker) = self
            .wake
            .lock()
            .expect("surface bridge wake lock poisoned")
            .clone()
        {
            waker();
        }
        response
            .recv_timeout(std::time::Duration::from_secs(1))
            .map_err(|_| "Rune surface request timed out".to_owned())??;
        if !visible && let Some(is_visible) = self.main_visible.lock().unwrap().clone() {
            while is_visible() {
                if started.elapsed() >= Duration::from_secs(1) {
                    return Err("主窗口尚未隐藏".into());
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    }

    pub fn take_requests(&self) -> Vec<DesktopSurfaceRequest> {
        let mut queue = self
            .queue
            .lock()
            .expect("surface bridge queue lock poisoned");
        queue.drain(..).collect()
    }
}

impl Default for DesktopSurfaceBridge {
    fn default() -> Self {
        Self::new()
    }
}
