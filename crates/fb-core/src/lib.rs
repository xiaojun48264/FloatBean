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

mod acceptance;
pub use acceptance::*;
