//! The compact view, activity and detail pages share one surface and one time series.
use super::*;
use crate::island_motion::{
    SPRING_ACTIVITY_ENTER, SPRING_ACTIVITY_EXIT, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER,
    VERTICAL_COMPACT_W, extra_width, vertical_cell_height, vertical_compact_height,
};
use fb_core::{IslandEdge, IslandMetric, IslandMode, IslandPreferences, IslandStyle};
use rune::{
    Anim, AnimExt, Curve, Easing, FillRule, LineCap, LoopSpec, Path, Shape, ShapeGradient, Spring,
    TextStyle, Transition, Tx, canvas,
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
        // Changing digit count can animate layout on every sample. Keep the
        // whole metric instant, including its centered caption in vertical mode.
        body = body.child(
            row()
                .key(key)
                .instant_changes()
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

fn vertical_capsule(prefs: &IslandPreferences, m: &MonitorView) -> El {
    let count = prefs.primary_metrics.len().clamp(1, 5);
    let cell_h = vertical_cell_height(count);
    let total_h = vertical_compact_height(prefs);
    let mut body = el().size(VERTICAL_COMPACT_W, total_h).child(
        logo(20.)
            .absolute((VERTICAL_COMPACT_W - 20.) / 2., 10.)
            .key("island-logo"),
    );
    for (pos, metric) in prefs.primary_metrics.iter().copied().take(5).enumerate() {
        let i = metric_id(metric);
        let tint = [mint(), mint(), blue(), orange(), blue()][i];
        let value = reading(m, i);
        let y = 36. + pos as f32 * cell_h;
        if pos > 0 {
            let key = if pos == 1 {
                "island-divider".into()
            } else {
                format!("island-divider-{pos}")
            };
            body = body.child(
                el().key(key)
                    .absolute(16., y)
                    .size(32., 1.)
                    .fill(Color::WHITE.alpha(0.20)),
            );
        }
        let label_size = if count >= 5 { 10. } else { 10.5 };
        let value_size = if value.len() >= 7 {
            9.5
        } else if value.len() > 5 {
            10.5
        } else if value.len() >= 4 {
            11.5
        } else {
            12.5
        };
        let key = [
            "island-cpu",
            "island-memory",
            "island-gpu",
            "island-disk",
            "island-network",
        ][i];
        body = body.child(
            col()
                .key(key)
                .instant_changes()
                .absolute(4., y + 2.)
                .size(VERTICAL_COMPACT_W - 8., cell_h - 4.)
                .center()
                .gap(1.5)
                .child(label(METRIC_LABELS[i], label_size, 720., tint))
                .child(
                    reading_label(value, value_size, 500.)
                        .key(format!("{key}-value"))
                        .truncate(),
                ),
        );
    }
    body
}

fn compact_capsule(prefs: &IslandPreferences, m: &MonitorView) -> El {
    if prefs.edge.is_vertical() {
        vertical_capsule(prefs, m)
    } else {
        capsule(prefs, m)
    }
}

pub(crate) fn preview_capsule(prefs: &IslandPreferences, monitor: &MonitorView) -> El {
    let radius = if prefs.edge.is_vertical() { 22. } else { 18.5 };
    compact_capsule(prefs, monitor)
        .fill(Color::BLACK)
        .corners(effective_corners(prefs.style, prefs.edge).radii(radius))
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

fn progress_arc(s: &IslandOverlayState, k: f32, animate_ring: bool) -> El {
    const SWEEP: f32 = 260. / 360.;
    if animate_ring && s.progress.is_none() {
        // Sweep the color around the ring. Rotating a canvas layer requires the GPU.
        let track = mint().alpha(0.11);
        let outer = (24. + 1.65) * k;
        let inner = (24. - 1.65) * k;
        let inset = (37. * k - outer) / 2.;
        return el()
            .size(outer, outer)
            .absolute(inset, inset)
            .radius(outer / 2.)
            .conic_gradient(
                [0.5, 0.5],
                0.,
                [
                    (0., track),
                    (0.01, mint()),
                    (SWEEP, mint()),
                    (SWEEP + 0.01, track),
                ],
            )
            .looping(LoopSpec::conic_angle(1.1))
            .center()
            .child(
                el().size(inner, inner)
                    .radius(inner / 2.)
                    .fill(Color::BLACK),
            );
    }
    let start = -FRAC_PI_2
        + if s.progress.is_none() {
            s.ring_phase * TAU
        } else {
            0.
        };
    // The rotating indeterminate arc in the reference spans about 260°.
    // A known job percentage always supersedes this decorative sweep.
    let sweep = s.progress.map_or(SWEEP, |p| p.min(100) as f32 / 100.) * TAU;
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
    canvas(arc.view_box(28., 28.))
        .size(28. * k, 28. * k)
        .absolute(4.5 * k, 4.5 * k)
}

fn progress(s: &IslandOverlayState, diameter: f32, animate_ring: bool) -> El {
    let k = diameter / 37.;
    let ring = progress_arc(s, k, animate_ring).key("island-progress");
    styled_surface(diameter, diameter, diameter / 2., SurfaceCorners::All)
        .key("island-activity")
        .child(ring)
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
// `instant_changes` keeps the invisible hit bands from allocating 21 spring tracks
// while the parent `island-body` springs its rounded clip.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfaceCorners {
    All,
    FlatTop,
    FlatLeft,
    FlatRight,
}

impl SurfaceCorners {
    const fn radii(self, r: f32) -> [f32; 4] {
        match self {
            Self::All => [r, r, r, r],
            Self::FlatTop => [0., 0., r, r],
            Self::FlatLeft => [0., r, r, 0.],
            Self::FlatRight => [r, 0., 0., r],
        }
    }
}

fn effective_corners(style: IslandStyle, edge: IslandEdge) -> SurfaceCorners {
    match style {
        IslandStyle::FloatingPill => SurfaceCorners::All,
        IslandStyle::DockedNotch => match edge {
            IslandEdge::Top => SurfaceCorners::FlatTop,
            IslandEdge::Left => SurfaceCorners::FlatLeft,
            IslandEdge::Right => SurfaceCorners::FlatRight,
        },
    }
}

fn hit_bands(w: f32, h: f32, r: f32, corners: SurfaceCorners) -> El {
    let mut layer = el().size(w, h).instant_changes();
    let [tl, tr, br, bl] = corners.radii(r.min(h / 2.).min(w / 2.).max(0.));
    let top_r = tl.max(tr);
    let bottom_r = bl.max(br);
    let bands = 10;
    if top_r > 0. {
        let band_h = top_r / bands as f32;
        for i in 0..bands {
            let y = top_r * i as f32 / bands as f32;
            let inset = top_r - (top_r * top_r - (top_r - y).powi(2)).max(0.).sqrt();
            let left = if tl > 0. { inset } else { 0. };
            let right = if tr > 0. { inset } else { 0. };
            let width = (w - left - right).max(1.);
            layer = layer.child(el().absolute(left, y).size(width, band_h).hit());
        }
    }
    if bottom_r > 0. {
        let band_h = bottom_r / bands as f32;
        for i in 0..bands {
            let y = bottom_r * i as f32 / bands as f32;
            let inset = bottom_r
                - (bottom_r * bottom_r - (bottom_r - y).powi(2))
                    .max(0.)
                    .sqrt();
            let left = if bl > 0. { inset } else { 0. };
            let right = if br > 0. { inset } else { 0. };
            let width = (w - left - right).max(1.);
            layer = layer.child(
                el().absolute(left, h - y - band_h)
                    .size(width, band_h)
                    .hit(),
            );
        }
    }
    let flat_h = h - top_r - bottom_r;
    if flat_h > 0. {
        layer = layer.child(el().absolute(0., top_r).size(w, flat_h).hit());
    }
    layer
}

fn styled_surface(w: f32, h: f32, r: f32, corners: SurfaceCorners) -> El {
    let radii = corners.radii(r);
    el().size(w, h)
        .corners(radii)
        .clip_corners(radii)
        .fill(Color::BLACK)
        .child(hit_bands(w, h, r, corners).absolute(0., 0.))
}

pub(crate) fn island_window_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    let (width, height) = super::ISLAND_CANVAS;
    let (surface, size, frame_anim) = island_surface_with_motion(s);
    let (inset_x, inset_y) = match s.prefs.edge {
        IslandEdge::Top => {
            let extra = extra_width(&s.prefs);
            let x = (width - extra - super::island_window_size((size.0 - extra, size.1)).0) / 2.;
            (x, 0.)
        }
        IslandEdge::Left => (0., (height - size.1) / 2.),
        IslandEdge::Right => (width - size.0, (height - size.1) / 2.),
    };
    // Only the rounded surface contributes native input regions.
    let mut host = el()
        .size(width, height)
        .child(surface.absolute(inset_x, inset_y).frame_motion(frame_anim));
    if s.frame.is_none() && !s.expanded {
        // Rune resolves Windows fallback fonts asynchronously. Shape the
        // overview's Chinese labels while compact so the first expand frame
        // never stalls on font fallback.
        host = host.child(
            label(
                "浮豆最近秒内存读写截图翻译提取文字已暂停不可用",
                18.,
                600.,
                Color::WHITE,
            )
            .absolute(width / 2., 0.)
            .opacity(0.),
        );
    }
    host
}

pub fn island_overlay_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    island_surface_with_motion(s).0
}

fn island_surface_with_motion(s: &IslandOverlayState) -> (El, (f32, f32), Anim) {
    if let Some((w, h)) = s.frame {
        let (el, size) = island_surface_snapshot(s, (w, h));
        return (el, size, Anim::INSTANT);
    }
    island_surface_live(s)
}

fn surface_radius(face: crate::island_motion::Face, vertical: bool, h: f32) -> f32 {
    use crate::island_motion::Face;
    if vertical {
        match face {
            Face::Overview => 50.,
            Face::Completed => 23.,
            Face::Compact | Face::Hovered | Face::Progress => 22.,
        }
    } else {
        (h / 2.).min(23. + (h - 46.).max(0.) * (27. / 251.))
    }
}

fn island_surface_live(s: &IslandOverlayState) -> (El, (f32, f32), Anim) {
    use crate::island_motion::Face;
    const ANCHOR_W: f32 = 492.;
    const ANCHOR_H: f32 = 297.;

    let fade = s.animation == IslandAnimation::Fade || s.prefs.reduced_motion;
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
    } else if s.hovered && !fade {
        Face::Hovered
    } else {
        Face::Compact
    };
    let surface_spring = if fade {
        Spring::NONE
    } else if face == Face::Overview {
        SPRING_EXPAND
    } else if face == Face::Hovered {
        SPRING_HOVER
    } else if matches!(face, Face::Progress | Face::Completed) {
        if s.from_overview {
            SPRING_COLLAPSE
        } else {
            SPRING_ACTIVITY_ENTER
        }
    } else if s.from_hovered {
        SPRING_HOVER
    } else {
        SPRING_COLLAPSE
    };
    let frame_anim: Anim = if fade {
        Anim::INSTANT
    } else {
        surface_spring.into()
    };

    let edge = s.prefs.edge;
    let vertical = edge.is_vertical();
    let (w, h) = face.sized_for(&s.prefs);
    let (compact_w, compact_h) = Face::Compact.sized_for(&s.prefs);
    let (body_w, body_h) = if busy { (compact_w, compact_h) } else { (w, h) };
    let radius = surface_radius(face, vertical, h);

    let face_placement = |fw: f32, fh: f32| match edge {
        IslandEdge::Top => ((ANCHOR_W - fw) / 2., 0., (0.5, 0.)),
        IslandEdge::Left => (0., (ANCHOR_H - fh) / 2., (0., 0.5)),
        IslandEdge::Right => (ANCHOR_W - fw, (ANCHOR_H - fh) / 2., (1., 0.5)),
    };

    let face_content = if let Some(value) = complete {
        let (fx, fy, (ox, oy)) = face_placement(265., 46.);
        let base = el()
            .key("island-face-completion")
            .absolute(fx, fy)
            .size(265., 46.)
            .origin(ox, oy)
            .mount_whole()
            .child(completion(value));
        if fade {
            let f = Curve::ease_in_out(0.12);
            base.transition(Transition::opacity())
                .transition_motion(f, f)
        } else {
            base.transition(Transition::scale(0.92).combined(Transition::opacity()))
                .transition_motion(
                    Curve::Spring(SPRING_ACTIVITY_ENTER),
                    Curve::tween(0.09, Easing::EASE_OUT),
                )
                .transition_opacity_motion(
                    Curve::tween(0.11, Easing::EASE_OUT),
                    Curve::tween(0.07, Easing::EASE_OUT),
                )
                .enter_delay(0.03)
        }
    } else if s.expanded {
        let content = if let Some(i) = s.detail.filter(|&i| i < 5) {
            details(s, i)
        } else {
            overview(s)
        };
        let (fx, fy, (ox, oy)) = face_placement(ANCHOR_W, ANCHOR_H);
        let base = el()
            .key("island-face-overview")
            .absolute(fx, fy)
            .size(ANCHOR_W, ANCHOR_H)
            .origin(ox, oy)
            .mount_whole()
            .child(content);
        if fade {
            let f = Curve::ease_in_out(0.12);
            base.transition(Transition::opacity())
                .transition_motion(f, f)
        } else {
            base.transition(Transition::scale(0.90).combined(Transition::opacity()))
                .transition_motion(
                    Curve::Spring(SPRING_EXPAND),
                    Curve::tween(0.11, Easing::EASE_OUT),
                )
                .transition_opacity_motion(
                    Curve::tween(0.15, Easing::EASE_OUT),
                    Curve::tween(0.08, Easing::EASE_OUT),
                )
                .enter_delay(0.04)
        }
    } else {
        let (fx, fy, (ox, oy)) = face_placement(compact_w, compact_h);
        let base = el()
            .key("island-face-compact")
            .absolute(fx, fy)
            .size(compact_w, compact_h)
            .origin(ox, oy)
            .mount_whole()
            .child(compact_capsule(&s.prefs, &s.monitor));
        if fade {
            let f = Curve::ease_in_out(0.12);
            base.transition(Transition::opacity())
                .transition_motion(f, f)
        } else {
            base.transition(Transition::scale(0.92).combined(Transition::opacity()))
                .transition_motion(
                    Curve::Spring(SPRING_COLLAPSE),
                    Curve::tween(0.09, Easing::EASE_OUT),
                )
                .transition_opacity_motion(
                    Curve::tween(0.11, Easing::EASE_OUT),
                    Curve::tween(0.07, Easing::EASE_OUT),
                )
                .enter_delay(0.05)
        }
    };

    // Pin the content anchor relative to the active edge on the exact same
    // spring as `island-surface` and `island-body`, so content never drifts
    // through expansion, overshoot, or mid-flight reversals.
    let (anchor_x, anchor_y) = match edge {
        IslandEdge::Top => ((body_w - ANCHOR_W) / 2., 0.),
        IslandEdge::Left => (0., (body_h - ANCHOR_H) / 2.),
        IslandEdge::Right => (body_w - ANCHOR_W, (body_h - ANCHOR_H) / 2.),
    };
    let anchor = el()
        .key("island-anchor")
        .absolute(anchor_x, anchor_y)
        .size(ANCHOR_W, ANCHOR_H)
        .token_motion(Spring::SMOOTH)
        .frame_motion(frame_anim)
        .child(face_content);

    let corners = effective_corners(s.prefs.style, edge);
    let body = styled_surface(body_w, body_h, radius, corners)
        .key("island-body")
        .motion(surface_spring)
        .frame_motion(frame_anim)
        .child(anchor);

    let mut root = el()
        .key("island-surface")
        .size(w, h)
        .motion(surface_spring)
        .frame_motion(frame_anim)
        .on_hover_change(hover)
        .on_drag(|s: &mut IslandOverlayState, drag, tx: &mut Tx| {
            if drag.cancelled() {
                if s.dragging {
                    s.dragging = false;
                    send(s, MonitorAction::DragEnd(true));
                }
                return;
            }
            match drag.phase {
                rune::Phase::Down => {
                    s.dragging = false;
                }
                rune::Phase::Move => {
                    let axis_delta = if s.prefs.edge.is_vertical() {
                        drag.dy.abs()
                    } else {
                        drag.dx.abs()
                    };
                    if !s.dragging && axis_delta >= 4.0 {
                        s.dragging = true;
                        send(s, MonitorAction::DragStart);
                    }
                    if s.dragging {
                        tx.instant();
                        send(s, MonitorAction::DragMove(drag.dx, drag.dy));
                    }
                }
                rune::Phase::Up => {
                    if s.dragging {
                        s.dragging = false;
                        send(s, MonitorAction::DragEnd(false));
                    }
                }
            }
        })
        .child(body.absolute(0., 0.));

    if s.dragging {
        root = root.cursor(rune::Cursor::Grabbing);
    }

    if busy {
        let (ring_x, ring_y) = if vertical {
            ((body_w - 37.) / 2., h - 37.)
        } else {
            (w - 37., 0.)
        };
        let ring = progress(s, 37., !fade)
            .absolute(ring_x, ring_y)
            .frame_motion(frame_anim);
        let ring = if fade {
            let f = Curve::ease_in_out(0.12);
            ring.transition(Transition::opacity())
                .transition_motion(f, f)
        } else {
            ring.transition(
                Transition::scale(0.5)
                    .allow_small_scale()
                    .combined(Transition::opacity()),
            )
            .transition_motion(
                Curve::Spring(SPRING_ACTIVITY_ENTER),
                Curve::Spring(SPRING_ACTIVITY_EXIT),
            )
            .transition_opacity_motion(
                Curve::tween(0.12, Easing::EASE_OUT),
                Curve::tween(0.09, Easing::EASE_OUT),
            )
        };
        root = root.child(ring);
    }

    if !s.expanded && s.prefs.interaction_mode != IslandMode::Hover {
        root = root
            .on_long_press(|s: &mut IslandOverlayState, _, _: &mut Tx| {
                if !s.dragging {
                    send(s, MonitorAction::Open);
                }
            })
            .long_press_delay(std::time::Duration::from_millis(
                fb_core::LONG_PRESS_DELAY_MS,
            ));
    }
    (root, (w, h), frame_anim)
}

/// Explicit-geometry snapshot renderer used by deterministic preview scenes (`island_preview`).
fn island_surface_snapshot(s: &IslandOverlayState, (w, h): (f32, f32)) -> (El, (f32, f32)) {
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
    let vertical = s.prefs.edge.is_vertical();
    let extra = extra_width(&s.prefs);
    let radius = surface_radius(face, vertical, h);
    let content = if let Some(value) = complete {
        completion(value)
    } else if s.expanded {
        if let Some(i) = s.detail.filter(|&i| i < 5) {
            details(s, i)
        } else {
            overview(s)
        }
    } else {
        compact_capsule(&s.prefs, &s.monitor)
    };
    let fade = s.animation == IslandAnimation::Fade;
    let sliding = !vertical
        && s.prefs.show_activity
        && !fade
        && !s.expanded
        && complete.is_none()
        && h == Face::Compact.sized(extra).1
        && w > Face::Compact.sized(extra).0
        && w <= Face::Progress.sized(extra).0;
    let (body_w, body_h) = if sliding {
        (Face::Compact.sized(extra).0, h)
    } else if busy && vertical {
        (w, (h - 43. * s.opacity).max(1.))
    } else if busy {
        (w - 43. * s.opacity, h)
    } else {
        (w, h)
    };
    let (content_w, content_h) = if busy {
        Face::Compact.sized_for(&s.prefs)
    } else {
        face.sized_for(&s.prefs)
    };
    let fit = (body_w / content_w).min(body_h / content_h);
    let zoom = if s.expanded { fit } else { fit.min(1.) };
    let content_y = if vertical {
        (body_h - content_h) / 2.
    } else {
        0.
    };
    let body = styled_surface(
        body_w,
        body_h,
        radius,
        effective_corners(s.prefs.style, s.prefs.edge),
    )
    .key("island-body")
    .child(
        content
            .absolute((body_w - content_w) / 2., content_y)
            .origin(0.5, if vertical { 0.5 } else { 0. })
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
        let (ring_x, ring_y) = if vertical {
            ((body_w - diameter) / 2., h - diameter)
        } else {
            (w - diameter, (37. - diameter) / 2.)
        };
        root = root.child(
            progress(s, diameter, false)
                .absolute(ring_x, ring_y)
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
            .on_long_press(|s: &mut IslandOverlayState, _, _: &mut Tx| {
                if !s.dragging {
                    send(s, MonitorAction::Open);
                }
            })
            .long_press_delay(std::time::Duration::from_millis(
                fb_core::LONG_PRESS_DELAY_MS,
            ));
    }
    (root, (w, h))
}

#[cfg(test)]
#[path = "island_visual/tests.rs"]
mod tests;
