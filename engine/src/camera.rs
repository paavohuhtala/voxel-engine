use glam::{Mat4, Vec2, Vec3};

use crate::{
    math::frustum::Frustum,
    voxels::coord::{ChunkPos, WorldPosF},
};

/// Vertical field of view, about 58.3°.
/// The projection used to be created with `45.0` as the field of view, which glam reads as radians.
/// The projection only depends on `tan(fov / 2)`, which repeats every π, so that is the same as 45 − 14π radians.
pub const DEFAULT_FOV_Y_RADIANS: f32 = 45.0 - 14.0 * std::f32::consts::PI;

#[derive(Debug, Clone)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y_radians: f32,

    pub projection_matrix: Mat4,
    pub view_matrix: Mat4,
    pub view_projection_matrix: Mat4,
    pub view_projection_inverse_matrix: Mat4,
    pub frustum: Frustum,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            eye: Vec3::new(0.0, 0.0, 0.0),
            target: Vec3::new(0.0, 0.0, -1.0),
            up: Vec3::Y,
            fov_y_radians: DEFAULT_FOV_Y_RADIANS,
            projection_matrix: Mat4::IDENTITY,
            view_matrix: Mat4::IDENTITY,
            view_projection_matrix: Mat4::IDENTITY,
            view_projection_inverse_matrix: Mat4::IDENTITY,
            frustum: Frustum::default(),
        }
    }
}

// These impls could be moved to renderer, but in theory we might want to build game logic
// that depends on a player's view as well.
impl Camera {
    pub fn new(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        Self {
            eye,
            target,
            up,
            ..Default::default()
        }
    }

    pub fn update_matrices(&mut self, resolution: Vec2) {
        self.view_matrix = self.get_view_matrix();
        self.projection_matrix = self.get_projection_matrix(resolution);
        self.view_projection_matrix = self.projection_matrix * self.view_matrix;
        self.view_projection_inverse_matrix = self.view_projection_matrix.inverse();
        self.frustum = Frustum::from_inverse_view_projection(&self.view_projection_inverse_matrix);
    }

    pub fn get_current_chunk(&self) -> ChunkPos {
        WorldPosF(self.eye).to_chunk_pos()
    }

    fn get_projection_matrix(&self, resolution: Vec2) -> Mat4 {
        glam::camera::lh::proj::directx::perspective_infinite_reverse(
            self.fov_y_radians,
            resolution.x / resolution.y,
            0.1,
        )
    }

    fn get_view_matrix(&self) -> Mat4 {
        glam::camera::lh::view::look_at_mat4(self.eye, self.target, self.up)
    }
}
