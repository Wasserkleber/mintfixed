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
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let install_label = self.install_toolbar_label(pending, "Install mods");
                    let button = if pending {
                        mint_text_button(
                            RichText::new(install_label).color(ui.visuals().warn_fg_color),
                        )
                        .stroke(egui::Stroke::new(1.0_f32, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button(install_label)
                    };
                    let tooltip = if pending {
                        self.install_state.installation_tracker.tooltip()
                    } else {
                        "Install the active profile and apply any reverted configuration changes."
                            .to_owned()
                    };
                    install = ui
                        .add_enabled(!busy && self.state.config.drg_pak_path.is_some(), button)
                        .on_hover_text(tooltip)
                        .clicked();
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    self.page_settings_button(ui);
                    self.frame_toolbar_status(ui, false);
                });
            });
        });
        if install {
            self.start_install_for_active(ctx);
        }
    }
}
