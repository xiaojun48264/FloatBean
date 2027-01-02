//! Pixel, crop, and PNG encoding value objects used by the image adapter.

use fb_core::api_version;
pub use fb_core::{zeroize_bytes, zeroize_string, zeroize_vec};

mod capture;
pub use capture::*;
mod scroll;
pub use scroll::{ScrollStitch, StitchResult};
mod backend;
pub use backend::*;
mod editor;
pub use editor::*;
mod submit;
pub use submit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelExtent {
    pub width: u32,
    pub height: u32,
}

impl PixelExtent {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn checked_area(self) -> Option<usize> {
        self.width
            .checked_mul(self.height)
            .map(|area| area as usize)
    }

    pub const fn schema_version(self) -> u16 {
        api_version()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_rejects_integer_overflow() {
        assert_eq!(PixelExtent::new(4, 5).checked_area(), Some(20));
        assert_eq!(PixelExtent::new(u32::MAX, u32::MAX).checked_area(), None);
    }
}

mod compose;
pub use compose::*;
mod layout;
pub use layout::*;
