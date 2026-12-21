//! Diagnostic page state and integration with the existing mod-management tools.
use crate::gui::*;

mod conflict_lookup;
mod failure;
pub(in crate::gui) use failure::{DiagnosticFailure, DiagnosticTarget, install_spec_eligible};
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
    Logs,
}

impl Section {
    const ALL: [Self; 3] = [Self::Overview, Self::Lint, Self::Logs];

    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Lint => "Lint mods",
            Self::Logs => "Logs & files",
        }
    }
}

/// Priority for mixed group findings: recorded errors, missing files, unavailable mods.
/// An overridden PAK fix has its own badge; a collapsed group shows it only when nothing worse is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::gui) enum BadgeDiagnostic {
    PakFixes,
    Unavailable,
    Missing,
    ModErrors,
}

#[derive(Default)]
pub(in crate::gui) struct DiagnosticsState {
    pub(in crate::gui) section: Section,
    pub(in crate::gui) focus_unavailable: bool,
    pending_installation: bool,
    conflict_lookup: Option<conflict_lookup::ConflictLookup>,
    force_conflict_scan: bool,
    missing: Option<overview::MissingScan>,
    refresh_requested: bool,
    lint_profile_id: Option<String>,
    lint_data_revision: Option<u64>,
    status_profile_id: Option<String>,
}

impl DiagnosticsState {
    pub(in crate::gui) fn invalidate_conflict_report(&mut self) {
        self.conflict_lookup = None;
    }

    pub(in crate::gui) fn take_force_conflict_scan(&mut self) -> bool {
        std::mem::take(&mut self.force_conflict_scan)
    }
}

impl App {
    fn rescan_asset_conflicts(&mut self, ctx: &egui::Context) {
        if self.diagnostics_busy() || self.state.config.drg_pak_path.is_none() {
            return;
        }
        self.diagnostics.force_conflict_scan = true;
        self.start_install_for_active(ctx);
        // Preflight may have refused to start; never leak a force request to another job.
        self.diagnostics.force_conflict_scan = false;
    }

    pub(in crate::gui) fn open_diagnostics(&mut self, section: Section) {
        self.main_tab = MainTab::Diagnostics;
        self.diagnostics.section = section;
    }

    pub(in crate::gui) fn diagnostics_busy(&self) -> bool {
        self.consolidation.is_some()
            || self.pak_fix_downloading()
            || self.install_operation_busy()
            || self.provider_check_busy()
            || self.lint_state.lint_rid.is_some()
            || self.resolve_state.resolve_mod_rid.is_some()
            || self.pending_group_files != 0
            || self.bitfix_menu.pending_conflict.is_some()
    }

    pub(in crate::gui) fn active_profile_id(&self) -> Option<String> {
        self.state
            .mod_data
            .profiles
            .get(&self.state.mod_data.active_profile)
            .map(|profile| profile.id.clone())
    }

    pub(in crate::gui) fn sync_profile_status(&mut self, ctx: &egui::Context) {
        let active = self.active_profile_id();
        let switched = self.diagnostics.status_profile_id != active;
        let foreign_action = self
            .status_state
            .last_action
            .as_ref()
            .is_some_and(|action| {
                action
                    .profile_id
                    .as_ref()
                    .is_some_and(|id| active.as_ref() != Some(id))
            });
        if foreign_action {
            self.status_state.last_action = None;
        }
        if switched || foreign_action {
            self.status_state.status_details = None;
            self.status_state.status_locations.clear();
            self.status_state.live_unavailable_details = false;
            ctx.data_mut(|data| {
                data.remove::<(ModSpecification, Instant)>(egui::Id::new(
                    "mintfixed-mod-error-focus",
                ))
            });
        }
        self.diagnostics.status_profile_id = active;
    }

    pub(in crate::gui) fn prepare_diagnostics_lint(&mut self) {
        let profile_id = self
            .state
            .mod_data
            .profiles
            .get(&self.state.mod_data.active_profile)
            .map(|profile| profile.id.clone());
        let revision = self.state.mod_data.revision();
        if self.diagnostics.lint_profile_id != profile_id
            || self.diagnostics.lint_data_revision != Some(revision)
        {
            if let Some(request) = self.lint_state.lint_rid.take() {
                request.handle.abort();
            }
            self.lint_state.lint_report = None;
            self.lint_state.lint_run = None;
            self.lint_state.lint_report_path = None;
            self.lint_state.lint_report_error = None;
            let mods = self.enabled_lint_specs();
            self.lint_state.lint_selected_mods = mods.iter().cloned().collect();
            self.lint_state.lint_focus = mods.first().cloned();
            self.lint_state.lint_filter.clear();
            self.lint_state.lint_focus_filter.clear();
            self.diagnostics.lint_profile_id = profile_id;
            self.diagnostics.lint_data_revision = Some(revision);
        }
    }
}
