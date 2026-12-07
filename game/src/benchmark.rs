//! Scripted benchmark mode: `cargo run --profile profiling --bin game -- --bench [--bench-out <path>]`.
//!
//! Drives the camera through a fixed sequence of phases, collects per-phase metrics and writes them as JSON.
//! The world seed, window size and camera path are fixed, so results of two runs can be compared directly.
//! Presentation is sometimes capped at the refresh rate in windowed mode, so compare CPU times rather than frame times.

use std::{
    f32::consts::TAU,
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use engine::{
    camera::Camera,
    limits::{VERTICAL_VIEW_DISTANCE, VIEW_DISTANCE},
    math::aabb::AABB,
    voxels::{
        chunk::{CHUNK_SIZE, ChunkState},
        coord::{ChunkKey, ChunkPos, WorldPosF},
    },
    world::WorldChunks,
    world_stats::{
        CHUNKS_BY_STATE, HistogramSnapshot, PIPELINE_COUNTERS, PIPELINE_LATENCIES,
        PipelineCountersSnapshot,
    },
};
use glam::{IVec3, Vec3};
use renderer::{renderer_types::RenderWorld, rendering::world_renderer::WorldRenderer};
use serde::Serialize;

pub const BENCHMARK_RESOLUTION: (u32, u32) = (1600, 900);

const SCENARIO_NAME: &str = "standard";
const START_POSITION: Vec3 = Vec3::new(8.0, 100.0, 8.0);
const CAMERA_PITCH: f32 = -0.25;
/// Chunks within this Chebyshev distance of the camera should always be ready. Missing ones are visible gaps.
const SURROUNDING_RADIUS: i32 = 3;
/// The loader counts as idle once no chunk has been in flight for this long.
const IDLE_DURATION: Duration = Duration::from_millis(500);
const TIMELINE_INTERVAL: Duration = Duration::from_millis(250);
/// How often the background thread counts visible chunks that are not ready.
const VISIBILITY_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);
/// Visible chunks within this Chebyshev distance are also counted separately.
const VISIBLE_NEAR_RADIUS: i32 = 8;
/// A phase whose median surface wait exceeds this was throttled by presentation, so its frame times are capped.
const THROTTLED_SURFACE_WAIT_MS: f32 = 1.0;

/// Chunk states that mean work is queued or in progress.
const IN_FLIGHT_STATES: [ChunkState; 6] = [
    ChunkState::Initial,
    ChunkState::InGenerationQueue,
    ChunkState::Generating,
    ChunkState::InMeshingQueue,
    ChunkState::Meshing,
    ChunkState::WaitingForRendererFlush,
];

pub struct BenchmarkOptions {
    pub output_path: Option<PathBuf>,
}

impl BenchmarkOptions {
    /// Returns `Some` if the command line asks for benchmark mode.
    pub fn from_args() -> anyhow::Result<Option<Self>> {
        let mut enabled = false;
        let mut output_path = None;

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--bench" => enabled = true,
                "--bench-out" => {
                    let path = args
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("--bench-out requires a path"))?;
                    output_path = Some(PathBuf::from(path));
                }
                other => anyhow::bail!("Unknown argument: {other}"),
            }
        }

        if !enabled && output_path.is_some() {
            anyhow::bail!("--bench-out requires --bench");
        }

        Ok(enabled.then_some(BenchmarkOptions { output_path }))
    }
}

#[derive(Clone, Copy)]
enum PhaseKind {
    /// Stay still until the loader is idle.
    WaitForIdle { timeout_s: f64 },
    /// Fly along +Z at a constant speed (blocks per simulated second).
    Fly { speed: f32, duration_s: f64 },
    /// Turn a full circle in place.
    Spin { duration_s: f64 },
    /// Jump by `offset`, then wait until the loader is idle.
    Teleport { offset: Vec3, timeout_s: f64 },
}

struct Phase {
    name: &'static str,
    kind: PhaseKind,
}

fn standard_phases() -> Vec<Phase> {
    vec![
        Phase {
            name: "load_spawn",
            kind: PhaseKind::WaitForIdle { timeout_s: 180.0 },
        },
        Phase {
            name: "fly_slow",
            kind: PhaseKind::Fly {
                speed: 64.0,
                duration_s: 15.0,
            },
        },
        Phase {
            name: "fly_fast",
            kind: PhaseKind::Fly {
                speed: 512.0,
                duration_s: 10.0,
            },
        },
        Phase {
            name: "catch_up",
            kind: PhaseKind::WaitForIdle { timeout_s: 180.0 },
        },
        Phase {
            name: "spin",
            kind: PhaseKind::Spin { duration_s: 6.0 },
        },
        Phase {
            name: "teleport",
            kind: PhaseKind::Teleport {
                offset: Vec3::new(100_000.0, 0.0, 0.0),
                timeout_s: 180.0,
            },
        },
    ]
}

/// Metrics collected while a phase runs.
struct PhaseState {
    started: Instant,
    sim_time_s: f64,
    counters_at_start: PipelineCountersSnapshot,
    teleport_pending: bool,
    idle_since: Option<Instant>,
    frame_times_ms: Vec<f32>,
    cpu_times_ms: Vec<f32>,
    surface_waits_ms: Vec<f32>,
    sync_times_ms: Vec<f32>,
    peak_in_flight: u32,
    peak_generation_queued: u32,
    peak_meshing_queued: u32,
    max_surrounding_not_ready: u32,
    frames_with_surrounding_not_ready: u32,
    latencies_at_start: LatencySnapshots,
    visibility: VisibilityStats,
}

impl PhaseState {
    fn new(kind: PhaseKind) -> Self {
        PhaseState {
            started: Instant::now(),
            sim_time_s: 0.0,
            counters_at_start: PIPELINE_COUNTERS.snapshot(),
            teleport_pending: matches!(kind, PhaseKind::Teleport { .. }),
            idle_since: None,
            frame_times_ms: Vec::new(),
            cpu_times_ms: Vec::new(),
            surface_waits_ms: Vec::new(),
            sync_times_ms: Vec::new(),
            peak_in_flight: 0,
            peak_generation_queued: 0,
            peak_meshing_queued: 0,
            max_surrounding_not_ready: 0,
            frames_with_surrounding_not_ready: 0,
            latencies_at_start: LatencySnapshots::take(),
            visibility: VisibilityStats::default(),
        }
    }
}

pub struct Benchmark {
    options: BenchmarkOptions,
    phases: Vec<Phase>,
    phase_index: usize,
    phase: PhaseState,
    results: Vec<PhaseResult>,
    timeline: Vec<TimelineSample>,
    started: Instant,
    /// Time from benchmark creation to the first rendered frame (window, renderer and world creation).
    startup: Option<Duration>,
    last_frame: Option<Instant>,
    last_timeline_sample: Option<Instant>,
    position: Vec3,
    yaw: f32,
    finished: bool,
    visibility_sampler: Option<VisibilitySampler>,
    latest_visibility: VisibilitySample,
    graphics: GraphicsInfo,
}

#[derive(Serialize, Default)]
pub struct GraphicsInfo {
    pub adapter: String,
    pub backend: String,
    pub present_mode: String,
}

impl Benchmark {
    pub fn new(options: BenchmarkOptions) -> Self {
        let phases = standard_phases();
        let phase = PhaseState::new(phases[0].kind);
        Benchmark {
            options,
            phases,
            phase_index: 0,
            phase,
            results: Vec::new(),
            timeline: Vec::new(),
            started: Instant::now(),
            startup: None,
            last_frame: None,
            last_timeline_sample: None,
            position: START_POSITION,
            yaw: 0.0,
            finished: false,
            visibility_sampler: None,
            latest_visibility: VisibilitySample::default(),
            graphics: GraphicsInfo::default(),
        }
    }

    pub fn set_graphics_info(&mut self, graphics: GraphicsInfo) {
        self.graphics = graphics;
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Moves the camera for one fixed update step. Replaces the player's own camera movement.
    pub fn update_camera(&mut self, delta_time_s: f64, camera: &mut Camera) {
        if !self.finished {
            match self.phases[self.phase_index].kind {
                PhaseKind::Fly { speed, .. } => {
                    self.position.z += speed * delta_time_s as f32;
                }
                PhaseKind::Spin { duration_s } => {
                    self.yaw += TAU * (delta_time_s / duration_s) as f32;
                }
                PhaseKind::Teleport { offset, .. } if self.phase.teleport_pending => {
                    self.position += offset;
                    self.phase.teleport_pending = false;
                }
                PhaseKind::WaitForIdle { .. } | PhaseKind::Teleport { .. } => {}
            }
            self.phase.sim_time_s += delta_time_s;
        }

        self.apply_camera(camera);
    }

    pub fn apply_camera(&self, camera: &mut Camera) {
        let direction = Vec3::new(
            self.yaw.sin() * CAMERA_PITCH.cos(),
            CAMERA_PITCH.sin(),
            self.yaw.cos() * CAMERA_PITCH.cos(),
        );
        camera.eye = self.position;
        camera.target = self.position + direction;
        camera.up = Vec3::Y;
    }

    /// Records the frame that was just rendered and advances to the next phase when the current one is done.
    /// `surface_wait` is the previous frame's time spent acquiring and presenting the surface texture.
    pub fn on_frame(
        &mut self,
        sync_time: Duration,
        surface_wait: Duration,
        world: &RenderWorld,
        world_renderer: &WorldRenderer,
    ) {
        if self.finished {
            return;
        }

        let now = Instant::now();
        if self.startup.is_none() {
            // Start measuring the first phase at the first frame, so it doesn't include startup.
            self.startup = Some(now.duration_since(self.started));
            self.phase = PhaseState::new(self.phases[0].kind);
            self.visibility_sampler = Some(VisibilitySampler::start(
                world.chunks.clone(),
                world.chunk_loader.camera.clone(),
            ));
        }
        if let Some(last_frame) = self.last_frame.replace(now) {
            let frame_time = now.duration_since(last_frame);
            self.phase
                .frame_times_ms
                .push(frame_time.as_secs_f32() * 1000.0);
            self.phase
                .cpu_times_ms
                .push(frame_time.saturating_sub(surface_wait).as_secs_f32() * 1000.0);
            self.phase
                .surface_waits_ms
                .push(surface_wait.as_secs_f32() * 1000.0);
        }
        self.phase
            .sync_times_ms
            .push(sync_time.as_secs_f32() * 1000.0);

        let in_flight = in_flight_chunks();
        self.phase.peak_in_flight = self.phase.peak_in_flight.max(in_flight);
        let generation_queued = CHUNKS_BY_STATE.get(ChunkState::InGenerationQueue);
        let meshing_queued = CHUNKS_BY_STATE.get(ChunkState::InMeshingQueue);
        self.phase.peak_generation_queued =
            self.phase.peak_generation_queued.max(generation_queued);
        self.phase.peak_meshing_queued = self.phase.peak_meshing_queued.max(meshing_queued);

        if let Some(sampler) = &self.visibility_sampler {
            for sample in sampler.receiver.try_iter() {
                self.phase.visibility.add(&sample);
                self.latest_visibility = sample;
            }
        }
        if in_flight == 0 {
            self.phase.idle_since.get_or_insert(now);
        } else {
            self.phase.idle_since = None;
        }

        let surrounding_not_ready = count_surrounding_not_ready(world, self.position);
        self.phase.max_surrounding_not_ready = self
            .phase
            .max_surrounding_not_ready
            .max(surrounding_not_ready);
        if surrounding_not_ready > 0 {
            self.phase.frames_with_surrounding_not_ready += 1;
        }

        if self
            .last_timeline_sample
            .is_none_or(|last| now.duration_since(last) >= TIMELINE_INTERVAL)
        {
            self.last_timeline_sample = Some(now);
            self.timeline.push(TimelineSample {
                t_s: now.duration_since(self.started).as_secs_f64(),
                phase: self.phases[self.phase_index].name,
                in_flight,
                generation_queued,
                meshing_queued,
                visible_not_ready: self.latest_visibility.not_ready,
                total_chunks: world.chunks.len(),
                surrounding_not_ready,
                frame_time_ms: self.phase.frame_times_ms.last().copied().unwrap_or(0.0),
                cpu_time_ms: self.phase.cpu_times_ms.last().copied().unwrap_or(0.0),
                face_bytes_used: face_bytes_used(world_renderer),
            });
        }

        if let Some(timed_out) = self.phase_done(now) {
            self.finish_phase(timed_out, world, world_renderer);
        }
    }

    /// Returns `Some(timed_out)` if the current phase is complete.
    fn phase_done(&self, now: Instant) -> Option<bool> {
        let idle = self
            .phase
            .idle_since
            .is_some_and(|since| now.duration_since(since) >= IDLE_DURATION);
        let wall_time_s = now.duration_since(self.phase.started).as_secs_f64();

        match self.phases[self.phase_index].kind {
            PhaseKind::WaitForIdle { timeout_s } | PhaseKind::Teleport { timeout_s, .. } => {
                if idle && !self.phase.teleport_pending {
                    Some(false)
                } else if wall_time_s >= timeout_s {
                    Some(true)
                } else {
                    None
                }
            }
            PhaseKind::Fly { duration_s, .. } | PhaseKind::Spin { duration_s } => {
                (self.phase.sim_time_s >= duration_s).then_some(false)
            }
        }
    }

    fn finish_phase(
        &mut self,
        timed_out: bool,
        world: &RenderWorld,
        world_renderer: &WorldRenderer,
    ) {
        let phase = &self.phase;
        let wall_time_s = phase.started.elapsed().as_secs_f64();
        let counters = PIPELINE_COUNTERS.snapshot() - phase.counters_at_start;
        let stats = world_renderer.get_statistics();
        let latencies = LatencySnapshots::take().since(&phase.latencies_at_start);

        let result = PhaseResult {
            name: self.phases[self.phase_index].name,
            wall_time_s,
            sim_time_s: phase.sim_time_s,
            timed_out,
            frames: FrameResult {
                count: phase.sync_times_ms.len(),
                frame_time_ms: Percentiles::from_samples(&phase.frame_times_ms),
                cpu_time_ms: Percentiles::from_samples(&phase.cpu_times_ms),
                surface_wait_ms: Percentiles::from_samples(&phase.surface_waits_ms),
                sync_with_world_ms: Percentiles::from_samples(&phase.sync_times_ms),
            },
            throughput: ThroughputResult::new(&counters, wall_time_s),
            queues: QueueResult {
                peak_in_flight: phase.peak_in_flight,
                peak_generation_queued: phase.peak_generation_queued,
                peak_meshing_queued: phase.peak_meshing_queued,
            },
            latency_ms: LatencyResult {
                generation_queue_wait: LatencyPercentiles::from_snapshot(
                    &latencies.generation_queue_wait,
                ),
                meshing_queue_wait: LatencyPercentiles::from_snapshot(
                    &latencies.meshing_queue_wait,
                ),
                chunk_ready: LatencyPercentiles::from_snapshot(&latencies.chunk_ready),
            },
            not_ready: NotReadyResult {
                visible: phase.visibility.visible.result(),
                visible_near: phase.visibility.visible_near.result(),
                surrounding_max: phase.max_surrounding_not_ready,
                surrounding_frames: phase.frames_with_surrounding_not_ready,
            },
            end: EndResult {
                total_chunks: world.chunks.len(),
                gpu_chunk_slots_used: stats.chunk_buffer_used,
                face_bytes_used: face_bytes_used(world_renderer),
            },
        };

        log::info!(
            "Benchmark phase '{}' done in {:.2} s{}",
            result.name,
            result.wall_time_s,
            if timed_out { " (timed out)" } else { "" }
        );
        self.results.push(result);

        self.phase_index += 1;
        if self.phase_index < self.phases.len() {
            self.phase = PhaseState::new(self.phases[self.phase_index].kind);
        } else {
            self.finished = true;
            self.visibility_sampler = None;
            if let Err(err) = self.write_report() {
                log::error!("Failed to write benchmark report: {err:?}");
            }
        }
    }

    fn write_report(&self) -> anyhow::Result<()> {
        let timestamp_unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let report = Report {
            scenario: SCENARIO_NAME,
            timestamp_unix,
            git_commit: git_commit(),
            debug_build: cfg!(debug_assertions),
            superluminal: cfg!(feature = "superluminal"),
            resolution: BENCHMARK_RESOLUTION,
            graphics: &self.graphics,
            startup_s: self.startup.unwrap_or_default().as_secs_f64(),
            total_time_s: self.started.elapsed().as_secs_f64(),
            phases: &self.results,
            timeline: &self.timeline,
        };

        let path = match &self.options.output_path {
            Some(path) => path.clone(),
            None => PathBuf::from(format!(
                "bench-results/{SCENARIO_NAME}-{timestamp_unix}.json"
            )),
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(&report)?)?;

        println!(
            "{} ({}, {}). Startup: {:.2} s",
            self.graphics.adapter,
            self.graphics.backend,
            self.graphics.present_mode,
            report.startup_s
        );
        println!("{}", summary_table(&self.results));
        let throttled: Vec<&str> = self
            .results
            .iter()
            .filter(|r| r.frames.surface_wait_ms.p50 > THROTTLED_SURFACE_WAIT_MS)
            .map(|r| r.name)
            .collect();
        if !throttled.is_empty() {
            println!(
                "Warning: presentation throttled the frame rate in {}. Compare CPU times instead of frame times there.",
                throttled.join(", ")
            );
        }
        println!("Benchmark report written to {}", path.display());
        Ok(())
    }
}

fn in_flight_chunks() -> u32 {
    IN_FLIGHT_STATES
        .iter()
        .map(|state| CHUNKS_BY_STATE.get(*state))
        .sum()
}

/// Counts chunks near `position` that are missing or not ready to render.
fn count_surrounding_not_ready(world: &RenderWorld, position: Vec3) -> u32 {
    let center = WorldPosF(position).to_chunk_pos();
    let mut missing = 0;
    for x in -SURROUNDING_RADIUS..=SURROUNDING_RADIUS {
        for y in -SURROUNDING_RADIUS..=SURROUNDING_RADIUS {
            for z in -SURROUNDING_RADIUS..=SURROUNDING_RADIUS {
                let pos = ChunkPos(center.0 + IVec3::new(x, y, z));
                let ready = world
                    .chunks
                    .get(&ChunkKey::level0(pos))
                    .is_some_and(|chunk| {
                        matches!(
                            chunk.state.load(),
                            ChunkState::Ready | ChunkState::ReadyEmpty
                        )
                    });
                if !ready {
                    missing += 1;
                }
            }
        }
    }
    missing
}

fn face_bytes_used(world_renderer: &WorldRenderer) -> u64 {
    let stats = world_renderer.get_statistics();
    stats.face_buffer_capacity_bytes - stats.face_buffer_storage_report.total_free_space as u64 * 4
}

fn average_us(total_ns: u64, count: u64) -> f64 {
    if count == 0 {
        0.0
    } else {
        total_ns as f64 / count as f64 / 1000.0
    }
}

fn git_commit() -> Option<String> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let commit = run(&["rev-parse", "--short", "HEAD"])?;
    let dirty = run(&["status", "--porcelain"]).is_some_and(|status| !status.is_empty());
    Some(if dirty {
        format!("{commit}-dirty")
    } else {
        commit
    })
}

fn summary_table(results: &[PhaseResult]) -> String {
    let mut table = format!(
        "{:<12} {:>8} {:>8} {:>8} {:>8} {:>9} {:>9} {:>9} {:>10} {:>10} {:>8} {:>10}\n",
        "phase",
        "time s",
        "cpu p50",
        "cpu p99",
        "cpu max",
        "wait p50",
        "gen/s",
        "mesh/s",
        "ready p95",
        "ready p99",
        "vis max",
        "vis ch*s"
    );
    for r in results {
        table += &format!(
            "{:<12} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>9.2} {:>9.0} {:>9.0} {:>10.1} {:>10.1} {:>8} {:>10.0}{}\n",
            r.name,
            r.wall_time_s,
            r.frames.cpu_time_ms.p50,
            r.frames.cpu_time_ms.p99,
            r.frames.cpu_time_ms.max,
            r.frames.surface_wait_ms.p50,
            r.throughput.generated_per_s,
            r.throughput.meshed_per_s,
            r.latency_ms.chunk_ready.p95,
            r.latency_ms.chunk_ready.p99,
            r.not_ready.visible.max,
            r.not_ready.visible.chunk_s,
            if r.timed_out { " (timed out)" } else { "" }
        );
    }
    table
}

#[derive(Serialize)]
struct Report<'a> {
    scenario: &'static str,
    timestamp_unix: u64,
    git_commit: Option<String>,
    debug_build: bool,
    superluminal: bool,
    resolution: (u32, u32),
    graphics: &'a GraphicsInfo,
    startup_s: f64,
    total_time_s: f64,
    phases: &'a [PhaseResult],
    timeline: &'a [TimelineSample],
}

#[derive(Serialize)]
struct PhaseResult {
    name: &'static str,
    wall_time_s: f64,
    sim_time_s: f64,
    timed_out: bool,
    frames: FrameResult,
    throughput: ThroughputResult,
    queues: QueueResult,
    latency_ms: LatencyResult,
    not_ready: NotReadyResult,
    /// State at the end of the phase.
    end: EndResult,
}

#[derive(Serialize)]
struct FrameResult {
    count: usize,
    /// Time between frames, including waits for presentation.
    frame_time_ms: Percentiles,
    /// Frame time minus surface wait. Unaffected by presentation throttling.
    cpu_time_ms: Percentiles,
    /// Time spent acquiring and presenting the surface texture.
    surface_wait_ms: Percentiles,
    sync_with_world_ms: Percentiles,
}

#[derive(Serialize)]
struct ThroughputResult {
    chunks_generated: u64,
    chunks_meshed: u64,
    chunks_meshed_empty: u64,
    generated_per_s: f64,
    meshed_per_s: f64,
    /// Average worker time per generation job.
    avg_generation_us: f64,
    /// Average worker time per meshing job, including empty chunks and uploads.
    avg_meshing_us: f64,
}

impl ThroughputResult {
    fn new(counters: &PipelineCountersSnapshot, wall_time_s: f64) -> Self {
        let meshed_total = counters.chunks_meshed + counters.chunks_meshed_empty;
        ThroughputResult {
            chunks_generated: counters.chunks_generated,
            chunks_meshed: counters.chunks_meshed,
            chunks_meshed_empty: counters.chunks_meshed_empty,
            generated_per_s: counters.chunks_generated as f64 / wall_time_s,
            meshed_per_s: meshed_total as f64 / wall_time_s,
            avg_generation_us: average_us(counters.generation_ns, counters.chunks_generated),
            avg_meshing_us: average_us(counters.meshing_ns, meshed_total),
        }
    }
}

#[derive(Serialize)]
struct QueueResult {
    peak_in_flight: u32,
    peak_generation_queued: u32,
    peak_meshing_queued: u32,
}

#[derive(Serialize)]
struct LatencyResult {
    /// From pushing a generation job to a worker starting it.
    generation_queue_wait: LatencyPercentiles,
    /// From pushing a meshing job to a worker starting it.
    meshing_queue_wait: LatencyPercentiles,
    /// From creating a chunk to it being ready to render.
    chunk_ready: LatencyPercentiles,
}

#[derive(Serialize)]
struct NotReadyResult {
    /// Chunks within the view distance and frustum, sampled every 100 ms.
    visible: NotReadyStats,
    /// Same as `visible`, but only within 8 chunks of the camera.
    visible_near: NotReadyStats,
    /// Most chunks within 3 of the camera, in any direction, that were not ready in a single frame.
    surrounding_max: u32,
    /// Frames in which any chunk within 3 of the camera was not ready.
    surrounding_frames: u32,
}

#[derive(Serialize)]
struct NotReadyStats {
    max: u32,
    mean: f64,
    /// Not-ready chunks integrated over time. Lower is better.
    chunk_s: f64,
}

#[derive(Serialize)]
struct EndResult {
    total_chunks: usize,
    gpu_chunk_slots_used: u64,
    face_bytes_used: u64,
}

#[derive(Serialize)]
struct TimelineSample {
    t_s: f64,
    phase: &'static str,
    in_flight: u32,
    generation_queued: u32,
    meshing_queued: u32,
    visible_not_ready: u32,
    total_chunks: usize,
    surrounding_not_ready: u32,
    frame_time_ms: f32,
    cpu_time_ms: f32,
    face_bytes_used: u64,
}

#[derive(Serialize, Default)]
struct Percentiles {
    p50: f32,
    p95: f32,
    p99: f32,
    max: f32,
}

impl Percentiles {
    fn from_samples(samples: &[f32]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f32::total_cmp);
        let at = |p: f32| sorted[((sorted.len() - 1) as f32 * p).round() as usize];
        Percentiles {
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
            max: sorted[sorted.len() - 1],
        }
    }
}

struct LatencySnapshots {
    generation_queue_wait: HistogramSnapshot,
    meshing_queue_wait: HistogramSnapshot,
    chunk_ready: HistogramSnapshot,
}

impl LatencySnapshots {
    fn take() -> Self {
        LatencySnapshots {
            generation_queue_wait: PIPELINE_LATENCIES.generation_queue_wait.snapshot(),
            meshing_queue_wait: PIPELINE_LATENCIES.meshing_queue_wait.snapshot(),
            chunk_ready: PIPELINE_LATENCIES.chunk_ready.snapshot(),
        }
    }

    fn since(self, earlier: &Self) -> Self {
        LatencySnapshots {
            generation_queue_wait: self.generation_queue_wait - earlier.generation_queue_wait,
            meshing_queue_wait: self.meshing_queue_wait - earlier.meshing_queue_wait,
            chunk_ready: self.chunk_ready - earlier.chunk_ready,
        }
    }
}

/// Percentiles from a histogram. Values are bucket midpoints, so they are within about 12.5% of the true value.
#[derive(Serialize, Default)]
struct LatencyPercentiles {
    count: u64,
    p50: f64,
    p95: f64,
    p99: f64,
}

impl LatencyPercentiles {
    fn from_snapshot(snapshot: &HistogramSnapshot) -> Self {
        let ms = |p: f64| {
            snapshot
                .percentile(p)
                .map_or(0.0, |duration| duration.as_secs_f64() * 1000.0)
        };
        LatencyPercentiles {
            count: snapshot.count(),
            p50: ms(0.50),
            p95: ms(0.95),
            p99: ms(0.99),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct VisibilitySample {
    /// Chunks within the view distance and frustum that are missing or not ready.
    not_ready: u32,
    /// Same, but within `VISIBLE_NEAR_RADIUS` chunks of the camera.
    near_not_ready: u32,
}

#[derive(Default)]
struct VisibilityStats {
    visible: NotReadyAccumulator,
    visible_near: NotReadyAccumulator,
}

impl VisibilityStats {
    fn add(&mut self, sample: &VisibilitySample) {
        self.visible.add(sample.not_ready);
        self.visible_near.add(sample.near_not_ready);
    }
}

#[derive(Default)]
struct NotReadyAccumulator {
    samples: u32,
    sum: u64,
    max: u32,
}

impl NotReadyAccumulator {
    fn add(&mut self, not_ready: u32) {
        self.samples += 1;
        self.sum += not_ready as u64;
        self.max = self.max.max(not_ready);
    }

    fn result(&self) -> NotReadyStats {
        NotReadyStats {
            max: self.max,
            mean: if self.samples == 0 {
                0.0
            } else {
                self.sum as f64 / self.samples as f64
            },
            chunk_s: self.sum as f64 * VISIBILITY_SAMPLE_INTERVAL.as_secs_f64(),
        }
    }
}

/// Counts visible chunks that are not ready on a background thread, since a full scan takes several milliseconds.
struct VisibilitySampler {
    receiver: Receiver<VisibilitySample>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl VisibilitySampler {
    fn start(chunks: Arc<WorldChunks>, camera: Arc<RwLock<Camera>>) -> Self {
        let (sender, receiver) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("Benchmark visibility sampler".to_string())
            .spawn(move || Self::run(&chunks, &camera, &sender, &thread_stop))
            .expect("Failed to start the visibility sampler thread");

        VisibilitySampler {
            receiver,
            stop,
            thread: Some(thread),
        }
    }

    fn run(
        chunks: &WorldChunks,
        camera: &RwLock<Camera>,
        sender: &Sender<VisibilitySample>,
        stop: &AtomicBool,
    ) {
        while !stop.load(Ordering::Relaxed) {
            let started = Instant::now();
            let camera = camera.read().unwrap().clone();
            let sample = Self::sample(chunks, &camera);
            if sender.send(sample).is_err() {
                return;
            }
            std::thread::sleep(VISIBILITY_SAMPLE_INTERVAL.saturating_sub(started.elapsed()));
        }
    }

    fn sample(chunks: &WorldChunks, camera: &Camera) -> VisibilitySample {
        profiling::scope!("VisibilitySampler::sample");
        let center = camera.get_current_chunk();
        let chunk_extent = Vec3::splat(CHUNK_SIZE as f32);
        let mut sample = VisibilitySample::default();

        for x in -VIEW_DISTANCE..=VIEW_DISTANCE {
            for y in -VERTICAL_VIEW_DISTANCE..=VERTICAL_VIEW_DISTANCE {
                for z in -VIEW_DISTANCE..=VIEW_DISTANCE {
                    let offset = IVec3::new(x, y, z);
                    let pos = ChunkPos(center.0 + offset);
                    let min = pos.origin().0.as_vec3();
                    if !camera
                        .frustum
                        .intersects_aabb(&AABB::new(min, min + chunk_extent))
                    {
                        continue;
                    }

                    // Missing chunks are outside the terrain's rows, and the rows bordering them are never meshed
                    let will_be_meshed = chunks.get(&ChunkKey::level0(pos)).is_some_and(|chunk| {
                        match chunk.state.load() {
                            ChunkState::Ready | ChunkState::ReadyEmpty => false,
                            ChunkState::Loaded => chunk.neighbor_state.is_ready_for_meshing(),
                            _ => true,
                        }
                    });
                    if will_be_meshed {
                        sample.not_ready += 1;
                        if offset.abs().max_element() <= VISIBLE_NEAR_RADIUS {
                            sample.near_not_ready += 1;
                        }
                    }
                }
            }
        }

        sample
    }
}

impl Drop for VisibilitySampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
