//! Device metrics normalization. This crate intentionally depends only on `fb-core`.

use fb_core::CoreIdentity;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricsSample {
    pub cpu_fraction: f32,
    pub memory_fraction: f32,
}

impl MetricsSample {
    pub fn new(cpu_fraction: f32, memory_fraction: f32) -> Self {
        Self {
            cpu_fraction: cpu_fraction.clamp(0.0, 1.0),
            memory_fraction: memory_fraction.clamp(0.0, 1.0),
        }
    }

    pub const fn schema(&self) -> CoreIdentity {
        CoreIdentity::current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_clamps_only_out_of_range_values() {
        let sample = MetricsSample::new(-1.0, 1.5);
        assert_eq!(sample.cpu_fraction, 0.0);
        assert_eq!(sample.memory_fraction, 1.0);
        assert_eq!(sample.schema().api_version, 1);
    }
}
