use bitfield_struct::bitfield;
use bytemuck::{Pod, Zeroable};
use glam::{IVec4, Mat4, Quat, UVec4, Vec3, Vec4};

use engine::{
    camera::Camera,
    game_loop::GameLoopTime,
    limits::VIEW_DISTANCE,
    math::frustum::Frustum,
    voxels::{chunk::CHUNK_SIZE, coord::WorldPosF},
};

use crate::{
    interpolated::Interpolated,
    rendering::{
        memory::typed_buffer::GpuBuffer,
        resolution::{PhysicalSizeExt, Resolution},
    },
};

#[bitfield(u32)]
struct CameraDebugFlags {
    #[bits(1)]
    pub enable_ao: bool,
    #[bits(1)]
    pub show_face_colors: bool,
    #[bits(30)]
    pub _reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Zeroable, Pod)]
pub struct CameraUniform {
    camera_relative_view_projection_matrix: Mat4,
    camera_relative_view_projection_inverse_matrix: Mat4,
    // w is unused in all vectors, included for alignment
    camera_chunk: IVec4,
    camera_offset_in_chunk: Vec4,
    sun_direction: Vec4,
    debug_flags: UVec4,
    fog: FogUniform,
}

#[repr(C)]
#[derive(Copy, Clone, Zeroable, Pod)]
struct FogUniform {
    start_distance: f32,
    end_distance: f32,
    _padding: [f32; 2],
}

#[derive(Debug, Clone, Copy)]
pub struct FogSettings {
    pub start_distance: f32,
    pub end_distance: f32,
}

impl FogSettings {
    pub const MAX_DISTANCE: f32 = ((VIEW_DISTANCE - 1) * CHUNK_SIZE as i32) as f32;

    fn to_uniform(self) -> FogUniform {
        FogUniform {
            start_distance: self.start_distance,
            end_distance: self.end_distance,
            _padding: [0.0; 2],
        }
    }
}

impl Default for FogSettings {
    fn default() -> Self {
        Self {
            start_distance: Self::MAX_DISTANCE * 0.4,
            end_distance: Self::MAX_DISTANCE,
        }
    }
}

pub struct RenderCamera {
    camera: Interpolated<Camera>,
    pub interpolated_camera: Camera,
    pub camera_relative_frustum: Frustum,
    pub sun_direction: Vec3,
    pub enable_ao: bool,
    pub show_face_colors: bool,
    pub fog: FogSettings,
    resolution: Resolution,
    pub uniform_buffer: GpuBuffer<CameraUniform>,
}

impl RenderCamera {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, resolution: Resolution) -> Self {
        let camera = Camera::default();

        let sun_direction = Quat::from_rotation_x(-0.5)
            .mul_vec3(Vec3::new(0.0, 1.0, 0.0))
            .normalize();

        let camera_relative_view = CameraRelativeView::new(&camera);
        let camera_uniform = CameraUniform {
            camera_relative_view_projection_matrix: camera_relative_view.view_projection_matrix,
            camera_relative_view_projection_inverse_matrix: camera_relative_view
                .view_projection_inverse_matrix,
            camera_chunk: camera_relative_view.camera_chunk,
            camera_offset_in_chunk: camera_relative_view.camera_offset_in_chunk,
            sun_direction: sun_direction.extend(1.0),
            debug_flags: UVec4::new(CameraDebugFlags::new().with_enable_ao(true).into(), 0, 0, 0),
            fog: FogSettings::default().to_uniform(),
        };

        let uniform_buffer = GpuBuffer::new_with_data(
            device,
            queue,
            "Camera uniform buffer",
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            &camera_uniform,
        );

        Self {
            camera: Interpolated::new(camera.clone()),
            interpolated_camera: camera,
            camera_relative_frustum: camera_relative_view.frustum,
            resolution,
            uniform_buffer,
            sun_direction: Quat::from_rotation_x(-0.5)
                .mul_vec3(Vec3::new(0.0, 1.0, 0.0))
                .normalize(),
            enable_ao: true,
            show_face_colors: false,
            fog: FogSettings::default(),
        }
    }

    /// Sets both previous and current camera to the same value (no interpolation).
    /// Use when teleporting or initializing.
    pub fn set_camera_immediate(&mut self, camera: &Camera) {
        self.camera.set_immediate(camera.clone());
        self.interpolated_camera = camera.clone();
        // TODO: This is probably not necessary, assuming the camera we receive already has up-to-date matrices.
        self.interpolated_camera
            .update_matrices(self.resolution.to_vec2());
        self.update_uniform_buffer();
    }

    /// Updates the camera for interpolation.
    /// Internally shifts the current state to previous before setting the new current.
    pub fn set_camera(&mut self, camera: &Camera, time: &GameLoopTime) {
        self.camera.set(camera.clone());
        self.interpolated_camera = self.camera.get(time.blending_factor);
        self.interpolated_camera
            .update_matrices(self.resolution.to_vec2());
        self.update_uniform_buffer();
    }

    pub fn eye(&self, blending_factor: f32) -> Vec3 {
        self.camera
            .previous
            .eye
            .lerp(self.camera.current.eye, blending_factor)
    }

    pub fn resize(&mut self, resolution: Resolution) {
        self.resolution = resolution;
    }

    pub fn view_projection(&self) -> &Mat4 {
        &self.camera.current.view_projection_matrix
    }

    pub fn inverse_view_projection(&self) -> &Mat4 {
        &self.camera.current.view_projection_inverse_matrix
    }

    fn update_uniform_buffer(&mut self) {
        let camera_relative_view = CameraRelativeView::new(&self.interpolated_camera);
        self.camera_relative_frustum = camera_relative_view.frustum;
        self.uniform_buffer.write_data(&CameraUniform {
            camera_relative_view_projection_matrix: camera_relative_view.view_projection_matrix,
            camera_relative_view_projection_inverse_matrix: camera_relative_view
                .view_projection_inverse_matrix,
            camera_chunk: camera_relative_view.camera_chunk,
            camera_offset_in_chunk: camera_relative_view.camera_offset_in_chunk,
            sun_direction: self.sun_direction.extend(0.0),
            debug_flags: UVec4::new(
                CameraDebugFlags::new()
                    .with_enable_ao(self.enable_ao)
                    .with_show_face_colors(self.show_face_colors)
                    .into(),
                0,
                0,
                0,
            ),
            fog: self.fog.to_uniform(),
        });
    }

    pub fn toggle_ao(&mut self) {
        self.enable_ao = !self.enable_ao;
    }

    pub fn toggle_face_colors(&mut self) {
        self.show_face_colors = !self.show_face_colors;
    }
}

/// View with the camera at the origin, so GPU positions stay precise far from the world origin.
struct CameraRelativeView {
    view_projection_matrix: Mat4,
    view_projection_inverse_matrix: Mat4,
    frustum: Frustum,
    camera_chunk: IVec4,
    camera_offset_in_chunk: Vec4,
}

impl CameraRelativeView {
    fn new(camera: &Camera) -> Self {
        let rotation = glam::camera::lh::view::look_to_mat3(camera.target - camera.eye, camera.up);
        let view_projection_matrix = camera.projection_matrix * Mat4::from_mat3(rotation);
        let view_projection_inverse_matrix = view_projection_matrix.inverse();
        let camera_chunk = WorldPosF(camera.eye).to_chunk_pos();
        let camera_offset_in_chunk = camera.eye - camera_chunk.origin().0.as_vec3();

        Self {
            view_projection_matrix,
            view_projection_inverse_matrix,
            frustum: Frustum::from_inverse_view_projection(&view_projection_inverse_matrix),
            camera_chunk: camera_chunk.0.extend(0),
            camera_offset_in_chunk: camera_offset_in_chunk.extend(0.0),
        }
    }
}
