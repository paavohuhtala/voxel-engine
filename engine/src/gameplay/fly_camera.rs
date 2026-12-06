use glam::{Vec2, Vec3};

use crate::camera::Camera;

/// Input for the fly camera, gathered between fixed updates.
#[derive(Debug, Default, Clone, Copy)]
pub struct FlyCameraInput {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub fast: bool,
    /// Mouse movement since the last update, in raw mouse units. Positive y is down.
    pub look_delta: Vec2,
}

/// A free-flying camera: forward and back follow the view direction, including pitch.
/// Strafing stays horizontal, and up and down move along the world Y axis.
#[derive(Debug, Clone, Copy)]
pub struct FlyCamera {
    pub position: Vec3,
    /// Rotation around the Y axis in radians. 0 looks towards +Z.
    pub yaw: f32,
    /// Rotation up from the horizon in radians.
    pub pitch: f32,
}

impl FlyCamera {
    /// Blocks per second.
    const SPEED: f32 = 32.0;
    const FAST_MULTIPLIER: f32 = 8.0;
    /// Radians per raw mouse unit.
    const LOOK_SENSITIVITY: f32 = 0.002;
    const MAX_PITCH: f32 = 89.0 * std::f32::consts::PI / 180.0;

    pub fn from_camera(camera: &Camera) -> Self {
        let direction = (camera.target - camera.eye).normalize_or(Vec3::Z);
        FlyCamera {
            position: camera.eye,
            yaw: direction.x.atan2(direction.z),
            pitch: direction.y.clamp(-1.0, 1.0).asin(),
        }
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        )
    }

    pub fn update(&mut self, input: &FlyCameraInput, delta_time_s: f32) {
        self.yaw += input.look_delta.x * Self::LOOK_SENSITIVITY;
        self.pitch = (self.pitch - input.look_delta.y * Self::LOOK_SENSITIVITY)
            .clamp(-Self::MAX_PITCH, Self::MAX_PITCH);

        let forward = self.forward();
        let right = Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let axis = |positive: bool, negative: bool| positive as i32 as f32 - negative as i32 as f32;
        let planar = (forward * axis(input.forward, input.back)
            + right * axis(input.right, input.left))
        .normalize_or_zero();
        let direction = planar + Vec3::Y * axis(input.up, input.down);

        let speed = if input.fast {
            Self::SPEED * Self::FAST_MULTIPLIER
        } else {
            Self::SPEED
        };
        self.position += direction * speed * delta_time_s;
    }

    pub fn apply(&self, camera: &mut Camera) {
        camera.eye = self.position;
        camera.target = self.position + self.forward();
        camera.up = Vec3::Y;
    }
}
