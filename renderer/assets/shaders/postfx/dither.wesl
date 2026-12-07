import package::fullscreen_vertex::{FullscreenVertexOutput};
import package::postfx::common::{screen_texture, constants};

const OUTPUT_QUANTIZATION_STEP: f32 = 1.0 / 255.0;

// Expects an sRGB render target: dithers in sRGB-encoded space, where the output is quantized
@fragment
fn fs_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let pixel = in.clip_position.xy;
    let color = textureLoad(screen_texture, vec2<i32>(pixel), 0).rgb;

    let frame_offset = 5.588238 * f32(constants.frame_index % 64u);
    let triangular_noise = interleaved_gradient_noise(pixel + frame_offset)
        + interleaved_gradient_noise(pixel + vec2<f32>(57.0, 31.0) + frame_offset)
        - 1.0;

    let dithered_srgb = linear_to_srgb(color) + triangular_noise * OUTPUT_QUANTIZATION_STEP;
    return vec4<f32>(srgb_to_linear(clamp(dithered_srgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

// Jimenez 2014, "Next Generation Post Processing in Call of Duty: Advanced Warfare"
fn interleaved_gradient_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

fn linear_to_srgb(linear: vec3<f32>) -> vec3<f32> {
    let clamped = max(linear, vec3<f32>(0.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, clamped <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(srgb: vec3<f32>) -> vec3<f32> {
    let low = srgb / 12.92;
    let high = pow((srgb + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, srgb <= vec3<f32>(0.04045));
}
