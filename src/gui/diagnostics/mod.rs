//! Diagnostic page state and integration with the existing mod-management tools.
use crate::gui::*;

mod logs;
mod overview;
mod page;
#[cfg(test)]
mod tests;
mod toolbar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::gui) enum Section {
    #[default]
    Overview,
    Lint,
    History,
    Logs,
}

impl Section {
    const ALL: [Self; 4] = [Self::Overview, Self::Lint, Self::History, Self::Logs];

    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Lint => "Lint mods",
            Self::History => "Installation history",
            Self::Logs => "Logs & files",
        }
    }
}

#[derive(Default)]
pub(in crate::gui) struct DiagnosticsState {
    pub(in crate::gui) section: Section,
    pub(in crate::gui) focus_unavailable: bool,
    pending_installation: bool,
    last_install: Option<InstallSnapshot>,
    missing: Option<overview::MissingScan>,
    refresh_requested: bool,
    lint_profile_id: Option<String>,
}

struct InstallSnapshot {
    details: String,
    conflicts: Option<usize>,
    groups: Vec<crate::installation::report::AssetConflictGroup>,
    verified: bool,
}

impl DiagnosticsState {
    pub(in crate::gui) fn record_install(
        &mut self,
        report: &crate::installation::report::InstallReport,
        verified: bool,
    ) {
        self.last_install = Some(InstallSnapshot {
            details: report.details(),
            conflicts: report.asset_conflicts,
            groups: report.asset_conflict_groups.clone(),
            verified,
        });
    }
}

impl App {
    pub(in crate::gui) fn open_diagnostics(&mut self, section: Section) {
        self.main_tab = MainTab::Diagnostics;
        self.diagnostics.section = section;
    }

    pub(in crate::gui) fn diagnostics_busy(&self) -> bool {
        self.consolidation.is_some()
            || self.pak_fix_downloading()
            || self.install_state.integrate_rid.is_some()
            || self.install_state.update_rid.is_some()
            || self.lint_state.lint_rid.is_some()
            || self.resolve_state.resolve_mod_rid.is_some()
            || self.update_state.self_update_rid.is_some()
            || self.pending_group_files != 0
            || self.bitfix_menu.pending_conflict.is_some()
    }

    fn prepare_diagnostics_lint(&mut self) {
        let profile_id = self
            .state
            .mod_data
            .profiles
            .get(&self.state.mod_data.active_profile)
            .map(|profile| profile.id.clone());
        if self.diagnostics.lint_profile_id != profile_id {
            let mods = self.enabled_lint_specs();
            self.lint_state.lint_selected_mods = mods.iter().cloned().collect();
            self.lint_state.lint_focus = mods.first().cloned();
            self.lint_state.lint_filter.clear();
            self.lint_state.lint_focus_filter.clear();
            self.diagnostics.lint_profile_id = profile_id;
        }
    }
}
