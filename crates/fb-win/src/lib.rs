//! Operating-system adapters live behind this package boundary.

use fb_core::api_version;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterStatus {
    Available,
    Unavailable,
}

pub const fn api_schema() -> u16 {
    api_version()
}

mod selection;
pub use selection::*;

mod capture;
pub use capture::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_status_is_explicit() {
        assert_eq!(AdapterStatus::Available, AdapterStatus::Available);
        assert_eq!(api_schema(), 1);
    }
}
