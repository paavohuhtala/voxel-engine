use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use engine::{
    assets::blocks::BlockDatabase,
    camera::Camera,
    config::config_manager::{Config, ConfigManager},
    game_loop::GameLoopTime,
};
use wgpu::{InstanceFlags, RenderPassDescriptor, wgt::CommandEncoderDescriptor};
use winit::window::Window;

#[cfg(feature = "shader-hot-reload")]
use crate::rendering::shaders::shader_watcher::ShaderWatcher;
use crate::{
    renderer_config::RendererConfig,
    rendering::{
        limits::FACE_BUFFER_SIZE_BYTES, resolution::Resolution, texture::DepthTexture,
        world_renderer::WorldRenderer,
    },
};

pub struct Renderer {
    _config: ConfigManager<RendererConfig>,
    #[cfg(feature = "shader-hot-reload")]
    shader_watcher: Option<ShaderWatcher>,
    surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    surface_config: wgpu::SurfaceConfiguration,
    depth_texture: DepthTexture,
    is_surface_configured: bool,
    window: Arc<Window>,
    pub world_renderer: WorldRenderer,
    pub enabled_features: Arc<EnabledFeatures>,
    pub adapter_name: String,
    pub backend: wgpu::Backend,
    pub present_mode: wgpu::PresentMode,
    /// Time the last frame spent acquiring and presenting the surface texture.
    /// High values mean presentation is throttling the frame rate.
    pub last_surface_wait: Duration,
}

pub struct EnabledFeatures {
    pub multi_draw_indirect_count: bool,
}

// This is essentially a copy of egui_wgpu::ScreenDescriptor to avoid adding a dependency on egui_wgpu
pub struct ScreenDescriptor {
    pub size_in_pixels: [u32; 2],
    pub pixels_per_point: f32,
}

impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        block_database: Arc<BlockDatabase>,
        force_no_vsync: bool,
    ) -> anyhow::Result<Self> {
        let config_manager =
            RendererConfig::create_manager().expect("Failed to create or load renderer config");
        let config = config_manager.get().read().unwrap().clone();

        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            // Debug and validation layers only in debug builds; they distort release and profiling measurements.
            flags: InstanceFlags::from_build_config().with_env(),
            // The backend can be overridden with WGPU_BACKEND, e.g. `vulkan` or `dx12`.
            backends: wgpu::Backends::all().with_env(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let window_clone = window.clone();
        let surface = instance.create_surface(window_clone)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await?;

        let supports_multi_draw_indirect_count = adapter
            .features()
            .contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT);

        let mut required_features = wgpu::Features::INDIRECT_FIRST_INSTANCE
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;

        if supports_multi_draw_indirect_count {
            required_features |= wgpu::Features::MULTI_DRAW_INDIRECT_COUNT;
        }

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                required_limits: wgpu::Limits {
                    max_binding_array_elements_per_shader_stage: u16::MAX as u32,
                    max_buffer_size: FACE_BUFFER_SIZE_BYTES,
                    max_storage_buffer_binding_size: FACE_BUFFER_SIZE_BYTES,
                    ..Default::default()
                },
                memory_hints: Default::default(),
                trace: wgpu::Trace::Off,
            })
            .await?;

        let surface_capabilities = surface.get_capabilities(&adapter);
        let surface_format = surface_capabilities
            .formats
            .iter()
            .find(|format| format.is_srgb())
            .copied()
            .unwrap_or(surface_capabilities.formats[0]);

        let vsync = config.enable_vsync && !force_no_vsync && !cfg!(feature = "superluminal");
        let present_mode = choose_present_mode(&surface_capabilities.present_modes, vsync);
        let adapter_info = adapter.get_info();
        log::info!(
            "Using {} ({:?}), present mode {:?}",
            adapter_info.name,
            adapter_info.backend,
            present_mode
        );

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width,
            height: size.height,
            present_mode,
            alpha_mode: surface_capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };

        let depth_texture = DepthTexture::new(
            &device,
            Resolution {
                width: size.width,
                height: size.height,
            },
            "Depth texture",
        );

        let enabled_features = Arc::new(EnabledFeatures {
            multi_draw_indirect_count: supports_multi_draw_indirect_count,
        });

        let world_renderer = WorldRenderer::new(
            &device,
            &queue,
            enabled_features.clone(),
            size,
            surface_format,
            &depth_texture,
            block_database.clone(),
        );

        #[cfg(feature = "shader-hot-reload")]
        let shader_watcher = config
            .enable_shader_hot_reload
            .then(|| {
                ShaderWatcher::new()
                    .inspect_err(|error| log::warn!("Shader hot reload disabled: {error:#}"))
                    .ok()
            })
            .flatten();

        Ok(Renderer {
            _config: config_manager,
            #[cfg(feature = "shader-hot-reload")]
            shader_watcher,
            surface,
            device,
            queue,
            surface_config,
            depth_texture,
            is_surface_configured: false,
            window,
            world_renderer,
            enabled_features,
            backend: adapter_info.backend,
            adapter_name: adapter_info.name.clone(),
            present_mode,
            last_surface_wait: Duration::ZERO,
        })
    }

    pub fn resize(&mut self, size: Resolution) {
        if size.width > 0 && size.height > 0 {
            self.surface_config.width = size.width;
            self.surface_config.height = size.height;
            self.surface.configure(&self.device, &self.surface_config);
            self.depth_texture.resize(&self.device, size);
            self.is_surface_configured = true;
            self.world_renderer.resize(size, &self.depth_texture);
        } else {
            self.is_surface_configured = false;
        }
    }

    pub fn surface_format(&self) -> wgpu::TextureFormat {
        self.surface_config.format
    }

    pub fn resolution(&self) -> Resolution {
        Resolution {
            width: self.surface_config.width,
            height: self.surface_config.height,
        }
    }

    /// Sets both previous and current camera to the same value (no interpolation).
    /// Use when teleporting or initializing.
    pub fn set_camera_immediate(&mut self, camera: &Camera) {
        self.world_renderer.set_camera_immediate(camera);
    }

    /// Updates the camera for this frame. Call once per frame after all game updates.
    pub fn set_camera(&mut self, camera: &Camera, time: &GameLoopTime) {
        self.world_renderer.set_camera(camera, time);
    }

    pub fn render(
        &mut self,
        time: &GameLoopTime,
        additional_render: Option<
            impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView, ScreenDescriptor),
        >,
    ) -> anyhow::Result<()> {
        self.window.request_redraw();

        #[cfg(feature = "shader-hot-reload")]
        if let Some(sources) = self
            .shader_watcher
            .as_ref()
            .and_then(ShaderWatcher::take_latest)
        {
            self.world_renderer.reload_shaders(&sources);
        }

        if !self.is_surface_configured {
            return Ok(());
        }

        let acquire_start = Instant::now();
        let output = self.surface.get_current_texture();
        let acquire_time = acquire_start.elapsed();
        let output = match output {
            wgpu::CurrentSurfaceTexture::Success(output)
            | wgpu::CurrentSurfaceTexture::Suboptimal(output) => output,
            wgpu::CurrentSurfaceTexture::Lost => {
                self.resize(Resolution {
                    width: self.surface_config.width,
                    height: self.surface_config.height,
                });
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded => return Ok(()),
            wgpu::CurrentSurfaceTexture::Validation => {
                anyhow::bail!("Validation error while acquiring surface texture")
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());

        {
            let _render_pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Default render pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: self.depth_texture.view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                multiview_mask: None,
                timestamp_writes: None,
            });
        }

        self.world_renderer
            .render(&mut encoder, &view, &self.depth_texture, time);

        if let Some(additional_render_fn) = additional_render {
            let descriptor = ScreenDescriptor {
                size_in_pixels: [self.surface_config.width, self.surface_config.height],
                pixels_per_point: self.window.scale_factor() as f32,
            };
            additional_render_fn(&mut encoder, &view, descriptor);
        }

        self.queue.submit([encoder.finish()]);
        let present_start = Instant::now();
        self.queue.present(output);
        self.last_surface_wait = acquire_time + present_start.elapsed();
        profiling::finish_frame!();

        Ok(())
    }

    pub fn is_minimized(&self) -> bool {
        self.window.is_minimized().unwrap_or(false)
    }
}

/// Picks the present mode explicitly instead of using `Auto*`, so the chosen mode can be logged.
fn choose_present_mode(supported: &[wgpu::PresentMode], vsync: bool) -> wgpu::PresentMode {
    let preferred: &[wgpu::PresentMode] = if vsync {
        &[wgpu::PresentMode::FifoRelaxed]
    } else {
        &[wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
    };
    preferred
        .iter()
        .copied()
        .find(|mode| supported.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo)
}
