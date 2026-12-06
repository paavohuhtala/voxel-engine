use crate::{
    camera::Camera,
    game_loop::GameLoopTime,
    gameplay::fly_camera::{FlyCamera, FlyCameraInput},
    math::spline::{Interpolation, Key, Spline},
};
use glam::Vec3;

#[allow(unused)]
enum CameraMode {
    /// Free flight controlled by keyboard and mouse.
    Fly(FlyCamera),
    Rotate,
    /// Follows `camera_path` while `should_move_camera` is set.
    Path,
}

pub struct Player {
    pub camera: Camera,
    pub is_local: bool,

    pub camera_progress: f32,
    pub camera_angle: f32,
    camera_path: Spline<Vec3>,
    camera_mode: CameraMode,
    pub should_move_camera: bool,
}

impl Player {
    pub fn new() -> Self {
        let camera = Camera::new(
            Vec3::new(0.0, 132.0, 0.0),
            Vec3::new(0.0, 100.0, 64.0),
            Vec3::Y,
        );

        let fly_camera = FlyCamera::from_camera(&camera);

        let camera_path = Spline::from_vec(vec![
            (Key::new(0.0, Vec3::new(0.0, 32.0, 0.0), Interpolation::Linear)),
            (Key::new(
                0.5,
                Vec3::new(200.0, 35.0, 8000.0),
                Interpolation::CatmullRom,
            )),
            (Key::new(
                0.9,
                Vec3::new(4000.0, 40.0, 900.0),
                Interpolation::CatmullRom,
            )),
            (Key::new(1.0, Vec3::new(2500.0, 32.0, -50.0), Interpolation::Linear)),
        ]);

        Player {
            camera,
            is_local: true,
            camera_path,
            camera_progress: 0.0,
            camera_angle: 0.0,
            camera_mode: CameraMode::Fly(fly_camera),
            should_move_camera: false,
        }
    }

    /// Switches between flying freely and following the camera path. Flying starts from the current view.
    pub fn toggle_camera_path(&mut self) {
        self.camera_mode = match self.camera_mode {
            CameraMode::Fly(_) => {
                self.should_move_camera = true;
                CameraMode::Path
            }
            CameraMode::Path | CameraMode::Rotate => {
                self.should_move_camera = false;
                CameraMode::Fly(FlyCamera::from_camera(&self.camera))
            }
        };
    }

    pub fn update(&mut self, time: &GameLoopTime, fly_input: &FlyCameraInput) {
        if self.should_move_camera {
            match self.camera_mode {
                CameraMode::Path => {
                    self.camera_progress =
                        (self.camera_progress + time.delta_time_s as f32 * 0.01).min(1.0);
                }
                CameraMode::Rotate => {
                    self.camera_angle += time.delta_time_s as f32 * 0.5;
                }
                CameraMode::Fly(_) => {}
            }
        }

        let (eye, target) = match &mut self.camera_mode {
            CameraMode::Fly(fly_camera) => {
                fly_camera.update(fly_input, time.delta_time_s as f32);
                fly_camera.apply(&mut self.camera);
                return;
            }
            CameraMode::Path => {
                self.camera_mode = CameraMode::Path;
                let eye = self
                    .camera_path
                    .clamped_sample(self.camera_progress)
                    .unwrap()
                    + Vec3::new(0.0, 100.0, 0.0);
                let target = self
                    .camera_path
                    .clamped_sample((self.camera_progress + 0.05).min(1.0))
                    .unwrap();

                (eye, target)
            }
            CameraMode::Rotate => {
                self.camera_mode = CameraMode::Rotate;

                let radius = 32.0;
                self.camera.eye = Vec3::new(
                    self.camera_angle.sin() * radius,
                    32.0,
                    self.camera_angle.cos() * radius,
                );
                let target = Vec3::new(0.0, 0.0, 0.0);
                (self.camera.eye, target)
            }
        };

        self.camera.eye = eye;
        self.camera.target = target;
    }

    pub fn before_render(&mut self, resolution: glam::Vec2) {
        self.camera.update_matrices(resolution);
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}
