//! The same fullscreen Rune surface owns the live stitched preview, controls,
//! and the subsequent crop. Only the worker has access to the source window.
use super::{
    view::{PillStyle, bar_button},
    *,
};

// GPU image dimensions can be smaller than a valid long PNG. Tile the
// display copy only. Sampling, marks and exports keep physical coordinates.
#[derive(Debug)]
pub(crate) struct Tile {
    rect: RectPx,
    bytes: Arc<[u8]>,
    image: rune::Pixels,
}

impl Drop for Tile {
    fn drop(&mut self) {
        self.image.set_shared(0, 0, Arc::default());
        if let Some(bytes) = Arc::get_mut(&mut self.bytes) {
            fb_core::zeroize_bytes(bytes);
        }
    }
}

impl Tile {
    pub(crate) fn split((w, h): (u32, u32), pixels: &[u8]) -> Arc<[Self]> {
        const EDGE: u32 = 4096;
        if w.max(h) <= EDGE
            || w == 0
            || h == 0
            || u64::from(w) * u64::from(h) != (pixels.len() / 4) as u64
        {
            return Arc::default();
        }
        let mut tiles = Vec::new();
        for y in (0..h).step_by(EDGE as usize) {
            for x in (0..w).step_by(EDGE as usize) {
                let width = (w - x).min(EDGE);
                let height = (h - y).min(EDGE);
                let row = width as usize * 4;
                let bytes: Arc<[u8]> = if width == w {
                    let start = y as usize * row;
                    Arc::from(&pixels[start..start + row * height as usize])
                } else {
                    let mut part: Arc<[u8]> = vec![0; row * height as usize].into();
                    let dest = Arc::get_mut(&mut part).unwrap();
                    for (dy, out) in dest.chunks_exact_mut(row).enumerate() {
                        let start = ((y as usize + dy) * w as usize + x as usize) * 4;
                        out.copy_from_slice(&pixels[start..start + row]);
                    }
                    part
                };
                let image = rune::Pixels::from_shared(width, height, bytes.clone());
                tiles.push(Self {
                    rect: RectPx::new(x as i32, y as i32, width, height),
                    bytes,
                    image,
                });
            }
        }
        tiles.into()
    }

    pub(crate) fn paint(tiles: &[Tile], mut node: El, scale: f32) -> El {
        for tile in tiles {
            let r = tile.rect;
            node = node.child(
                el().absolute(r.x as f32 * scale, r.y as f32 * scale)
                    .size(r.width as f32 * scale, r.height as f32 * scale)
                    .pixels(&tile.image)
                    .instant_changes(),
            );
        }
        node
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAction {
    Start(RectPx),
    Step { upward: bool },
    SetAutomatic(bool),
    ToggleCrop,
    Finish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollPreview {
    pub crop: RectPx,
    pub auto_crop: bool,
    pub automatic: bool,
    pub upward: bool,
    pub status: &'static str,
}

impl EditorSnapshot {
    pub(super) fn passes_scroll_input(&self) -> bool {
        self.scroll_viewport.is_some()
            && !self.scroll_input_blocked
            && self.scrolling.is_some_and(|p| !p.automatic)
    }
    pub(super) fn paint_preview(&self, node: El, scale: f32) -> El {
        if self.preview_tiles.is_empty() {
            return node.pixels(&self.preview_image);
        }
        Tile::paint(&self.preview_tiles, node, scale)
    }

    pub(super) fn long_controls(&self, root: El, layout: preview::CanvasLayout) -> El {
        if !self.long_image || self.has_modal() {
            return root;
        }
        let (vw, vh) = layout.viewport;
        let (w, h) = self.preview_extent();
        let full_scale = ((vw - 48.).max(32.) / w.max(1) as f32).min(1.);
        let range = h as f32 * full_scale - (vh - 148.).max(32.);
        if range <= 0. {
            return root;
        }
        let detail = self.long_position.is_some();
        root.on_wheel(
            move |s: &mut EditorSnapshot, ev: rune::WheelEvent, tx: &mut Tx| {
                if !ev.cancelled
                    && !s.gesture_active()
                    && s.draft_rect.is_none()
                    && let Some(pos) = &mut s.long_position
                {
                    let half = (vh - 148.).max(32.) * 0.5;
                    let top = (*pos * full_scale - half).clamp(0., range);
                    *pos = ((top - ev.dy).clamp(0., range) + half) / full_scale;
                    tx.instant();
                    return true;
                }
                false
            },
        )
        .child(
            bar_button(
                "long-view-toggle",
                if detail {
                    "适应窗口"
                } else {
                    "查看细节"
                },
                "放大长图后使用滚轮上下查看",
                84.,
                30.,
                None,
                PillStyle::Elevated,
            )
            .absolute(14., 8.)
            .on_press(|s: &mut EditorSnapshot, tx: &mut Tx| {
                if !s.gesture_active() && !s.canvas_locked() && s.draft_rect.is_none() {
                    s.long_position = s.long_position.is_none().then_some(0.);
                    tx.blur();
                    tx.settle();
                }
            }),
        )
    }

    pub fn set_long_crop(&mut self, crop: RectPx) {
        self.long_image = true;
        self.crop = Some(crop);
        self.selection = crop;
    }

    pub(super) fn scroll_action(&mut self, action: ScrollAction) {
        if self.canvas_locked() || self.gesture_active() || self.draft_rect.is_some() {
            return;
        }
        if matches!(action, ScrollAction::Start(_) | ScrollAction::Finish) {
            self.selection_pending = true;
        }
        let action = if matches!(action, ScrollAction::Step { .. })
            && self.scrolling.is_some_and(|p| p.automatic)
        {
            ScrollAction::SetAutomatic(false)
        } else {
            action
        };
        self.queue(EditorCommand::Scroll(action));
    }
}

pub(super) fn key(s: &mut EditorSnapshot, event: &KeyEvent) -> bool {
    match &event.key {
        Key::Escape => s.queue(EditorCommand::Cancel),
        Key::Enter => s.scroll_action(ScrollAction::Finish),
        Key::Text(v) if v == " " => s.scroll_action(ScrollAction::SetAutomatic(
            !s.scrolling.is_some_and(|p| p.automatic),
        )),
        Key::Up | Key::Down => s.scroll_action(ScrollAction::Step {
            upward: event.key == Key::Up,
        }),
        _ => {}
    }
    true
}

fn intercept(node: El) -> El {
    node.hit()
        .on_wheel(|s: &mut EditorSnapshot, ev: rune::WheelEvent, _: &mut Tx| {
            if !ev.cancelled && ev.dy != 0. && !ev.momentum {
                s.scroll_action(ScrollAction::Step { upward: ev.dy > 0. });
            }
            true
        })
        .on_secondary_press(|s: &mut EditorSnapshot, _, _| s.queue(EditorCommand::Cancel))
}

pub(super) fn view(state: &EditorSnapshot, p: ScrollPreview, (vw, vh): (f32, f32)) -> El {
    let (w, h) = state.preview_extent();
    let available = (vh - 190.).max(32.);
    let mut root = el().key("scroll-surface").w_full().h_full();
    let mut preview_mid = vw * 0.5;
    let mut preview_width = (vw - 64.).max(32.);
    let mut controls_y = (vh - 108.).max(0.);
    if let Some((source, (dw, dh))) = state.scroll_viewport {
        let scale = (vw / dw.max(1) as f32).min(vh / dh.max(1) as f32);
        let x = (vw - dw as f32 * scale) * 0.5 + source.x as f32 * scale;
        let y = (vh - dh as f32 * scale) * 0.5 + source.y as f32 * scale;
        let sw = source.width as f32 * scale;
        let sh = source.height as f32 * scale;
        // A short scroller near the bottom must not be covered by the bar.
        // For screen-filling selections stay on the less obstructive edge.
        if y + sh > controls_y && y > vh - y - sh {
            controls_y = if y >= 164. { 56. } else { 8. };
        }
        // Regions must have no interactive ancestor spanning the source.
        // Windows then hit-tests the real app, including its nested scrollers.
        for (key, l, t, width, height) in [
            ("scroll-above", 0., 0., vw, y),
            ("scroll-below", 0., y + sh, vw, vh - y - sh),
            ("scroll-left", 0., y, x, sh),
            ("scroll-right", x + sw, y, vw - x - sw, sh),
        ] {
            if width > 0. && height > 0. {
                root = root.child(intercept(
                    el().key(key)
                        .absolute(l, t)
                        .size(width, height)
                        .fill(Color::BLACK.alpha(0.60)),
                ));
            }
        }
        let frame = el()
            .key("scroll-source")
            .absolute(x - 2., y - 2.)
            .size(sw + 4., sh + 4.)
            .border(2., theme::hud_mint())
            .instant_changes();
        root = root.child(if state.passes_scroll_input() {
            frame
        } else {
            intercept(frame)
        });
        let right = vw - x - sw;
        let space = x.max(right);
        preview_width = (space - 28.).clamp(88., 216.).min((vw * 0.23).max(32.));
        let inset = if space > preview_width + 24. {
            space * 0.5
        } else {
            preview_width * 0.5 + 12.
        };
        preview_mid = if right >= x { vw - inset } else { inset };
    } else {
        root = intercept(root.fill(theme::hud_window()));
    }
    let scale = (preview_width / w.max(1) as f32).min(available / h.max(1) as f32);
    let (width, height) = (w as f32 * scale, h as f32 * scale);
    let toggle = |on| {
        if on {
            PillStyle::ActiveAccent
        } else {
            PillStyle::Elevated
        }
    };
    let mut bar = row()
        .key("scroll-controls")
        .absolute(((vw - 372.) * 0.5).max(0.), controls_y + 44.)
        .size(372., 46.)
        .center()
        .gap(6.)
        .radius(14.)
        .hit()
        .fill(theme::hud_surface())
        .border(1., Color::WHITE.alpha(0.16));
    for (key, label, help, style, action) in [
        (
            "scroll-auto",
            if p.automatic {
                "暂停"
            } else {
                "自动滚动"
            },
            "自动滚动 / 暂停（空格）",
            toggle(p.automatic),
            Some(ScrollAction::SetAutomatic(!p.automatic)),
        ),
        (
            "scroll-crop",
            if p.auto_crop {
                "✓ 自动裁剪"
            } else {
                "自动裁剪"
            },
            "裁掉固定顶栏和底栏，完成后可调整",
            toggle(p.auto_crop),
            Some(ScrollAction::ToggleCrop),
        ),
        (
            "scroll-cancel",
            "取消",
            "取消长截图（Esc）",
            PillStyle::Ghost,
            None,
        ),
        (
            "scroll-finish",
            "完成",
            "完成并编辑长截图（Enter）",
            PillStyle::Primary,
            Some(ScrollAction::Finish),
        ),
    ] {
        bar = bar.child(
            bar_button(key, label, help, 84., 30., None, style).on_press(
                move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    tx.blur();
                    if let Some(a) = action {
                        s.scroll_action(a);
                    } else {
                        s.queue(EditorCommand::Cancel);
                    }
                },
            ),
        );
    }
    let header_w = 600_f32.min((vw - 16.).max(1.));
    root.child(intercept(
        row()
            .absolute((vw - header_w) * 0.5, controls_y)
            .size(header_w, 36.)
            .radius(14.)
            .fill(theme::hud_surface())
            .center()
            .gap(16.)
            .child(theme::label("长截图", 15., 650., theme::hud_mint()))
            .child(theme::tnum_label(
                format!("{} × {} px", p.crop.width, p.crop.height),
                13.,
                550.,
                Color::WHITE,
            ))
            .child(
                theme::label(p.status, 12., 450., theme::hud_ink_secondary()).key("scroll-status"),
            ),
    ))
    .child(intercept(
        el().key("scroll-preview")
            .absolute(preview_mid - width * 0.5, 60. + (available - height) * 0.5)
            .size(width, height)
            .pixels(&state.preview_image)
            .border(1., Color::WHITE.alpha(0.55))
            .shadow(5., 18., Color::BLACK.alpha(0.50))
            .instant_changes(),
    ))
    .child(bar)
}
