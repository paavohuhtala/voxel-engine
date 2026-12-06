
import package::common::common::{Camera};
import package::common::sky::{sky_color, SUN_COLOR};

@group(0) @binding(0)
var<uniform> camera: Camera;

struct FullscreenVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) view_dir: vec3<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> FullscreenVertexOutput {
    var out: FullscreenVertexOutput;

    let x = f32((vertex_index & 1u) << 2u) - 1.0;
    let y = f32((vertex_index & 2u) << 1u) - 1.0;

    out.clip_position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);

    // Unproject at the near plane (z = 1.0 for reverse-Z), the infinite far plane has w = 0
    let near_plane_pos = camera.view_proj_inverse * vec4<f32>(x, y, 1.0, 1.0);
    out.view_dir = near_plane_pos.xyz / near_plane_pos.w - camera.camera_position.xyz;

    return out;
}

@fragment
fn fs_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let dir = normalize(in.view_dir);
    let sun_dir = normalize(camera.sun_direction.xyz);

    let sun_dot = max(dot(dir, sun_dir), 0.0);
    let sun_radius = 0.998; // Closer to 1.0 = smaller sun
    let sun_intensity = smoothstep(sun_radius, sun_radius + 0.001, sun_dot);

    let final_color = sky_color(dir, sun_dir) + SUN_COLOR * sun_intensity;
    return vec4<f32>(final_color, 1.0);
}
