use engine::config::config_manager::Config;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RendererConfig {
    pub enable_vsync: bool,
    pub enable_shader_hot_reload: bool,
}

impl Config for RendererConfig {
    fn get_path() -> &'static str {
        "renderer.ron"
    }
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            enable_vsync: true,
            enable_shader_hot_reload: true,
        }
    }
}
