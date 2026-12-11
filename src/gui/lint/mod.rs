//! Lint UI and scan orchestration. Low-level lint checks live in crate::mod_lints.
#[path = "configuration/checks.rs"]
mod checks_ui;
mod report;
#[path = "report/sections.rs"]
mod report_sections;
#[path = "report/ui.rs"]
mod report_ui;
#[path = "configuration/scope.rs"]
mod scope_ui;
#[cfg(test)]
mod tests;
mod ui;
mod workflow;

// egui stores collapsing header state persistently. Only the first display
// of each lint header in this session overrides that saved state. Nested
// headers are reset lazily when their parent is opened.
fn session_header(ui: &egui::Ui, title: impl Into<egui::WidgetText>) -> egui::CollapsingHeader {
    let title = title.into();
    let marker = ui.make_persistent_id(("lint-header-session", title.text()));
    let first = ui.ctx().data_mut(|data| {
        let first = !data.get_temp::<bool>(marker).unwrap_or(false);
        if first {
            data.insert_temp(marker, true);
        }
        first
    });
    egui::CollapsingHeader::new(title).open(first.then_some(false))
}

pub(super) use report::save_txt;
pub(super) use workflow::{LintRun, LintScope, choose_mods, focus_only};

pub(super) struct LintOptions {
    archive_with_multiple_paks: bool,
    archive_with_only_non_pak_files: bool,
    asset_register_bin: bool,
    conflicting: bool,
    empty_archive: bool,
    outdated_pak_version: bool,
    shader_files: bool,
    non_asset_files: bool,
    split_asset_pairs: bool,
    unmodified_game_assets: bool,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            archive_with_multiple_paks: true,
            archive_with_only_non_pak_files: true,
            asset_register_bin: true,
            conflicting: true,
            empty_archive: true,
            outdated_pak_version: true,
            shader_files: true,
            non_asset_files: true,
            split_asset_pairs: true,
            // Potentially costly: opt in when a game pak has been configured.
            unmodified_game_assets: false,
        }
    }
}

#[cfg(test)]
mod session_header_tests {
    use super::*;

    #[test]
    fn lint_headers_reset_saved_expansion_once_per_session() {
        use egui::collapsing_header::CollapsingState;
        let ctx = egui::Context::default();
        let title = "Lint findings";
        for phase in 0..4 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let marker = ui.make_persistent_id(("lint-header-session", title));
                    if phase == 3 {
                        // A fresh session has no temporary marker, but can
                        // still have a saved open CollapsingState.
                        ctx.data_mut(|data| data.remove::<bool>(marker));
                    }
                    let header = if phase == 0 {
                        egui::CollapsingHeader::new(title).open(Some(true))
                    } else {
                        session_header(ui, title)
                    };
                    let response = header.show(ui, |ui| {
                        ui.label("Details");
                    });
                    let mut state = CollapsingState::load(ctx, response.header_response.id)
                        .expect("header state was stored");
                    assert_eq!(state.is_open(), phase == 0 || phase == 2);
                    if phase == 1 {
                        // Simulate an explicit expansion by the user.
                        state.set_open(true);
                        state.store(ctx);
                    }
                });
            });
        }
    }
}
