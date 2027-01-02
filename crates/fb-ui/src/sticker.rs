use super::DesktopSurfaceBridge;
use crate::editor::scroll::Tile;
use crate::theme;
use rune::{Color, Cx, El, OverlayHandle, Pixels, Tx, el, row};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub const STICKER_LIMIT: usize = 5;

/// This boundary exposes only the flattened output, never the editor's unmasked base.
pub trait StickerSource: Send + Sync {
    fn extent(&self) -> (u32, u32);
    fn rgba(&self) -> &[u8];
    fn export(&self, path: Option<PathBuf>, allow_replace: bool, valid: Arc<AtomicBool>) -> String;
}

pub struct StickerExport {
    image: Arc<dyn StickerSource>,
    path: Option<PathBuf>,
    allow_replace: bool,
    valid: Arc<AtomicBool>,
}
impl StickerExport {
    pub fn execute(self) -> String {
        self.image.export(self.path, self.allow_replace, self.valid)
    }
}

pub(crate) struct Request {
    pub image: Arc<dyn StickerSource>,
    pub valid: Arc<AtomicBool>,
    pub reply: mpsc::SyncSender<u64>,
}
pub(crate) enum Event {
    Open(Request),
    Presented(u64, bool),
    Close(u64),
    Resize(u64, (f32, f32)),
    Export(u64, Option<PathBuf>),
}

#[derive(Default)]
pub(crate) struct View {
    valid: Arc<AtomicBool>,
    id: u64,
    pixels: Option<Pixels>,
    tiles: Arc<[Tile]>,
    bridge: Option<DesktopSurfaceBridge>,
    extent: (u32, u32),
    scale: f32,
    display_percent: u32,
    menu: bool,
}
impl View {
    pub(crate) fn preview(w: u32, h: u32, menu: bool) -> Self {
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                match (x, y) {
                    (24..=240, 74..=92) => [25, 44, 40, 255],
                    (24..=190, 114..=138) => [11, 13, 15, 255],
                    (202..=360, 118..=134) => [98, 113, 110, 255],
                    _ => [244, 248, 246, 255],
                }
            })
            .collect();
        Self {
            valid: Arc::new(AtomicBool::new(true)),
            id: 2,
            pixels: Some(Pixels::from_rgba(w, h, pixels)),
            tiles: Arc::default(),
            bridge: None,
            extent: (w, h),
            scale: 1.0,
            display_percent: 100,
            menu,
        }
    }
    fn emit(&self, event: Event) {
        if let Some(bridge) = &self.bridge {
            bridge.sticker_event(event)
        }
    }
    fn size(&self) -> (f32, f32) {
        // Overlay sizes are logical. The zoom factor is relative to physical source pixels.
        let percent = match self.display_percent {
            0 => 100,
            value => value,
        };
        let factor = self.scale * 100.0 / percent as f32;
        let w = (self.extent.0 as f32 * factor).max(1.0);
        let h = (self.extent.1 as f32 * factor).max(1.0);
        if self.menu {
            // Keep the full sticker image visible; only ensure room for the top micro-capsule.
            (w.max(360.0), h.max(48.0))
        } else {
            (w, h)
        }
    }
    fn zoom(&mut self, scale: f32) {
        let side = self.extent.0.max(self.extent.1).max(1) as f32;
        self.scale = if self.tiles.is_empty() {
            scale.clamp(0.25, 4.)
        } else {
            scale.clamp((1024. / side).min(0.25), (8192. / side).min(4.))
        };
        self.emit(Event::Resize(self.id, self.size()));
    }
    fn toggle_menu(&mut self) {
        self.menu = !self.menu;
        self.emit(Event::Resize(self.id, self.size()));
    }
}

pub(crate) fn view(state: &View, _: &mut Cx<View>) -> El {
    let base = el().key("sticker-image").w_full().h_full();
    let base = if let Some(image) = &state.pixels {
        base.pixels(image)
    } else if !state.tiles.is_empty() {
        let scale = state.scale * 100. / state.display_percent.max(100) as f32;
        let (w, h) = (state.extent.0 as f32 * scale, state.extent.1 as f32 * scale);
        let size = state.size();
        base.child(Tile::paint(
            &state.tiles,
            el().absolute((size.0 - w) * 0.5, (size.1 - h) * 0.5)
                .size(w, h),
            scale,
        ))
    } else {
        return el();
    };
    let base = base
        .border(1., theme::card_ink_primary().alpha(0.18))
        .cursor(rune::Cursor::Grab)
        .hit()
        .on_drag(|_: &mut View, drag, tx: &mut Tx| {
            // `window_drag_thresholded()` is ignored by Rune whenever the same node also
            // handles `on_double_press`. Start the OS window move explicitly once pointer
            // travel crosses the drag threshold so dragging and double-click zoom reset coexist.
            if !drag.cancelled()
                && matches!(drag.phase, rune::Phase::Move)
                && drag.dx.hypot(drag.dy) >= 3.0
            {
                tx.drag_window();
            }
        })
        .on_secondary_press(|s: &mut View, _, _| s.toggle_menu())
        .on_double_press(|s: &mut View, _: &mut Tx| s.zoom(1.0))
        .on_wheel(|s: &mut View, wheel: rune::WheelEvent, _: &mut Tx| {
            if !wheel.cancelled && wheel.dy != 0.0 {
                s.zoom(s.scale * if wheel.dy > 0.0 { 1.1 } else { 1.0 / 1.1 });
            }
            true
        });
    if !state.menu {
        return base;
    }
    let capsule_btn =
        |label: &'static str, width: f32, ink: Color, action: fn(&mut View, &mut Tx)| {
            el().key(format!("sticker-{label}"))
                .role("button")
                .label(label)
                .center()
                .radius(13.)
                .hover_fill(Color::WHITE.alpha(0.12))
                .size(width, 26.)
                .hit()
                .child(theme::label(label, 12., 550., ink))
                .on_press(action)
        };
    let (win_w, _) = state.size();
    let capsule_w = 348.0_f32;
    let capsule_x = ((win_w - capsule_w) / 2.0).max(4.0);
    let capsule = row()
        .key("sticker-menu")
        .absolute(capsule_x, 8.0)
        .size(capsule_w, 34.0)
        .radius(17.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.92))
        .border(1., Color::WHITE.alpha(0.16))
        .shadow(6., 18., Color::BLACK.alpha(0.45))
        .child(el().w(8.))
        .child(el().w(62.).center().child(
            theme::tnum_label(format!("#{}", state.id), 12., 650., theme::hud_mint()).truncate(),
        ))
        .child(el().size(1., 14.).fill(Color::WHITE.alpha(0.18)))
        .child(el().w(6.))
        .child(capsule_btn("复制", 56., Color::WHITE, |s, _| {
            s.toggle_menu();
            s.emit(Event::Export(s.id, None))
        }))
        .child(el().w(4.))
        .child(capsule_btn("另存为", 66., Color::WHITE, |s, tx| {
            let id = s.id;
            let valid = s.valid.clone();
            s.toggle_menu();
            tx.save_file(
                rune::FileDialogOptions::new()
                    .filter("PNG", &["png"])
                    .add_to_recent(false),
                move |s: &mut View, result, _| {
                    if s.id == id
                        && valid.load(Ordering::Acquire)
                        && let Ok(Some(mut path)) = result
                    {
                        path.set_extension("png");
                        s.emit(Event::Export(id, Some(path)));
                    }
                },
            );
        }))
        .child(el().w(4.))
        .child(el().size(1., 14.).fill(Color::WHITE.alpha(0.18)))
        .child(el().w(4.))
        .child(capsule_btn("关闭", 56., theme::hud_danger(), |s, _| {
            s.emit(Event::Close(s.id))
        }))
        .child(el().w(4.))
        .child(capsule_btn(
            "返回",
            56.,
            theme::hud_ink_secondary(),
            |s, _| s.toggle_menu(),
        ));
    base.child(capsule)
}

struct CopyState {
    id: u64,
    image: Arc<dyn StickerSource>,
    pending: Option<(Arc<AtomicBool>, mpsc::SyncSender<u64>)>,
    valid: Arc<AtomicBool>,
    visible: bool,
}
struct Slot {
    handle: OverlayHandle<View>,
    copy: Option<CopyState>,
    closing: Arc<AtomicBool>,
}
impl Slot {
    fn clear(&mut self) {
        if let Some(copy) = self.copy.take() {
            copy.valid.store(false, Ordering::Release);
            self.closing = Arc::new(AtomicBool::new(true));
            let closing = self.closing.clone();
            self.handle.hide();
            self.handle
                .after_hidden(move |_, _| closing.store(false, Ordering::Release));
            self.handle.update(|s, _| *s = View::default());
        }
    }
}

#[derive(Default)]
pub(crate) struct Board {
    slots: Vec<Slot>,
    next: u64,
}
impl Board {
    pub fn new(handles: Vec<OverlayHandle<View>>) -> Self {
        Self {
            slots: handles
                .into_iter()
                .take(STICKER_LIMIT)
                .map(|handle| Slot {
                    handle,
                    copy: None,
                    closing: Arc::new(AtomicBool::new(false)),
                })
                .collect(),
            next: 1,
        }
    }
    pub fn ids(&self) -> Vec<u64> {
        self.slots
            .iter()
            .filter_map(|s| s.copy.as_ref().map(|c| c.id))
            .collect()
    }
    pub fn count(&self) -> usize {
        self.slots.iter().filter(|s| s.copy.is_some()).count()
    }
    fn slot(&mut self, id: u64) -> Option<&mut Slot> {
        self.slots
            .iter_mut()
            .find(|s| s.copy.as_ref().is_some_and(|c| c.id == id))
    }
    pub fn open(&mut self, req: Request, bridge: &DesktopSurfaceBridge, display_percent: u32) {
        let Some(slot) = self.slots.iter_mut().find(|s| s.copy.is_none()) else {
            return;
        };
        let (w, h) = req.image.extent();
        if w == 0
            || h == 0
            || (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                != Some(req.image.rgba().len())
            || !req.valid.load(Ordering::Acquire)
            || slot.handle.failure().is_some()
        {
            return;
        }
        let id = self.next;
        self.next += 1;
        let valid = Arc::new(AtomicBool::new(true));
        let tiles = Tile::split((w, h), req.image.rgba());
        let view = View {
            valid: valid.clone(),
            id,
            extent: (w, h),
            display_percent,
            scale: if tiles.is_empty() {
                1.
            } else {
                2048. / w.max(h) as f32
            },
            menu: false,
            bridge: Some(bridge.clone()),
            pixels: tiles
                .is_empty()
                .then(|| Pixels::from_rgba(w, h, req.image.rgba().to_vec())),
            tiles,
        };
        if !req.valid.load(Ordering::Acquire) {
            return;
        }
        slot.copy = Some(CopyState {
            id,
            image: req.image,
            pending: Some((req.valid, req.reply)),
            valid,
            visible: true,
        });
        slot.handle.resize(view.size());
        slot.handle
            .set_placement(Some(rune::OverlayPlacement::AtPointer {
                offset: (12.0, 12.0),
            }));
        slot.handle.update(move |s, _| *s = view);
        slot.handle.show();
        let callback = bridge.clone();
        slot.handle.after_presented(move |s, outcome, _| {
            callback.sticker_event(Event::Presented(id, s.id == id && outcome.is_presented()));
        });
    }
    pub fn presented(&mut self, id: u64, shown: bool) {
        let Some(slot) = self.slot(id) else { return };
        let Some((valid, reply)) = slot.copy.as_mut().and_then(|c| c.pending.take()) else {
            return;
        };
        if !shown || !valid.load(Ordering::Acquire) || reply.send(id).is_err() {
            slot.clear()
        }
    }
    pub fn discard_revoked(&mut self) {
        for slot in &mut self.slots {
            if slot
                .copy
                .as_ref()
                .and_then(|c| c.pending.as_ref())
                .is_some_and(|(v, _)| !v.load(Ordering::Acquire))
            {
                slot.clear()
            }
        }
    }
    pub fn close(&mut self, id: u64) {
        if let Some(slot) = self.slot(id) {
            slot.clear()
        }
    }
    pub fn resize(&mut self, id: u64, size: (f32, f32)) {
        if let Some(slot) = self.slot(id) {
            slot.handle.resize(size)
        }
    }
    pub fn export(
        &mut self,
        id: u64,
        path: Option<PathBuf>,
        allow_replace: bool,
    ) -> Option<StickerExport> {
        let copy = self.slot(id)?.copy.as_ref()?;
        (copy.visible && copy.pending.is_none()).then(|| StickerExport {
            image: copy.image.clone(),
            path,
            allow_replace,
            valid: copy.valid.clone(),
        })
    }
    pub fn lock(&mut self) {
        for slot in &mut self.slots {
            if let Some(copy) = &mut slot.copy {
                if copy.pending.is_some() {
                    slot.clear();
                    continue;
                }
                copy.valid.store(false, Ordering::Release);
                copy.visible = false;
                slot.handle.hide();
            }
        }
    }
    pub fn restore(&mut self) {
        for slot in &mut self.slots {
            if let Some(copy) = &mut slot.copy
                && !copy.visible
            {
                copy.valid = Arc::new(AtomicBool::new(true));
                let valid = copy.valid.clone();
                slot.handle.update(move |s, _| {
                    s.valid = valid;
                    if s.menu {
                        s.toggle_menu()
                    }
                });
                copy.visible = true;
                slot.handle.show();
            }
        }
    }
    pub fn resume_after_capture(&self) {
        for slot in &self.slots {
            if slot.copy.as_ref().is_some_and(|c| c.visible) {
                slot.handle.show()
            }
        }
    }
    pub fn hide_confirmed(&self, done: impl FnOnce() + Send + 'static) {
        // Never wait for a compositor callback on a window that has not opened.
        // A recently closed slot still needs confirmation until its native hide completes.
        let active = self
            .slots
            .iter()
            .filter(|s| s.copy.is_some() || s.closing.load(Ordering::Acquire));
        let count = active.clone().count();
        if count == 0 {
            done();
            return;
        }
        let shared = Arc::new(std::sync::Mutex::new((count, Some(done))));
        for slot in active {
            slot.handle.hide();
            let shared = shared.clone();
            slot.handle.after_hidden(move |_, _| {
                let mut guard = shared.lock().unwrap();
                guard.0 -= 1;
                if guard.0 == 0
                    && let Some(done) = guard.1.take()
                {
                    done()
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct TestImage;
    impl StickerSource for TestImage {
        fn extent(&self) -> (u32, u32) {
            (2, 1)
        }
        fn rgba(&self) -> &[u8] {
            &[0, 0, 0, 255, 1, 2, 3, 255]
        }
        fn export(&self, _: Option<PathBuf>, _: bool, _: Arc<AtomicBool>) -> String {
            unreachable!()
        }
    }

    fn board() -> Board {
        Board::new(
            (0..STICKER_LIMIT)
                .map(|_| OverlayHandle::pending().1)
                .collect(),
        )
    }

    fn request() -> (Request, mpsc::Receiver<u64>) {
        let (reply, rx) = mpsc::sync_channel(1);
        (
            Request {
                image: Arc::new(TestImage),
                valid: Arc::new(AtomicBool::new(true)),
                reply,
            },
            rx,
        )
    }

    #[test]
    fn a_sticker_is_committed_only_after_its_own_present_receipt() {
        let mut board = board();
        let bridge = DesktopSurfaceBridge::new();
        let (req, rx) = request();
        board.open(req, &bridge, 100);
        assert!(rx.try_recv().is_err());
        board.presented(1, false);
        assert!(rx.try_recv().is_err());
        assert_eq!(board.count(), 0);
        let (req, rx) = request();
        board.open(req, &bridge, 100);
        board.presented(1, true);
        assert!(rx.try_recv().is_err());
        board.presented(2, true);
        assert_eq!(rx.try_recv().unwrap(), 2);
        assert_eq!(board.count(), 1);
    }

    #[test]
    fn revoked_and_locked_stickers_cannot_commit_or_export() {
        let mut board = board();
        let bridge = DesktopSurfaceBridge::new();
        let (req, rx) = request();
        let valid = req.valid.clone();
        board.open(req, &bridge, 100);
        valid.store(false, Ordering::Release);
        board.presented(1, true);
        assert!(rx.try_recv().is_err());
        assert_eq!(board.count(), 0);
        let (req, rx) = request();
        board.open(req, &bridge, 100);
        board.presented(2, true);
        let id = rx.try_recv().unwrap();
        let export = board.export(id, None, false).unwrap();
        board.lock();
        assert!(!export.valid.load(Ordering::Acquire));
        assert!(board.export(id, None, false).is_none());
        board.restore();
        assert!(board.export(id, None, false).is_some());
        assert!(!export.valid.load(Ordering::Acquire));
    }

    #[test]
    fn sixth_sticker_never_evicts_a_copy_and_late_close_does_not_affect_reused_slot() {
        let mut board = board();
        let bridge = DesktopSurfaceBridge::new();
        for i in 1..=5 {
            let (req, rx) = request();
            board.open(req, &bridge, 100);
            board.presented(i, true);
            assert_eq!(rx.try_recv().unwrap(), i);
        }
        let (req, rx) = request();
        board.open(req, &bridge, 100);
        assert!(rx.try_recv().is_err());
        assert_eq!(board.ids(), vec![1, 2, 3, 4, 5]);
        board.close(3);
        let (req, rx) = request();
        board.open(req, &bridge, 100);
        board.presented(6, true);
        assert_eq!(rx.try_recv().unwrap(), 6);
        board.close(3);
        assert_eq!(board.ids(), vec![1, 2, 6, 4, 5]);
    }

    #[test]
    fn tall_stickers_render_all_tiles_with_a_bounded_window() {
        let mut s = View {
            extent: (160, 15960),
            display_percent: 150,
            tiles: Tile::split((160, 15960), &vec![255; 160 * 15960 * 4]),
            ..Default::default()
        };
        assert_eq!(s.tiles.len(), 4);
        s.zoom(4.);
        assert!(s.size().1 * 1.5 <= 8192.1);
        s.zoom(2048. / 15960.);
        let size = s.size();
        let mut rt = rune::Runtime::new(s, view, size, rune::Env::new(false, 1.5));
        rt.frame(0.);
        assert!(rt.find("sticker-image").is_some());
    }

    #[test]
    fn long_id_keeps_menu_actions_inside_sticker_and_return_restores_image() {
        let state = View {
            id: u64::MAX,
            menu: true,
            pixels: Some(Pixels::from_rgba(1, 1, vec![255; 4])),
            ..Default::default()
        };
        let size = state.size();
        let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(false, 2.));
        rt.frame(0.);
        let mut right = 70.;
        for key in [
            "sticker-复制",
            "sticker-另存为",
            "sticker-关闭",
            "sticker-返回",
        ] {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            assert!(x > right && x + w <= size.0 && y >= 0. && y + h <= size.1);
            right = x + w;
        }
        let (x, y) = rt.find("sticker-返回").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(rt.find("sticker-image").is_some());
    }

    #[test]
    fn rune_sticker_accepts_wheel_double_press_and_secondary_press() {
        let state = View {
            id: 1,
            extent: (200, 100),
            scale: 1.0,
            pixels: Some(Pixels::from_rgba(200, 100, vec![255; 200 * 100 * 4])),
            ..Default::default()
        };
        let mut rt = rune::Runtime::new(state, view, (200.0, 100.0), rune::Env::new(false, 1.0));
        rt.frame(0.0);
        let (x, y) = rt.find("sticker-image").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 12.0, y + 6.0);
        rt.frame(0.016);
        assert_eq!(rt.take_titlebar_action(), Some(rune::TitlebarAction::Drag));
        rt.pointer_up(x + 12.0, y + 6.0);
        rt.frame(0.016);
        rt.wheel_event(rune::WheelEvent::new(0.0, 40.0).at(x, y));
        rt.frame(0.016);
        assert!(rt.state.scale > 1.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
        }
        assert_eq!(rt.state.scale, 1.0);
        assert_eq!(rt.take_titlebar_action(), None);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
        assert!(rt.state.menu);
    }

    #[test]
    fn reset_preserves_physical_pixels_at_scaled_desktop_dpi() {
        for display_percent in [100, 125, 150, 200] {
            let mut view = View {
                extent: (1540, 509),
                display_percent,
                ..Default::default()
            };
            view.zoom(0.5);
            view.zoom(1.0);
            let (w, h) = view.size();
            let dpi = display_percent as f32 / 100.;
            assert_eq!(((w * dpi).round(), (h * dpi).round()), (1540., 509.));
        }
    }

    #[test]
    fn zoom_has_limits_and_reset_uses_source_size() {
        let mut view = View {
            extent: (200, 100),
            ..Default::default()
        };
        view.zoom(0.1);
        assert_eq!(view.size(), (50.0, 25.0));
        view.zoom(10.0);
        assert_eq!(view.size(), (800.0, 400.0));
        view.zoom(1.0);
        assert_eq!(view.size(), (200.0, 100.0));
    }

    #[test]
    fn menu_preserves_full_image_dimensions_for_normal_stickers() {
        let mut view = View::preview(420, 220, false);
        assert_eq!(view.size(), (420.0, 220.0));
        view.toggle_menu();
        assert_eq!(view.size(), (420.0, 220.0));
        let mut rt = rune::Runtime::new(
            view,
            super::view,
            (420.0, 220.0),
            rune::Env::new(false, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("sticker-image").is_some());
        assert!(rt.find("sticker-menu").is_some());
    }
}
