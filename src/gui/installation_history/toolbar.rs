//! Shared bottom toolbar: apply reversions through the regular installation path.
use crate::gui::*;

impl App {
    pub(in crate::gui) fn frame_history_toolbar(&mut self, ctx: &egui::Context, pending: bool) {
        let busy = self.diagnostics_busy();
        let mut install = false;
        crate::gui::app::toolbar::show_bottom_toolbar(ctx, "mintfixed_history_toolbar", |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                let path = self.state.dirs.data_dir.join("installation_history.json");
                if ui.add(mint_text_button("Open history file"))
                    .on_hover_text("Open the local installation history JSON. It can contain local paths; review before sharing.")
                    .clicked()
                {
                    self.status_state.last_action = Some(match std::fs::metadata(&path) {
                        Ok(metadata) if metadata.is_file() => match opener::open(&path) {
                            Ok(()) => LastAction::info("Opened installation history".into()),
                            Err(error) => LastAction::failure(format!("Could not open history: {error}")),
                        },
                        Ok(_) => LastAction::failure("History path is not a file".into()),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            LastAction::info("No installation history file yet".into())
                        }
                        Err(error) => LastAction::failure(format!("Could not inspect history: {error}")),
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let button = if pending {
                        mint_text_button(RichText::new("Install mods").color(ui.visuals().warn_fg_color))
                            .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button("Install mods")
                    };
                    let tooltip = if pending {
                        self.install_state.installation_tracker.tooltip()
                    } else {
                        "Install the active profile and apply any reverted configuration changes.".to_owned()
                    };
                    install = ui.add_enabled(!busy && self.state.config.drg_pak_path.is_some(), button)
                        .on_hover_text(tooltip).clicked();
                    if pending && self.install_state.integrate_rid.is_none() {
                        crate::gui::app::toolbar::bottom_toolbar_warning(ui)
                            .on_hover_text(self.install_state.installation_tracker.tooltip());
                    }
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    let settings_icon = egui::Image::new(egui::include_image!("../../../assets/icons/settings.svg"))
                        .fit_to_exact_size(egui::vec2(14.0, 14.0))
                        .tint(ui.visuals().text_color());
                    if ui.add(egui::Button::image(settings_icon)).on_hover_text("Open settings").clicked() {
                        self.settings_window = Some(WindowSettings::new(&self.state));
                    }
                    self.frame_toolbar_status(ui, false);
                });
            });
        });
        if install {
            self.start_install_for_active(ctx);
        }
    }
}
