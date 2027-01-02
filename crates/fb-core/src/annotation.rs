//! Shared screenshot annotation style and strict redaction mode contracts.

/// Opaque RGB color used for screenshot annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnnotationColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl AnnotationColor {
    pub const RED: Self = Self::new(255, 71, 65);
    pub const ORANGE: Self = Self::new(255, 159, 28);
    pub const YELLOW: Self = Self::new(255, 209, 102);
    pub const GREEN: Self = Self::new(56, 217, 139);
    pub const BLUE: Self = Self::new(77, 150, 255);
    pub const PURPLE: Self = Self::new(179, 136, 255);
    pub const WHITE: Self = Self::new(255, 255, 255);
    pub const INK: Self = Self::new(30, 36, 43);

    /// Curated high-contrast swatches shown in the screenshot editor toolbar.
    pub const PALETTE: [Self; 8] = [
        Self::RED,
        Self::ORANGE,
        Self::YELLOW,
        Self::GREEN,
        Self::BLUE,
        Self::PURPLE,
        Self::WHITE,
        Self::INK,
    ];

    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    pub const fn rgba(self) -> [u8; 4] {
        [self.red, self.green, self.blue, 255]
    }

    pub const fn hex(self) -> u32 {
        ((self.red as u32) << 16) | ((self.green as u32) << 8) | (self.blue as u32)
    }

    pub const fn label(self) -> &'static str {
        match (self.red, self.green, self.blue) {
            (255, 71, 65) => "红色",
            (255, 159, 28) => "橙色",
            (255, 209, 102) => "黄色",
            (56, 217, 139) => "绿色",
            (77, 150, 255) => "蓝色",
            (179, 136, 255) => "紫色",
            (255, 255, 255) => "白色",
            (30, 36, 43) => "深灰",
            _ => "自定义色",
        }
    }
}

impl Default for AnnotationColor {
    fn default() -> Self {
        Self::RED
    }
}

/// Stroke thickness for shape/freehand tools, mapped to font size tiers for text annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AnnotationThickness {
    Small,
    #[default]
    Medium,
    Large,
}

/// DPI-scaled visual metrics shared by the live preview (`fb-ui`) and final rasterizer (`fb-image`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnnotationMetrics {
    pub rect_border_px: f32,
    pub stroke_px: f32,
    pub head_min_px: f32,
    pub head_max_px: f32,
    pub arrow_scale: f32,
    pub font_px: f32,
}

impl AnnotationThickness {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub const fn stroke_label(self) -> &'static str {
        match self {
            Self::Small => "细",
            Self::Medium => "中",
            Self::Large => "粗",
        }
    }

    pub const fn text_label(self) -> &'static str {
        match self {
            Self::Small => "小",
            Self::Medium => "中",
            Self::Large => "大",
        }
    }

    pub fn metrics(self, scale_percent: u32) -> AnnotationMetrics {
        let dpi = (scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
        match self {
            Self::Small => AnnotationMetrics {
                rect_border_px: (1.5 * dpi).round().max(2.0),
                stroke_px: (2.0 * dpi).round().max(2.0),
                head_min_px: 11.0 * dpi,
                head_max_px: 26.0 * dpi,
                arrow_scale: 0.72,
                font_px: (14.0 * dpi).round().clamp(12.0, 56.0),
            },
            Self::Medium => AnnotationMetrics {
                rect_border_px: (2.5 * dpi).round().max(2.0),
                stroke_px: (3.0 * dpi).round().max(3.0),
                head_min_px: 15.0 * dpi,
                head_max_px: 36.0 * dpi,
                arrow_scale: 1.0,
                font_px: (20.0 * dpi).round().clamp(16.0, 72.0),
            },
            Self::Large => AnnotationMetrics {
                rect_border_px: (5.0 * dpi).round().max(4.0),
                stroke_px: (6.5 * dpi).round().max(6.0),
                head_min_px: 22.0 * dpi,
                head_max_px: 52.0 * dpi,
                arrow_scale: 1.45,
                font_px: (28.0 * dpi).round().clamp(22.0, 96.0),
            },
        }
    }
}

/// Combined visual style carried by each screenshot annotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AnnotationStyle {
    pub color: AnnotationColor,
    pub thickness: AnnotationThickness,
    /// An installed family from the process font catalog; never user-entered text.
    pub font_family: Option<&'static str>,
}

impl AnnotationStyle {
    /// Keep the whole badge inside the crop, even for clicks on its last pixel.
    pub fn number_rect(self, center: (i32, i32), bounds: crate::RectPx, dpi: u32) -> crate::RectPx {
        let diameter = ((self.thickness.metrics(dpi).font_px * 1.6).round() as u32)
            .min(bounds.width)
            .min(bounds.height);
        let axis = |c: i32, start: i32, size: u32| {
            (c - (diameter / 2) as i32).clamp(start, start + (size - diameter) as i32)
        };
        crate::RectPx::new(
            axis(center.0, bounds.x, bounds.width),
            axis(center.1, bounds.y, bounds.height),
            diameter,
            diameter,
        )
    }

    pub fn resize_number(self, r: crate::RectPx, bounds: crate::RectPx, dpi: u32) -> crate::RectPx {
        self.number_rect(
            (r.x + (r.width / 2) as i32, r.y + (r.height / 2) as i32),
            bounds,
            dpi,
        )
    }

    /// A small self-contained raster shared by Rune and PNG/clipboard rendering.
    /// The decimal outlines are independent of installed fonts and text fallback.
    pub fn number_pixels(self, number: usize, diameter: u32) -> Vec<u8> {
        const DIGITS: [&[(u8, u8)]; 10] = [
            &[
                (3, 0),
                (7, 0),
                (9, 2),
                (10, 5),
                (10, 11),
                (9, 14),
                (7, 16),
                (3, 16),
                (1, 14),
                (0, 11),
                (0, 5),
                (1, 2),
                (3, 0),
            ],
            &[(1, 3), (6, 0), (6, 16)],
            &[
                (0, 3),
                (2, 1),
                (4, 0),
                (7, 0),
                (9, 1),
                (10, 4),
                (9, 7),
                (0, 16),
                (10, 16),
            ],
            &[
                (0, 2),
                (3, 0),
                (7, 0),
                (10, 2),
                (10, 5),
                (8, 7),
                (4, 8),
                (8, 8),
                (10, 10),
                (10, 13),
                (8, 15),
                (6, 16),
                (3, 16),
                (0, 14),
            ],
            &[(8, 16), (8, 0), (0, 11), (11, 11)],
            &[
                (10, 0),
                (1, 0),
                (0, 8),
                (3, 6),
                (7, 6),
                (10, 9),
                (10, 13),
                (7, 16),
                (3, 16),
                (0, 14),
            ],
            &[
                (9, 1),
                (7, 0),
                (4, 0),
                (1, 3),
                (0, 7),
                (0, 12),
                (2, 15),
                (5, 16),
                (8, 15),
                (10, 12),
                (10, 9),
                (8, 7),
                (5, 6),
                (2, 7),
                (0, 10),
            ],
            &[(0, 0), (10, 0), (3, 16)],
            &[
                (5, 7),
                (1, 5),
                (1, 2),
                (3, 0),
                (7, 0),
                (9, 2),
                (9, 5),
                (5, 7),
                (1, 9),
                (0, 11),
                (0, 13),
                (3, 16),
                (7, 16),
                (10, 13),
                (10, 11),
                (9, 9),
                (5, 7),
            ],
            &[
                (1, 15),
                (3, 16),
                (6, 16),
                (9, 13),
                (10, 9),
                (10, 4),
                (8, 1),
                (5, 0),
                (2, 1),
                (0, 4),
                (0, 7),
                (2, 9),
                (5, 10),
                (8, 9),
                (10, 6),
            ],
        ];
        let n = diameter.min(160) as usize;
        let radius = n as f32 / 2.;
        let mut pixels = vec![0; n * n * 4];
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let d = ((i % n) as f32 + 0.5 - radius).hypot((i / n) as f32 + 0.5 - radius);
            p.copy_from_slice(&self.color.rgba());
            p[3] = ((radius + 0.5 - d).clamp(0., 1.) * 255.).round() as u8;
        }
        let label = number.to_string();
        let unit = (n as f32 / 35.).min(n as f32 * 0.77 / (label.len() * 16 - 3) as f32);
        let ink = if self.color == AnnotationColor::WHITE {
            AnnotationColor::INK
        } else {
            AnnotationColor::WHITE
        };
        for (index, digit) in label.bytes().enumerate() {
            let x0 = radius + (16. * index as f32 - 8. * label.len() as f32 + 3.) * unit;
            let pos = |(x, y): (u8, u8)| (x0 + x as f32 * unit, radius + (y as f32 - 8.) * unit);
            for segment in DIGITS[(digit - b'0') as usize].windows(2) {
                let (x, y) = pos(segment[0]);
                let (u, v) = pos(segment[1]);
                let (dx, dy) = (u - x, v - y);
                let pad = 1.65 * unit + 0.5;
                for py in (y.min(v) - pad) as usize..n.min((y.max(v) + pad).ceil() as usize) {
                    for px in (x.min(u) - pad) as usize..n.min((x.max(u) + pad).ceil() as usize) {
                        let (a, b) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                        let t = ((a * dx + b * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                        let coverage = (pad - (a - dx * t).hypot(b - dy * t)).clamp(0., 1.);
                        let i = (py * n + px) * 4;
                        for (ch, c) in ink.rgba()[..3].iter().enumerate() {
                            let old = pixels[i + ch] as f32;
                            pixels[i + ch] = (old + (*c as f32 - old) * coverage).round() as u8;
                        }
                    }
                }
            }
        }
        pixels
    }

    pub const fn new(color: AnnotationColor, thickness: AnnotationThickness) -> Self {
        Self {
            color,
            thickness,
            font_family: None,
        }
    }
}

/// Opaque replacement tiles. Never average or sample pixels inside a protected region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MosaicSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl MosaicSize {
    pub const fn pixels(self) -> u32 {
        match self {
            Self::Small => 6,
            Self::Medium => 12,
            Self::Large => 20,
        }
    }

    /// A shared slate palette keeps the preview identical to the exported mask.
    pub fn tile(x: u32, y: u32) -> [u8; 4] {
        const PATTERN: [[u8; 5]; 5] = [
            [104, 159, 128, 78, 144],
            [132, 88, 112, 162, 100],
            [76, 120, 148, 98, 170],
            [150, 96, 74, 136, 116],
            [118, 172, 134, 106, 86],
        ];
        let v = PATTERN[(y % 5) as usize][(x % 5) as usize];
        [v, v + 6, v + 12, 255]
    }
}

/// Irreversible redaction modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RedactionMode {
    /// Solid opaque fill sampled strictly from pixels outside the redacted rectangle's perimeter.
    #[default]
    BackgroundFill,
    Mosaic(MosaicSize),
}

impl RedactionMode {
    pub const ALL: [Self; 2] = [Self::BackgroundFill, Self::Mosaic(MosaicSize::Medium)];

    pub const fn label(self) -> &'static str {
        match self {
            Self::BackgroundFill => "背景填充",
            Self::Mosaic(_) => "马赛克",
        }
    }
}
