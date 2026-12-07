use crate::rendering::shaders::{ShaderLibrary, shader_id::ShaderId};

pub const FULLSCREEN_TRIANGLE_PRIMITIVE_STATE: wgpu::PrimitiveState = wgpu::PrimitiveState {
    topology: wgpu::PrimitiveTopology::TriangleList,
    strip_index_format: None,
    front_face: wgpu::FrontFace::Ccw,
    cull_mode: None,
    unclipped_depth: false,
    polygon_mode: wgpu::PolygonMode::Fill,
    conservative: false,
};

pub fn fullscreen_vertex_state(shaders: &ShaderLibrary) -> wgpu::VertexState<'_> {
    wgpu::VertexState {
        module: shaders.get(ShaderId::FullscreenVertex),
        entry_point: Some("vs_main"),
        buffers: &[],
        compilation_options: Default::default(),
    }
}
