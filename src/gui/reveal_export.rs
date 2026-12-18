//! "Open folder" button shown next to export success messages.
use std::path::{Path, PathBuf};

fn slot(scope: &str) -> egui::Id {
    egui::Id::new(("last-export-path", scope))
}

/// Remember the most recent export path for `scope` (e.g. "profile", "group").
pub(in crate::gui) fn remember(ctx: &egui::Context, scope: &str, path: &Path) {
    ctx.data_mut(|d| d.insert_temp(slot(scope), path.to_path_buf()));
}

/// Show an "Open folder" button for the remembered path, if any.
pub(in crate::gui) fn button(ui: &mut egui::Ui, scope: &str) {
    let Some(path) = ui.data(|d| d.get_temp::<PathBuf>(slot(scope))) else {
        return;
    };
    if ui
        .add(crate::gui::mint_text_button("Open folder"))
        .on_hover_text("Show the exported file in your file manager")
        .clicked()
        && let Err(error) = reveal(&path)
    {
        crate::gui::LastAction::queue_failure(ui.ctx(), error);
    }
}

fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if path.is_file() {
        use std::os::windows::process::CommandExt as _;
        // Opens Explorer with the exported file selected.
        return std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to open folder: {e}"));
    }
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    opener::open(dir).map_err(|e| format!("Failed to open folder: {e}"))
}
