use std::sync::Arc;

use engine::game_loop::GameLoopTime;

use crate::rendering::{
    passes::postfx::postfx_pass::PostFxPass,
    postfx_constants::PostFxConstantsBuffer,
    resolution::Resolution,
    shaders::{ShaderLibrary, shader_id::ShaderId},
    texture::Texture,
};

const INTERMEDIATE_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub struct PostFxPipelines {
    tonemap: wgpu::RenderPipeline,
    fxaa: wgpu::RenderPipeline,
    dither: wgpu::RenderPipeline,
}

pub struct PostFxRenderer {
    device: wgpu::Device,
    tonemap_pass: PostFxPass,
    fxaa_pass: PostFxPass,
    dither_pass: PostFxPass,
    tonemapped_texture: Texture,
    antialiased_texture: Texture,
    constants_buffer: Arc<PostFxConstantsBuffer>,
    frame_index: u32,
}

impl PostFxRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shaders: &ShaderLibrary,
        output_format: wgpu::TextureFormat,
        input_view: &wgpu::TextureView,
        size: Resolution,
    ) -> Self {
        let constants_buffer = PostFxConstantsBuffer::new(device, queue);
        let constants_buffer = Arc::new(constants_buffer);

        let tonemapped_texture = create_intermediate_texture(device, "Tonemapped texture", size);
        let antialiased_texture = create_intermediate_texture(device, "Antialiased texture", size);

        let tonemap_pass = PostFxPass::new(
            "Tonemap",
            device,
            shaders,
            ShaderId::PostFxTonemap,
            INTERMEDIATE_TEXTURE_FORMAT,
            input_view,
            constants_buffer.clone(),
        );
        let fxaa_pass = PostFxPass::new(
            "FXAA",
            device,
            shaders,
            ShaderId::PostFxFxaa,
            INTERMEDIATE_TEXTURE_FORMAT,
            &tonemapped_texture.view,
            constants_buffer.clone(),
        );
        let dither_pass = PostFxPass::new(
            "Dither",
            device,
            shaders,
            ShaderId::PostFxDither,
            output_format,
            &antialiased_texture.view,
            constants_buffer.clone(),
        );

        PostFxRenderer {
            device: device.clone(),
            tonemap_pass,
            fxaa_pass,
            dither_pass,
            tonemapped_texture,
            antialiased_texture,
            constants_buffer,
            frame_index: 0,
        }
    }

    pub fn create_pipelines(
        &self,
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
    ) -> PostFxPipelines {
        PostFxPipelines {
            tonemap: self.tonemap_pass.create_pipeline(device, shaders),
            fxaa: self.fxaa_pass.create_pipeline(device, shaders),
            dither: self.dither_pass.create_pipeline(device, shaders),
        }
    }

    pub fn set_pipelines(&mut self, pipelines: PostFxPipelines) {
        self.tonemap_pass.set_pipeline(pipelines.tonemap);
        self.fxaa_pass.set_pipeline(pipelines.fxaa);
        self.dither_pass.set_pipeline(pipelines.dither);
    }

    pub fn update(&mut self, time: &GameLoopTime) {
        self.frame_index = self.frame_index.wrapping_add(1);
        self.constants_buffer
            .update(time.elapsed_time_s as f32, self.frame_index);
    }

    pub fn render(&self, encoder: &mut wgpu::CommandEncoder, output_view: &wgpu::TextureView) {
        self.tonemap_pass
            .render(encoder, &self.tonemapped_texture.view);
        self.fxaa_pass
            .render(encoder, &self.antialiased_texture.view);
        self.dither_pass.render(encoder, output_view);
    }

    pub fn resize(&mut self, size: Resolution, input_view: &wgpu::TextureView) {
        self.tonemapped_texture.resize(&self.device, size);
        self.antialiased_texture.resize(&self.device, size);
        self.tonemap_pass.update_bind_group(input_view);
        self.fxaa_pass
            .update_bind_group(&self.tonemapped_texture.view);
        self.dither_pass
            .update_bind_group(&self.antialiased_texture.view);
    }
}

fn create_intermediate_texture(
    device: &wgpu::Device,
    label: &'static str,
    size: Resolution,
) -> Texture {
    Texture::from_descriptor(
        device,
        wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: INTERMEDIATE_TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        None,
    )
}
