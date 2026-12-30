//! Offline fixture for the production editor and related transient surfaces.
//! No desktop capture or command dispatch.
use fb_core::{RectPx, Revision};
use fb_ui::{EditorSnapshot, EditorTool, editor_overlay_view};
use rune::AppSpec;

fn sample() -> EditorSnapshot {
    let mut s = EditorSnapshot::new(640, 240, Revision::new(2));
    let pixels: Vec<u8> = (0..640 * 240)
        .flat_map(|i| {
            let (x, y) = (i % 640, i / 640);
            match (x, y) {
                (32..=320, 52..=68) => [25, 44, 40, 255],
                (32..=560, 102..=120) | (32..=420, 134..=148) => [98, 113, 110, 255],
                (32..=168, 176..=208) => [35, 155, 113, 255],
                _ => [244, 248, 246, 255],
            }
        })
        .collect();
    s.set_preview_pixels(pixels);
    s.set_screenshot_available(true);
    s.frozen_time = Some("14:31:22".into());
    s.set_tool(EditorTool::Arrow);
    s.chart_available = [true; 5];
    s.charts[0] = true;
    s.charts[2] = true;
    s.set_status("已选择 640 × 240 像素区域");
    s
}

fn main() {
    if !std::env::args_os().any(|arg| arg == "--snap") {
        return;
    }
    if let Some(surface) = std::env::args()
        .skip_while(|a| a != "--surface")
        .nth(1)
    {
        fb_ui::snap_surface_fixture(&surface);
        return;
    }
    rune::run(AppSpec::<EditorSnapshot> {
        scenes: &[
            ("edit", |_| {}),
            ("select", |s| {
                s.selecting = true;
                s.set_selection(RectPx::new(80, 40, 460, 150));
                s.set_crop_for_preview(RectPx::new(80, 40, 460, 150));
            }),
            ("result", |s| {
                s.can_translate = true;
                s.set_tool(EditorTool::Select);
                s.set_original(
                    Revision::new(2),
                    "The request timed out. Please try again later.",
                );
                s.set_translation("请求超时，请稍后重试。");
                s.set_status("本地离线翻译完成 · Enter 直接复制图片，Esc 关闭译文");
            }),
            ("ocr", |s| {
                s.can_translate = false;
                s.set_tool(EditorTool::Select);
                s.set_original(
                    Revision::new(2),
                    "Please check local network settings and retry.",
                );
                s.set_status("本地 OCR 已完成 · 可直接编辑原文或复制");
            }),
            ("loading", |s| {
                s.can_translate = true;
                s.recognizing = true;
                s.set_status("正在本地识别并翻译…");
            }),
            ("stale", |s| {
                s.set_tool(EditorTool::Occlusion);
                s.mark_stale(Revision::new(3));
            }),
            ("sticker-limit", |s| {
                s.set_sticker_choices_for_preview(vec![1, 2, 3, 4, 5]);
            }),
        ],
        ..AppSpec::new("编辑器预览", (900., 680.), sample, editor_overlay_view)
    });
}
