use std::{
    collections::HashMap,
    ops::RangeInclusive,
    sync::{Arc, RwLock},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crossbeam::atomic::AtomicCell;
use crossbeam_channel::{Receiver, Sender, select};
use rayon::prelude::*;

use crate::{
    assets::blocks::BlockDatabaseSlim,
    camera::Camera,
    limits::{LOAD_DISTANCE, UNLOAD_DISTANCE, VERTICAL_LOAD_DISTANCE, VERTICAL_UNLOAD_DISTANCE},
    loader_job_queue::{JobPriority, JobType, LoaderJobQueue, QueuedJob, Viewpoint},
    mesh_generation::{
        chunk_mesh_generator_input::{
            ChunkMeshGeneratorInput, MeshGeneratorInputError, MeshGeneratorWarning,
        },
        greedy_mesher::GreedyMesher,
    },
    voxels::{
        chunk::{
            Chunk, ChunkData, ChunkHandle, ChunkState, IChunkRenderContext, IChunkRenderState,
        },
        coord::{ChunkPos, ColumnPos},
        face::Face,
    },
    world::WorldChunks,
    world_stats::{PIPELINE_COUNTERS, PIPELINE_LATENCIES},
    worldgen::WorldGenerator,
};

/// Events sent from the chunk loader to the main thread.
///
/// Loader threads must not drop render states, so they send them to the main thread in these events (see `IChunkRenderState`).
/// Before dropping a render state, the receiver must submit the event's flush result.
#[derive(Debug)]
pub enum ChunkLoaderEvent<T: IChunkRenderState> {
    ChunkMeshesReady(
        Vec<ChunkMeshUpdate<T>>,
        Option<<T::Context as IChunkRenderContext>::FlushResult>,
    ),
    ChunksUnloaded(Vec<ChunkPos>),
    /// Fast-path for large teleports: the world was cleared and should be treated as rebuilt.
    WorldReset,
}

// Used by the main thread to communicate with the chunk loader thread
pub enum ChunkLoaderCommand {
    Shutdown,
}

/// The camera's viewpoint, published by the camera thread so workers can prioritize jobs.
type SharedViewpoint = AtomicCell<Viewpoint>;

pub trait WorldAccess: Send + Sync {
    fn exists(&self, pos: ChunkPos) -> bool;
    fn insert_initial_chunk(&self, pos: ChunkPos) -> ChunkHandle;
    /// Computes the neighbor-ready bitmask for `pos` by checking the current world map.
    /// A bit is set if the neighbor exists and is suitable for meshing.
    fn compute_neighbor_mask(&self, pos: ChunkPos) -> u8;
    fn create_mesh_input(
        &self,
        pos: ChunkPos,
        block_database: &BlockDatabaseSlim,
    ) -> Result<Option<ChunkMeshGeneratorInput>, MeshGeneratorInputError>;
    /// Inserts voxel data to the chunk and updates its state and neighbor mask.
    /// Also propagates neighbor-ready bits to neighboring chunks.
    /// Pushes the chunks that became ready for meshing (this one or its neighbors) to `ready_for_meshing`.
    /// Return true if the chunk the data was inserted successfully, false if the chunk was not found (likely unloaded).
    fn insert_chunk_data_and_update_neighbor_masks(
        &self,
        chunk: &ChunkHandle,
        data: ChunkData,
        ready_for_meshing: &mut Vec<ChunkHandle>,
    ) -> bool;
    /// Unloads and removes the given chunk positions from the world map.
    /// Returns the positions of the chunks that were actually removed.
    fn unload_chunks(&self, positions: &[ChunkPos]) -> Vec<ChunkPos>;
    /// Unloads all chunks and clears the world map. Intended for large teleports.
    fn clear_all_chunks(&self);
}

impl WorldAccess for WorldChunks {
    fn exists(&self, pos: ChunkPos) -> bool {
        self.contains_key(&pos)
    }

    fn insert_initial_chunk(&self, pos: ChunkPos) -> ChunkHandle {
        let chunk = Chunk::new(pos);
        let handle = chunk.handle();
        self.insert(pos, chunk);
        handle
    }

    fn compute_neighbor_mask(&self, pos: ChunkPos) -> u8 {
        let mut neighbor_mask = 0u8;

        for face in Face::all().iter().copied() {
            let neighbor_pos = pos.get_neighbor(face);
            let neighbor_is_loaded = self
                .get(&neighbor_pos)
                .map(|c| c.is_suitable_neighbor_for_meshing())
                .unwrap_or(false);

            if neighbor_is_loaded {
                neighbor_mask |= 1 << (face as u8);
            }
        }

        neighbor_mask
    }

    #[profiling::function]
    fn create_mesh_input(
        &self,
        pos: ChunkPos,
        block_database: &BlockDatabaseSlim,
    ) -> Result<Option<ChunkMeshGeneratorInput>, MeshGeneratorInputError> {
        ChunkMeshGeneratorInput::try_from_map(self, pos, block_database)
    }

    #[profiling::function]
    fn insert_chunk_data_and_update_neighbor_masks(
        &self,
        chunk: &ChunkHandle,
        data: ChunkData,
        ready_for_meshing: &mut Vec<ChunkHandle>,
    ) -> bool {
        if let Some(mut existing) = self.get_mut(&chunk.pos) {
            existing.data = Some(data);
        } else {
            // Chunk was unloaded before data could be inserted, ignore
            return false;
        }

        // Mark this chunk as generated for every neighboring chunk
        let mut neighbor_bits = 0u8;
        for direction in Face::all().iter().copied() {
            let neighbor_pos = chunk.pos.get_neighbor(direction);

            let Some(neighbor_chunk) = self.get(&neighbor_pos) else {
                continue;
            };

            // For each not-unloaded neighbor, mark that neighbor as having this chunk present
            let neighbor_handle = neighbor_chunk.handle();
            if neighbor_handle.state() != ChunkState::Unloaded {
                let neighbor_ready_for_meshing = neighbor_handle
                    .neighbor_state
                    .set_neighbor_ready(direction.opposite());

                // Enqueue the neighbor for meshing if it's now ready
                if neighbor_ready_for_meshing && neighbor_handle.state() == ChunkState::Loaded {
                    ready_for_meshing.push(neighbor_handle);
                }

                // Track which neighbors are already suitable so we can set our own neighbor mask.
                if neighbor_chunk.is_suitable_neighbor_for_meshing() {
                    neighbor_bits |= 1 << (direction as u8);
                }
            }
        }

        if chunk.try_transition(ChunkState::Generating, ChunkState::Loaded) {
            let ready = chunk.neighbor_state.set_neighbor_bits(neighbor_bits);
            if ready {
                ready_for_meshing.push(chunk.clone());
            }
        }

        true
    }

    #[profiling::function]
    fn unload_chunks(&self, positions: &[ChunkPos]) -> Vec<ChunkPos> {
        let mut removed = Vec::new();

        for pos in positions {
            if let Some((pos, chunk)) = self.remove(pos) {
                chunk.unload();
                removed.push(pos);
            }
        }

        if removed.is_empty() {
            return Vec::new();
        }

        // Update neighbor states of remaining chunks
        for removed_pos in &removed {
            for face in Face::all().iter().copied() {
                let neighbor_pos = removed_pos.get_neighbor(face);
                if let Some(neighbor) = self.get(&neighbor_pos) {
                    neighbor
                        .neighbor_state
                        .clear_neighbor_ready(face.opposite());
                }
            }
        }

        removed
    }

    #[profiling::function]
    fn clear_all_chunks(&self) {
        // Mark all chunks as unloaded first so any outstanding handles quickly stop doing work.
        for entry in self.iter() {
            entry.value().unload();
        }

        // Then drop everything from the map. No neighbor updates needed.
        self.clear();
    }
}

pub struct ChunkLoaderHandle<T: IChunkRenderState> {
    pub command_sender: Sender<ChunkLoaderCommand>,
    pub event_receiver: Receiver<ChunkLoaderEvent<T>>,
    pub camera_moved_sender: Sender<()>,
    pub _thread_handle: JoinHandle<()>,
    pub camera: Arc<RwLock<Camera>>,
}

impl<T: IChunkRenderState> ChunkLoaderHandle<T> {
    pub fn notify_camera_moved(&self) {
        let _ = self.camera_moved_sender.try_send(());
    }
}

/// Starts the chunk loader: a camera thread that loads and unloads chunks around the camera, and a pool of
/// workers that generate and mesh them. Workers queue meshing jobs themselves when a chunk's neighbors are ready.
pub struct ChunkLoader;

/// Leaves threads free for the main and camera threads and the rest of the system, so workers don't starve rendering.
fn worker_count() -> usize {
    const RESERVED_THREADS: usize = 4;
    std::thread::available_parallelism()
        .map_or(4, |n| n.get().saturating_sub(RESERVED_THREADS))
        .max(1)
}

impl ChunkLoader {
    pub fn start<T: IChunkRenderState>(
        world_generator: Box<dyn WorldGenerator>,
        block_database: Arc<BlockDatabaseSlim>,
        world_access: Arc<dyn WorldAccess>,
        render_context: T::Context,
    ) -> ChunkLoaderHandle<T> {
        let job_queue = Arc::new(LoaderJobQueue::new());
        let (command_sender, command_receiver) = crossbeam_channel::unbounded();
        let (camera_moved_sender, camera_moved_receiver) = crossbeam_channel::bounded(1);
        let (event_sender, event_receiver) = crossbeam_channel::unbounded();

        let camera = Arc::new(RwLock::new(Camera::default()));
        let viewpoint = Arc::new(SharedViewpoint::default());
        let world_generator: Arc<dyn WorldGenerator> = Arc::from(world_generator);

        // Worker threads run until the process exits.
        ChunkLoaderWorkerPool::spawn(
            worker_count(),
            event_sender.clone(),
            job_queue.clone(),
            viewpoint.clone(),
            world_generator.clone(),
            block_database,
            world_access.clone(),
            render_context,
        );

        let camera_thread = {
            let camera = camera.clone();
            std::thread::Builder::new()
                .name("Chunk loader camera".to_string())
                .spawn(move || {
                    let mut camera_worker = ChunkLoaderCameraWorker {
                        event_sender,
                        world_access,
                        world_generator,
                        camera_moved_receiver,
                        job_queue,
                        camera,
                        viewpoint,

                        previous_chunk_pos: None,
                        column_chunk_ranges: HashMap::default(),
                        unload_batch: Vec::new(),
                        generation_job_batch: Vec::new(),
                    };

                    // Do an initial pass so we enqueue around spawn without requiring a move.
                    camera_worker.on_camera_moved();
                    camera_worker.run(command_receiver);
                })
                .unwrap()
        };

        ChunkLoaderHandle {
            command_sender,
            event_receiver,
            camera_moved_sender,
            _thread_handle: camera_thread,
            camera,
        }
    }
}

struct ChunkLoaderCameraWorker<T: IChunkRenderState> {
    event_sender: Sender<ChunkLoaderEvent<T>>,
    world_access: Arc<dyn WorldAccess>,
    world_generator: Arc<dyn WorldGenerator>,
    camera_moved_receiver: Receiver<()>,
    job_queue: Arc<LoaderJobQueue>,
    camera: Arc<RwLock<Camera>>,
    viewpoint: Arc<SharedViewpoint>,

    previous_chunk_pos: Option<ChunkPos>,
    /// The generator's chunk row range for each column within the unload distance that has been in the load distance.
    column_chunk_ranges: HashMap<ColumnPos, Option<RangeInclusive<i32>>, ahash::RandomState>,
    unload_batch: Vec<ChunkPos>,
    generation_job_batch: Vec<(ChunkLoaderJob, JobPriority)>,
}

impl<T: IChunkRenderState> ChunkLoaderCameraWorker<T> {
    const MAX_GENERATION_JOB_BATCH: usize = 16 * 1024;
    /// New columns are processed nearest first in batches, so generating near chunks doesn't wait for every column's range.
    const NEW_COLUMN_BATCH: usize = 1024;

    fn flush_generation_jobs(&mut self, total_enqueued: &mut usize, batches: &mut usize) {
        if self.generation_job_batch.is_empty() {
            return;
        }

        let count = self.generation_job_batch.len();
        *total_enqueued += count;
        *batches += 1;

        self.job_queue
            .push_batch(self.generation_job_batch.drain(..));
    }

    fn run(&mut self, command_receiver: Receiver<ChunkLoaderCommand>) {
        loop {
            select! {
                recv(command_receiver) -> command => {
                    match command {
                        Err(_) | Ok(ChunkLoaderCommand::Shutdown) => break,
                    }
                }
                recv(self.camera_moved_receiver) -> msg => {
                    if msg.is_err() {
                        break;
                    }
                    self.on_camera_moved();
                }
            }
        }
    }

    fn enqueue_generation(
        &mut self,
        chunk_pos: ChunkPos,
        viewpoint: &Viewpoint,
        total_enqueued: &mut usize,
        batches: &mut usize,
    ) {
        if self.world_access.exists(chunk_pos) {
            return;
        }

        let chunk = self.world_access.insert_initial_chunk(chunk_pos);
        chunk.set_state(ChunkState::InGenerationQueue);
        let priority = viewpoint.priority(chunk_pos, JobType::Generation);
        self.generation_job_batch
            .push((ChunkLoaderJob::GenerateChunk(chunk), priority));

        if self.generation_job_batch.len() >= Self::MAX_GENERATION_JOB_BATCH {
            self.flush_generation_jobs(total_enqueued, batches);
        }
    }

    /// Chunk rows of `column` to keep loaded: the generator's range plus a row above and below as meshing
    /// neighbors, or `camera_radius` rows around `camera_y` if the generator gives none.
    /// `None` if the column's range isn't known yet.
    fn column_rows(
        &self,
        column: ColumnPos,
        camera_y: i32,
        camera_radius: i32,
    ) -> Option<RangeInclusive<i32>> {
        let range = self.column_chunk_ranges.get(&column)?;
        Some(match range {
            Some(range) => range.start() - 1..=range.end() + 1,
            None => camera_y - camera_radius..=camera_y + camera_radius,
        })
    }

    fn load_rows(&self, column: ColumnPos, camera_y: i32) -> Option<RangeInclusive<i32>> {
        self.column_rows(column, camera_y, VERTICAL_LOAD_DISTANCE)
    }

    fn unload_rows(&self, column: ColumnPos, camera_y: i32) -> Option<RangeInclusive<i32>> {
        self.column_rows(column, camera_y, VERTICAL_UNLOAD_DISTANCE)
    }

    /// Loads the chunks that entered the load distance and unloads those that left the unload distance.
    /// The unload distance is larger, so a camera moving back and forth across a chunk boundary doesn't thrash.
    #[profiling::function]
    fn on_camera_moved(&mut self) {
        let (viewpoint, current_chunk_pos) = {
            let camera = self.camera.read().unwrap();
            (Viewpoint::from_camera(&camera), camera.get_current_chunk())
        };
        self.viewpoint.store(viewpoint);

        if self.previous_chunk_pos == Some(current_chunk_pos) {
            return;
        }
        let previous_chunk_pos = self.previous_chunk_pos.replace(current_chunk_pos);
        let current_column = current_chunk_pos.column();

        let previous_chunk_pos = match previous_chunk_pos {
            Some(previous)
                if column_distance(previous.column(), current_column)
                    <= 2 * UNLOAD_DISTANCE as u32 =>
            {
                self.unload_rows_outside(previous, current_chunk_pos);
                Some(previous)
            }
            Some(previous) => {
                let removed_jobs = self.job_queue.clear();
                self.world_access.clear_all_chunks();
                log::info!(
                    "Large teleport detected ({} chunks): cleared world and {} queued jobs",
                    (current_chunk_pos.0 - previous.0).abs().max_element(),
                    removed_jobs
                );
                self.event_sender
                    .send(ChunkLoaderEvent::WorldReset)
                    .unwrap();
                None
            }
            None => None,
        };

        self.column_chunk_ranges
            .retain(|column, _| column_distance(*column, current_column) <= UNLOAD_DISTANCE as u32);
        self.world_generator
            .retain_near(0, current_column, UNLOAD_DISTANCE as u32);

        self.generation_job_batch.clear();
        let mut total_enqueued = 0usize;
        let mut batches = 0usize;

        let mut new_columns = Vec::new();
        for_each_column_around(current_column, LOAD_DISTANCE, |column| {
            let Some(rows) = self.load_rows(column, current_chunk_pos.y()) else {
                new_columns.push(column);
                return;
            };
            let previous_rows = previous_chunk_pos
                .filter(|previous| {
                    column_distance(column, previous.column()) <= LOAD_DISTANCE as u32
                })
                .and_then(|previous| self.load_rows(column, previous.y()));
            for y in rows {
                if !previous_rows
                    .as_ref()
                    .is_some_and(|previous| previous.contains(&y))
                {
                    self.enqueue_generation(
                        ChunkPos::new(column.x(), y, column.z()),
                        &viewpoint,
                        &mut total_enqueued,
                        &mut batches,
                    );
                }
            }
        });

        new_columns.sort_unstable_by_key(|column| column_distance(*column, current_column));
        for batch in new_columns.chunks(Self::NEW_COLUMN_BATCH) {
            let ranges: Vec<_> = batch
                .par_iter()
                .map(|&column| (column, self.world_generator.column_chunk_range(column, 0)))
                .collect();
            for (column, range) in ranges {
                self.column_chunk_ranges.insert(column, range);
                for y in self.load_rows(column, current_chunk_pos.y()).unwrap() {
                    self.enqueue_generation(
                        ChunkPos::new(column.x(), y, column.z()),
                        &viewpoint,
                        &mut total_enqueued,
                        &mut batches,
                    );
                }
            }
            self.flush_generation_jobs(&mut total_enqueued, &mut batches);
        }
        self.flush_generation_jobs(&mut total_enqueued, &mut batches);

        if total_enqueued > 0 {
            log::debug!(
                "Enqueued {} chunk generation jobs in {} batches",
                total_enqueued,
                batches
            );
        }
    }

    fn unload_rows_outside(&mut self, previous: ChunkPos, current: ChunkPos) {
        self.unload_batch.clear();
        let mut unload_batch = std::mem::take(&mut self.unload_batch);
        for_each_column_around(previous.column(), UNLOAD_DISTANCE, |column| {
            let Some(rows) = self.unload_rows(column, previous.y()) else {
                return;
            };
            let kept_rows = (column_distance(column, current.column()) <= UNLOAD_DISTANCE as u32)
                .then(|| self.unload_rows(column, current.y()))
                .flatten();
            for y in rows {
                if !kept_rows.as_ref().is_some_and(|kept| kept.contains(&y)) {
                    unload_batch.push(ChunkPos::new(column.x(), y, column.z()));
                }
            }
        });

        let unloaded = self.world_access.unload_chunks(&unload_batch);
        self.unload_batch = unload_batch;
        self.event_sender
            .send(ChunkLoaderEvent::ChunksUnloaded(unloaded))
            .unwrap();
    }
}

fn column_distance(a: ColumnPos, b: ColumnPos) -> u32 {
    a.0.chebyshev_distance(b.0)
}

fn for_each_column_around(center: ColumnPos, radius: i32, mut f: impl FnMut(ColumnPos)) {
    for x in center.x() - radius..=center.x() + radius {
        for z in center.z() - radius..=center.z() + radius {
            f(ColumnPos::new(x, z));
        }
    }
}

struct ChunkLoaderWorkerPool;

impl ChunkLoaderWorkerPool {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn<T: IChunkRenderState>(
        num_workers: usize,
        loader_event_sender: Sender<ChunkLoaderEvent<T>>,
        job_queue: Arc<LoaderJobQueue>,
        viewpoint: Arc<SharedViewpoint>,
        world_generator: Arc<dyn WorldGenerator>,
        block_database: Arc<BlockDatabaseSlim>,
        chunk_access: Arc<dyn WorldAccess>,
        render_context: T::Context,
    ) {
        for _ in 0..num_workers {
            let world_generator = world_generator.clone();
            let block_database = block_database.clone();
            let chunk_access = chunk_access.clone();
            let render_context = render_context.clone();
            let loader_event_sender = loader_event_sender.clone();
            let job_queue = job_queue.clone();
            let viewpoint = viewpoint.clone();

            std::thread::Builder::new()
                .name("Chunk loader worker".to_string())
                .spawn(move || {
                    let mut worker = ChunkLoaderWorker::new(
                        world_generator,
                        block_database,
                        chunk_access,
                        render_context,
                        job_queue,
                        viewpoint,
                        loader_event_sender,
                    );

                    worker.process_jobs();
                })
                .unwrap();
        }
    }
}

#[derive(Clone)]
pub enum ChunkLoaderJob {
    GenerateChunk(ChunkHandle),
    GenerateMesh(ChunkHandle),
}

impl ChunkLoaderJob {
    pub fn pos(&self) -> ChunkPos {
        match self {
            ChunkLoaderJob::GenerateChunk(chunk) | ChunkLoaderJob::GenerateMesh(chunk) => chunk.pos,
        }
    }
}

#[derive(Debug)]
pub struct ChunkMeshUpdate<T> {
    pub handle: ChunkHandle,
    /// `None` if the chunk needs no mesh.
    pub render_state: Option<T>,
}

struct ChunkLoaderWorker<T: IChunkRenderState> {
    world_generator: Arc<dyn WorldGenerator>,
    mesh_generator: Arc<GreedyMesher>,
    chunk_access: Arc<dyn WorldAccess>,
    render_context: T::Context,
    job_queue: Arc<LoaderJobQueue>,
    job_notifications: Receiver<()>,
    viewpoint: Arc<SharedViewpoint>,
    loader_event_sender: Sender<ChunkLoaderEvent<T>>,
    pending_chunks: Vec<ChunkMeshUpdate<T>>,
    ready_for_meshing: Vec<ChunkHandle>,
    last_flush: Instant,
}

impl<T: IChunkRenderState> ChunkLoaderWorker<T> {
    pub fn new(
        world_generator: Arc<dyn WorldGenerator>,
        block_database: Arc<BlockDatabaseSlim>,
        chunk_access: Arc<dyn WorldAccess>,
        render_context: T::Context,
        job_queue: Arc<LoaderJobQueue>,
        viewpoint: Arc<SharedViewpoint>,
        loader_event_sender: Sender<ChunkLoaderEvent<T>>,
    ) -> Self {
        let mesh_generator = Arc::new(GreedyMesher::new(block_database));
        let job_notifications = job_queue.subscribe();

        ChunkLoaderWorker {
            world_generator,
            mesh_generator,
            chunk_access,
            render_context,
            job_queue,
            job_notifications,
            viewpoint,
            loader_event_sender,
            pending_chunks: Vec::new(),
            ready_for_meshing: Vec::new(),
            last_flush: Instant::now(),
        }
    }

    #[profiling::function]
    fn generate_chunk(&mut self, chunk: ChunkHandle, queued_at: Instant) {
        if !chunk.try_transition(ChunkState::InGenerationQueue, ChunkState::Generating) {
            // Chunk has likely been unloaded while in the generation queue, ignore
            return;
        }
        PIPELINE_LATENCIES
            .generation_queue_wait
            .record(queued_at.elapsed());

        let start = Instant::now();
        let data = self.world_generator.generate_chunk(chunk.pos);
        PIPELINE_COUNTERS.record_generation(start.elapsed());

        let mut ready_for_meshing = std::mem::take(&mut self.ready_for_meshing);
        let _ = self
            .chunk_access
            .insert_chunk_data_and_update_neighbor_masks(&chunk, data, &mut ready_for_meshing);
        for chunk in ready_for_meshing.drain(..) {
            self.enqueue_meshing(chunk);
        }
        self.ready_for_meshing = ready_for_meshing;
    }

    /// Queues a meshing job, unless another thread already queued one for this chunk.
    fn enqueue_meshing(&self, chunk: ChunkHandle) {
        if chunk.try_transition(ChunkState::Loaded, ChunkState::InMeshingQueue) {
            let priority = self.viewpoint.load().priority(chunk.pos, JobType::Meshing);
            self.job_queue
                .push(ChunkLoaderJob::GenerateMesh(chunk), priority);
        }
    }

    #[profiling::function]
    fn generate_mesh(&mut self, chunk: ChunkHandle, queued_at: Instant) {
        if !chunk.try_transition(ChunkState::InMeshingQueue, ChunkState::Meshing) {
            // Chunk has likely been unloaded while in the meshing queue, ignore
            return;
        }
        PIPELINE_LATENCIES
            .meshing_queue_wait
            .record(queued_at.elapsed());

        let start = Instant::now();
        let input = match self
            .chunk_access
            .create_mesh_input(chunk.pos, self.mesh_generator.block_database())
        {
            Ok(input) => input,
            Err(err) => {
                // We failed to create mesh input, handle the error
                match err {
                    MeshGeneratorInputError::Warning(warning) => {
                        match warning {
                            MeshGeneratorWarning::ChunkMissing { .. } => {
                                // The chunk was likely unloaded while waiting for meshing
                                // Nothing to do here
                            }
                            MeshGeneratorWarning::NeighborMissing { .. }
                            | MeshGeneratorWarning::NeighborInInvalidState { .. } => {
                                // Since we tried to mesh but a neighbor is missing or invalid, the most likely explanation is that
                                // the neighbor was unloaded while waiting for meshing.
                                // Roll back the chunk to Loaded and queue it again if its neighbors are all present.
                                // Otherwise, the missing neighbor queues it once it has been generated again.
                                if chunk.try_transition(ChunkState::Meshing, ChunkState::Loaded)
                                    && chunk.neighbor_state.is_ready_for_meshing()
                                {
                                    self.enqueue_meshing(chunk);
                                }
                            }
                        }
                    }
                    MeshGeneratorInputError::Fatal(err) => {
                        log::error!(
                            "Failed to create mesh input for chunk {:?}: {:?}",
                            chunk.pos,
                            err
                        );
                    }
                }

                return;
            }
        };

        let Some(input) = input else {
            // The chunk doesn't need a mesh, since it's either empty or fully occluded.
            PIPELINE_COUNTERS.record_meshing(start.elapsed(), true);
            if chunk.try_transition(ChunkState::Meshing, ChunkState::WaitingForRendererFlush) {
                self.pending_chunks.push(ChunkMeshUpdate {
                    handle: chunk,
                    render_state: None,
                });
            }
            return;
        };

        let mesh_data = self.mesh_generator.generate_mesh(&input);
        let render_state = {
            profiling::scope!("create_and_upload_mesh");
            T::create_and_upload_mesh(&mut self.render_context, mesh_data)
        };
        PIPELINE_COUNTERS.record_meshing(start.elapsed(), false);

        // We can set the state unconditionally, because either the chunk is still in `Meshing` or it has been unloaded.
        // If it was unloaded, `set_state` will ignore it, which is fine.
        // We still send the render state to the main thread for proper cleanup.
        chunk.set_state(ChunkState::WaitingForRendererFlush);
        self.pending_chunks.push(ChunkMeshUpdate {
            handle: chunk,
            render_state: Some(render_state),
        });
    }

    #[profiling::function]
    fn flush_pending(&mut self) {
        log::debug!(
            "Flushing {} pending chunk meshes",
            self.pending_chunks.len()
        );

        let pending_meshes = std::mem::take(&mut self.pending_chunks);
        let has_uploads = pending_meshes.iter().any(|m| m.render_state.is_some());
        let results = has_uploads.then(|| self.render_context.flush());
        self.loader_event_sender
            .send(ChunkLoaderEvent::ChunkMeshesReady(pending_meshes, results))
            .unwrap();

        self.last_flush = Instant::now();
    }

    pub fn process_jobs(&mut self) {
        loop {
            if let Some(QueuedJob { job, queued_at }) = self.job_queue.pop(&self.viewpoint.load()) {
                match job {
                    ChunkLoaderJob::GenerateChunk(chunk) => {
                        self.generate_chunk(chunk, queued_at);
                    }
                    ChunkLoaderJob::GenerateMesh(chunk) => {
                        self.generate_mesh(chunk, queued_at);
                    }
                }

                let should_flush_time = self.last_flush.elapsed() >= Duration::from_millis(30);
                let should_flush_count = self.pending_chunks.len() >= 512;

                if !self.pending_chunks.is_empty() && (should_flush_time || should_flush_count) {
                    self.flush_pending();
                }
            } else {
                if !self.pending_chunks.is_empty() {
                    // We have time, so flush any pending meshes
                    self.flush_pending();
                }

                // Block until notified of new jobs
                let _ = self
                    .job_notifications
                    .recv_timeout(Duration::from_millis(5));
            }
        }
    }
}
