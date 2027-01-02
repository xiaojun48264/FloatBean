//! Offline fixture for the production editor and related transient surfaces.
//! No desktop capture or command dispatch.
use fb_core::{RectPx, Revision, TextBlock};
use fb_ui::{
    EditorSnapshot, EditorTool, PreviewAnnotation, PreviewGeometry, ScrollPreview, SnapWindow,
    editor_overlay_view,
};
use rune::AppSpec;

fn sample() -> EditorSnapshot {
    let mut s = EditorSnapshot::new(640, 280, Revision::new(2));
    let pixels: Vec<u8> = (0..640 * 280)
        .flat_map(|i| {
            let (x, y) = (i % 640, i / 640);
            match (x, y) {
                (0..=639, 0..=44) => [24, 28, 34, 255],
                (28..=320, 72..=96) => [25, 44, 40, 255],
                (28..=560, 128..=154) | (28..=440, 162..=182) => [98, 113, 110, 255],
                (28..=168, 210..=244) => [35, 155, 113, 255],
                _ => [244, 248, 246, 255],
            }
        })
        .collect();
    s.set_preview_pixels(pixels);
    s.set_screenshot_available(true);
    s.set_tool(EditorTool::Arrow);
    s.set_status("已选择 640 × 280 像素区域");
    s
}

fn main() {
    if !std::env::args_os().any(|arg| arg == "--snap") {
        return;
    }
    if let Some(surface) = std::env::args().skip_while(|a| a != "--surface").nth(1) {
        fb_ui::snap_surface_fixture(&surface);
        return;
    }
    rune::run(AppSpec::<EditorSnapshot> {
        scenes: &[
            ("edit", |_| {}),
            ("select-loupe", |s| {
                s.selecting = true;
                s.snap_windows = std::sync::Arc::from([SnapWindow::new(
                    RectPx::new(28, 68, 532, 132),
                    Vec::new,
                )]);
                s.set_pointer_for_preview((180, 110));
            }),
            ("numbers", |s| {
                s.set_tool(EditorTool::Number);
                s.set_preview_annotations(
                    [1, 2, 10]
                        .into_iter()
                        .enumerate()
                        .map(|(i, n)| {
                            PreviewAnnotation::new(
                                i as u64 + 1,
                                RectPx::new(7, 66 + i as i32 * 70, 32, 32),
                            )
                            .with_geometry(PreviewGeometry::Number(n))
                        })
                        .collect::<Vec<_>>(),
                );
            }),
            ("scroll", |s| {
                let pixels = s.preview_pixels().repeat(4);
                *s = EditorSnapshot::new(640, 1120, Revision::new(3));
                s.set_screenshot_available(true);
                s.set_preview_pixels(pixels);
                s.selecting = true;
                s.scrolling = Some(ScrollPreview {
                    crop: RectPx::new(0, 0, 640, 1120),
                    auto_crop: true,
                    automatic: true,
                    upward: false,
                    status: "自动滚动中 · 空格暂停",
                });
            }),
            ("long-crop", |s| {
                let pixels = s.preview_pixels().repeat(57);
                *s = EditorSnapshot::new(640, 15960, Revision::new(4));
                s.set_screenshot_available(true);
                s.selecting = true;
                s.set_long_crop(RectPx::new(0, 44, 640, 15916));
                s.set_preview_pixels(pixels);
            }),
            ("select-toolbar", |s| {
                s.selecting = true;
                s.can_scroll = true;
                s.can_translate = true;
                s.set_selection(RectPx::new(60, 36, 480, 170));
                s.set_crop_for_preview(RectPx::new(60, 36, 480, 170));
            }),
            ("translate-overlay", |s| {
                s.can_translate = true;
                s.set_tool(EditorTool::Select);
                s.set_original(
                    Revision::new(2),
                    "Connection Settings\nThe request timed out. Please try again later.\nRetry",
                );
                s.set_translation("连接设置\n请求超时，请稍后重试。\n重试");
                s.overlay_blocks = vec![
                    TextBlock::new(RectPx::new(24, 10, 220, 26), "Connection Settings")
                        .with_colors([24, 28, 34, 248], [245, 247, 250, 255])
                        .with_translation("连接设置"),
                    TextBlock::new(
                        RectPx::new(28, 124, 532, 62),
                        "The request timed out. Please try again later.",
                    )
                    .with_colors([244, 248, 246, 248], [20, 24, 28, 255])
                    .with_translation("请求超时，请稍后重试。"),
                    TextBlock::new(RectPx::new(28, 210, 140, 34), "Retry")
                        .with_colors([35, 155, 113, 248], [255, 255, 255, 255])
                        .with_translation("重试"),
                ];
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
                s.set_status("正在本地识别并原位翻译…");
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
