//! Device metrics normalization, 60-second sliding history, and frozen snapshots.

mod collector;
mod devices;
mod history;
mod model;
#[cfg(test)]
mod tests;

pub const HISTORY_WINDOW_MS: u64 = 60_000;
pub const DEFAULT_SAMPLE_INTERVAL_MS: u64 = 1_000;
pub const MIN_SAMPLE_INTERVAL_MS: u64 = 1_000;
pub const MAX_SAMPLE_INTERVAL_MS: u64 = 5_000;
pub const VOLUME_SAMPLE_INTERVAL_MS: u64 = 30_000;

pub use collector::MetricsCollector;
pub use fb_core::{
    CpuCounterSnapshot as CpuCounters, DiskCounterSnapshot, GpuCounterSnapshot, GpuEngineCounter,
    LogicalProcessorCounter as LogicalCounter, MemoryCounterSnapshot as MemoryCounters,
    NetworkCounterSnapshot, VolumeCounterSnapshot,
};
pub use model::*;
