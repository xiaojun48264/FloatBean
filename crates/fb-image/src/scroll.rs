//! Vertical scrolling. Only the accepted canvas and the last viewport's row
//! signatures survive between frames. A failed match never changes either one.
use crate::{DesktopFrame, FrameStatus};
use fb_core::RectPx;

mod features;
use features::{Features, VisualMatch};

// Leave room for the editor, masked copy and encoder, and stay within a D3D texture.
const MAX_HEIGHT: usize = 16_384;
const MAX_BYTES: usize = 96 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StitchResult {
    Added(u32),
    Unchanged,
    NoMatch,
    Limit,
}

#[derive(Debug)]
pub struct ScrollStitch {
    image: DesktopFrame,
    rows: Vec<u64>,
    features: Features,
    fixed: Option<(usize, usize)>,
    proven_fixed: (usize, usize),
    fixed_confirmed: bool,
    upward: Option<bool>,
}

fn valid(f: &DesktopFrame) -> bool {
    f.status == FrameStatus::Ready
        && f.width >= 16
        && f.height >= 24
        && f.height as usize <= MAX_HEIGHT
        && f.rgba8.len() <= MAX_BYTES
        && f.width as usize <= MAX_BYTES / 4
        && f.rgba8.len() == f.width as usize * 4 * f.height as usize
}

fn margin(width: usize) -> usize {
    // A Windows browser scrollbar can exceed 20 physical pixels at 150% DPI.
    (width / 16).min(40)
}

fn signatures(f: &DesktopFrame) -> Vec<u64> {
    let w = f.width as usize;
    // Ignore outer scrollbars when matching. Copy the original pixels at the seam.
    let margin = margin(w);
    f.rgba8
        .chunks_exact(w * 4)
        .map(|row| {
            use std::hash::{DefaultHasher, Hasher};
            let mut hash = DefaultHasher::new();
            hash.write(&row[margin * 4..(w - margin) * 4]);
            hash.finish()
        })
        .collect()
}

struct Match {
    offset: usize,
    seam: usize,
    top: usize,
    bottom: usize,
    common: (usize, usize),
}

enum Alignment {
    Missing,
    Ambiguous,
    Unique(Match),
}

fn alignment(old: &[u64], new: &[u64]) -> Alignment {
    // Track fixed-band evidence separately from seam validation. A fixed
    // footer can momentarily have the same pixels as the scrolling content.
    let fixed_top = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let fixed_bottom = old
        .iter()
        .zip(new)
        .rev()
        .take_while(|(a, b)| a == b)
        .count();
    let mut result = None;
    // Check *every* displacement, including those without unique rows. A
    // single wheel step must retain at least a quarter of the moving area.
    for offset in 1..=old.len() * 3 / 4 {
        let overlap = old.len() - offset;
        let mut top = fixed_top.min(overlap);
        let mut bottom = fixed_bottom.min(overlap);
        while top > 0 && old[top - 1 + offset] == new[top - 1] {
            top -= 1;
        }
        while bottom > 0 && old[old.len() - bottom] == new[overlap - bottom] {
            bottom -= 1;
        }
        // A fractional-DPI clip blends the first and last moving scanline
        // against a pinned bar. Allow that boundary pixel only. Require exact
        // agreement everywhere inside, including isolated markers.
        if top + bottom >= overlap
            || overlap - top - bottom < (old.len() - top - bottom).div_ceil(4).max(6)
        {
            continue;
        }
        let start = top;
        let end = overlap - bottom;
        let same = |y: usize| old[y + offset] == new[y];
        let agrees = |y: usize| {
            same(y)
                || (fixed_top > 0 && y == fixed_top)
                || (fixed_bottom > 0 && y + fixed_bottom + 1 == overlap)
        };
        if !(start..end).all(agrees) {
            continue;
        }
        // Even a featureless second alignment makes the first one ambiguous.
        if result.replace((offset, top, bottom)).is_some() {
            return Alignment::Ambiguous;
        }
    }
    let Some((offset, top, bottom)) = result else {
        return Alignment::Missing;
    };
    let end = old.len() - offset - bottom;
    // Only after establishing uniqueness check whether the moving overlap
    // contains enough detail to distinguish it from a margin or divider.
    let evidence = (top..end).filter(|&y| {
        old[y + offset] == new[y] && (old[y] != new[y] || old[y + offset] != new[y + offset])
    });
    let mut distinct = [0u64; 4];
    let mut count = 0;
    for y in evidence.clone() {
        if !distinct[..count].contains(&new[y]) {
            distinct[count] = new[y];
            count += 1;
            if count == distinct.len() {
                break;
            }
        }
    }
    if count < distinct.len() {
        return Alignment::Ambiguous;
    }
    let seam = evidence
        .min_by_key(|y| y.abs_diff((top + end) / 2))
        .expect("four distinct matching rows");
    Alignment::Unique(Match {
        offset,
        seam,
        top,
        bottom,
        common: (fixed_top, fixed_bottom),
    })
}

fn direction(
    old: &[u64],
    new: &[u64],
    requested: Option<bool>,
) -> Result<Option<(bool, Match)>, ()> {
    use Alignment::{Missing, Unique};
    let down = if requested == Some(true) {
        Missing
    } else {
        alignment(old, new)
    };
    let up = if requested == Some(false) {
        Missing
    } else {
        alignment(new, old)
    };
    // Competing displacements in either direction veto the other direction,
    // even when only one direction has a high-detail seam.
    match (down, up) {
        (Unique(m), Missing) => Ok(Some((false, m))),
        (Missing, Unique(m)) => Ok(Some((true, m))),
        (Missing, Missing) => Ok(None),
        _ => Err(()),
    }
}

impl ScrollStitch {
    pub fn new(first: DesktopFrame) -> Option<Self> {
        if !valid(&first) {
            return None;
        }
        Some(Self {
            rows: signatures(&first),
            features: Features::new(&first),
            image: first,
            fixed: None,
            proven_fixed: (0, 0),
            fixed_confirmed: false,
            upward: None,
        })
    }

    pub fn image(&self) -> &DesktopFrame {
        &self.image
    }
    pub fn has_scroll(&self) -> bool {
        self.upward.is_some()
    }
    pub fn viewport_height(&self) -> u32 {
        self.rows.len() as u32
    }
    pub fn into_image(self) -> DesktopFrame {
        self.image
    }

    pub fn crop(&self, auto: bool) -> RectPx {
        let (top, bottom) = if auto && self.fixed_confirmed {
            let (common_top, common_bottom) = self.fixed.unwrap_or_default();
            (
                common_top.min(self.proven_fixed.0),
                common_bottom.min(self.proven_fixed.1),
            )
        } else {
            (0, 0)
        };
        RectPx::new(
            0,
            top as i32,
            self.image.width,
            self.image.height - (top + bottom) as u32,
        )
    }

    pub fn append(&mut self, frame: &DesktopFrame, upward: bool) -> StitchResult {
        self.append_direction(frame, Some(upward))
    }

    /// In the live viewport the OS delivers the wheel directly to the source.
    /// Infer direction from pixels; refuse ambiguous or reversed movement.
    pub fn observe(&mut self, frame: &DesktopFrame) -> StitchResult {
        self.append_direction(frame, None)
    }

    pub fn upward(&self) -> Option<bool> {
        self.upward
    }

    fn append_direction(&mut self, frame: &DesktopFrame, requested: Option<bool>) -> StitchResult {
        if !valid(frame)
            || frame.width != self.image.width
            || frame.height as usize != self.rows.len()
            || self
                .upward
                .zip(requested)
                .is_some_and(|(d, want)| d != want)
        {
            return StitchResult::NoMatch;
        }
        let rows = signatures(frame);
        if rows == self.rows {
            return StitchResult::Unchanged;
        }
        let features = Features::new(frame);
        let (upward, matched) = match direction(&self.rows, &rows, requested) {
            Ok(Some(hit)) => hit,
            // A known competing alignment must not be overruled by local features.
            Err(()) => return StitchResult::NoMatch,
            Ok(None) => match self.features.compare(&features, &self.rows, &rows) {
                VisualMatch::Shift(upward, matched) if requested.is_none_or(|d| d == upward) => {
                    (upward, matched)
                }
                VisualMatch::Stationary => return StitchResult::Unchanged,
                _ => return StitchResult::NoMatch,
            },
        };
        if self.upward.is_some_and(|d| d != upward) {
            return StitchResult::NoMatch;
        }
        let Match {
            offset,
            seam,
            top,
            bottom,
            common,
        } = matched;
        let stride = self.image.width as usize * 4;
        let height = self.image.height as usize + offset;
        if height > MAX_HEIGHT || height > MAX_BYTES / stride {
            return StitchResult::Limit;
        }
        let pixels = &mut self.image.rgba8;
        if pixels.capacity() < height * stride {
            // Vec growth can free the old allocation without scrubbing it.
            let mut next = Vec::new();
            let capacity = (height * stride).max((pixels.len() * 2).min(MAX_BYTES));
            if next.try_reserve_exact(capacity).is_err() {
                return StitchResult::Limit;
            }
            next.extend_from_slice(pixels);
            crate::zeroize_bytes(pixels);
            *pixels = next;
        }
        let old_len = pixels.len();
        pixels.resize(height * stride, 0);
        if upward {
            let split = (seam + offset) * stride;
            pixels.copy_within(seam * stride..old_len, split);
            pixels[..split].copy_from_slice(&frame.rgba8[..split]);
        } else {
            let split = (height - self.rows.len() + seam) * stride;
            pixels[split..].copy_from_slice(&frame.rgba8[seam * stride..]);
        }
        self.fixed_confirmed = self.fixed.is_some();
        // A removable row must be unchanged at the same position on every
        // step, and have been distinguished from moving content at least once.
        self.proven_fixed = (
            self.proven_fixed.0.max(top),
            self.proven_fixed.1.max(bottom),
        );
        self.fixed = Some(
            self.fixed
                .map_or(common, |(t, b)| (common.0.min(t), common.1.min(b))),
        );
        self.upward = Some(upward);
        self.image.height = height as u32;
        self.rows = rows;
        self.features = features;
        StitchResult::Added(offset as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::MonoTime;

    // A moving column of ink on a page with a hover highlight, a fixed
    // navigation panel, a sticky header/footer and an inner scrollbar.
    fn article(start: usize, hover: usize) -> DesktopFrame {
        patterned_article(start, hover, usize::MAX)
    }

    fn patterned_article(start: usize, hover: usize, period: usize) -> DesktopFrame {
        let (w, h) = (620usize, 480usize);
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let line = (start + y) % period;
            for x in 0..w {
                let px = if y < 32 || y >= h - 24 {
                    [16, 52, 80, 255]
                } else if x < 116 {
                    [42, 48, 55, 255]
                } else if (528..548).contains(&x) && (50 + start / 8..155 + start / 8).contains(&y)
                {
                    [104, 104, 104, 255]
                } else if (162..510).contains(&x)
                    && line % 29 < 18
                    && ((line * 701 + x * 71) ^ (line * 11 * x + 17)) % 17 < 6
                {
                    [20, 23, 28, 255]
                } else if (hover..hover + 74).contains(&y) {
                    [220, 239, 250, 255]
                } else {
                    [248, 248, 248, 255]
                };
                data.extend_from_slice(&px);
            }
        }
        DesktopFrame::new(
            w as u32,
            h as u32,
            data,
            MonoTime::from_millis(0),
            1,
            FrameStatus::Ready,
        )
    }

    #[test]
    fn browser_hover_inner_scrollbar_and_fixed_navigation_keep_the_correct_seam() {
        for upward in [false, true] {
            let starts = if upward {
                [344, 195, 85, 0]
            } else {
                [0, 85, 195, 344]
            };
            let mut s = ScrollStitch::new(article(starts[0], 112)).unwrap();
            assert_eq!(s.observe(&article(starts[0], 244)), StitchResult::Unchanged);
            for (step, pair) in starts.windows(2).enumerate() {
                let current = article(pair[1], 143 + step * 30);
                assert!(matches!(
                    direction(&s.rows, &signatures(&current), None),
                    Ok(None)
                ));
                assert_eq!(
                    s.observe(&current),
                    StitchResult::Added(pair[1].abs_diff(pair[0]) as u32)
                );
                assert_eq!(s.upward(), Some(upward));
                assert_eq!(s.observe(&current), StitchResult::Unchanged);
            }
            assert_eq!(s.image().height, 824);
            // The source's glyphs must be intact in every row across all seams.
            for y in 32..800 {
                for x in 162..510 {
                    let ink = y % 29 < 18 && ((y * 701 + x * 71) ^ (y * 11 * x + 17)) % 17 < 6;
                    assert_eq!(s.image().rgba8[(y * 620 + x) * 4] < 64, ink, "({x},{y})");
                }
            }
        }
    }

    #[test]
    fn browser_repeated_text_and_independent_sidebar_do_not_invent_scrolls() {
        let mut s = ScrollStitch::new(patterned_article(0, 80, 300)).unwrap();
        assert_eq!(
            s.observe(&patterned_article(240, 140, 300)),
            StitchResult::NoMatch
        );
        assert_eq!(s.upward(), None);
        let mut next = article(0, 80);
        let mut s = ScrollStitch::new(next.clone()).unwrap();
        let moving = article(88, 80);
        let stride = next.width as usize * 4;
        for (dst, src) in next
            .rgba8
            .chunks_exact_mut(stride)
            .zip(moving.rgba8.chunks_exact(stride))
        {
            dst[446 * 4..514 * 4].copy_from_slice(&src[446 * 4..514 * 4]);
        }
        assert!(!matches!(s.observe(&next), StitchResult::Added(_)));
        assert!(!s.has_scroll());
        let mut first = article(0, 80);
        for row in first.rgba8.chunks_exact_mut(stride) {
            row[174 * 4..242 * 4].fill(255);
        }
        let mut next = first.clone();
        for (dst, src) in next
            .rgba8
            .chunks_exact_mut(stride)
            .zip(moving.rgba8.chunks_exact(stride))
        {
            dst[378 * 4..514 * 4].copy_from_slice(&src[378 * 4..514 * 4]);
        }
        let mut s = ScrollStitch::new(first).unwrap();
        assert!(!matches!(s.observe(&next), StitchResult::Added(_)));
        assert!(!s.has_scroll());
    }

    #[test]
    fn conflicting_scrollers_are_not_combined_and_rejected_frames_are_retryable() {
        let mut s = ScrollStitch::new(article(0, 80)).unwrap();
        let mut mixed = article(88, 100);
        let second = article(140, 145);
        let stride = mixed.width as usize * 4;
        for (left, right) in mixed
            .rgba8
            .chunks_exact_mut(stride)
            .zip(second.rgba8.chunks_exact(stride))
        {
            left[1340..].copy_from_slice(&right[1340..]);
        }
        assert_eq!(s.observe(&mixed), StitchResult::NoMatch);
        assert_eq!(s.image().height, 480);
        assert_eq!(s.append(&article(93, 134), false), StitchResult::Added(93));
        assert_eq!(s.observe(&article(0, 110)), StitchResult::NoMatch);
        assert_eq!(s.image().height, 573);
    }

    #[test]
    fn observed_frames_infer_direction_and_ignore_reversal_without_moving_the_seam() {
        for upward in [false, true] {
            let starts = if upward { [66, 32, 0] } else { [0, 32, 66] };
            let mut s = ScrollStitch::new(page(starts[0], 120)).unwrap();
            assert_eq!(s.observe(&page(starts[0], 120)), StitchResult::Unchanged);
            assert_eq!(s.upward(), None);
            assert_eq!(
                s.observe(&page(starts[1], 120)),
                StitchResult::Added(starts[1].abs_diff(starts[0]) as u32)
            );
            assert_eq!(s.upward(), Some(upward));
            assert_eq!(s.observe(&page(starts[0], 120)), StitchResult::NoMatch);
            assert_eq!(
                s.observe(&page(starts[2], 120)),
                StitchResult::Added(starts[2].abs_diff(starts[1]) as u32)
            );
            assert_eq!(s.image().rgba8, page(0, 186).rgba8);
        }
    }

    #[test]
    fn accepted_periodic_alignments_preserve_the_actual_displacement() {
        // Exercise matching and low-information alternatives on both sides
        // of the seam for every admissible displacement of a 120-row page.
        for period in 4..=120u64 {
            for detail in [0, 1, 2] {
                let rows: Vec<_> = (0..210u64)
                    .map(|y| match detail {
                        1 if y % period > period / 4 => 0,
                        2 if y == 95 => 999,
                        _ => 1 + y % period,
                    })
                    .collect();
                for dy in 1..=90 {
                    let (old, new) = (&rows[..120], &rows[dy..dy + 120]);
                    if let Alignment::Unique(m) = alignment(old, new) {
                        assert_eq!(m.offset, dy, "period {period}, detail {detail}");
                    }
                    for (a, b, up) in [(old, new, false), (new, old, true)] {
                        if let Ok(Some((actual, m))) = direction(a, b, None) {
                            assert_eq!(
                                (actual, m.offset),
                                (up, dy),
                                "period {period}, detail {detail}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn periodic_rows_need_a_unique_alignment_and_one_overlap_cannot_prove_a_header() {
        let frame = |start: usize, color: fn(usize) -> u8| {
            let pixels = (start..start + 120)
                .flat_map(|y| (0..40).flat_map(move |_| [color(y), 30, 205, 255]))
                .collect();
            DesktopFrame::new(
                40,
                120,
                pixels,
                MonoTime::from_millis(0),
                1,
                FrameStatus::Ready,
            )
        };
        let marker = |y| if y == 70 { 250 } else { (y % 24) as u8 };
        let mut s = ScrollStitch::new(frame(0, marker)).unwrap();
        assert_eq!(s.append(&frame(32, marker), false), StitchResult::Added(32));
        assert_eq!(s.image().rgba8[70 * 40 * 4], 250);
        let ambiguous = |y| (y % 60) as u8;
        let mut observed = ScrollStitch::new(frame(0, ambiguous)).unwrap();
        assert_eq!(
            observed.observe(&frame(24, ambiguous)),
            StitchResult::NoMatch
        );
        assert_eq!(observed.upward(), None);
        let periodic = |y| (y % 24) as u8;
        let mut s = ScrollStitch::new(frame(0, periodic)).unwrap();
        assert_eq!(s.append(&frame(32, periodic), false), StitchResult::NoMatch);
        let repeat = |y| {
            if (32..42).contains(&y) {
                (y - 32) as u8
            } else {
                y as u8
            }
        };
        let mut s = ScrollStitch::new(frame(0, repeat)).unwrap();
        assert_eq!(s.append(&frame(32, repeat), false), StitchResult::Added(32));
        assert_eq!(s.crop(true).height, 152);
        assert_eq!(s.append(&frame(64, repeat), false), StitchResult::Added(32));
        assert_eq!(s.crop(true).height, 184);
        let sparse = |y| {
            if y == 95 {
                250
            } else {
                ((y % 50) as u8).saturating_sub(41)
            }
        };
        let mut s = ScrollStitch::new(frame(0, sparse)).unwrap();
        assert_eq!(s.append(&frame(72, sparse), false), StitchResult::Added(72));
        assert_eq!(s.image().height, 192);
        assert_eq!(s.image().rgba8[95 * 40 * 4], 250);
        let repeated = |y| if y == 95 { 250 } else { (y % 70) as u8 };
        let mut s = ScrollStitch::new(frame(0, repeated)).unwrap();
        assert_eq!(
            s.append(&frame(72, repeated), false),
            StitchResult::Added(72)
        );
        assert_eq!(s.image().height, 192);
        assert_eq!(s.image().rgba8[95 * 40 * 4], 250);
        let list = |y| if y < 72 { (y % 24) as u8 } else { y as u8 };
        let mut s = ScrollStitch::new(frame(0, list)).unwrap();
        for dy in [24, 48] {
            assert_eq!(s.append(&frame(dy, list), false), StitchResult::Added(24));
        }
        assert_eq!(s.crop(true), RectPx::new(0, 0, 40, 168));
        let repeated = |y| (y % 70) as u8;
        let mut s = ScrollStitch::new(frame(0, repeated)).unwrap();
        assert_eq!(s.append(&frame(72, repeated), false), StitchResult::NoMatch);
        assert_eq!(s.image().height, 120);
        let mixed = |y: usize| match y % 60 {
            0..=11 => (y % 60 + 1) as u8,
            36 => 255,
            37 => 254,
            _ => 0,
        };
        let mut s = ScrollStitch::new(frame(0, mixed)).unwrap();
        assert_eq!(s.append(&frame(72, mixed), false), StitchResult::NoMatch);
        assert_eq!(s.image().height, 120);
        for color in [
            (|y: usize| {
                if (90..120).contains(&y) || (132..162).contains(&y) {
                    0
                } else {
                    (y + 1) as u8
                }
            }) as fn(usize) -> u8,
            |y| {
                if (90..120).contains(&y) || (132..162).contains(&y) {
                    (y % 3) as u8
                } else {
                    (y + 1) as u8
                }
            },
        ] {
            let mut s = ScrollStitch::new(frame(0, color)).unwrap();
            assert_eq!(s.append(&frame(132, color), false), StitchResult::NoMatch);
            assert_eq!(s.image().height, 120);
        }
    }

    fn page(start: usize, n: usize) -> DesktopFrame {
        let mut data = Vec::new();
        for y in 0..n {
            let row = if y < 9 {
                254
            } else if y >= n - 6 {
                255
            } else {
                ((start + y) % 251) as u8
            };
            for x in 0..80 {
                data.extend_from_slice(&[row, x, row ^ x, 255]);
            }
        }
        DesktopFrame::new(
            80,
            n as u32,
            data,
            MonoTime::from_millis(1),
            1,
            FrameStatus::Ready,
        )
    }

    #[test]
    fn seams_preserve_every_pixel_and_static_bars_only_once() {
        let mut s = ScrollStitch::new(page(0, 120)).unwrap();
        assert_eq!(s.append(&page(32, 120), false), StitchResult::Added(32));
        assert_eq!(s.append(&page(32, 120), false), StitchResult::Unchanged);
        assert_eq!(s.append(&page(170, 120), false), StitchResult::NoMatch);
        assert_eq!(s.append(&page(97, 120), false), StitchResult::Added(65));
        assert_eq!(s.crop(true), RectPx::new(0, 9, 80, 202));
        assert_eq!(s.crop(false), RectPx::new(0, 0, 80, 217));
        assert_eq!(s.image().rgba8, page(0, 217).rgba8);
        let mut upward = ScrollStitch::new(page(97, 120)).unwrap();
        assert_eq!(upward.append(&page(32, 120), true), StitchResult::Added(65));
        assert_eq!(upward.append(&page(0, 120), true), StitchResult::Added(32));
        assert_eq!(upward.into_image().rgba8, page(0, 217).rgba8);
    }

    #[test]
    fn no_false_growth_on_flat_content_or_changed_dimensions() {
        let mut s = ScrollStitch::new(page(0, 120)).unwrap();
        let mut changed = page(10, 120);
        changed.rgba8.fill(240);
        assert_eq!(s.append(&changed, false), StitchResult::NoMatch);
        assert_eq!(s.append(&page(10, 119), false), StitchResult::NoMatch);
        changed.status = FrameStatus::ProtectedContent;
        assert_eq!(s.append(&changed, false), StitchResult::NoMatch);
        assert_eq!(s.image().rgba8, page(0, 120).rgba8);
    }
}
