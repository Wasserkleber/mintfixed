//! Lint check toggles and game-pak prerequisite.
use super::super::*;

impl App {
    pub(super) fn show_lint_checks(&mut self, ui: &mut egui::Ui) {
        let saved_before = self.lint_state.lint_options.saved_checks();
        let pak_available = self.state.config.drg_pak_path.is_some();
        let secondary = crate::gui::widget_style::secondary_text_color(ui.visuals());

        ui.horizontal(|ui| {
            ui.label(RichText::new("Enable").color(secondary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    self.lint_state.lint_options.set_all(false);
                }
                if ui.small_button("All").clicked() {
                    self.lint_state.lint_options.set_all(true);
                }
            });
        });

        let options = &mut self.lint_state.lint_options;
        egui::Grid::new("lints-toggle-grid")
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                let row = |ui: &mut egui::Ui, value: &mut bool, label: &str| {
                    ui.add(toggle_switch(value));
                    ui.label(label);
                    ui.end_row();
                };
                row(
                    ui,
                    &mut options.archive_with_multiple_paks,
                    "Archive with multiple paks",
                );
                row(
                    ui,
                    &mut options.archive_with_only_non_pak_files,
                    "Archive with only non-pak files",
                );
                row(
                    ui,
                    &mut options.asset_register_bin,
                    "Mods containing AssetRegistry.bin",
                );
                row(
                    ui,
                    &mut options.conflicting,
                    "Mods containing conflicting files",
                );
                row(
                    ui,
                    &mut options.empty_archive,
                    "Mods containing empty archives",
                );
                row(
                    ui,
                    &mut options.outdated_pak_version,
                    "Mods containing outdated pak version",
                );
                row(
                    ui,
                    &mut options.shader_files,
                    "Mods containing shader files",
                );
                row(
                    ui,
                    &mut options.non_asset_files,
                    "Mods containing non-asset files",
                );
                row(
                    ui,
                    &mut options.split_asset_pairs,
                    "Mods containing split {uexp, uasset} pairs",
                );

                ui.add_enabled(
                    pak_available,
                    toggle_switch(&mut options.unmodified_game_assets),
                )
                .on_disabled_hover_text("This lint requires DRG pak path to be specified");
                ui.add_enabled(
                    pak_available,
                    egui::Label::new("Mods containing unmodified game assets"),
                )
                .on_disabled_hover_text("This lint requires DRG pak path to be specified");
                ui.end_row();
            });

        // Persist changes so the choice survives a restart.
        let saved_after = self.lint_state.lint_options.saved_checks();
        if saved_after != saved_before {
            self.state.config.lint_enabled_checks = Some(saved_after);
            if let Err(error) = self.state.config.save() {
                tracing::warn!(%error, "could not save lint check selection");
            }
        }
    }
}
