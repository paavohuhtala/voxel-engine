pub mod shader_id;
#[cfg(feature = "shader-hot-reload")]
pub mod shader_watcher;

use shader_id::ShaderId;

pub struct ShaderSources {
    wgsl: [String; ShaderId::ALL.len()],
}

impl ShaderSources {
    pub fn embedded() -> Self {
        Self {
            wgsl: ShaderId::ALL.map(|shader| embedded_wgsl(shader).to_string()),
        }
    }

    #[cfg(feature = "shader-hot-reload")]
    fn from_wgsl(wgsl: Vec<String>) -> Self {
        Self {
            wgsl: wgsl
                .try_into()
                .expect("Expected WGSL source for every shader"),
        }
    }

    pub fn get(&self, shader: ShaderId) -> &str {
        &self.wgsl[shader as usize]
    }
}

fn embedded_wgsl(shader: ShaderId) -> &'static str {
    match shader {
        ShaderId::WorldGeoDraw => include_str!(concat!(env!("OUT_DIR"), "/world_geo_draw.wgsl")),
        ShaderId::WorldGeoReset => include_str!(concat!(env!("OUT_DIR"), "/world_geo_reset.wgsl")),
        ShaderId::WorldGeoGenerateCommands => {
            include_str!(concat!(
                env!("OUT_DIR"),
                "/world_geo_generate_commands.wgsl"
            ))
        }
        ShaderId::Sky => include_str!(concat!(env!("OUT_DIR"), "/sky.wgsl")),
        ShaderId::ChunkBounds => include_str!(concat!(env!("OUT_DIR"), "/chunk_bounds.wgsl")),
        ShaderId::PostFxFxaa => include_str!(concat!(env!("OUT_DIR"), "/postfx_fxaa.wgsl")),
        ShaderId::PostFxTonemap => include_str!(concat!(env!("OUT_DIR"), "/postfx_tonemap.wgsl")),
        ShaderId::PostFxDither => include_str!(concat!(env!("OUT_DIR"), "/postfx_dither.wgsl")),
        ShaderId::FullscreenVertex => {
            include_str!(concat!(env!("OUT_DIR"), "/fullscreen_vertex.wgsl"))
        }
    }
}

pub struct ShaderLibrary {
    modules: [wgpu::ShaderModule; ShaderId::ALL.len()],
}

impl ShaderLibrary {
    pub fn new(device: &wgpu::Device, sources: &ShaderSources) -> Self {
        Self {
            modules: ShaderId::ALL.map(|shader| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(shader.artifact_name()),
                    source: wgpu::ShaderSource::Wgsl(sources.get(shader).into()),
                })
            }),
        }
    }

    pub fn get(&self, shader: ShaderId) -> &wgpu::ShaderModule {
        &self.modules[shader as usize]
    }
}
