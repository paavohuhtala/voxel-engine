use std::{
    sync::{
        LazyLock,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use crate::voxels::chunk::ChunkState;

pub static CHUNKS_BY_STATE: LazyLock<ChunksByState> = LazyLock::new(ChunksByState::default);

/// Cumulative counts and worker time of chunk loader jobs, for benchmarks and debug UI.
pub static PIPELINE_COUNTERS: PipelineCounters = PipelineCounters::new();

#[derive(Debug)]
pub struct PipelineCounters {
    chunks_generated: AtomicU64,
    generation_ns: AtomicU64,
    chunks_meshed: AtomicU64,
    chunks_meshed_empty: AtomicU64,
    meshing_ns: AtomicU64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PipelineCountersSnapshot {
    pub chunks_generated: u64,
    pub generation_ns: u64,
    /// Chunks that produced a mesh.
    pub chunks_meshed: u64,
    /// Chunks that needed no mesh (empty or fully occluded).
    pub chunks_meshed_empty: u64,
    /// Worker time spent meshing, including uploads. Covers both meshed and empty chunks.
    pub meshing_ns: u64,
}

impl PipelineCounters {
    const fn new() -> Self {
        Self {
            chunks_generated: AtomicU64::new(0),
            generation_ns: AtomicU64::new(0),
            chunks_meshed: AtomicU64::new(0),
            chunks_meshed_empty: AtomicU64::new(0),
            meshing_ns: AtomicU64::new(0),
        }
    }

    pub fn record_generation(&self, duration: Duration) {
        self.chunks_generated.fetch_add(1, Ordering::Relaxed);
        self.generation_ns
            .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
    }

    pub fn record_meshing(&self, duration: Duration, empty: bool) {
        let counter = if empty {
            &self.chunks_meshed_empty
        } else {
            &self.chunks_meshed
        };
        counter.fetch_add(1, Ordering::Relaxed);
        self.meshing_ns
            .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> PipelineCountersSnapshot {
        PipelineCountersSnapshot {
            chunks_generated: self.chunks_generated.load(Ordering::Relaxed),
            generation_ns: self.generation_ns.load(Ordering::Relaxed),
            chunks_meshed: self.chunks_meshed.load(Ordering::Relaxed),
            chunks_meshed_empty: self.chunks_meshed_empty.load(Ordering::Relaxed),
            meshing_ns: self.meshing_ns.load(Ordering::Relaxed),
        }
    }
}

impl std::ops::Sub for PipelineCountersSnapshot {
    type Output = Self;

    fn sub(self, earlier: Self) -> Self {
        Self {
            chunks_generated: self.chunks_generated - earlier.chunks_generated,
            generation_ns: self.generation_ns - earlier.generation_ns,
            chunks_meshed: self.chunks_meshed - earlier.chunks_meshed,
            chunks_meshed_empty: self.chunks_meshed_empty - earlier.chunks_meshed_empty,
            meshing_ns: self.meshing_ns - earlier.meshing_ns,
        }
    }
}

#[derive(Debug, Default)]
pub struct ChunksByState([AtomicU32; ChunkState::TOTAL_STATES]);

impl ChunksByState {
    pub fn increment(&self, state: ChunkState) {
        self.0[state as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn increment_by(&self, state: ChunkState, amount: u32) {
        self.0[state as usize].fetch_add(amount, Ordering::Relaxed);
    }

    pub fn decrement(&self, state: ChunkState) {
        self.0[state as usize].fetch_sub(1, Ordering::Relaxed);
    }

    pub fn decrement_by(&self, state: ChunkState, amount: u32) {
        self.0[state as usize].fetch_sub(amount, Ordering::Relaxed);
    }

    pub fn get(&self, state: ChunkState) -> u32 {
        self.0[state as usize].load(Ordering::Relaxed)
    }

    pub fn transition(&self, from: ChunkState, to: ChunkState) {
        self.decrement(from);
        self.increment(to);
    }
}

#[derive(Default)]
pub struct WorldStatistics {
    pub total_chunks: usize,
    pub approximate_memory_usage_bytes: usize,
}

impl WorldStatistics {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Latency distributions of the chunk pipeline, for benchmarks.
pub static PIPELINE_LATENCIES: PipelineLatencies = PipelineLatencies::new();

#[derive(Debug)]
pub struct PipelineLatencies {
    /// From pushing a generation job to a worker starting it.
    pub generation_queue_wait: LatencyHistogram,
    /// From pushing a meshing job to a worker starting it.
    pub meshing_queue_wait: LatencyHistogram,
    /// From creating a chunk to it becoming `Ready` or `ReadyEmpty`.
    pub chunk_ready: LatencyHistogram,
}

impl PipelineLatencies {
    const fn new() -> Self {
        Self {
            generation_queue_wait: LatencyHistogram::new(),
            meshing_queue_wait: LatencyHistogram::new(),
            chunk_ready: LatencyHistogram::new(),
        }
    }
}

/// A lock-free histogram of durations with log-scaled buckets (4 per power of two).
/// Percentiles are bucket midpoints, so they are within about 12.5% of the true value.
#[derive(Debug)]
pub struct LatencyHistogram([AtomicU64; LatencyHistogram::BUCKETS]);

impl LatencyHistogram {
    const BUCKETS: usize = 160;

    const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; Self::BUCKETS])
    }

    pub fn record(&self, duration: Duration) {
        let index = Self::bucket_index(duration.as_micros() as u64);
        self.0[index].fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> HistogramSnapshot {
        HistogramSnapshot(self.0.each_ref().map(|count| count.load(Ordering::Relaxed)))
    }

    fn bucket_index(micros: u64) -> usize {
        if micros < 4 {
            return micros as usize;
        }
        let msb = 63 - micros.leading_zeros() as usize;
        let sub_bucket = ((micros >> (msb - 2)) & 3) as usize;
        ((msb - 1) * 4 + sub_bucket).min(Self::BUCKETS - 1)
    }

    /// The smallest value in microseconds that falls into the bucket.
    fn bucket_lower_bound(index: usize) -> u64 {
        if index < 4 {
            return index as u64;
        }
        let msb = index / 4 + 1;
        let sub_bucket = (index % 4) as u64;
        (4 + sub_bucket) << (msb - 2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistogramSnapshot([u64; LatencyHistogram::BUCKETS]);

impl HistogramSnapshot {
    pub fn count(&self) -> u64 {
        self.0.iter().sum()
    }

    /// Returns the approximate value at percentile `p` (0.0–1.0), or `None` if the histogram is empty.
    pub fn percentile(&self, p: f64) -> Option<Duration> {
        let count = self.count();
        if count == 0 {
            return None;
        }
        let target = ((count as f64 * p).ceil() as u64).clamp(1, count);
        let mut seen = 0;
        for (index, bucket_count) in self.0.iter().enumerate() {
            seen += bucket_count;
            if seen >= target {
                // Midpoint of the bucket.
                let low = LatencyHistogram::bucket_lower_bound(index);
                let high = LatencyHistogram::bucket_lower_bound(index + 1);
                return Some(Duration::from_micros((low + high) / 2));
            }
        }
        unreachable!()
    }
}

impl std::ops::Sub for HistogramSnapshot {
    type Output = Self;

    fn sub(self, earlier: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] - earlier.0[i]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_buckets_are_contiguous() {
        for index in 0..LatencyHistogram::BUCKETS - 1 {
            let low = LatencyHistogram::bucket_lower_bound(index);
            let next = LatencyHistogram::bucket_lower_bound(index + 1);
            assert!(next > low);
            assert_eq!(LatencyHistogram::bucket_index(low), index);
            assert_eq!(LatencyHistogram::bucket_index(next - 1), index);
        }
    }

    #[test]
    fn histogram_percentiles() {
        let histogram = LatencyHistogram::new();
        for micros in 1..=1000 {
            histogram.record(Duration::from_micros(micros));
        }
        let snapshot = histogram.snapshot();
        let p50 = snapshot.percentile(0.5).unwrap().as_micros() as f64;
        let p99 = snapshot.percentile(0.99).unwrap().as_micros() as f64;
        assert!((p50 - 500.0).abs() / 500.0 < 0.15, "p50 = {p50}");
        assert!((p99 - 990.0).abs() / 990.0 < 0.15, "p99 = {p99}");
        assert_eq!(LatencyHistogram::new().snapshot().percentile(0.5), None);
    }
}
