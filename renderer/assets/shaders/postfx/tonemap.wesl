import package::fullscreen_vertex::{FullscreenVertexOutput};
import package::postfx::common::{screen_texture};

@fragment
fn fs_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let hdr_color = textureLoad(screen_texture, vec2<i32>(in.clip_position.xy), 0).rgb;
    return vec4<f32>(khronos_pbr_neutral(hdr_color), 1.0);
}

// https://github.com/KhronosGroup/ToneMapping/blob/main/PBR_Neutral/README.md
fn khronos_pbr_neutral(hdr_color: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;

    let min_channel = min(hdr_color.r, min(hdr_color.g, hdr_color.b));
    let offset = select(0.04, min_channel - 6.25 * min_channel * min_channel, min_channel < 0.08);
    let color = hdr_color - offset;

    let peak = max(color.r, max(color.g, color.b));
    if peak < start_compression {
        return color;
    }

    let compression_range = 1.0 - start_compression;
    let new_peak = 1.0 - compression_range * compression_range / (peak + compression_range - start_compression);
    let compressed_color = color * (new_peak / peak);

    let desaturation_amount = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(compressed_color, vec3<f32>(new_peak), desaturation_amount);
}
