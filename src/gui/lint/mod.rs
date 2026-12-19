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
    let key = title.text().to_owned();
    session_header_keyed(ui, &key, title)
}

// Same reset behaviour, but keyed independently of the (changing) title text so a
// header showing live counts keeps its open state while the counts change.
fn session_header_keyed(
    ui: &egui::Ui,
    key: &str,
    title: impl Into<egui::WidgetText>,
) -> egui::CollapsingHeader {
    let title = title.into();
    let marker = ui.make_persistent_id(("lint-header-session", key));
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

impl LintOptions {
    fn slots(&mut self) -> [(&'static str, &mut bool); 10] {
        [
            (
                "archive_with_multiple_paks",
                &mut self.archive_with_multiple_paks,
            ),
            (
                "archive_with_only_non_pak_files",
                &mut self.archive_with_only_non_pak_files,
            ),
            ("asset_register_bin", &mut self.asset_register_bin),
            ("conflicting", &mut self.conflicting),
            ("empty_archive", &mut self.empty_archive),
            ("outdated_pak_version", &mut self.outdated_pak_version),
            ("shader_files", &mut self.shader_files),
            ("non_asset_files", &mut self.non_asset_files),
            ("split_asset_pairs", &mut self.split_asset_pairs),
            ("unmodified_game_assets", &mut self.unmodified_game_assets),
        ]
    }

    /// Restore saved choices; None keeps the defaults.
    pub(in crate::gui) fn from_saved(saved: Option<&[String]>) -> Self {
        let mut options = Self::default();
        if let Some(saved) = saved {
            for (key, value) in options.slots() {
                *value = saved.iter().any(|name| name == key);
            }
        }
        options
    }

    pub(super) fn saved_checks(&mut self) -> Vec<String> {
        self.slots()
            .into_iter()
            .filter_map(|(key, value)| (*value).then(|| key.to_owned()))
            .collect()
    }

    /// (enabled, available) checks. The game-asset check only counts with a pak path.
    pub(super) fn enabled_count(&self, pak_available: bool) -> (usize, usize) {
        let flags = [
            self.archive_with_multiple_paks,
            self.archive_with_only_non_pak_files,
            self.asset_register_bin,
            self.conflicting,
            self.empty_archive,
            self.outdated_pak_version,
            self.shader_files,
            self.non_asset_files,
            self.split_asset_pairs,
            self.unmodified_game_assets && pak_available,
        ];
        let total = if pak_available { 10 } else { 9 };
        (flags.into_iter().filter(|on| *on).count(), total)
    }

    /// The game-asset check keeps its choice without a pak path; it simply
    /// does not run until one is configured.
    pub(super) fn set_all(&mut self, on: bool) {
        self.archive_with_multiple_paks = on;
        self.archive_with_only_non_pak_files = on;
        self.asset_register_bin = on;
        self.conflicting = on;
        self.empty_archive = on;
        self.outdated_pak_version = on;
        self.shader_files = on;
        self.non_asset_files = on;
        self.split_asset_pairs = on;
        self.unmodified_game_assets = on;
    }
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
