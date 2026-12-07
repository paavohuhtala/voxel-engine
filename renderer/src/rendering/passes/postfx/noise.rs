use std::sync::Arc;

use crate::rendering::{
    passes::postfx::postfx_pass::PostFxPass,
    postfx_constants::PostFxConstantsBuffer,
    shaders::{ShaderLibrary, shader_id::ShaderId},
};

pub struct NoisePass(PostFxPass);

impl NoisePass {
    pub fn new(
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
        texture_format: wgpu::TextureFormat,
        input_view: &wgpu::TextureView,
        post_fx_constants: Arc<PostFxConstantsBuffer>,
    ) -> Self {
        let post_fx_pass = PostFxPass::new(
            "Noise",
            device,
            shaders,
            ShaderId::PostFxNoise,
            texture_format,
            input_view,
            post_fx_constants,
        );
        NoisePass(post_fx_pass)
    }

    pub fn create_pipeline(
        &self,
        device: &wgpu::Device,
        shaders: &ShaderLibrary,
    ) -> wgpu::RenderPipeline {
        self.0.create_pipeline(device, shaders)
    }

    pub fn set_pipeline(&mut self, pipeline: wgpu::RenderPipeline) {
        self.0.set_pipeline(pipeline);
    }

    pub fn render(&self, encoder: &mut wgpu::CommandEncoder, output_view: &wgpu::TextureView) {
        self.0.render(encoder, output_view);
    }

    pub fn update_bind_group(&mut self, input_view: &wgpu::TextureView) {
        self.0.update_bind_group(input_view);
    }
}
