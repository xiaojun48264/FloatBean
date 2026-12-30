//! The compact view, activity and detail pages share one surface and one time series.
use super::*;
use crate::island_motion::extra_width;
use fb_core::{IslandMetric, IslandMode, IslandPreferences};
use rune::{
    AnimExt, Curve, Easing, FillRule, LineCap, Path, Shape, ShapeGradient, Spring, TextStyle,
    Transition, Tx, canvas,
};
use std::f32::consts::{FRAC_PI_2, TAU};

fn mint() -> Color {
    Color::srgb(0x98f6a1)
}
fn blue() -> Color {
    Color::srgb(0x90b3ff)
}
fn orange() -> Color {
    Color::srgb(0xffbe70)
}
fn secondary() -> Color {
    Color::srgb(0xb6b6bc)
}
fn label(value: &str, size: f32, weight: f32, ink: Color) -> El {
    text(value).font(TextStyle::new(size, weight)).color(ink)
}
fn reading_label(value: &str, size: f32, weight: f32) -> El {
    label(value, size, weight, Color::WHITE).font_features([(*b"tnum", 1)])
}
fn send(s: &IslandOverlayState, action: MonitorAction) {
    if let Some(cb) = &s.control.0 {
        cb(action);
    }
}
pub(crate) fn island_key(s: &mut IslandOverlayState, key: &rune::KeyEvent, _: &mut Tx) -> bool {
    // The native keyboard grant can arrive before the opening animation
    // swaps the compact content for the overview.
    if key.key != rune::Key::Escape || !s.active {
        return false;
    }
    if !std::mem::take(&mut s.device_menu) && s.detail.take().is_none() {
        send(s, MonitorAction::Escape);
    }
    true
}

pub(crate) fn logo(size: f32) -> El {
    // Use the original vector outline and cut-out, scaled to the visible ink.
    const SVG: &str = include_str!("../../../assets/brand/FloatBean.svg");
    let path = SVG
        .split_once(" d=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let shape = Shape::new()
        .fill_svg_with(path, FillRule::EvenOdd, mint())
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
                .fill(mint()),
        )
}

fn metric_id(metric: IslandMetric) -> usize {
    match metric {
        IslandMetric::Cpu => 0,
        IslandMetric::Memory => 1,
        IslandMetric::Gpu => 2,
        IslandMetric::Disk => 3,
        IslandMetric::Network => 4,
    }
}
fn reading(m: &MonitorView, index: usize) -> &str {
    if m.paused {
        "已暂停"
    } else if m.values[index].is_empty() {
        "--"
    } else {
        &m.values[index]
    }
}
fn capsule(prefs: &IslandPreferences, m: &MonitorView) -> El {
    let total = 230. + extra_width(prefs);
    let mut body = el()
        .size(total, 37.)
        .child(logo(24.).absolute(15.5, 7.).key("island-logo"));
    let count = prefs.primary_metrics.len();
    let pair = count > 1;
    for (pos, metric) in prefs.primary_metrics.iter().copied().take(5).enumerate() {
        let i = metric_id(metric);
        let tint = [mint(), mint(), blue(), orange(), blue()][i];
        let value = reading(m, i);
        let (x, width) = match count {
            1 => (73., 133.),
            2 => (50. + pos as f32 * 94., 76.),
            _ => {
                let step = (total - 47.) / count as f32;
                (47. + pos as f32 * step, step - 6.)
            }
        };
        if pos > 0 {
            let key = if pos == 1 {
                "island-divider".into()
            } else {
                format!("island-divider-{pos}")
            };
            body = body.child(
                el().key(key)
                    .absolute(x - if count == 2 { 11. } else { 4. }, 12.)
                    .size(1., 13.)
                    .fill(Color::WHITE.alpha(0.24)),
            );
        }
        let size = if pair && i == 4 && value.len() >= 7 {
            9.5
        } else if !pair {
            14.
        } else if value.len() > 5 {
            10.5
        } else if value.len() >= 4 {
            12.5
        } else {
            14.
        };
        let key = [
            "island-cpu",
            "island-memory",
            "island-gpu",
            "island-disk",
            "island-network",
        ][i];
        body = body.child(
            row()
                .key(key)
                .absolute(x, 0.5)
                .size(width, 37.)
                .center_y()
                .gap(if i == 4 || count > 2 { 3. } else { 7. })
                .child(label(
                    METRIC_LABELS[i],
                    if count > 2 { 12. } else { 13.7 },
                    720.,
                    tint,
                ))
                .child(
                    reading_label(value, size, 415.)
                        .key(format!("{key}-value"))
                        .truncate(),
                ),
        );
    }
    body
}
pub(crate) fn preview_capsule(prefs: &IslandPreferences, monitor: &MonitorView) -> El {
    capsule(prefs, monitor).fill(Color::BLACK).radius(18.5)
}
fn action(key: &str, width: f32, height: f32, action: MonitorAction) -> El {
    el().key(key.to_owned())
        .role("button")
        .hit()
        .size(width, height)
        .center()
        .radius(9.)
        .hover_fill(Color::WHITE.alpha(0.10))
        .on_press(move |s: &mut IslandOverlayState, _: &mut Tx| send(s, action))
}
fn stroke(d: &str, ink: Color, size: f32) -> El {
    canvas(
        Shape::new()
            .stroke_svg(d, 1.65, LineCap::Round, ink)
            .view_box(20., 20.),
    )
    .size(size, size)
}

#[path = "island_visual/monitor.rs"]
mod monitor;
use monitor::{details, overview};

fn progress(s: &IslandOverlayState, diameter: f32) -> El {
    let start = -FRAC_PI_2
        + if s.progress.is_none() {
            s.ring_phase * TAU
        } else {
            0.
        };
    // The rotating indeterminate arc in the reference spans about 260°.
    // A known job percentage always supersedes this decorative sweep.
    let sweep = s.progress.map_or(260. / 360., |p| p.min(100) as f32 / 100.) * TAU;
    let arc = Shape::new()
        .stroke_path(
            &Path::arc([14., 14.], 12., 0., TAU),
            1.4,
            LineCap::Round,
            mint().alpha(0.11),
        )
        .stroke_path(
            &Path::arc([14., 14.], 12., start, start + sweep),
            1.65,
            LineCap::Round,
            mint(),
        );
    let k = diameter / 37.;
    rounded_surface(diameter, diameter, diameter / 2.)
        .key("island-activity")
        .child(
            canvas(arc.view_box(28., 28.))
                .key("island-progress")
                .size(28. * k, 28. * k)
                .absolute(4.5 * k, 4.5 * k),
        )
        .child(
            el().size(diameter, diameter)
                .absolute(0., 0.5 * k)
                .center()
                .child(label("译", 11. * k, 500., Color::WHITE)),
        )
}
fn completion(message: &str) -> El {
    let mut content = el().size(265., 46.).key("island-completion").child(
        el().absolute(20.5, 13.)
            .size(20., 20.)
            .radius(10.)
            .fill(mint())
            .center()
            .child(stroke("M3 10 L8 15 L17 5", Color::BLACK, 15.)),
    );
    if message == "翻译完成" {
        content = content
            .child(label(message, 15., 600., Color::WHITE).absolute(54., 14.))
            .child(
                action(
                    "island-view-translation",
                    103.,
                    34.,
                    MonitorAction::ViewTranslation,
                )
                .label("查看译文")
                .absolute(149., 6.)
                .child(
                    row()
                        .center_y()
                        .gap(8.)
                        .child(label("查看译文", 12.75, 550., mint()))
                        .child(stroke("M5 13 L15 3 M6 3 H15 V12", mint(), 16.)),
                ),
            );
    } else {
        content = content.child(
            label(message, 14., 600., Color::WHITE)
                .absolute(54., 12.)
                .w(193.)
                .truncate(),
        );
    }
    content
}
// Rune's native overlay input uses rectangles. Narrow the ends of each band so
// the transparent corners and the gap before the progress ring stay pass-through.
fn rounded_surface(w: f32, h: f32, r: f32) -> El {
    let mut root = el().size(w, h).radius(r).clip_rounded(r).fill(Color::BLACK);
    let bands = 10;
    for i in 0..bands {
        let y = r * i as f32 / bands as f32;
        let inset = r - (r * r - (r - y).powi(2)).max(0.).sqrt();
        for offset in [y, h - y - r / bands as f32] {
            root = root.child(
                el().absolute(inset, offset)
                    .size((w - 2. * inset).max(1.), r / bands as f32)
                    .hit(),
            );
        }
    }
    if h > 2. * r {
        root = root.child(el().absolute(0., r).size(w, h - 2. * r).hit());
    }
    root
}

pub(crate) fn island_window_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    let (width, height) = super::ISLAND_CANVAS;
    let (surface, size) = island_surface(s);
    let extra = extra_width(&s.prefs);
    let inset = (width - extra - super::island_window_size((size.0 - extra, size.1)).0) / 2.;
    // Only the rounded surface contributes native input regions.
    let mut host = el().size(width, height).child(surface.absolute(inset, 0.));
    if s.frame.is_none() && !s.expanded {
        // Rune resolves Windows fallback fonts asynchronously. Shape the
        // Chinese title at initial layout, while only the Latin readings are
        // visible, so the first panel frame already has its glyphs.
        host = host.child(
            label("浮豆", 18., 600., Color::WHITE)
                .absolute(width / 2., 0.)
                .opacity(0.),
        );
    }
    host
}

pub fn island_overlay_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    island_surface(s).0
}

fn island_surface(s: &IslandOverlayState) -> (El, (f32, f32)) {
    use crate::island_motion::Face;
    let complete = s
        .completion
        .as_deref()
        .filter(|_| s.prefs.show_activity && !s.expanded);
    let busy = complete.is_none() && !s.expanded && s.prefs.show_activity && !s.activity.is_empty();
    let face = if s.expanded {
        Face::Overview
    } else if busy {
        Face::Progress
    } else if complete.is_some() {
        Face::Completed
    } else {
        Face::Compact
    };
    let extra = extra_width(&s.prefs);
    let (w, h) = s.frame.unwrap_or_else(|| face.sized(extra));
    // Both the normal and completed capsules have semicircular ends.
    let radius = (h / 2.).min(23. + (h - 46.).max(0.) * (27. / 251.));
    let content = if let Some(value) = complete {
        completion(value)
    } else if s.expanded {
        if let Some(i) = s.detail.filter(|&i| i < 5) {
            details(s, i)
        } else {
            overview(s)
        }
    } else {
        capsule(&s.prefs, &s.monitor)
    };
    let fade = s.animation == IslandAnimation::Fade;
    // A progress transition only changes the space beside the readouts.
    // Never stretch or blank the main capsule while the ring arrives.
    let sliding = s.prefs.show_activity
        && !fade
        && !s.expanded
        && complete.is_none()
        && h == Face::Compact.sized(extra).1
        && w > Face::Compact.sized(extra).0
        && w <= Face::Progress.sized(extra).0;
    let body_w = if sliding {
        Face::Compact.sized(extra).0
    } else if busy {
        w - 43. * s.opacity
    } else {
        w
    };
    let (content_w, content_h) = if busy {
        Face::Compact.sized(extra)
    } else {
        face.sized(extra)
    };
    // Keep every row in the silhouette as the panel recedes. The upper
    // midpoint, including the scale pivot, stays on the capsule's axis.
    let fit = (body_w / content_w).min(h / content_h);
    let zoom = if s.expanded { fit } else { fit.min(1.) };
    let body = rounded_surface(body_w, h, radius).key("island-body").child(
        content
            .absolute((body_w - content_w) / 2., 0.)
            .origin(0.5, 0.)
            .scale(zoom)
            .opacity(if fade || sliding { 1. } else { s.opacity }),
    );
    let mut root = el()
        .key("island-surface")
        .size(w, h)
        .on_hover_change(hover)
        .opacity(if fade { s.opacity } else { 1. })
        .child(body.absolute(0., 0.));
    let scale = if sliding {
        ((w - body_w) / 43.).clamp(0., 1.)
    } else if busy {
        1.
    } else {
        0.
    };
    if scale > 0.15 {
        let diameter = 37. * scale;
        root = root.child(
            progress(s, diameter)
                .absolute(w - diameter, (37. - diameter) / 2.)
                .opacity(if sliding {
                    scale
                } else if fade {
                    1.
                } else {
                    s.opacity
                }),
        );
    }
    if !s.expanded && s.prefs.interaction_mode != IslandMode::Hover {
        root = root
            .on_long_press(|s: &mut IslandOverlayState, _, _: &mut Tx| send(s, MonitorAction::Open))
            .long_press_delay(std::time::Duration::from_millis(
                fb_core::LONG_PRESS_DELAY_MS,
            ));
    }
    (root, (w, h))
}

#[cfg(test)]
#[path = "island_visual/tests.rs"]
mod tests;
