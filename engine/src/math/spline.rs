use std::ops::{Add, Div, Mul, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
    Linear,
    /// Needs a key before and after the segment; sampling such a segment without them yields `None`.
    CatmullRom,
}

#[derive(Debug, Clone, Copy)]
pub struct Key<V> {
    pub t: f32,
    pub value: V,
    pub interpolation: Interpolation,
}

impl<V> Key<V> {
    pub fn new(t: f32, value: V, interpolation: Interpolation) -> Self {
        Self {
            t,
            value,
            interpolation,
        }
    }
}

pub trait SplineValue:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<f32, Output = Self> + Div<f32, Output = Self>
{
}

impl<V> SplineValue for V where
    V: Copy + Add<Output = V> + Sub<Output = V> + Mul<f32, Output = V> + Div<f32, Output = V>
{
}

#[derive(Debug, Clone)]
pub struct Spline<V> {
    keys: Vec<Key<V>>,
}

impl<V: SplineValue> Spline<V> {
    /// Creates a spline from keys, sorting them by `t`.
    pub fn from_vec(mut keys: Vec<Key<V>>) -> Self {
        keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        Self { keys }
    }

    /// Samples the spline at `t`. Returns `None` outside the key range, or on a Catmull-Rom
    /// segment that lacks its surrounding keys.
    pub fn sample(&self, t: f32) -> Option<V> {
        let i = self.lower_key_index(t)?;
        let k0 = &self.keys[i];
        let k1 = &self.keys[i + 1];
        let nt = (t - k0.t) / (k1.t - k0.t);

        match k0.interpolation {
            Interpolation::Linear => Some(k0.value + (k1.value - k0.value) * nt),
            Interpolation::CatmullRom => {
                if i == 0 || i + 2 >= self.keys.len() {
                    return None;
                }
                let before = &self.keys[i - 1];
                let after = &self.keys[i + 2];
                Some(cubic_hermite(nt, before, k0, k1, after))
            }
        }
    }

    /// Like [`Spline::sample`], but returns the first or last key's value when `t` is outside the
    /// key range.
    pub fn clamped_sample(&self, t: f32) -> Option<V> {
        let first = self.keys.first()?;
        let last = self.keys.last()?;
        if t <= first.t {
            Some(first.value)
        } else if t >= last.t {
            Some(last.value)
        } else {
            self.sample(t)
        }
    }

    /// Index of the key that starts the segment containing `t`.
    fn lower_key_index(&self, t: f32) -> Option<usize> {
        let len = self.keys.len();
        if len < 2 {
            return None;
        }
        match self.keys.binary_search_by(|key| key.t.total_cmp(&t)) {
            Ok(i) if i == len - 1 => None,
            Ok(i) => Some(i),
            Err(0) => None,
            Err(i) if i >= len => None,
            Err(i) => Some(i - 1),
        }
    }
}

/// Cubic Hermite interpolation between `a` and `b`, with Catmull-Rom tangents from the
/// neighboring keys `x` and `y` (scaled for non-uniform key spacing).
fn cubic_hermite<V: SplineValue>(t: f32, x: &Key<V>, a: &Key<V>, b: &Key<V>, y: &Key<V>) -> V {
    let t2 = t * t;
    let t3 = t2 * t;

    let m0 = (b.value - x.value) / (b.t - x.t) * (b.t - a.t);
    let m1 = (y.value - a.value) / (y.t - a.t) * (b.t - a.t);

    a.value * (2.0 * t3 - 3.0 * t2 + 1.0)
        + m0 * (t3 - 2.0 * t2 + t)
        + b.value * (3.0 * t2 - 2.0 * t3)
        + m1 * (t3 - t2)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn test_spline() -> Spline<Vec3> {
        Spline::from_vec(vec![
            Key::new(0.0, Vec3::new(0.0, 32.0, 0.0), Interpolation::Linear),
            Key::new(
                0.5,
                Vec3::new(200.0, 35.0, 8000.0),
                Interpolation::CatmullRom,
            ),
            Key::new(
                0.9,
                Vec3::new(4000.0, 40.0, 900.0),
                Interpolation::CatmullRom,
            ),
            Key::new(1.0, Vec3::new(2500.0, 32.0, -50.0), Interpolation::Linear),
        ])
    }

    #[test]
    fn linear_segment_interpolates_linearly() {
        let spline = test_spline();
        let mid = spline.sample(0.25).unwrap();
        assert!(mid.abs_diff_eq(Vec3::new(100.0, 33.5, 4000.0), 1e-3));
    }

    #[test]
    fn catmull_rom_passes_through_keys() {
        let spline = test_spline();
        assert!(
            spline
                .sample(0.5)
                .unwrap()
                .abs_diff_eq(Vec3::new(200.0, 35.0, 8000.0), 1e-3)
        );
        // 0.9 starts the last segment, whose Catmull-Rom has no key after it.
        assert_eq!(spline.sample(0.9), None);
    }

    #[test]
    fn clamped_sample_clamps_outside_range() {
        let spline = test_spline();
        assert_eq!(spline.clamped_sample(-1.0), Some(Vec3::new(0.0, 32.0, 0.0)));
        assert_eq!(
            spline.clamped_sample(2.0),
            Some(Vec3::new(2500.0, 32.0, -50.0))
        );
        assert_eq!(
            spline.clamped_sample(1.0),
            Some(Vec3::new(2500.0, 32.0, -50.0))
        );
        // Unsampleable Catmull-Rom segment inside the range is not clamped.
        assert_eq!(spline.clamped_sample(0.95), None);
    }
}
