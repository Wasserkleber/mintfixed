//! Diagnostic files retain the existing safe availability checks and report lookup.
use super::*;

pub(super) fn open_path(ctx: &egui::Context, path: &std::path::Path, label: &str) {
    if !path.exists() {
        LastAction::queue(
            ctx,
            LastActionStatus::Info(format!("{label} is not available yet")),
        );
    } else if let Err(error) = opener::open(path) {
        LastAction::queue_failure(ctx, format!("Could not open {label}: {error}"));
    }
}

pub(super) fn show(ui: &mut Ui, state: &State) {
    egui::ScrollArea::vertical()
        .id_salt("diagnostics-files")
        .show(ui, |ui| {
            ui.weak(
                "Open files or copy their paths. Review logs and configuration before sharing.",
            );
            crate::gui::settings::windows::logs_diagnostics_grid(ui, state);
        });
}
