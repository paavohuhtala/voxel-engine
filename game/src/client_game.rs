use std::{sync::Arc, time::Instant};

use anyhow::Context;
use egui_wgpu::ScreenDescriptor;
use glam::Vec2;
use renderer::{
    renderer::Renderer,
    rendering::resolution::{PhysicalSizeExt, Resolution},
};
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, MouseButton},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window},
};

use engine::{
    config::config_manager::ConfigManager,
    game_loop::{Game, GameLoopTime},
    gameplay::fly_camera::FlyCameraInput,
};

use crate::{
    benchmark::{Benchmark, GraphicsInfo},
    client_types::ClientEngineContext,
    config::ClientConfig,
    egui::{
        chunk_inspector::{ChunkInspectorState, draw_chunk_inspector_ui},
        egui_instance::EguiInstance,
        render_settings::draw_render_settings_ui,
        timeline::draw_timeline,
        world_stats::draw_world_stats_ui,
    },
    fps_counter::FpsCounter,
};

pub struct ClientGame {
    should_exit: bool,
    pub renderer: Option<Renderer>,
    pub egui: Option<EguiInstance>,
    pub ctx: ClientEngineContext,
    client_config: ConfigManager<ClientConfig>,
    fps_counter: FpsCounter,
    chunk_inspector: ChunkInspectorState,
    benchmark: Option<Benchmark>,
    window: Option<Arc<Window>>,
    fly_input: FlyCameraInput,
    /// Whether mouse movement turns the camera (while the right mouse button is held).
    mouse_look: bool,
}

impl Game for ClientGame {
    fn before_update(&mut self) {
        if let Some(egui_renderer) = &mut self.egui {
            egui_renderer.begin_frame();
        }
        self.fps_counter.tick();
    }

    #[profiling::function]
    fn update(&mut self, time: &GameLoopTime) -> anyhow::Result<()> {
        // TODO: Re-enable physics when we start using it for something
        // self.ctx.physics.update(time.delta_time_s as f32);
        if let Some(benchmark) = &mut self.benchmark {
            benchmark.update_camera(time.delta_time_s, &mut self.ctx.player.camera);
        } else {
            self.ctx.player.update(time, &self.fly_input);
            self.fly_input.look_delta = Vec2::ZERO;
        }

        Ok(())
    }

    fn before_render(&mut self, time: &GameLoopTime) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };

        let resolution = renderer.resolution();
        self.ctx.player.before_render(resolution.to_vec2());
        renderer.set_camera(&self.ctx.player.camera, time);

        if let Some(world) = &mut self.ctx.world {
            *world.chunk_loader.camera.write().unwrap() =
                renderer.world_renderer.camera.interpolated_camera.clone();

            // We probably shouldn't do this every frame, but it's fine for now
            world.chunk_loader.notify_camera_moved();
        }
    }

    #[profiling::function]
    fn render(&mut self, time: &GameLoopTime) -> anyhow::Result<()> {
        self.draw_egui();

        let Some(renderer) = &mut self.renderer else {
            return Ok(());
        };

        if let Some(world) = &self.ctx.world {
            let sync_start = Instant::now();
            renderer.world_renderer.sync_with_world(world);
            if let Some(benchmark) = &mut self.benchmark {
                benchmark.on_frame(
                    sync_start.elapsed(),
                    renderer.last_surface_wait,
                    world,
                    &renderer.world_renderer,
                );
                if benchmark.is_finished() {
                    self.should_exit = true;
                }
            }
        }

        let egui_renderer = &mut self.egui;

        renderer.render(
            time,
            Some(
                |encoder: &mut egui_wgpu::wgpu::CommandEncoder,
                 view: &egui_wgpu::wgpu::TextureView,
                 descriptor: renderer::renderer::ScreenDescriptor| {
                    if let Some(egui_instance) = egui_renderer {
                        egui_instance.end_frame_and_draw(
                            encoder,
                            view,
                            ScreenDescriptor {
                                size_in_pixels: descriptor.size_in_pixels,
                                pixels_per_point: descriptor.pixels_per_point,
                            },
                        );
                    }
                },
            ),
        )?;

        Ok(())
    }
}

impl ClientGame {
    pub fn new(
        engine_context: ClientEngineContext,
        client_config: ConfigManager<ClientConfig>,
        benchmark: Option<Benchmark>,
    ) -> Self {
        let mut ctx = engine_context;
        if let Some(benchmark) = &benchmark {
            benchmark.apply_camera(&mut ctx.player.camera);
        }

        ClientGame {
            should_exit: false,
            renderer: None,
            egui: None,
            ctx,
            client_config,
            fps_counter: FpsCounter::new(),
            chunk_inspector: ChunkInspectorState::default(),
            benchmark,
            window: None,
            fly_input: FlyCameraInput::default(),
            mouse_look: false,
        }
    }

    pub fn is_benchmark(&self) -> bool {
        self.benchmark.is_some()
    }

    pub fn should_exit(&self) -> bool {
        self.should_exit
    }

    fn draw_egui(&mut self) {
        let player = &mut self.ctx.player;
        let Some(egui_renderer) = &mut self.egui else {
            return;
        };

        self.fps_counter.draw_ui(egui_renderer.ctx());
        draw_timeline(player, egui_renderer.ctx());

        if let Some(world) = &self.ctx.world {
            draw_world_stats_ui(
                &self.renderer.as_ref().unwrap().world_renderer,
                world,
                egui_renderer.ctx(),
            );

            if let Some(renderer) = &mut self.renderer {
                draw_render_settings_ui(
                    &mut renderer.world_renderer.camera.fog,
                    egui_renderer.ctx(),
                );

                let resolution = renderer.resolution();
                draw_chunk_inspector_ui(
                    &mut self.chunk_inspector,
                    &mut renderer.world_renderer,
                    world,
                    egui_renderer.ctx(),
                    resolution,
                );
            }
        }
    }

    pub fn on_resumed(&mut self, window: Arc<Window>) {
        let mut renderer = pollster::block_on(Renderer::new(
            window.clone(),
            self.ctx.block_database.clone(),
            self.is_benchmark(),
        ))
        .context("Failed to create the renderer")
        .unwrap();

        // The debug UI isn't used during benchmarks and would add its own cost to every frame.
        if !self.is_benchmark() {
            let egui_renderer = EguiInstance::new(
                window.clone(),
                &renderer.device,
                &renderer.queue,
                renderer.surface_format(),
            );
            self.egui = Some(egui_renderer);
        }

        renderer.set_camera_immediate(&self.ctx.player.camera);
        if let Some(benchmark) = &mut self.benchmark {
            benchmark.set_graphics_info(GraphicsInfo {
                adapter: renderer.adapter_name.clone(),
                backend: format!("{:?}", renderer.backend),
                present_mode: format!("{:?}", renderer.present_mode),
            });
        }

        // renderer.world_renderer.create_all_chunks(&self.ctx.world);

        self.renderer = Some(renderer);
        self.window = Some(window);
    }

    pub fn on_window_resized(&mut self, size: Resolution) {
        if !self.is_benchmark() {
            self.client_config.update_and_save(|config| {
                config.window_size = Some((size.width, size.height));
            });
        }
        self.ctx.player.camera.update_matrices(size.to_vec2());
        self.renderer
            .as_mut()
            .unwrap()
            .set_camera_immediate(&self.ctx.player.camera);
        self.renderer.as_mut().unwrap().resize(size);
    }

    pub fn on_window_moved(&mut self, position: PhysicalPosition<i32>) {
        if self.is_benchmark() || self.renderer.as_ref().unwrap().is_minimized() {
            return;
        }
        self.client_config.update_and_save(|config| {
            config.window_position = Some((position.x, position.y));
        });
    }

    pub fn on_key_event(&mut self, key_event: &KeyEvent) {
        let KeyEvent {
            physical_key: PhysicalKey::Code(code),
            state: key_state,
            ..
        } = key_event
        else {
            return;
        };

        let pressed = *key_state == ElementState::Pressed;
        let input = &mut self.fly_input;
        match code {
            KeyCode::KeyW => input.forward = pressed,
            KeyCode::KeyS => input.back = pressed,
            KeyCode::KeyA => input.left = pressed,
            KeyCode::KeyD => input.right = pressed,
            KeyCode::Space => input.up = pressed,
            KeyCode::ControlLeft | KeyCode::ControlRight => input.down = pressed,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => input.fast = pressed,
            _ => {}
        }

        match (code, key_state) {
            (KeyCode::Escape, ElementState::Pressed) => {
                self.should_exit = true;
            }
            (KeyCode::F2, ElementState::Pressed) => {
                self.renderer
                    .as_mut()
                    .unwrap()
                    .world_renderer
                    .camera
                    .toggle_ao();
            }
            (KeyCode::F3, ElementState::Pressed) => {
                self.ctx.player.toggle_camera_path();
            }
            (KeyCode::F4, ElementState::Pressed) => {
                let world_renderer = &mut self.renderer.as_mut().unwrap().world_renderer;
                world_renderer.camera.toggle_face_colors();
            }
            (KeyCode::F5, ElementState::Pressed) => {
                let world_renderer = &mut self.renderer.as_mut().unwrap().world_renderer;
                world_renderer.toggle_chunk_bounds();
            }
            _ => {}
        }
    }

    pub fn on_mouse_button(&mut self, button: MouseButton, state: ElementState) {
        if button == MouseButton::Right && !self.is_benchmark() {
            self.set_mouse_look(state == ElementState::Pressed);
        }
    }

    /// Raw mouse movement, unaffected by cursor acceleration or the window edges.
    pub fn on_mouse_motion(&mut self, delta: (f64, f64)) {
        if self.mouse_look {
            self.fly_input.look_delta += Vec2::new(delta.0 as f32, delta.1 as f32);
        }
    }

    /// Releases all held keys and the mouse, since key releases are not delivered to an unfocused window.
    pub fn on_focus_lost(&mut self) {
        self.fly_input = FlyCameraInput::default();
        self.set_mouse_look(false);
    }

    fn set_mouse_look(&mut self, enabled: bool) {
        self.mouse_look = enabled;
        let Some(window) = &self.window else {
            return;
        };
        if enabled {
            // Locking the cursor in place is not supported on every platform (including Windows).
            let _ = window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
        }
        window.set_cursor_visible(!enabled);
    }
}
