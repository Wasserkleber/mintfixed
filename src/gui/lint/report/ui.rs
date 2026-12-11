//! Lint results window, report export actions and progress.
use super::super::*;

impl App {
    pub(in crate::gui) fn show_lint_report(&mut self, ctx: &egui::Context) {
        if self.lint_state.lint_report_window.is_some() {
            let mut open = true;

            egui::Window::new("Lint results")
                .open(&mut open)
                .resizable(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.render_diagnostics_lint_report(ui);
                    });
                });
            if !open {
                self.lint_state.lint_report_window = None;
            }
        }
    }

    pub(in crate::gui) fn render_diagnostics_lint_report(&mut self, ui: &mut egui::Ui) {
        if let Some(path) = self.lint_state.lint_report_path.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("TXT saved: {}", path.display()));
                if ui.button("Open TXT").clicked()
                    && let Err(error) = opener::open(&path)
                {
                    self.status_state.last_action = Some(LastAction::failure(format!(
                        "Could not open lint report: {error}"
                    )));
                }
                if ui.button("Copy path").clicked() {
                    ui.ctx().copy_text(path.to_string_lossy().to_string());
                }
            });
        }
        if let Some(error) = &self.lint_state.lint_report_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(report) = &self.lint_state.lint_report {
            let (checked, findings) = lint_result_counts(report);
            if checked == 0 {
                ui.weak("No checks were completed.");
            } else if findings == 0 {
                ui.label(format!("No findings in {checked} completed checks."));
            } else {
                super::report_sections::show(ui, report);
            }
        } else if self.lint_state.lint_rid.is_some() {
            ui.spinner();
            ui.label("Lint report generating...");
        } else if self.lint_state.lint_run.is_some() {
            ui.label("Lint failed. See the bottom status message for details.");
        } else {
            ui.weak("No lint scan run yet.");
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
