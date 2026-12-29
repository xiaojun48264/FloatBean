//! Offline fixture for the production editor. No desktop capture or command dispatch.
use fb_core::Revision;
use fb_ui::{EditorSnapshot, EditorTool, editor_overlay_view};
use rune::AppSpec;

fn sample() -> EditorSnapshot {
    let mut s = EditorSnapshot::new(640, 240, Revision::new(2));
    let pixels: Vec<u8> = (0..640 * 240)
        .flat_map(|i| {
            let (x, y) = (i % 640, i / 640);
            match (x, y) {
                (32..=320, 52..=68) => [216, 234, 250, 255],
                (32..=470, 102..=112) | (32..=380, 130..=140) => [122, 159, 198, 255],
                (32..=152, 172..=205) => [77, 139, 250, 255],
                _ => [22, 40, 67, 255],
            }
        })
        .collect();
    s.set_preview_pixels(pixels);
    s.set_screenshot_available(true);
    s.set_tool(EditorTool::Arrow);
    s.chart_available = [true; 5];
    s.charts[0] = true;
    s.set_status("已选择 640 × 240 像素区域");
    s
}

fn main() {
    if !std::env::args_os().any(|arg| arg == "--snap") {
        return;
    }
    rune::run(AppSpec::<EditorSnapshot> {
        scenes: &[
            ("edit", |_| {}),
            ("result", |s| {
                s.can_translate = true;
                s.set_original(Revision::new(2), "Please try again.");
                s.set_translation("请稍后重试。");
            }),
        ],
        ..AppSpec::new("编辑器预览", (900., 680.), sample, editor_overlay_view)
    });
}
