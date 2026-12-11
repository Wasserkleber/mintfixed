//! Use the same status, cancellation and settings controls as the other tabs.
use super::*;

impl App {
    pub(in crate::gui) fn frame_diagnostics_toolbar(&mut self, ctx: &egui::Context, pending: bool) {
        self.diagnostics.pending_installation = pending;
        let mut install = false;
        egui::TopBottomPanel::bottom("mintfixed_diagnostics_toolbar").show(ctx, |ui| {
            if self.consolidation.is_some() { ui.disable(); }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui.add(mint_text_button("Open logs folder")).clicked() {
                    super::logs::open_path(ctx, &self.state.dirs.data_dir, "Mintfixed logs folder");
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let install_button = if pending {
                        mint_text_button(RichText::new("Install mods").color(ui.visuals().warn_fg_color))
                            .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button("Install mods")
                    };
                    let tooltip = if pending {
                        self.install_state.installation_tracker.tooltip()
                    } else {
                        "Install all enabled mods in the active profile".to_owned()
                    };
                    install = ui
                        .add_enabled(!self.diagnostics_busy() && self.state.config.drg_pak_path.is_some(), install_button)
                        .on_hover_text(&tooltip)
                        .on_disabled_hover_text("Wait for the current operation to finish or configure the DRG path in Settings.")
                        .clicked();
                    if pending && self.install_state.integrate_rid.is_none() {
                        ui.add(
                            egui::Image::new(egui::include_image!("../../../assets/icons/warning.svg"))
                                .fit_to_exact_size(egui::vec2(14.0, 14.0))
                                .tint(ui.visuals().warn_fg_color)
                                .sense(egui::Sense::hover()),
                        ).on_hover_text(tooltip);
                    }
                    match self.diagnostics.section {
                        Section::Overview => {
                            if ui.add_enabled(!self.diagnostics_busy(), mint_text_button("Refresh"))
                                .on_hover_text("Refresh local file and cached-download checks; does not download mods.").clicked()
                            {
                                self.diagnostics.refresh_requested = true;
                                let store = &self.state.store;
                                unavailable_mods::check_downloads(&mut self.status_state.unavailable_overview.entries, true,
                                    |spec| store.has_cached_modio_download(spec));
                                ctx.request_repaint();
                            }
                            if ui.add(mint_text_button("Lint mods")).clicked() {
                                self.diagnostics.section = Section::Lint;
                            }
                        }
                        Section::Lint => {
                            if ui.add_enabled(self.lint_state.lint_report_path.is_some(), mint_text_button("Open TXT")).clicked()
                                && let Some(path) = self.lint_state.lint_report_path.as_ref()
                            {
                                super::logs::open_path(ctx, path, "lint report");
                            }
                        }
                        Section::Logs => {}
                    }
                    let settings_icon = egui::Image::new(egui::include_image!("../../../assets/icons/settings.svg"))
                        .fit_to_exact_size(egui::vec2(14.0, 14.0)).tint(ui.visuals().text_color());
                    if ui.add(egui::Button::image(settings_icon)).on_hover_text("Open settings").clicked() {
                        self.settings_window = Some(WindowSettings::new(&self.state));
                    }
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    self.frame_toolbar_status(ui, self.diagnostics.section == Section::Overview);
                });
            });
        });
        if install {
            self.start_install_for_active(ctx);
        }
    }
}
