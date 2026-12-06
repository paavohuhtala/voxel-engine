import package::common::common::{Camera};

const SUN_COLOR = vec3<f32>(1.0, 0.9, 0.6);

// Sky color without the sun disc, also used as the fog color so distant terrain blends into the horizon
fn sky_color(view_dir: vec3<f32>, sun_dir: vec3<f32>) -> vec3<f32> {
    let color_top = vec3<f32>(0.1, 0.4, 0.8);
    let color_horizon = vec3<f32>(0.24, 0.67, 1.0);
    let color = mix(color_horizon, color_top, pow(max(view_dir.y, 0.0), 0.8));

    let sun_dot = max(dot(view_dir, sun_dir), 0.0);
    let sun_halo = pow(sun_dot, 200.0) * 0.5;
    return color + SUN_COLOR * sun_halo;
}

fn apply_distance_fog(color: vec3<f32>, world_position: vec3<f32>, camera: Camera) -> vec3<f32> {
    let to_fragment = world_position - camera.camera_position.xyz;
    let distance = length(to_fragment);
    let fog_amount = smoothstep(camera.fog.start_distance, camera.fog.end_distance, distance);
    let fog_color = sky_color(to_fragment / distance, normalize(camera.sun_direction.xyz));
    return mix(color, fog_color, fog_amount);
}
