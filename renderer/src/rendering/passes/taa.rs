use bytemuck::{Pod, Zeroable};

use crate::rendering::{
    common::{FULLSCREEN_TRIANGLE_PRIMITIVE_STATE, fullscreen_vertex_state},
    memory::typed_buffer::GpuBuffer,
    resolution::Resolution,
    shaders::{ShaderLibrary, shader_id::ShaderId},
    texture::{DepthTexture, SCENE_TEXTURE_FORMAT, Texture},
    util::bind_group_builder::BindGroupBuilder,
};

const HISTORY_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Copy, Clone, Zeroable, Pod)]
struct TaaParams {
    reset_history: u32,
    _padding: [u32; 3],
}

pub struct TaaInputs<'a> {
    pub scene_view: &'a wgpu::TextureView,
    pub motion_vector_view: &'a wgpu::TextureView,
    pub depth_texture: &'a DepthTexture,
}

pub struct TaaPass {
    device: wgpu::Device,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    linear_sampler: wgpu::Sampler,
    params: GpuBuffer<TaaParams>,
    pub resolved_texture: Texture,
    history_textures: [Texture; 2],
    /// Indexed by the history texture the bind group reads
    bind_groups: [wgpu::BindGroup; 2],
    history_read_index: usize,
    reset_history: bool,
}

impl TaaPass {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shaders: &ShaderLibrary,
        size: Resolution,
        inputs: TaaInputs,
    ) -> Self {
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("TAA linear sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = GpuBuffer::new_with_data(
            device,
            queue,
            "TAA params",
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            &TaaParams {
                reset_history: 1,
                _padding: [0; 3],
            },
        );

        let resolved_texture = create_resolved_texture(device, size);
        let history_textures = create_history_textures(device, size);
        let (bind_group_layout, bind_groups) =
            create_bind_groups(device, &history_textures, &linear_sampler, &params, &inputs);

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("TAA pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });
        let pipeline = create_pipeline(device, &pipeline_layout, shaders);

        Self {
            device: device.clone(),
            pipeline_layout,
            pipeline,
            linear_sampler,
            params,
            resolved_texture,
            history_textures,
            bind_groups,
            history_read_index: 0,
            reset_history: true,
        }
    }

    pub fn create_pipeline(
        &self,
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
    ) -> wgpu::RenderPipeline {
        create_pipeline(device, &self.pipeline_layout, shaders)
    }

    pub fn set_pipeline(&mut self, pipeline: wgpu::RenderPipeline) {
        self.pipeline = pipeline;
    }

    pub fn reset_history(&mut self) {
        self.reset_history = true;
    }

    pub fn resize(&mut self, size: Resolution, inputs: TaaInputs) {
        self.resolved_texture = create_resolved_texture(&self.device, size);
        self.history_textures = create_history_textures(&self.device, size);
        let (_, bind_groups) = create_bind_groups(
            &self.device,
            &self.history_textures,
            &self.linear_sampler,
            &self.params,
            &inputs,
        );
        self.bind_groups = bind_groups;
        self.reset_history = true;
    }

    /// Passes the scene through unchanged when `use_history` is false
    pub fn render(&mut self, encoder: &mut wgpu::CommandEncoder, use_history: bool) {
        self.params.write_data(&TaaParams {
            reset_history: (self.reset_history || !use_history) as u32,
            _padding: [0; 3],
        });
        self.reset_history = false;

        let history_write_index = 1 - self.history_read_index;
        let output_views = [
            &self.resolved_texture.view,
            &self.history_textures[history_write_index].view,
        ];

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("TAA pass"),
                color_attachments: &output_views.map(|view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::DontCare(unsafe {
                                wgpu::LoadOpDontCare::enabled()
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })
                }),
                ..Default::default()
            });

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.bind_groups[self.history_read_index], &[]);
            render_pass.draw(0..3, 0..1);
        }

        self.history_read_index = history_write_index;
    }
}

fn create_resolved_texture(device: &wgpu::Device, size: Resolution) -> Texture {
    Texture::new_render_target(device, "TAA resolved texture", size, SCENE_TEXTURE_FORMAT)
}

fn create_history_textures(device: &wgpu::Device, size: Resolution) -> [Texture; 2] {
    ["TAA history texture A", "TAA history texture B"]
        .map(|label| Texture::new_render_target(device, label, size, HISTORY_TEXTURE_FORMAT))
}

fn create_bind_groups(
    device: &wgpu::Device,
    history_textures: &[Texture; 2],
    linear_sampler: &wgpu::Sampler,
    params: &GpuBuffer<TaaParams>,
    inputs: &TaaInputs,
) -> (wgpu::BindGroupLayout, [wgpu::BindGroup; 2]) {
    let [(bind_group_layout, read_a), (_, read_b)] = history_textures.each_ref().map(|history| {
        let float_texture = wgpu::TextureSampleType::Float { filterable: true };
        BindGroupBuilder::new("TAA", wgpu::ShaderStages::FRAGMENT)
            .texture(
                0,
                "Scene",
                wgpu::BindingResource::TextureView(inputs.scene_view),
                float_texture,
            )
            .texture(
                1,
                "History",
                wgpu::BindingResource::TextureView(&history.view),
                float_texture,
            )
            .texture(
                2,
                "Motion vectors",
                wgpu::BindingResource::TextureView(inputs.motion_vector_view),
                float_texture,
            )
            .texture(
                3,
                "Depth",
                wgpu::BindingResource::TextureView(inputs.depth_texture.view()),
                wgpu::TextureSampleType::Depth,
            )
            .sampler(
                4,
                "Linear sampler",
                wgpu::BindingResource::Sampler(linear_sampler),
                wgpu::SamplerBindingType::Filtering,
            )
            .uniform(
                5,
                "Params",
                wgpu::BindingResource::Buffer(params.inner().as_entire_buffer_binding()),
            )
            .build(device)
    });

    (bind_group_layout, [read_a, read_b])
}

fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shaders: &ShaderLibrary,
) -> wgpu::RenderPipeline {
    let output_target = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::REPLACE),
            write_mask: wgpu::ColorWrites::ALL,
        })
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("TAA pipeline"),
        layout: Some(layout),
        vertex: fullscreen_vertex_state(shaders),
        fragment: Some(wgpu::FragmentState {
            module: shaders.get(ShaderId::Taa),
            entry_point: Some("fs_main"),
            targets: &[
                output_target(SCENE_TEXTURE_FORMAT),
                output_target(HISTORY_TEXTURE_FORMAT),
            ],
            compilation_options: Default::default(),
        }),
        primitive: FULLSCREEN_TRIANGLE_PRIMITIVE_STATE,
        cache: None,
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
    })
}
