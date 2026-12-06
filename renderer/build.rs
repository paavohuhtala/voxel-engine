use wesl::{Compiler, syntax::ModulePath};

const SHADER_ROOT: &str = "assets/shaders";

/// (module path, artifact name). Artifacts are written to `$OUT_DIR/<name>.wgsl`.
const SHADERS: &[(&str, &str)] = &[
    ("package::passes::world_geo_draw", "world_geo_draw"),
    ("package::passes::world_geo_reset", "world_geo_reset"),
    (
        "package::passes::world_geo_generate_commands",
        "world_geo_generate_commands",
    ),
    ("package::passes::sky", "sky"),
    ("package::passes::chunk_bounds", "chunk_bounds"),
    ("package::postfx::fxaa", "postfx_fxaa"),
    ("package::postfx::noise", "postfx_noise"),
    ("package::fullscreen_vertex", "fullscreen_vertex"),
];

fn main() {
    let compiler = Compiler::default();

    for &(module, artifact) in SHADERS {
        let module_path: ModulePath = module.parse().unwrap();
        let compiled = compiler
            .compile_module(SHADER_ROOT, &module_path)
            .unwrap_or_else(|e| panic!("failed to build WESL shader `{module}`.\n{e}"));
        compiled.emit_rerun_if_changed();
        compiled.write_artifact(artifact);
    }
}
