//! Rune UI boundary. UI dependencies stop at this crate and the desktop shell.
// architecture-check

use fb_core::CoreIdentity;

/// Stable semantic identity used by R1 UI tests and accessibility adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiIdentity {
    pub role: &'static str,
    pub schema: u16,
}

pub const fn identity() -> UiIdentity {
    UiIdentity {
        role: "floatbean-shell",
        schema: CoreIdentity::current().api_version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_identity_is_stable() {
        assert_eq!(
            identity(),
            UiIdentity {
                role: "floatbean-shell",
                schema: 1
            }
        );
    }
}

mod shell;
pub use shell::*;

mod island;
pub use island::*;
mod island_motion;
mod preferences;
mod theme;

mod accessibility;
pub use accessibility::*;

mod selection;
pub use selection::*;

mod translation;
pub use translation::{TranslationInput, TranslationReply};
mod desktop;
pub use desktop::*;

mod editor;
pub use editor::*;

mod sticker;
pub use sticker::{STICKER_LIMIT, StickerExport, StickerSource};
