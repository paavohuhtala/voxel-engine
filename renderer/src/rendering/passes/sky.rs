use wgpu::{LoadOpDontCare, MultisampleState, RenderPassDescriptor, ShaderStages};

use crate::rendering::{
    common::FULLSCREEN_TRIANGLE_PRIMITIVE_STATE,
    memory::typed_buffer::GpuBuffer,
    render_camera::CameraUniform,
    shaders::{ShaderLibrary, shader_id::ShaderId},
    texture::SCENE_COLOR_TARGETS,
    util::bind_group_builder::BindGroupBuilder,
};

pub struct SkyPass {
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
}

impl SkyPass {
    pub fn new(
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
        camera_uniform_buffer: &GpuBuffer<CameraUniform>,
    ) -> Self {
        let (bind_group_layout, bind_group) =
            BindGroupBuilder::new("sky", ShaderStages::VERTEX | ShaderStages::FRAGMENT)
                .uniform(
                    0,
                    "Camera uniform buffer",
                    wgpu::BindingResource::Buffer(
                        camera_uniform_buffer.inner().as_entire_buffer_binding(),
                    ),
                )
                .build(device);

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Sky Pass Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });

        let pipeline = create_pipeline(device, &pipeline_layout, shaders);

        SkyPass {
            pipeline_layout,
            pipeline,
            bind_group,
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

    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene_view: &wgpu::TextureView,
        motion_vector_view: &wgpu::TextureView,
    ) {
        let mut render_pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Sky pass"),
            // Sky overwrites every pixel, so we can use DontCare load operation
            color_attachments: &[scene_view, motion_vector_view].map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::DontCare(unsafe { LoadOpDontCare::enabled() }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })
            }),
            depth_stencil_attachment: None,
            multiview_mask: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });

        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_bind_group(0, &self.bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shaders: &ShaderLibrary,
) -> wgpu::RenderPipeline {
    let module = shaders.get(ShaderId::Sky);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Sky Pass Pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            targets: &SCENE_COLOR_TARGETS,
            compilation_options: Default::default(),
        }),
        primitive: FULLSCREEN_TRIANGLE_PRIMITIVE_STATE,
        depth_stencil: None,
        multisample: MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
