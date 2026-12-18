//! Lint results panel, report actions and progress.
use super::super::*;

impl App {
    pub(in crate::gui) fn render_diagnostics_lint_report(&mut self, ui: &mut egui::Ui) {
        const AMBER: Color32 = Color32::from_rgb(255, 191, 0);
        let secondary = crate::gui::widget_style::secondary_text_color(ui.visuals());
        let panel =
            crate::gui::widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10);

        // Headline: what ran, what it found, and what to do with the report.
        if self.lint_state.lint_run.is_some() || self.lint_state.lint_report_path.is_some() {
            egui::Frame::new()
                .fill(panel)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let findings = self.lint_state.lint_report.as_ref().map(lint_result_counts);
                    let scanning = self.lint_state.lint_rid.is_some();
                    ui.horizontal_wrapped(|ui| {
                        if scanning {
                            ui.spinner();
                            let count = self
                                .lint_state
                                .lint_run
                                .as_ref()
                                .map_or(0, |run| run.mods.len());
                            ui.label(format!("Scanning {count} mods..."));
                        }
                        match findings {
                            Some((0, _)) => {
                                ui.label(RichText::new("No checks completed").color(
                                    crate::gui::widget_style::body_text_color(ui.visuals()),
                                ));
                            }
                            Some((checked, 0)) => {
                                ui.label(
                                    RichText::new(format!("No findings in {checked} checks"))
                                        .strong()
                                        .color(crate::gui::widget_style::selection_accent(
                                            ui.visuals(),
                                        )),
                                );
                            }
                            Some((checked, count)) => {
                                ui.label(
                                    RichText::new(format!(
                                        "{count} finding{} in {checked} checks",
                                        if count == 1 { "" } else { "s" }
                                    ))
                                    .strong()
                                    .color(AMBER),
                                );
                            }
                            None => {}
                        }
                        // Open TXT lives in the Diagnostics toolbar.
                        if let Some(path) = self.lint_state.lint_report_path.clone() {
                            if ui.button("Copy path").clicked() {
                                ui.ctx().copy_text(path.to_string_lossy().to_string());
                            }
                        }
                    });
                    if let Some(run) = &self.lint_state.lint_run {
                        let mut line = if scanning {
                            run.scope.label().to_owned()
                        } else {
                            format!("{} - {} mods scanned", run.scope.label(), run.mods.len())
                        };
                        if run.profile != self.state.mod_data.active_profile {
                            line.push_str(&format!(
                                " - profile \"{}\" (not the active profile)",
                                run.profile
                            ));
                        }
                        ui.add(egui::Label::new(RichText::new(line).color(secondary)).truncate());
                    }
                });
            ui.add_space(ui.spacing().item_spacing.y);
        }
        if let Some(error) = &self.lint_state.lint_report_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(report) = &self.lint_state.lint_report {
            let (checked, findings) = lint_result_counts(report);
            if checked == 0 {
                ui.weak("No checks were completed.");
            } else if findings > 0 {
                // Collapsing headers never wrap, so long asset paths scroll sideways
                // instead of being cut off at the column edge.
                egui::ScrollArea::horizontal()
                    .id_salt("lint-findings-scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| super::report_sections::show(ui, report));
            }
        } else if self.lint_state.lint_rid.is_some() {
            // Progress is shown in the summary box above.
        } else if self.lint_state.lint_run.is_some() {
            ui.label("Lint failed. See the bottom status message for details.");
        } else {
            egui::Frame::new()
                .fill(panel)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("No scan yet")
                            .color(crate::gui::widget_style::body_text_color(ui.visuals())),
                    );
                    ui.label(
                        RichText::new(
                            "Scanning checks your enabled mods for conflicting assets, shader \
                             files, outdated pak versions and other install problems. Choose \
                             what to scan, then press Scan.",
                        )
                        .color(secondary),
                    );
                });
        }
    }
}

// A skipped check is None; Some(empty) means a completed check with no findings.
fn lint_result_counts(report: &LintReport) -> (usize, usize) {
    let counts = [
        report.conflicting_mods.as_ref().map(|v| v.len()),
        report.asset_register_bin_mods.as_ref().map(|v| v.len()),
        report.shader_file_mods.as_ref().map(|v| v.len()),
        report.outdated_pak_version_mods.as_ref().map(|v| v.len()),
        report.empty_archive_mods.as_ref().map(|v| v.len()),
        report
            .archive_with_only_non_pak_files_mods
            .as_ref()
            .map(|v| v.len()),
        report
            .archive_with_multiple_paks_mods
            .as_ref()
            .map(|v| v.len()),
        report.non_asset_file_mods.as_ref().map(|v| v.len()),
        report.split_asset_pairs_mods.as_ref().map(|v| v.len()),
        report.unmodified_game_assets_mods.as_ref().map(|v| v.len()),
    ];
    (
        counts.iter().flatten().count(),
        counts.into_iter().flatten().sum(),
    )
}

#[cfg(test)]
mod diagnostics_result_tests {
    use super::*;

    #[test]
    fn diagnostics_lint_distinguishes_skipped_clean_and_nonempty_checks() {
        let mut report = LintReport::default();
        assert_eq!(lint_result_counts(&report), (0, 0));
        report.empty_archive_mods = Some(Default::default());
        assert_eq!(lint_result_counts(&report), (1, 0));
        report
            .empty_archive_mods
            .as_mut()
            .unwrap()
            .insert(ModSpecification::new("example.pak".into()));
        assert_eq!(lint_result_counts(&report), (1, 1));
    }
}
