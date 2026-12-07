use engine::camera::Camera;
use glam::{Quat, Vec3};

pub trait Mixable: Clone {
    fn mix(&self, other: &Self, factor: f64) -> Self;
}

impl Mixable for Vec3 {
    fn mix(&self, other: &Self, factor: f64) -> Self {
        // Unlike lerp, returns self exactly when self == other, so a still camera doesn't jitter by an ulp
        self.lerp_monotonic(*other, factor as f32)
    }
}

impl Mixable for f32 {
    fn mix(&self, other: &Self, factor: f64) -> Self {
        self + (other - self) * factor as f32
    }
}

impl Mixable for Quat {
    fn mix(&self, other: &Self, factor: f64) -> Self {
        self.slerp(*other, factor as f32)
    }
}

impl Mixable for Camera {
    fn mix(&self, other: &Self, factor: f64) -> Self {
        Self {
            eye: self.eye.mix(&other.eye, factor),
            target: self.target.mix(&other.target, factor),
            up: self.up.mix(&other.up, factor),
            fov_y_radians: self.fov_y_radians.mix(&other.fov_y_radians, factor),
            ..Default::default()
        }
    }
}

pub struct Interpolated<T> {
    pub previous: T,
    pub current: T,
}

impl<T: Mixable> Interpolated<T> {
    pub fn new(initial: T) -> Self {
        Self {
            previous: initial.clone(),
            current: initial,
        }
    }

    pub fn get(&self, factor: f64) -> T {
        self.previous.mix(&self.current, factor)
    }

    pub fn set(&mut self, new: T) {
        self.previous = self.current.clone();
        self.current = new;
    }

    /// Sets both previous and current to the new value.
    /// Should be used for teleporting and other instant changes.
    pub fn set_immediate(&mut self, new: T) {
        self.previous = new.clone();
        self.current = new;
    }
}
