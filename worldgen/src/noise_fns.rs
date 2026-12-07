use glam::DVec2;
use noise::{NoiseFn, SuperSimplex};

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn sample(noise: &SuperSimplex, p: DVec2) -> f64 {
    noise.get(p.to_array())
}

/// Fractal noise in about [-1, 1].
pub fn fbm(noise: &SuperSimplex, mut p: DVec2, octaves: usize) -> f64 {
    let mut sum = 0.0;
    let mut amplitude = 1.0;
    let mut norm = 0.0;
    for _ in 0..octaves {
        sum += sample(noise, p) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        p *= 2.0;
    }
    sum / norm
}

/// Ridged multifractal in [0, 1]: sharp crests where the noise crosses zero, with finer octaves
/// weighted by the coarser ones so detail gathers on the ridges.
pub fn ridged_fbm(noise: &SuperSimplex, mut p: DVec2, octaves: usize) -> f64 {
    let mut sum = 0.0;
    let mut amplitude = 1.0;
    let mut norm = 0.0;
    let mut weight = 1.0;
    for _ in 0..octaves {
        let ridge = 1.0 - sample(noise, p).abs();
        let ridge = ridge * ridge * weight;
        weight = (ridge * 2.0).clamp(0.0, 1.0);
        sum += ridge * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        p *= 2.0;
    }
    sum / norm
}

/// SplitMix64 finalizer: a fast, stable hash for deterministic placement.
pub fn hash_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub fn catmull_rom(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    ((a * t + b) * t + c) * t + p1
}
