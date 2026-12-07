use std::{path::Path, time::Duration};

use anyhow::{Context, anyhow};
use crossbeam_channel::Receiver;
use notify_debouncer_mini::{
    DebounceEventResult, Debouncer, new_debouncer,
    notify::{RecommendedWatcher, RecursiveMode},
};
use wesl::{Compiler, syntax::ModulePath};
use wgpu::naga;

use crate::rendering::shaders::{ShaderSources, shader_id::ShaderId};

const SHADER_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders");

/// Watches the shader directory and recompiles every shader on change on a background thread.
pub struct ShaderWatcher {
    compiled_shaders: Receiver<ShaderSources>,
    _debouncer: Debouncer<RecommendedWatcher>,
}

impl ShaderWatcher {
    pub fn new() -> anyhow::Result<Self> {
        let (sender, receiver) = crossbeam_channel::unbounded();

        let mut debouncer = new_debouncer(
            Duration::from_millis(100),
            move |result: DebounceEventResult| match result {
                Ok(_) => match compile_all_shaders() {
                    Ok(sources) => {
                        let _ = sender.send(sources);
                    }
                    Err(error) => log::error!("Shader hot reload failed: {error:#}"),
                },
                Err(error) => log::error!("Shader watcher error: {error}"),
            },
        )?;

        debouncer
            .watcher()
            .watch(Path::new(SHADER_ROOT), RecursiveMode::Recursive)
            .with_context(|| format!("Failed to watch shader directory {SHADER_ROOT}"))?;

        log::info!("Watching {SHADER_ROOT} for shader changes");

        Ok(Self {
            compiled_shaders: receiver,
            _debouncer: debouncer,
        })
    }

    pub fn take_latest(&self) -> Option<ShaderSources> {
        self.compiled_shaders.try_iter().last()
    }
}

fn compile_all_shaders() -> anyhow::Result<ShaderSources> {
    let compiler = Compiler::default();
    let mut wgsl = Vec::with_capacity(ShaderId::ALL.len());

    for shader in ShaderId::ALL {
        let module = shader.module_path();
        let module_path: ModulePath = module.parse()?;
        let source = compiler
            .compile_module(SHADER_ROOT, &module_path)
            .map_err(|error| anyhow!("Failed to compile `{module}`:\n{error}"))?
            .to_string();
        validate_wgsl(&source, shader.artifact_name())?;
        wgsl.push(source);
    }

    Ok(ShaderSources::from_wgsl(wgsl))
}

fn validate_wgsl(source: &str, name: &str) -> anyhow::Result<()> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|error| anyhow!(error.emit_to_string_with_path(source, name)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|error| anyhow!(error.emit_to_string_with_path(source, name)))?;
    Ok(())
}
