
struct Chunk {
    position: vec4<i32>,
    face_byte_offset: u32,
    total_face_count: u32,
    opaque_face_count: u32,
    aabb: u32,
}

struct Camera {
    camera_relative_view_proj: mat4x4<f32>,
    camera_relative_view_proj_inverse: mat4x4<f32>,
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
