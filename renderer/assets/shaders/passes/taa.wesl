// Ported from Bevy's TAA (MIT/Apache-2.0)
// https://github.com/bevyengine/bevy/blob/221e52ae323febfd399bd7d067918fc43648cfb3/crates/bevy_anti_alias/src/taa/taa.wesl
// References:
// https://www.elopezr.com/temporal-aa-and-the-quest-for-the-holy-trail
// http://behindthepixels.io/assets/files/TemporalAA.pdf
// http://leiy.cc/publications/TAA/TAA_EG2020_Talk.pdf
// https://advances.realtimerendering.com/s2014/index.html#_HIGH-QUALITY_TEMPORAL_SUPERSAMPLING

import package::fullscreen_vertex::{FullscreenVertexOutput};

struct TaaParams {
    reset_history: u32,
}

// Lower = more of the history = more smoothing
const DEFAULT_HISTORY_BLEND_RATE: f32 = 0.1;
const MIN_HISTORY_BLEND_RATE: f32 = 0.015;

// Still pixels clip the history less, so subpixel details that only some jitter offsets hit (leaves) converge instead of flickering
const MOVING_CLIP_STD_DEVIATIONS: f32 = 1.0;
const STILL_CLIP_STD_DEVIATIONS: f32 = 2.5;
const FULLY_STILL_HISTORY_CONFIDENCE: f32 = 60.0;

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var history: texture_2d<f32>;
@group(0) @binding(2) var motion_vectors: texture_2d<f32>;
@group(0) @binding(3) var depth: texture_depth_2d;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var<uniform> params: TaaParams;

struct TaaOutput {
    @location(0) resolved: vec4<f32>,
    @location(1) history: vec4<f32>,
}

// Resolving in tonemapped space keeps bright pixels from dominating the blend; the output is reverse tonemapped back to HDR
// https://gpuopen.com/learn/optimized-reversible-tonemapper-for-resolve
fn max3(x: vec3<f32>) -> f32 { return max(x.r, max(x.g, x.b)); }
fn reversible_tonemap(color: vec3<f32>) -> vec3<f32> { return color / (max3(color) + 1.0); }
fn reverse_tonemap(color: vec3<f32>) -> vec3<f32> { return color / (1.0 - max3(color)); }

// From Playdead (MIT): https://github.com/playdeadgames/temporal/blob/master/Assets/Shaders/TemporalReprojection.shader
fn rgb_to_ycocg(rgb: vec3<f32>) -> vec3<f32> {
    let y = (rgb.r / 4.0) + (rgb.g / 2.0) + (rgb.b / 4.0);
    let co = (rgb.r / 2.0) - (rgb.b / 2.0);
    let cg = (-rgb.r / 4.0) + (rgb.g / 2.0) - (rgb.b / 4.0);
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(ycocg: vec3<f32>) -> vec3<f32> {
    let r = ycocg.x + ycocg.y - ycocg.z;
    let g = ycocg.x + ycocg.z;
    let b = ycocg.x - ycocg.y - ycocg.z;
    return saturate(vec3<f32>(r, g, b));
}

fn clip_towards_aabb_center(history_color: vec3<f32>, aabb_min: vec3<f32>, aabb_max: vec3<f32>) -> vec3<f32> {
    let p_clip = 0.5 * (aabb_max + aabb_min);
    let e_clip = 0.5 * (aabb_max - aabb_min) + 0.00000001;
    let v_clip = history_color - p_clip;
    let ma_unit = max3(abs(v_clip / e_clip));
    if ma_unit > 1.0 {
        return p_clip + (v_clip / ma_unit);
    }
    return history_color;
}

fn clamp_to_screen(pixel: vec2<i32>) -> vec2<i32> {
    return clamp(pixel, vec2<i32>(0), vec2<i32>(textureDimensions(scene)) - 1);
}

fn load_scene_ycocg(pixel: vec2<i32>) -> vec3<f32> {
    return rgb_to_ycocg(reversible_tonemap(textureLoad(scene, clamp_to_screen(pixel), 0).rgb));
}

fn load_depth(pixel: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp_to_screen(pixel), 0);
}

fn sample_history(u: f32, v: f32) -> vec3<f32> {
    return textureSampleLevel(history, linear_sampler, vec2<f32>(u, v), 0.0).rgb;
}

@fragment
fn fs_main(in: FullscreenVertexOutput) -> TaaOutput {
    let texture_size = vec2<f32>(textureDimensions(scene));
    let texel_size = 1.0 / texture_size;
    let pixel = vec2<i32>(in.clip_position.xy);
    let uv = in.uv;

    var current_color = reversible_tonemap(textureLoad(scene, pixel, 0).rgb);
    var history_confidence = 1.0 / MIN_HISTORY_BLEND_RATE;

    if params.reset_history == 0u {
        // Use the motion vector of the closest of 5 samples (reduces aliasing on the edges of moving objects)
        // https://advances.realtimerendering.com/s2014/index.html#_HIGH-QUALITY_TEMPORAL_SUPERSAMPLING, slide 27
        var closest_pixel = pixel;
        var closest_depth = load_depth(pixel);
        for (var i = 0; i < 4; i++) {
            let corner = vec2<i32>(select(-2, 2, (i & 1) != 0), select(-2, 2, (i & 2) != 0));
            let corner_depth = load_depth(pixel + corner);
            // Reverse-Z: larger depth is closer
            if corner_depth > closest_depth {
                closest_pixel = pixel + corner;
                closest_depth = corner_depth;
            }
        }
        let closest_motion_vector = textureLoad(motion_vectors, clamp_to_screen(closest_pixel), 0).rg;

        // 5-sample Catmull-Rom history filtering (reduces blurriness)
        // https://gist.github.com/TheRealMJP/c83b8c0f46b63f3a88a5986f4fa982b1
        // https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf#page=68
        let history_uv = uv - closest_motion_vector;
        let sample_position = history_uv * texture_size;
        let texel_center = floor(sample_position - 0.5) + 0.5;
        let f = sample_position - texel_center;
        let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
        let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
        let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
        let w3 = f * f * (-0.5 + 0.5 * f);
        let w12 = w1 + w2;
        let texel_position_0 = (texel_center - 1.0) * texel_size;
        let texel_position_3 = (texel_center + 2.0) * texel_size;
        let texel_position_12 = (texel_center + (w2 / w12)) * texel_size;
        var history_color = sample_history(texel_position_12.x, texel_position_0.y) * w12.x * w0.y;
        history_color += sample_history(texel_position_0.x, texel_position_12.y) * w0.x * w12.y;
        history_color += sample_history(texel_position_12.x, texel_position_12.y) * w12.x * w12.y;
        history_color += sample_history(texel_position_3.x, texel_position_12.y) * w3.x * w12.y;
        history_color += sample_history(texel_position_12.x, texel_position_3.y) * w12.x * w3.y;

        // Use more of the history while the pixel is still (reduces noise)
        // https://hhoppe.com/supersample.pdf, section 4.1
        history_confidence = textureLoad(history, pixel, 0).a;
        let pixel_motion_vector = abs(closest_motion_vector) * texture_size;
        if pixel_motion_vector.x < 0.01 && pixel_motion_vector.y < 0.01 {
            history_confidence += 10.0;
        } else {
            history_confidence = 1.0;
        }

        // 3x3 YCoCg variance clipping (reduces ghosting)
        // https://developer.download.nvidia.com/gameworks/events/GDC2016/msalvi_temporal_supersampling.pdf
        var moment_1 = vec3<f32>(0.0);
        var moment_2 = vec3<f32>(0.0);
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let neighbor = load_scene_ycocg(pixel + vec2<i32>(x, y));
                moment_1 += neighbor;
                moment_2 += neighbor * neighbor;
            }
        }
        let mean = moment_1 / 9.0;
        let variance = (moment_2 / 9.0) - (mean * mean);
        let stillness = saturate((history_confidence - 1.0) / FULLY_STILL_HISTORY_CONFIDENCE);
        let clip_std_deviations = mix(MOVING_CLIP_STD_DEVIATIONS, STILL_CLIP_STD_DEVIATIONS, stillness);
        let std_deviation = sqrt(max(variance, vec3<f32>(0.0))) * clip_std_deviations;
        history_color = rgb_to_ycocg(history_color);
        history_color = clip_towards_aabb_center(history_color, mean - std_deviation, mean + std_deviation);
        history_color = ycocg_to_rgb(history_color);

        var current_color_factor = clamp(1.0 / history_confidence, MIN_HISTORY_BLEND_RATE, DEFAULT_HISTORY_BLEND_RATE);

        let history_is_off_screen = any(saturate(history_uv) != history_uv);
        if history_is_off_screen {
            current_color_factor = 1.0;
            history_confidence = 1.0;
        }

        current_color = mix(history_color, current_color, current_color_factor);
    }

    var out: TaaOutput;
    out.history = vec4<f32>(current_color, history_confidence);
    out.resolved = vec4<f32>(reverse_tonemap(current_color), 1.0);
    return out;
}
