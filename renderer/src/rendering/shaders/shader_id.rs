// Shared with build.rs through include!, so this file can't depend on anything else in the crate.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShaderId {
    WorldGeoDraw,
    WorldGeoReset,
    WorldGeoGenerateCommands,
    Sky,
    ChunkBounds,
    PostFxTonemap,
    PostFxFxaa,
    PostFxDither,
    FullscreenVertex,
}

impl ShaderId {
    pub const ALL: [ShaderId; 9] = [
        ShaderId::WorldGeoDraw,
        ShaderId::WorldGeoReset,
        ShaderId::WorldGeoGenerateCommands,
        ShaderId::Sky,
        ShaderId::ChunkBounds,
        ShaderId::PostFxTonemap,
        ShaderId::PostFxFxaa,
        ShaderId::PostFxDither,
        ShaderId::FullscreenVertex,
    ];

    pub const fn module_path(self) -> &'static str {
        match self {
            ShaderId::WorldGeoDraw => "package::passes::world_geo_draw",
            ShaderId::WorldGeoReset => "package::passes::world_geo_reset",
            ShaderId::WorldGeoGenerateCommands => "package::passes::world_geo_generate_commands",
            ShaderId::Sky => "package::passes::sky",
            ShaderId::ChunkBounds => "package::passes::chunk_bounds",
            ShaderId::PostFxTonemap => "package::postfx::tonemap",
            ShaderId::PostFxFxaa => "package::postfx::fxaa",
            ShaderId::PostFxDither => "package::postfx::dither",
            ShaderId::FullscreenVertex => "package::fullscreen_vertex",
        }
    }

    /// Artifacts are written to `$OUT_DIR/<name>.wgsl`
    pub const fn artifact_name(self) -> &'static str {
        match self {
            ShaderId::WorldGeoDraw => "world_geo_draw",
            ShaderId::WorldGeoReset => "world_geo_reset",
            ShaderId::WorldGeoGenerateCommands => "world_geo_generate_commands",
            ShaderId::Sky => "sky",
            ShaderId::ChunkBounds => "chunk_bounds",
            ShaderId::PostFxTonemap => "postfx_tonemap",
            ShaderId::PostFxFxaa => "postfx_fxaa",
            ShaderId::PostFxDither => "postfx_dither",
            ShaderId::FullscreenVertex => "fullscreen_vertex",
        }
    }
}
