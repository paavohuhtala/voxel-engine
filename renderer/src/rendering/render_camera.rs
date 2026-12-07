use bitfield_struct::bitfield;
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, IVec4, Mat4, Quat, UVec4, Vec2, Vec3, Vec4};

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
    // All matrices are camera-relative, the jittered ones are used for rendering
    view_projection_matrix: Mat4,
    view_projection_inverse_matrix: Mat4,
    unjittered_view_projection_matrix: Mat4,
    previous_unjittered_view_projection_matrix: Mat4,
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
    pub enable_taa: bool,
    pub freeze_taa_jitter: bool,
    resolution: Resolution,
    frame_index: u32,
    previous_frame_view: Option<CameraRelativeView>,
    pub uniform_buffer: GpuBuffer<CameraUniform>,
}

impl RenderCamera {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, resolution: Resolution) -> Self {
        let camera = Camera::default();

        let sun_direction = Quat::from_rotation_x(-0.5)
            .mul_vec3(Vec3::new(0.0, 1.0, 0.0))
            .normalize();

        let camera_relative_view = CameraRelativeView::new(&camera, Vec2::ZERO);
        let camera_uniform = CameraUniform {
            view_projection_matrix: camera_relative_view.view_projection_matrix,
            view_projection_inverse_matrix: camera_relative_view.view_projection_inverse_matrix,
            unjittered_view_projection_matrix: camera_relative_view
                .unjittered_view_projection_matrix,
            previous_unjittered_view_projection_matrix: camera_relative_view
                .unjittered_view_projection_matrix,
            camera_chunk: camera_relative_view.camera_chunk.extend(0),
            camera_offset_in_chunk: camera_relative_view.camera_offset_in_chunk.extend(0.0),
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
            frame_index: 0,
            previous_frame_view: None,
            uniform_buffer,
            sun_direction: Quat::from_rotation_x(-0.5)
                .mul_vec3(Vec3::new(0.0, 1.0, 0.0))
                .normalize(),
            enable_ao: true,
            show_face_colors: false,
            fog: FogSettings::default(),
            enable_taa: true,
            freeze_taa_jitter: false,
        }
    }

    /// Sets both previous and current camera to the same value (no interpolation).
    /// Use when teleporting or initializing.
    pub fn set_camera_immediate(&mut self, camera: &Camera) {
        self.camera.set_immediate(camera.clone());
        self.interpolated_camera = camera.clone();
        self.previous_frame_view = None;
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
        if !self.freeze_taa_jitter {
            self.frame_index = self.frame_index.wrapping_add(1);
        }
        let jitter = if self.enable_taa {
            self.jitter_ndc()
        } else {
            Vec2::ZERO
        };
        let camera_relative_view = CameraRelativeView::new(&self.interpolated_camera, jitter);
        let previous_unjittered_view_projection_matrix = match &self.previous_frame_view {
            Some(previous) => {
                previous.unjittered_view_projection_relative_to(&camera_relative_view)
            }
            None => camera_relative_view.unjittered_view_projection_matrix,
        };

        self.camera_relative_frustum = camera_relative_view.frustum;
        self.uniform_buffer.write_data(&CameraUniform {
            view_projection_matrix: camera_relative_view.view_projection_matrix,
            view_projection_inverse_matrix: camera_relative_view.view_projection_inverse_matrix,
            unjittered_view_projection_matrix: camera_relative_view
                .unjittered_view_projection_matrix,
            previous_unjittered_view_projection_matrix,
            camera_chunk: camera_relative_view.camera_chunk.extend(0),
            camera_offset_in_chunk: camera_relative_view.camera_offset_in_chunk.extend(0.0),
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
        self.previous_frame_view = Some(camera_relative_view);
    }

    /// Subpixel offset from a Halton(2, 3) sequence, in NDC units
    fn jitter_ndc(&self) -> Vec2 {
        let sample_index = self.frame_index % TAA_JITTER_SAMPLE_COUNT + 1;
        let jitter_pixels = Vec2::new(halton(sample_index, 2), halton(sample_index, 3)) - 0.5;
        jitter_pixels * 2.0 / self.resolution.to_vec2()
    }

    pub fn toggle_ao(&mut self) {
        self.enable_ao = !self.enable_ao;
    }

    pub fn toggle_face_colors(&mut self) {
        self.show_face_colors = !self.show_face_colors;
    }
}

const TAA_JITTER_SAMPLE_COUNT: u32 = 8;

fn halton(mut index: u32, base: u32) -> f32 {
    let mut fraction = 1.0;
    let mut result = 0.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

/// View with the camera at the origin, so GPU positions stay precise far from the world origin.
struct CameraRelativeView {
    view_projection_matrix: Mat4,
    view_projection_inverse_matrix: Mat4,
    unjittered_view_projection_matrix: Mat4,
    frustum: Frustum,
    camera_chunk: IVec3,
    camera_offset_in_chunk: Vec3,
}

impl CameraRelativeView {
    fn new(camera: &Camera, jitter_ndc: Vec2) -> Self {
        let rotation = Mat4::from_mat3(glam::camera::lh::view::look_to_mat3(
            camera.target - camera.eye,
            camera.up,
        ));
        let unjittered_view_projection_matrix = camera.projection_matrix * rotation;

        let mut jittered_projection_matrix = camera.projection_matrix;
        jittered_projection_matrix.z_axis.x += jitter_ndc.x;
        jittered_projection_matrix.z_axis.y += jitter_ndc.y;
        let view_projection_matrix = jittered_projection_matrix * rotation;

        let camera_chunk = WorldPosF(camera.eye).to_chunk_pos();

        Self {
            view_projection_matrix,
            view_projection_inverse_matrix: view_projection_matrix.inverse(),
            unjittered_view_projection_matrix,
            frustum: Frustum::from_inverse_view_projection(
                &unjittered_view_projection_matrix.inverse(),
            ),
            camera_chunk: camera_chunk.0,
            camera_offset_in_chunk: camera.eye - camera_chunk.origin().0.as_vec3(),
        }
    }

    /// This view's unjittered view projection, for positions relative to `current`'s camera
    fn unjittered_view_projection_relative_to(&self, current: &CameraRelativeView) -> Mat4 {
        let chunk_delta = (current.camera_chunk - self.camera_chunk) * CHUNK_SIZE as i32;
        let camera_delta =
            chunk_delta.as_vec3() + current.camera_offset_in_chunk - self.camera_offset_in_chunk;
        self.unjittered_view_projection_matrix * Mat4::from_translation(camera_delta)
    }
}
