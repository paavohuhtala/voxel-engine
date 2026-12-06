use renderer::rendering::render_camera::FogSettings;

pub fn draw_render_settings_ui(fog: &mut FogSettings, context: &egui::Context) {
    egui::Window::new("Render settings")
        .default_open(false)
        .show(context, |ui| {
            ui.label("Fog");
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
