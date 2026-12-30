//! Shared Dark HUD and Light Card design tokens, brand SVG mark, and 20x20 stroke icons
//! for FloatBean's screenshot, translation, sticker, and recovery surfaces.
//!
//! Colors and radii align directly with the completed Dynamic Island (`island_visual.rs`)
//! and Island Settings (`preferences.rs`), with all light-card primaries converged to
//! FloatBean Green (`#239B71`).

use rune::{
    Align, Color, El, FillRule, LineCap, OverlayPlacement, ScreenEdge, Shape, TextStyle, canvas,
    el, text,
};

// ---------------------------------------------------------------------------
// Dark HUD tokens (inherited from Dynamic Island)
// ---------------------------------------------------------------------------
pub(crate) fn hud_surface() -> Color {
    Color::BLACK
}
pub(crate) fn hud_window() -> Color {
    Color::srgb(0x0B0D0F)
}
pub(crate) fn hud_bar() -> Color {
    Color::srgb(0x101316)
}
pub(crate) fn hud_subbar() -> Color {
    Color::srgb(0x14181B)
}
pub(crate) fn hud_elevated() -> Color {
    Color::srgb(0x242426)
}
pub(crate) fn hud_elevated_hover() -> Color {
    Color::srgb(0x333335)
}
pub(crate) fn hud_notice_bg() -> Color {
    Color::srgb(0x171B1E)
}
pub(crate) fn hud_divider() -> Color {
    Color::WHITE.alpha(0.11)
}
pub(crate) fn hud_divider_soft() -> Color {
    Color::WHITE.alpha(0.08)
}
pub(crate) fn hud_ink_primary() -> Color {
    Color::WHITE
}
pub(crate) fn hud_ink_secondary() -> Color {
    Color::srgb(0xB6B6BC)
}
pub(crate) fn hud_ink_tool() -> Color {
    Color::srgb(0xD0D4D8)
}
pub(crate) fn hud_mint() -> Color {
    Color::srgb(0x98F6A1)
}
pub(crate) fn hud_mint_hover() -> Color {
    Color::srgb(0xBBFFC1)
}
pub(crate) fn hud_metric_gpu() -> Color {
    Color::srgb(0x90B3FF)
}
pub(crate) fn hud_metric_disk() -> Color {
    Color::srgb(0xFFBE70)
}
pub(crate) fn hud_danger() -> Color {
    Color::srgb(0xFF8A8A)
}
pub(crate) fn hud_scrim() -> Color {
    Color::BLACK.alpha(0.52)
}
pub(crate) fn hud_crop_stroke() -> Color {
    Color::srgb(0x3B82F6)
}

// ---------------------------------------------------------------------------
// Light Card tokens (inherited from Island Settings, converged to #239B71)
// ---------------------------------------------------------------------------
pub(crate) fn card_surface() -> Color {
    Color::WHITE
}
pub(crate) fn card_surface_subtle() -> Color {
    Color::srgb(0xF4F8F6)
}
pub(crate) fn card_surface_footer() -> Color {
    Color::srgb(0xF7FAF8)
}
pub(crate) fn card_border() -> Color {
    Color::srgb(0xDFE7E4)
}
pub(crate) fn card_divider() -> Color {
    Color::srgb(0xEDF3F0)
}
pub(crate) fn card_input_border() -> Color {
    Color::srgb(0xD4E2DC)
}
pub(crate) fn card_ink_primary() -> Color {
    Color::srgb(0x192C28)
}
pub(crate) fn card_ink_muted() -> Color {
    Color::srgb(0x62716E)
}
pub(crate) fn brand_primary() -> Color {
    Color::srgb(0x239B71)
}
pub(crate) fn brand_primary_hover() -> Color {
    Color::srgb(0x1E8561)
}
pub(crate) fn brand_soft() -> Color {
    Color::srgb(0xD8F4E6)
}
pub(crate) fn brand_soft_hover() -> Color {
    Color::srgb(0xC9ECDD)
}
pub(crate) fn brand_accent_ink() -> Color {
    Color::srgb(0x12664E)
}
pub(crate) fn status_ok() -> Color {
    Color::srgb(0x13753C)
}
pub(crate) fn status_error() -> Color {
    Color::srgb(0xAB341D)
}
pub(crate) fn status_error_bg() -> Color {
    Color::srgb(0xFDF0EC)
}

// ---------------------------------------------------------------------------
// Safe Area constants for Pinned Translation CompactOverlay
// ---------------------------------------------------------------------------
/// Top clearance (`14` island margin + `37` capsule height + `25` gap = `76px`).
pub(crate) const PIN_SAFE_TOP_MARGIN: f32 = 76.0;
pub(crate) const PIN_SAFE_RIGHT_INSET: f32 = 20.0;
pub(crate) const PIN_WINDOW_SIZE: (f32, f32) = (380.0, 210.0);

pub(crate) const fn pin_safe_placement() -> OverlayPlacement {
    OverlayPlacement::Edge {
        edge: ScreenEdge::Top,
        margin: PIN_SAFE_TOP_MARGIN,
        align: Align::End,
        inset: PIN_SAFE_RIGHT_INSET,
    }
}

// ---------------------------------------------------------------------------
// 20x20 Stroke SVG Icon Paths (1.65px, LineCap::Round)
// ---------------------------------------------------------------------------
pub(crate) const ICON_SELECT: &str = "M4 3 L14 10 L9.5 11.2 L7.5 16 Z";
pub(crate) const ICON_RECT: &str = "M3.5 5.5 H16.5 V14.5 H3.5 Z";
pub(crate) const ICON_ARROW: &str = "M4 16 L16 4 M9 4 H16 V11";
pub(crate) const ICON_TEXT: &str = "M4 5 H16 M10 5 V16 M7.5 16 H12.5";
pub(crate) const ICON_BRUSH: &str = "M3 14 C6 8 9 15 12 9 C14 5 16 7 17 6";
pub(crate) const ICON_OCCLUDE: &str = "M3 5 H17 V15 H3 Z M3 15 L17 5";
pub(crate) const ICON_UNDO: &str = "M8 6 L4 10 L8 14 M4 10 H12.5 A3.5 3.5 0 0 1 12.5 17 H10";
pub(crate) const ICON_REDO: &str = "M12 6 L16 10 L12 14 M16 10 H7.5 A3.5 3.5 0 0 0 7.5 17 H10";
pub(crate) const ICON_TRANSLATE: &str = "M7 14 H2 V2 H13 V6 M4 6 H9 M6 4 V6 M8 6 Q7 9 4 11 M5 8 L7 10 M8 7 H19 V18 H8 Z M11 15 L13.5 10 L16 15 M12 13.5 H15";
pub(crate) const ICON_PERF: &str = "M2.5 13 L6.5 9 L9.5 12 L13.5 6 L17.5 10";
pub(crate) const ICON_PIN: &str = "M12.5 3.5 L16.5 7.5 L11.5 12.5 L7.5 8.5 Z M9.5 10.5 L4 16";
pub(crate) const ICON_COPY: &str = "M7 7 H16.5 V16.5 H7 Z M13 7 V4 H4 V13 H7";
pub(crate) const ICON_CLOSE: &str = "M5 5 L15 15 M15 5 L5 15";
pub(crate) const ICON_WARN: &str = "M10 3 L18 17 H2 Z M10 8 V12 M10 14.8 V15.2";

// ---------------------------------------------------------------------------
// Shared Primitives
// ---------------------------------------------------------------------------
pub(crate) fn stroke_icon(d: &str, ink: Color, size: f32) -> El {
    canvas(
        Shape::new()
            .stroke_svg(d, 1.65, LineCap::Round, ink)
            .view_box(20., 20.),
    )
    .size(size, size)
}

pub(crate) fn logo_tinted(size: f32, tint: Color) -> El {
    const SVG: &str = include_str!("../../../assets/brand/FloatBean.svg");
    let path = SVG
        .split_once(" d=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let shape = Shape::new()
        .fill_svg_with(path, FillRule::EvenOdd, tint)
        .view_box(48., 36.);
    el().size(size, size)
        .child(
            canvas(shape)
                .size(size, size * 0.75)
                .absolute(0., size * 0.15),
        )
        .child(
            el().size(size * 0.1375, size * 0.1375)
                .absolute(size * 0.848, size * 0.12)
                .radius(size * 0.07)
                .fill(tint),
        )
}

pub(crate) fn label(value: impl Into<String>, size: f32, weight: f32, ink: Color) -> El {
    text(value.into())
        .font(TextStyle::new(size, weight))
        .color(ink)
}

pub(crate) fn tnum_label(value: impl Into<String>, size: f32, weight: f32, ink: Color) -> El {
    label(value, size, weight, ink).font_features([(*b"tnum", 1)])
}

pub(crate) fn metric_tint(index: usize) -> Color {
    match index {
        0 | 1 => hud_mint(),
        2 | 4 => hud_metric_gpu(),
        _ => hud_metric_disk(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_placement_clears_top_dynamic_island_safe_area() {
        let placement = pin_safe_placement();
        assert_eq!(
            placement,
            OverlayPlacement::Edge {
                edge: ScreenEdge::Top,
                margin: 76.0,
                align: Align::End,
                inset: 20.0,
            }
        );
        // Compact island occupies y in [13, 50]; pinned card starts at y >= 76 and aligns right.
        const { assert!(PIN_SAFE_TOP_MARGIN >= 76.0) };
    }
}
