use std::mem::size_of;
use std::sync::Arc;

use wgpu::wgt::DrawIndexedIndirectArgs;
use wgpu::{
    BindGroup, CompareFunction, ComputePipeline, DepthStencilState, PipelineLayout, PrimitiveState,
    RenderPipeline, RenderPipelineDescriptor, ShaderStages, VertexState,
};

use crate::renderer::EnabledFeatures;
use crate::rendering::limits::MAX_GPU_CHUNKS;
use crate::rendering::{
    memory::typed_buffer::{GpuBuffer, GpuBufferArray},
    shaders::{ShaderLibrary, shader_id::ShaderId},
    texture::{DepthTexture, SCENE_TEXTURE_FORMAT},
    texture_manager::TextureManager,
    util::bind_group_builder::BindGroupBuilder,
    world_renderer::{CullingParams, WorldBuffers},
};

pub struct WorldGeometryPass {
    enabled_features: Arc<EnabledFeatures>,
    camera_bind_group: BindGroup,
    chunks_bind_group: BindGroup,
    culling_bind_group: BindGroup,
    textures_bind_group: BindGroup,
    reset_culling_bind_group: BindGroup,
    pipeline_layouts: WorldGeometryPipelineLayouts,
    pipelines: WorldGeometryPipelines,

    quad_indices: GpuBuffer<[u16; 6]>,

    culling_params: GpuBuffer<CullingParams>,
    input_chunk_ids: GpuBufferArray<u32>,

    opaque_draw_commands: GpuBufferArray<DrawIndexedIndirectArgs>,
    opaque_draw_command_count: GpuBuffer<u32>,

    alpha_cutout_draw_commands: GpuBufferArray<DrawIndexedIndirectArgs>,
    alpha_cutout_draw_command_count: GpuBuffer<u32>,
}

impl WorldGeometryPass {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shaders: &ShaderLibrary,
        enabled_features: Arc<EnabledFeatures>,
        buffers: &WorldBuffers,
        texture_manager: &TextureManager,
    ) -> Self {
        let (camera_bind_group_layout, camera_bind_group) = BindGroupBuilder::new(
            "camera",
            ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE,
        )
        .uniform(
            0,
            "Camera uniform buffer",
            wgpu::BindingResource::Buffer(buffers.camera.inner().as_entire_buffer_binding()),
        )
        .build(device);

        let (chunks_bind_group_layout, chunks_bind_group) =
            BindGroupBuilder::new("chunks", ShaderStages::VERTEX | ShaderStages::COMPUTE)
                .storage_r(
                    0,
                    "Chunks buffer",
                    wgpu::BindingResource::Buffer(
                        buffers.chunks.buffer().as_entire_buffer_binding(),
                    ),
                )
                .storage_r(
                    1,
                    "Chunk face data buffer",
                    wgpu::BindingResource::Buffer(
                        buffers.faces.buffer().as_entire_buffer_binding(),
                    ),
                )
                .build(device);

        let culling_params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Culling params buffer"),
            size: size_of::<CullingParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let input_chunk_ids_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Input chunk IDs buffer"),
            size: (MAX_GPU_CHUNKS * size_of::<u32>() as u64),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let opaque_draw_commands = GpuBufferArray::new(
            device,
            queue,
            "Opaque draw commands buffer",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            MAX_GPU_CHUNKS as usize,
        );
        let opaque_draw_command_count = GpuBuffer::from_data(
            device,
            queue,
            "Opaque draw command count buffer",
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST,
            &0u32,
        );

        let alpha_cutout_draw_commands = GpuBufferArray::new(
            device,
            queue,
            "Alpha cutout draw commands buffer",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            MAX_GPU_CHUNKS as usize,
        );
        let alpha_cutout_draw_command_count = GpuBuffer::from_data(
            device,
            queue,
            "Alpha cutout draw command count buffer",
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST,
            &0u32,
        );

        let (reset_culling_bind_group_layout, reset_culling_bind_group) =
            BindGroupBuilder::new("reset_culling", ShaderStages::COMPUTE)
                .storage_rw(
                    0,
                    "Opaque draw command buffer",
                    wgpu::BindingResource::Buffer(opaque_draw_commands.binding()),
                )
                .storage_rw(
                    1,
                    "Alpha cutout draw command buffer",
                    wgpu::BindingResource::Buffer(alpha_cutout_draw_commands.binding()),
                )
                .build(device);

        let (culling_bind_group_layout, culling_bind_group) =
            BindGroupBuilder::new("culling", ShaderStages::COMPUTE)
                .uniform(
                    0,
                    "Culling params buffer",
                    wgpu::BindingResource::Buffer(culling_params_buffer.as_entire_buffer_binding()),
                )
                .storage_r(
                    1,
                    "Input chunk IDs buffer",
                    wgpu::BindingResource::Buffer(
                        input_chunk_ids_buffer.as_entire_buffer_binding(),
                    ),
                )
                .storage_rw(
                    2,
                    "Draw commands buffer",
                    wgpu::BindingResource::Buffer(opaque_draw_commands.binding()),
                )
                .storage_rw(
                    3,
                    "Draw command count buffer",
                    wgpu::BindingResource::Buffer(
                        opaque_draw_command_count.inner().as_entire_buffer_binding(),
                    ),
                )
                .storage_rw(
                    4,
                    "Alpha cutout draw commands buffer",
                    wgpu::BindingResource::Buffer(alpha_cutout_draw_commands.binding()),
                )
                .storage_rw(
                    5,
                    "Alpha cutout draw command count buffer",
                    wgpu::BindingResource::Buffer(
                        alpha_cutout_draw_command_count
                            .inner()
                            .as_entire_buffer_binding(),
                    ),
                )
                .build(device);

        let (textures_bind_group_layout, textures_bind_group) =
            BindGroupBuilder::new("textures", ShaderStages::FRAGMENT)
                .array_texture(
                    0,
                    "World texture array",
                    wgpu::BindingResource::TextureView(texture_manager.array_texture_view()),
                    wgpu::TextureSampleType::Float { filterable: true },
                )
                .sampler(
                    1,
                    "World texture sampler",
                    wgpu::BindingResource::Sampler(texture_manager.sampler()),
                    wgpu::SamplerBindingType::Filtering,
                )
                .build(device);

        let pipeline_layouts = WorldGeometryPipelineLayouts {
            reset_culling: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("World geometry clear command buffers pipeline layout"),
                bind_group_layouts: &[Some(&reset_culling_bind_group_layout)],
                ..Default::default()
            }),
            culling: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("World geometry command generation pipeline layout"),
                bind_group_layouts: &[
                    Some(&camera_bind_group_layout),
                    Some(&chunks_bind_group_layout),
                    Some(&culling_bind_group_layout),
                ],
                ..Default::default()
            }),
            draw: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("World geometry pipeline layout"),
                bind_group_layouts: &[
                    Some(&camera_bind_group_layout),
                    Some(&chunks_bind_group_layout),
                    Some(&textures_bind_group_layout),
                ],
                ..Default::default()
            }),
        };
        let pipelines = WorldGeometryPipelines::new(device, &pipeline_layouts, shaders);

        let quad_indices = GpuBuffer::from_data(
            device,
            queue,
            "Quad indices buffer",
            wgpu::BufferUsages::INDEX,
            &[0, 3, 1, 3, 2, 1],
        );

        Self {
            enabled_features,
            reset_culling_bind_group,
            pipeline_layouts,
            pipelines,
            camera_bind_group,
            chunks_bind_group,
            culling_bind_group,
            textures_bind_group,

            quad_indices,

            culling_params: GpuBuffer::from_buffer(queue, culling_params_buffer),
            input_chunk_ids: GpuBufferArray::from_buffer(queue, input_chunk_ids_buffer),

            opaque_draw_commands,
            opaque_draw_command_count,

            alpha_cutout_draw_commands,
            alpha_cutout_draw_command_count,
        }
    }

    pub fn create_pipelines(
        &self,
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
    ) -> WorldGeometryPipelines {
        WorldGeometryPipelines::new(device, &self.pipeline_layouts, shaders)
    }

    pub fn set_pipelines(&mut self, pipelines: WorldGeometryPipelines) {
        self.pipelines = pipelines;
    }

    #[profiling::function]
    pub fn cull_chunks(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        culling_params: &CullingParams,
        chunk_ids: &[u32],
    ) {
        self.culling_params.write_data(culling_params);
        self.input_chunk_ids.write_data(chunk_ids);
        self.opaque_draw_command_count.write_data(&0);
        self.alpha_cutout_draw_command_count.write_data(&0);

        // If multi-draw indirect count is not supported, we need to zero the instance counts with a separate pass
        if !self.enabled_features.multi_draw_indirect_count {
            let mut re4set_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("World geometry culling reset pass"),
                timestamp_writes: None,
            });
            re4set_pass.set_pipeline(&self.pipelines.reset_culling);
            re4set_pass.set_bind_group(0, &self.reset_culling_bind_group, &[]);
            let workgroup_count = self
                .opaque_draw_commands
                .capacity()
                .max(self.alpha_cutout_draw_commands.capacity())
                .div_ceil(64);
            re4set_pass.dispatch_workgroups(workgroup_count as u32, 1, 1);
        }

        let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("World geometry culling pass"),
            timestamp_writes: None,
        });
        compute_pass.set_pipeline(&self.pipelines.culling);
        compute_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        compute_pass.set_bind_group(1, &self.chunks_bind_group, &[]);
        compute_pass.set_bind_group(2, &self.culling_bind_group, &[]);

        let workgroup_size = 64;
        let workgroup_count = culling_params.input_chunk_count.div_ceil(workgroup_size);
        compute_pass.dispatch_workgroups(workgroup_count, 1, 1);
    }

    #[profiling::function]
    pub fn draw_chunks(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_texture: &DepthTexture,
        max_draw_count: u32,
    ) {
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("World geometry render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_texture.view(),
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });

        render_pass.set_pipeline(&self.pipelines.opaque_draw);
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        render_pass.set_bind_group(1, &self.chunks_bind_group, &[]);
        render_pass.set_bind_group(2, &self.textures_bind_group, &[]);
        render_pass.set_index_buffer(
            self.quad_indices.inner().slice(..),
            wgpu::IndexFormat::Uint16,
        );

        self.draw_commands(
            &mut render_pass,
            &self.opaque_draw_commands,
            &self.opaque_draw_command_count,
            max_draw_count,
        );

        render_pass.set_pipeline(&self.pipelines.alpha_cutout_draw);
        self.draw_commands(
            &mut render_pass,
            &self.alpha_cutout_draw_commands,
            &self.alpha_cutout_draw_command_count,
            max_draw_count,
        );
    }

    fn draw_commands(
        &self,
        render_pass: &mut wgpu::RenderPass,
        draw_commands: &GpuBufferArray<DrawIndexedIndirectArgs>,
        draw_command_count: &GpuBuffer<u32>,
        max_draw_count: u32,
    ) {
        if self.enabled_features.multi_draw_indirect_count {
            render_pass.multi_draw_indexed_indirect_count(
                draw_commands.inner(),
                0,
                draw_command_count.inner(),
                0,
                max_draw_count,
            );
        } else {
            render_pass.multi_draw_indexed_indirect(draw_commands.inner(), 0, max_draw_count);
        }
    }
}

struct WorldGeometryPipelineLayouts {
    reset_culling: PipelineLayout,
    culling: PipelineLayout,
    draw: PipelineLayout,
}

pub struct WorldGeometryPipelines {
    reset_culling: ComputePipeline,
    culling: ComputePipeline,
    opaque_draw: RenderPipeline,
    alpha_cutout_draw: RenderPipeline,
}

impl WorldGeometryPipelines {
    fn new(
        device: &wgpu::Device,
        layouts: &WorldGeometryPipelineLayouts,
        shaders: &ShaderLibrary,
    ) -> Self {
        let draw_shader = shaders.get(ShaderId::WorldGeoDraw);
        Self {
            reset_culling: create_compute_pipeline(
                device,
                &layouts.reset_culling,
                shaders.get(ShaderId::WorldGeoReset),
                "World geometry clear command buffers pipeline",
            ),
            culling: create_compute_pipeline(
                device,
                &layouts.culling,
                shaders.get(ShaderId::WorldGeoGenerateCommands),
                "World geometry command generation pipeline",
            ),
            opaque_draw: create_draw_pipeline(
                device,
                &layouts.draw,
                draw_shader,
                "World geometry opaque pipeline",
                "fs_main",
            ),
            alpha_cutout_draw: create_draw_pipeline(
                device,
                &layouts.draw,
                draw_shader,
                "World geometry alpha cutout pipeline",
                "fs_alpha_cutout",
            ),
        }
    }
}

fn create_compute_pipeline(
    device: &wgpu::Device,
    layout: &PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &str,
) -> ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        module,
        entry_point: Some("main"),
        cache: None,
        compilation_options: Default::default(),
    })
}

fn create_draw_pipeline(
    device: &wgpu::Device,
    layout: &PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &str,
    fragment_entry_point: &str,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment_entry_point),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_TEXTURE_FORMAT,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Cw,
            cull_mode: Some(wgpu::Face::Back),
            polygon_mode: wgpu::PolygonMode::Fill,
            unclipped_depth: false,
            conservative: false,
        },
        depth_stencil: Some(DepthStencilState {
            format: DepthTexture::DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
