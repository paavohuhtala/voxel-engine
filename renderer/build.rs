use wesl::{Compiler, syntax::ModulePath};

include!("src/rendering/shaders/shader_id.rs");

const SHADER_ROOT: &str = "assets/shaders";

fn main() {
    println!("cargo::rerun-if-changed=src/rendering/shaders/shader_id.rs");
    let compiler = Compiler::default();

    for shader in ShaderId::ALL {
        let module = shader.module_path();
        let module_path: ModulePath = module.parse().unwrap();
        let compiled = compiler
            .compile_module(SHADER_ROOT, &module_path)
            .unwrap_or_else(|e| panic!("failed to build WESL shader `{module}`.\n{e}"));
        compiled.emit_rerun_if_changed();
        compiled.write_artifact(shader.artifact_name());
    }
}
