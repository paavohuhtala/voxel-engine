use renderer::rendering::render_camera::{FogSettings, RenderCamera};

pub fn draw_render_settings_ui(camera: &mut RenderCamera, context: &egui::Context) {
    egui::Window::new("Render settings")
        .default_open(false)
        .show(context, |ui| {
            ui.label("Anti-aliasing");
            ui.checkbox(&mut camera.enable_taa, "TAA");
            ui.checkbox(&mut camera.freeze_taa_jitter, "Freeze TAA jitter");

            ui.label("Fog");
            let fog = &mut camera.fog;
            ui.add(
                egui::Slider::new(&mut fog.start_distance, 0.0..=FogSettings::MAX_DISTANCE)
                    .text("Start distance"),
            );
            ui.add(
                egui::Slider::new(&mut fog.end_distance, 0.0..=FogSettings::MAX_DISTANCE)
                    .text("End distance"),
            );
            fog.start_distance = fog.start_distance.min(fog.end_distance);
        });
}
