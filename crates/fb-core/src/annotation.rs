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
