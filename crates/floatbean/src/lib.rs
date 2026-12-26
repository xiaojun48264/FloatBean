//! Public startup contract for the desktop process.
//!
//! The real Windows event loop and desktop surface are intentionally deferred
//! to a later ticket. This contract gives the executable a side-effect-free
//! startup boundary that can be exercised by tests today.

use fb_core::CoreIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runtime {
    pub identity: CoreIdentity,
    pub protocol_version: u16,
}

/// Construct the process state without writing to stdout or touching desktop APIs.
pub const fn startup() -> Runtime {
    Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
    }
}

/// Run the current process contract.
///
/// The event loop is a later-ticket scope. Keeping this boundary explicit lets
/// the binary remain silent while desktop integration is implemented.
pub const fn run(_runtime: Runtime) -> Result<(), ()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_exposes_current_contract_without_output() {
        let runtime = startup();
        assert_eq!(runtime.identity, CoreIdentity::current());
        assert_eq!(runtime.protocol_version, fb_wire::PROTOCOL_VERSION);
        assert_eq!(run(runtime), Ok(()));
    }
}
