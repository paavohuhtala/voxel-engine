import package::common::common::{Camera, camera_relative_chunk_origin};

@group(0) @binding(0)
var<uniform> camera: Camera;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) chunk_position: vec3<i32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
}

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    
    let position = camera_relative_chunk_origin(input.chunk_position, camera) + input.position;
    out.clip_position = camera.camera_relative_view_proj * vec4<f32>(position, 1.0);
    
    // Color based on chunk position for variety
    let r = f32((input.chunk_position.x & 3)) / 3.0 * 0.5 + 0.5;
    let g = f32((input.chunk_position.y & 3)) / 3.0 * 0.5 + 0.5;
    let b = f32((input.chunk_position.z & 3)) / 3.0 * 0.5 + 0.5;
    out.color = vec3<f32>(r, g, b);
    
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
