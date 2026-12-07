struct PostFxConstants {
    time: f32,
    frame_index: u32,
}

@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var<uniform> constants: PostFxConstants;
