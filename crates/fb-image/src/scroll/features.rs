//! A web page may change the hover background, sticky shadow, scrollbar or
//! one sidebar without changing the text that crossed the seam. Match local
//! edge patterns in multiple parts of the viewport when whole rows disagree.
use super::{DesktopFrame, Match, margin};
use std::collections::HashMap;

const STRIPS: usize = 8;
type Row = [[u8; 8]; STRIPS];

pub(super) struct Features(Vec<Row>);

impl Drop for Features {
    fn drop(&mut self) {
        fb_core::zeroize_bytes(self.0.as_flattened_mut().as_flattened_mut());
    }
}

impl std::fmt::Debug for Features {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Features").field(&self.0.len()).finish()
    }
}

pub(super) enum VisualMatch {
    Shift(bool, Match),
    Stationary,
    Unknown,
}

#[derive(Default, Clone, Copy)]
struct Support {
    count: usize,
    first: usize,
    last: usize,
    strips: u8,
}

impl Support {
    fn add(&mut self, strip: usize, y: usize) {
        if self.count == 0 {
            self.first = y;
            self.last = y;
        }
        self.first = self.first.min(y);
        self.last = self.last.max(y);
        self.count += 1;
        self.strips |= 1 << strip;
    }
}

impl Features {
    pub(super) fn new(frame: &DesktopFrame) -> Self {
        let width = frame.width as usize;
        if width < 96 || frame.height < 48 {
            return Self(Vec::new());
        }
        let inset = margin(width);
        let usable = width - 2 * inset;
        let mut rows = Vec::with_capacity(frame.height as usize);
        for row in frame.rgba8.chunks_exact(width * 4) {
            let pixels = row.as_chunks::<4>().0;
            let mut features = [[0; 8]; STRIPS];
            for (strip, value) in features.iter_mut().enumerate() {
                let left = inset + strip * usable / STRIPS;
                let right = inset + (strip + 1) * usable / STRIPS;
                let sample = |x: usize| {
                    let [r, g, b, _] = pixels[x];
                    (i16::from(r) + 2 * i16::from(g) + i16::from(b)) / 4
                };
                // Positions of strong transitions are insensitive to flat
                // fills, small colour shifts, and the alpha of the surface.
                let mut last = sample(left);
                let n = (right - left).min(64);
                let mut edges = 0u64;
                for i in 1..n {
                    let current = sample(left + i * (right - left) / n);
                    edges = (edges << 1) | u64::from((current - last).abs() >= 35);
                    last = current;
                }
                if edges.count_ones() >= 3 {
                    *value = edges.to_le_bytes();
                }
            }
            rows.push(features);
        }
        Self(rows)
    }

    // Keep repeated positions: another occurrence can prove that an otherwise
    // convincing shift is ambiguous. Skip very common decorative patterns.
    fn landmarks(&self, strip: usize) -> HashMap<u64, Vec<usize>> {
        use std::hash::{DefaultHasher, Hasher};
        let mut map = HashMap::<u64, Vec<usize>>::new();
        for (y, rows) in self.0.windows(3).enumerate() {
            if rows[1][strip] == [0; 8] || (rows[0][strip] == [0; 8] && rows[2][strip] == [0; 8]) {
                continue;
            }
            let mut hash = DefaultHasher::new();
            for row in rows {
                hash.write(&row[strip]);
            }
            map.entry(hash.finish()).or_default().push(y + 1);
        }
        map
    }

    pub(super) fn compare(&self, next: &Self, old: &[u64], new: &[u64]) -> VisualMatch {
        let h = self.0.len();
        if h == 0 || h != next.0.len() {
            return VisualMatch::Unknown;
        }
        let mut votes = vec![Support::default(); 2 * h];
        for strip in 0..STRIPS {
            let previous = self.landmarks(strip);
            for (key, positions) in next.landmarks(strip) {
                let Some(before) = previous.get(&key) else {
                    continue;
                };
                if positions.len() > 12 || before.len() > 12 {
                    continue;
                }
                for &prior in before {
                    for &y in &positions {
                        if y == prior
                            || self.0[y][strip] != next.0[y][strip]
                            || self.0[prior][strip] != next.0[prior][strip]
                        {
                            votes[h + prior - y].add(strip, y.min(prior));
                        }
                    }
                }
            }
        }
        let stationary = votes[h];
        votes[h] = Support::default();
        if votes.iter().all(|v| v.count < 4)
            && stationary.count >= 24
            && stationary.last - stationary.first >= h / 3
            && self.0.iter().zip(&next.0).filter(|(a, b)| a == b).count() * 10 >= h * 9
        {
            return VisualMatch::Stationary;
        }
        let mut found = VisualMatch::Unknown;
        for (index, support) in votes.into_iter().enumerate() {
            let offset = index.abs_diff(h);
            if offset == 0
                || offset > h * 3 / 4
                || support.count < 12
                || support.last - support.first < 24
            {
                continue;
            }
            let upward = index < h;
            let hit = if upward {
                next.verify(self, new, old, offset, support)
            } else {
                self.verify(next, old, new, offset, support)
            };
            let Some(hit) = hit else {
                continue;
            };
            // Do not grow the page because of an independently moving widget
            // in a static sidebar, or when two directions fit the same text.
            if !matches!(found, VisualMatch::Unknown)
                || (support.strips.count_ones() == 1
                    && (support.count < 32 || stationary.count >= support.count))
                || (support.strips & 0b00011000 == 0
                    && (stationary.count > support.count
                        || self.static_center(next, hit.top, h - hit.bottom)))
            {
                return VisualMatch::Unknown;
            }
            found = VisualMatch::Shift(upward, hit);
        }
        found
    }

    fn static_center(&self, next: &Self, start: usize, end: usize) -> bool {
        let mut detail = 0;
        let mut same = 0;
        for y in start..end {
            for strip in STRIPS / 2 - 1..=STRIPS / 2 {
                let a = self.0[y][strip];
                let b = next.0[y][strip];
                if a != [0; 8] || b != [0; 8] {
                    detail += 1;
                    same += usize::from(a == b);
                }
            }
        }
        same >= 12 && same * 5 >= detail * 4
    }

    fn verify(
        &self,
        next: &Self,
        old: &[u64],
        new: &[u64],
        offset: usize,
        best: Support,
    ) -> Option<Match> {
        let h = self.0.len();
        let (a, b) = (&self.0, &next.0);
        let overlap = h - offset;
        let mut top = old
            .iter()
            .zip(new)
            .take_while(|(l, r)| l == r)
            .count()
            .min(best.first);
        let mut bottom = old
            .iter()
            .zip(new)
            .rev()
            .take_while(|(l, r)| l == r)
            .count()
            .min(overlap - best.last - 1);
        while top > 0 && old[top - 1 + offset] == new[top - 1] {
            top -= 1;
        }
        while bottom > 0 && old[h - bottom] == new[overlap - bottom] {
            bottom -= 1;
        }
        let end = overlap - bottom;
        if (end - top) * 4 < h - top - bottom || (best.last - best.first) * 5 < end - top {
            return None;
        }
        // Validate the entire candidate against moving detail, not just the
        // rare patterns. Ignore stationary columns and flat backgrounds.
        let mut aligned = 0usize;
        let mut compared = 0usize;
        let mut seam = None;
        let center = (best.first + best.last) / 2;
        for y in top..end {
            let mut good = 0;
            let mut bad = 0;
            for strip in 0..STRIPS {
                let prior = a[y + offset][strip];
                let current = b[y][strip];
                if (prior == [0; 8] && current == [0; 8])
                    || (prior == b[y + offset][strip] && current == a[y][strip])
                {
                    continue;
                }
                if prior == current {
                    good += 1;
                } else {
                    bad += 1;
                }
            }
            aligned += good;
            compared += good + bad;
            if good > 0
                && bad == 0
                && seam.is_none_or(|s: usize| y.abs_diff(center) < s.abs_diff(center))
            {
                seam = Some(y);
            }
        }
        // Text repeated in successive cards may match part of a viewport;
        // require agreement across at least 70% of moving signatures.
        if aligned < 16 || aligned * 10 < compared * 7 {
            return None;
        }
        Some(Match {
            offset,
            seam: seam?,
            top,
            bottom,
            common: (top, bottom),
        })
    }
}
