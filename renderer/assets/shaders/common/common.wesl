
struct Chunk {
    position: vec4<i32>,
    face_byte_offset: u32,
    total_face_count: u32,
    opaque_face_count: u32,
    aabb: u32,
}

struct Camera {
    view_proj: mat4x4<f32>,
    view_proj_inverse: mat4x4<f32>,
    unjittered_view_proj: mat4x4<f32>,
    previous_unjittered_view_proj: mat4x4<f32>,
    camera_chunk: vec4<i32>,
    camera_offset_in_chunk: vec4<f32>,
    sun_direction: vec4<f32>,
    flags: vec4<u32>,
    fog: Fog,
}

struct Fog {
    start_distance: f32,
    end_distance: f32,
    _padding: vec2<f32>,
}

fn camera_relative_chunk_origin(chunk_position: vec3<i32>, camera: Camera) -> vec3<f32> {
    return vec3<f32>((chunk_position - camera.camera_chunk.xyz) * 16) - camera.camera_offset_in_chunk.xyz;
}

struct SceneFragmentOutput {
    @location(0) color: vec4<f32>,
    @location(1) motion_vector: vec2<f32>,
}

// Screen UV in this frame minus screen UV in the previous frame
fn motion_vector(unjittered_clip_position: vec4<f32>, previous_clip_position: vec4<f32>) -> vec2<f32> {
    let ndc_to_uv_scale = vec2<f32>(0.5, -0.5);
    let current_uv = unjittered_clip_position.xy / unjittered_clip_position.w * ndc_to_uv_scale;
    let previous_uv = previous_clip_position.xy / previous_clip_position.w * ndc_to_uv_scale;
    return current_uv - previous_uv;
}
