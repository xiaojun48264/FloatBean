//! Pure domain primitives shared by every production entry point.
// architecture-check

/// The protocol and executable schema version shared at process boundaries.
pub const API_VERSION: u16 = 1;

/// A stable value used in diagnostics and health checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreIdentity {
    pub api_version: u16,
}

impl CoreIdentity {
    pub const fn current() -> Self {
        Self {
            api_version: API_VERSION,
        }
    }
}

/// Returns the production schema version without touching an operating-system API.
pub const fn api_version() -> u16 {
    API_VERSION
}

/// One OCR text block positioned in physical pixels relative to the selected crop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    pub rect: RectPx,
    pub source: String,
    pub translation: Option<String>,
    pub bg_rgba: [u8; 4],
    pub fg_rgba: [u8; 4],
}

impl TextBlock {
    pub fn new(rect: RectPx, source: impl Into<String>) -> Self {
        Self {
            rect,
            source: source.into(),
            translation: None,
            bg_rgba: [255, 255, 255, 240],
            fg_rgba: [20, 24, 28, 255],
        }
    }

    pub const fn with_colors(mut self, bg_rgba: [u8; 4], fg_rgba: [u8; 4]) -> Self {
        self.bg_rgba = bg_rgba;
        self.fg_rgba = fg_rgba;
        self
    }

    pub fn with_translation(mut self, translation: impl Into<String>) -> Self {
        self.translation = Some(translation.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_identity_exposes_api_version() {
        assert_eq!(CoreIdentity::current().api_version, 1);
        assert_eq!(api_version(), 1);
    }
}

mod contracts;
pub use contracts::*;

mod island;
pub use island::*;

mod settings;
pub use settings::*;

mod selection;
pub use selection::*;

mod install;
pub use install::*;

mod json;

mod acceptance;
pub use acceptance::*;

mod update;
pub use update::*;
