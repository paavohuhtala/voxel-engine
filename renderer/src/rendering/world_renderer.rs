use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
    sync::{Arc, OnceLock},
    thread::ThreadId,
};

use anyhow::Context;
use bytemuck::{Pod, Zeroable};
use glam::IVec3;
use offset_allocator::StorageReport;

use engine::{
    assets::blocks::BlockDatabase,
    camera::Camera,
    chunk_loader::ChunkLoaderEvent,
    game_loop::GameLoopTime,
    math::{
        aabb::{AABB8, PackedAABB},
        frustum::Frustum,
    },
    mesh_generation::chunk_mesh::{ChunkMeshData, PackedVoxelFace},
    voxels::{
        chunk::{ChunkState, IChunkRenderContext, IChunkRenderState},
        coord::{ChunkKey, ChunkPos},
    },
    world_stats::PIPELINE_LATENCIES,
};
use wgpu::{CommandEncoder, wgt::CommandEncoderDescriptor};

use crate::{
    renderer::EnabledFeatures,
    renderer_types::RenderWorld,
    rendering::{
        buffer_update_batcher::BufferUpdateBatcher,
        chunk_mesh::{ChunkMesh, GpuChunk},
        limits::{FACE_BUFFER_SIZE_BYTES, MAX_GPU_CHUNKS},
        memory::{
            gpu_heap::GpuHeap,
            gpu_pool::{GpuPool, GpuPoolHandle},
            typed_buffer::GpuBuffer,
        },
        passes::{
            chunk_bounds::ChunkBoundsPass,
            sky::SkyPass,
            taa::{TaaInputs, TaaPass},
            world_geo::WorldGeometryPass,
        },
        postfx::PostFxRenderer,
        render_camera::{CameraUniform, RenderCamera},
        resolution::Resolution,
        shaders::{ShaderLibrary, ShaderSources},
        texture::{DepthTexture, MOTION_VECTOR_TEXTURE_FORMAT, SCENE_TEXTURE_FORMAT, Texture},
        texture_manager::TextureManager,
    },
};

#[derive(Copy, Clone, Eq, PartialEq)]
struct DebugChunkCandidate {
    dist: i32,
    pos: [i32; 3],
}

impl Ord for DebugChunkCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        // Max-heap by distance; break ties by position for determinism.
        self.dist
            .cmp(&other.dist)
            .then_with(|| self.pos.cmp(&other.pos))
    }
}

impl PartialOrd for DebugChunkCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The thread that calls `WorldRenderer::sync_with_world`, which is the only thread allowed to drop chunk render states.
static RENDER_THREAD: OnceLock<ThreadId> = OnceLock::new();

pub struct ChunkRenderState {
    pub mesh: ChunkMesh,
    pub gpu_chunk: GpuPoolHandle<GpuChunk>,
}

impl Drop for ChunkRenderState {
    fn drop(&mut self) {
        // Dropping frees GPU memory that pending copies may still write to (see `IChunkRenderState`).
        debug_assert_eq!(
            RENDER_THREAD.get(),
            Some(&std::thread::current().id()),
            "ChunkRenderState dropped outside the render thread"
        );
    }
}

#[derive(Clone)]
pub struct ChunkRenderContext {
    device: wgpu::Device,
    pub batcher: BufferUpdateBatcher,
    pub buffers: Arc<WorldBuffers>,
}

impl IChunkRenderContext for ChunkRenderContext {
    type FlushResult = (wgpu::CommandBuffer, Option<wgpu::Buffer>);

    fn flush(&mut self) -> Self::FlushResult {
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("ChunkRenderContext flush encoder"),
            });
        let staging_buffer = self.batcher.flush(&mut encoder);
        (encoder.finish(), staging_buffer)
    }
}

impl IChunkRenderState for ChunkRenderState {
    type Context = ChunkRenderContext;

    fn create_and_upload_mesh(context: &mut Self::Context, mesh_data: ChunkMeshData) -> Self {
        let mesh = context
            .buffers
            .initialize_chunk_mesh(&mut context.batcher, &mesh_data);
        let gpu_chunk = context
            .buffers
            .chunks
            .allocate()
            .expect("Failed to allocate chunk");
        let aabb = PackedAABB::try_from(mesh_data.aabb).expect("Failed to pack chunk AABB");

        gpu_chunk.write_data_batched(
            &mut context.batcher,
            &GpuChunk {
                position: mesh.position.0.extend(0),
                total_face_count: mesh_data.total_faces() as u32,
                face_byte_offset: mesh.faces_handle.byte_offset(),
                opaque_face_count: mesh_data.opaque_faces.len() as u32,
                aabb,
            },
        );

        ChunkRenderState { mesh, gpu_chunk }
    }

    fn chunk_gpu_id(&self) -> u64 {
        self.gpu_chunk.offset()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Zeroable, Pod)]
pub struct CullingParams {
    pub frustum: Frustum,
    pub input_chunk_count: u32,
    _padding: [u32; 3],
}

pub struct WorldBuffers {
    pub faces: Arc<GpuHeap<PackedVoxelFace>>,
    pub chunks: Arc<GpuPool<GpuChunk>>,
    pub camera: GpuBuffer<CameraUniform>,
}

impl WorldBuffers {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: GpuBuffer<CameraUniform>,
    ) -> Self {
        let faces = GpuHeap::new(
            device,
            queue,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            FACE_BUFFER_SIZE_BYTES as u32,
            (MAX_GPU_CHUNKS * 4) as u32,
            "World face buffer",
        );

        let chunk_buffer = GpuPool::new(
            device,
            queue,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            MAX_GPU_CHUNKS,
            "World chunk buffer",
        );

        Self {
            faces: Arc::new(faces),
            chunks: Arc::new(chunk_buffer),
            camera,
        }
    }

    pub fn initialize_chunk_mesh(
        &self,
        batcher: &mut BufferUpdateBatcher,
        mesh_data: &ChunkMeshData,
    ) -> ChunkMesh {
        let mut all_faces = Vec::new();
        all_faces.extend_from_slice(&mesh_data.opaque_faces);
        all_faces.extend_from_slice(&mesh_data.alpha_cutout_faces);

        let face_allocation = self
            .faces
            .clone()
            .allocate(all_faces.len() as u32)
            .with_context(|| {
                format!(
                    "Failed to allocate {} faces for chunk mesh",
                    all_faces.len()
                )
            })
            .expect("Failed to allocate face buffer for chunk mesh");

        face_allocation.write_data_batched(batcher, &all_faces);

        ChunkMesh {
            position: mesh_data.position,
            aabb: mesh_data.aabb,
            faces_handle: face_allocation,
        }
    }
}

pub struct WorldRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    buffers: Arc<WorldBuffers>,
    sky_pass: SkyPass,
    world_geo_pass: WorldGeometryPass,
    chunk_bounds_pass: ChunkBoundsPass,
    pub camera: RenderCamera,
    scene_texture: Texture,
    motion_vector_texture: Texture,
    taa_pass: TaaPass,
    post_fx: PostFxRenderer,
    pub texture_manager: TextureManager,
    /// GPU state of every chunk that has a mesh.
    chunk_render_states: HashMap<ChunkKey, ChunkRenderState>,
    /// Whether to show chunk boundary wireframes for debugging
    pub show_chunk_bounds: bool,
    /// If true, the chunk bounds debug pass draws each chunk's mesh AABB instead of the full chunk.
    pub use_mesh_aabb_for_bounds: bool,
}

pub struct WorldRendererStatistics {
    pub chunk_buffer_capacity: u64,
    pub chunk_buffer_used: u64,
    pub face_buffer_capacity_bytes: u64,
    pub face_buffer_storage_report: StorageReport,
}

impl WorldRenderer {
    fn camera_chunk_pos(&self) -> IVec3 {
        let eye = self.camera.interpolated_camera.eye;

        // Match engine's chunking: floor division for negatives.
        fn floor_div_16(v: f32) -> i32 {
            (v / 16.0).floor() as i32
        }

        IVec3::new(
            floor_div_16(eye.x),
            floor_div_16(eye.y),
            floor_div_16(eye.z),
        )
    }

    fn collect_nearest_debug_chunk_positions(&self) -> Vec<IVec3> {
        let max = self.chunk_bounds_pass.max_chunks();
        let camera_chunk = self.camera_chunk_pos();
        let mut heap: BinaryHeap<DebugChunkCandidate> = BinaryHeap::new();

        for key in self.chunk_render_states.keys().filter(|key| key.level == 0) {
            let p = key.pos.0;
            let dist = (p - camera_chunk).abs().max_element();
            let candidate = DebugChunkCandidate {
                dist,
                pos: p.to_array(),
            };

            if heap.len() < max {
                heap.push(candidate);
            } else if let Some(worst) = heap.peek().copied()
                && dist < worst.dist
            {
                let _ = heap.pop();
                heap.push(candidate);
            }
        }

        let mut picked = heap.into_vec();
        picked.sort_unstable_by_key(|c| c.dist);
        picked
            .into_iter()
            .map(|c| IVec3::from_array(c.pos))
            .collect()
    }

    fn collect_nearest_debug_chunk_aabbs(&self) -> Vec<(IVec3, AABB8)> {
        let max = self.chunk_bounds_pass.max_chunks();
        let camera_chunk = self.camera_chunk_pos();
        let mut heap: BinaryHeap<DebugChunkCandidate> = BinaryHeap::new();

        for key in self.chunk_render_states.keys().filter(|key| key.level == 0) {
            let p = key.pos.0;
            let dist = (p - camera_chunk).abs().max_element();
            let candidate = DebugChunkCandidate {
                dist,
                pos: p.to_array(),
            };

            if heap.len() < max {
                heap.push(candidate);
            } else if let Some(worst) = heap.peek().copied()
                && dist < worst.dist
            {
                let _ = heap.pop();
                heap.push(candidate);
            }
        }

        let mut picked = heap.into_vec();
        picked.sort_unstable_by_key(|c| c.dist);
        let mut out = Vec::with_capacity(picked.len());
        for c in picked {
            let pos = IVec3::from_array(c.pos);
            if let Some(render_state) = self
                .chunk_render_states
                .get(&ChunkKey::level0(ChunkPos(pos)))
            {
                out.push((pos, render_state.mesh.aabb));
            }
        }

        out
    }

    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enabled_features: Arc<EnabledFeatures>,
        size: Resolution,
        output_format: wgpu::TextureFormat,
        depth_texture: &DepthTexture,
        block_database: Arc<BlockDatabase>,
    ) -> Self {
        let _ = RENDER_THREAD.set(std::thread::current().id());

        let render_camera = RenderCamera::new(device, queue, size);
        let shaders = ShaderLibrary::new(device, &ShaderSources::embedded());

        let buffers = WorldBuffers::new(device, queue, render_camera.uniform_buffer.clone());

        let sky_pass = SkyPass::new(device, &shaders, &render_camera.uniform_buffer);

        let mut texture_manager = TextureManager::new(device, queue);
        texture_manager
            .load_all_textures(&block_database.world_textures)
            .expect("Failed to load block materials");

        let world_geo_pass = WorldGeometryPass::new(
            device,
            queue,
            &shaders,
            enabled_features,
            &buffers,
            &texture_manager,
        );
        let chunk_bounds_pass =
            ChunkBoundsPass::new(device, &shaders, &render_camera.uniform_buffer);
        let buffers = Arc::new(buffers);

        let scene_texture =
            Texture::new_render_target(device, "Scene texture", size, SCENE_TEXTURE_FORMAT);
        let motion_vector_texture = Texture::new_render_target(
            device,
            "Motion vector texture",
            size,
            MOTION_VECTOR_TEXTURE_FORMAT,
        );

        let taa_pass = TaaPass::new(
            device,
            queue,
            &shaders,
            size,
            TaaInputs {
                scene_view: &scene_texture.view,
                motion_vector_view: &motion_vector_texture.view,
                depth_texture,
            },
        );

        let post_fx = PostFxRenderer::new(
            device,
            queue,
            &shaders,
            output_format,
            &taa_pass.resolved_texture.view,
            size,
        );

        Self {
            device: device.clone(),
            queue: queue.clone(),
            buffers,
            sky_pass,
            world_geo_pass,
            chunk_bounds_pass,
            camera: render_camera,
            scene_texture,
            motion_vector_texture,
            taa_pass,
            post_fx,
            texture_manager,
            chunk_render_states: HashMap::new(),
            show_chunk_bounds: false,
            use_mesh_aabb_for_bounds: false,
        }
    }

    /// Rebuilds every pipeline from `sources`. Keeps the previous pipelines if any of them fail to build.
    pub fn reload_shaders(&mut self, sources: &ShaderSources) {
        let error_scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shaders = ShaderLibrary::new(&self.device, sources);
        let sky_pipeline = self.sky_pass.create_pipeline(&self.device, &shaders);
        let world_geo_pipelines = self.world_geo_pass.create_pipelines(&self.device, &shaders);
        let chunk_bounds_pipeline = self
            .chunk_bounds_pass
            .create_pipeline(&self.device, &shaders);
        let taa_pipeline = self.taa_pass.create_pipeline(&self.device, &shaders);
        let post_fx_pipelines = self.post_fx.create_pipelines(&self.device, &shaders);

        if let Some(error) = pollster::block_on(error_scope.pop()) {
            log::error!("Failed to reload shaders, keeping the previous pipelines: {error}");
            return;
        }

        self.sky_pass.set_pipeline(sky_pipeline);
        self.world_geo_pass.set_pipelines(world_geo_pipelines);
        self.chunk_bounds_pass.set_pipeline(chunk_bounds_pipeline);
        self.taa_pass.set_pipeline(taa_pipeline);
        self.post_fx.set_pipelines(post_fx_pipelines);
        log::info!("Shaders reloaded");
    }

    pub fn chunk_render_state(&self, key: ChunkKey) -> Option<&ChunkRenderState> {
        self.chunk_render_states.get(&key)
    }

    pub fn create_chunk_render_context(&self) -> ChunkRenderContext {
        ChunkRenderContext {
            device: self.device.clone(),
            batcher: BufferUpdateBatcher::new(self.device.clone(), 4 * 1024 * 1024),
            buffers: self.buffers.clone(),
        }
    }

    /// Applies chunk loader events. This is the only place where chunk render states are dropped (see `IChunkRenderState`).
    #[profiling::function]
    pub fn sync_with_world(&mut self, world: &RenderWorld) {
        let mut command_buffers = Vec::new();
        let mut staging_buffers = Vec::new();
        // Copies to these may be in `command_buffers`, so they are dropped after the submit.
        let mut removed_render_states = Vec::new();

        for message in world.chunk_loader.event_receiver.try_iter() {
            match message {
                ChunkLoaderEvent::ChunkMeshesReady(chunk_mesh_updates, flush_result) => {
                    if let Some((command_buffer, staging_buffer)) = flush_result {
                        command_buffers.push(command_buffer);
                        staging_buffers.extend(staging_buffer);
                    }

                    for update in chunk_mesh_updates {
                        let key = update.handle.key;
                        let target_state = if update.render_state.is_some() {
                            ChunkState::Ready
                        } else {
                            ChunkState::ReadyEmpty
                        };

                        // If the chunk was unloaded, the transition fails and the render state is removed.
                        // If it succeeds, the chunk's unload event comes after this one.
                        if !update
                            .handle
                            .try_transition(ChunkState::WaitingForRendererFlush, target_state)
                        {
                            removed_render_states.extend(update.render_state);
                            continue;
                        }
                        PIPELINE_LATENCIES
                            .chunk_ready
                            .record(update.handle.created_at.elapsed());

                        if let Some(render_state) = update.render_state {
                            self.chunk_render_states.insert(key, render_state);
                        }
                    }
                }
                ChunkLoaderEvent::ChunksUnloaded(keys) => {
                    removed_render_states.extend(
                        keys.iter()
                            .filter_map(|key| self.chunk_render_states.remove(key)),
                    );
                }
                ChunkLoaderEvent::WorldReset => {
                    removed_render_states.extend(self.chunk_render_states.drain().map(|(_, s)| s));
                }
            }
        }

        if !command_buffers.is_empty() {
            self.queue.submit(command_buffers);
        }
        drop(staging_buffers);
        drop(removed_render_states);
    }

    pub fn resize(&mut self, size: Resolution, depth_texture: &DepthTexture) {
        self.camera.resize(size);
        self.scene_texture.resize(&self.device, size);
        self.motion_vector_texture.resize(&self.device, size);
        self.taa_pass.resize(
            size,
            TaaInputs {
                scene_view: &self.scene_texture.view,
                motion_vector_view: &self.motion_vector_texture.view,
                depth_texture,
            },
        );
        self.post_fx
            .resize(size, &self.taa_pass.resolved_texture.view);
    }

    #[profiling::function]
    pub fn render(
        &mut self,
        encoder: &mut CommandEncoder,
        view: &wgpu::TextureView,
        depth_texture: &DepthTexture,
        time: &GameLoopTime,
    ) {
        self.post_fx.update(time);

        // Collect chunk IDs for rendering
        let chunk_ids: Vec<u32> = self
            .chunk_render_states
            .values()
            .map(|render_state| render_state.chunk_gpu_id() as u32)
            .collect();

        let frustum = self.camera.camera_relative_frustum;
        // Update culling params
        let culling_params = CullingParams {
            frustum,
            input_chunk_count: chunk_ids.len() as u32,
            _padding: [0; 3],
        };
        // Perform culling pass
        self.world_geo_pass
            .cull_chunks(encoder, &culling_params, &chunk_ids);

        // Render sky
        self.sky_pass.render(
            encoder,
            &self.scene_texture.view,
            &self.motion_vector_texture.view,
        );

        // Render visible chunks
        self.world_geo_pass.draw_chunks(
            encoder,
            &self.scene_texture.view,
            &self.motion_vector_texture.view,
            depth_texture,
            culling_params.input_chunk_count,
        );

        // Render chunk bounds wireframes if enabled
        if self.show_chunk_bounds {
            if self.use_mesh_aabb_for_bounds {
                let chunks = self.collect_nearest_debug_chunk_aabbs();
                self.chunk_bounds_pass
                    .update_chunk_aabbs(&self.queue, &chunks);
            } else {
                let chunk_positions = self.collect_nearest_debug_chunk_positions();
                self.chunk_bounds_pass
                    .update_chunks(&self.queue, &chunk_positions);
            }
            self.chunk_bounds_pass
                .render(encoder, &self.scene_texture.view, depth_texture);
        }

        self.taa_pass.render(encoder, self.camera.enable_taa);
        self.post_fx.render(encoder, view);
    }

    /// Sets both previous and current camera to the same value (no interpolation).
    /// Use when teleporting or initializing.
    pub fn set_camera_immediate(&mut self, camera: &Camera) {
        self.camera.set_camera_immediate(camera);
        self.taa_pass.reset_history();
    }

    /// Updates the camera for this frame. Call once per frame after all game updates.
    /// Internally manages interpolation between previous and current states.
    pub fn set_camera(&mut self, camera: &Camera, time: &GameLoopTime) {
        self.camera.set_camera(camera, time);
    }

    pub fn get_statistics(&self) -> WorldRendererStatistics {
        WorldRendererStatistics {
            chunk_buffer_capacity: self.buffers.chunks.capacity(),
            chunk_buffer_used: self.buffers.chunks.used(),
            face_buffer_capacity_bytes: self.buffers.faces.capacity_bytes() as u64,
            face_buffer_storage_report: self.buffers.faces.storage_report(),
        }
    }

    /// Toggle the visibility of chunk boundary wireframes for debugging
    pub fn toggle_chunk_bounds(&mut self) {
        self.show_chunk_bounds = !self.show_chunk_bounds;
    }
}
