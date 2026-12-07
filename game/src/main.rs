use engine::{config::config_manager::Config, init_engine, worldgen::generate_noise_world};
use winit::event_loop::{ControlFlow, EventLoop};

use crate::{application::Application, benchmark::BenchmarkOptions, config::ClientConfig};

mod application;
mod benchmark;
mod client_game;
mod client_types;
mod config;
mod egui;
mod fps_counter;

fn main() -> anyhow::Result<()> {
    pretty_env_logger::init_timed();
    log::info!("Starting game client...");

    let benchmark_options = BenchmarkOptions::from_args()?;
    if benchmark_options.is_some() && std::env::var_os("VK_LOADER_LAYERS_DISABLE").is_none() {
        // Implicit Vulkan layers (OBS capture hook, Steam and other overlays) are loaded into every
        // Vulkan app and add cost to each present, so the benchmark disables them.
        // NVIDIA's own driver layers stay enabled.
        // SAFETY: No other threads have been started yet.
        unsafe {
            std::env::set_var("VK_LOADER_LAYERS_DISABLE", "~implicit~");
            std::env::set_var("VK_LOADER_LAYERS_ALLOW", "VK_LAYER_NV_*");
        }
    }

    //let world = generate_torture_test_world();
    let context = init_engine()?;
    let client_config = ClientConfig::create_manager()?;
    // The benchmark keeps the noise world so results stay comparable with earlier runs.
    let is_benchmark = benchmark_options.is_some();
    let mut app = Application::new(
        context,
        client_config,
        benchmark_options,
        Box::new(move |block_database, render_context| {
            if is_benchmark {
                generate_noise_world(block_database, render_context)
            } else {
                worldgen::generate_valley_world(block_database, render_context)
            }
        }),
    );

    let event_loop: EventLoop<()> = EventLoop::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut app)?;

    Ok(())
}
