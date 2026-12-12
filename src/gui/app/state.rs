//! Runtime-only UI state grouped by responsibility. Persistent data stays in State.
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use crate::gui::{
    LastAction, PendingReplacementAddition, SpecFetchProgress, WindowLintReport, WindowLintsToggle,
    lint::{self, LintOptions},
    message::{self, MessageHandle},
    request_counter::RequestID,
    unavailable_mods,
};
use crate::mod_lints::LintReport;
use crate::providers::ModSpecification;

#[derive(Default)]
pub(in crate::gui) struct LintUiState {
    pub(in crate::gui) lint_rid: Option<MessageHandle<()>>,
    pub(in crate::gui) lint_report_window: Option<WindowLintReport>,
    pub(in crate::gui) lint_report: Option<LintReport>,
    pub(in crate::gui) lints_toggle_window: Option<WindowLintsToggle>,
    pub(in crate::gui) lint_options: LintOptions,
    pub(in crate::gui) lint_scope: lint::LintScope,
    pub(in crate::gui) lint_selected_mods: BTreeSet<ModSpecification>,
    pub(in crate::gui) lint_focus: Option<ModSpecification>,
    pub(in crate::gui) lint_filter: String,
    pub(in crate::gui) lint_focus_filter: String,
    pub(in crate::gui) lint_run: Option<lint::LintRun>,
    pub(in crate::gui) lint_report_path: Option<PathBuf>,
    pub(in crate::gui) lint_report_error: Option<String>,
}

pub(in crate::gui) struct InstallUiState {
    pub(in crate::gui) installation_tracker: crate::state::installation_state::Tracker,
    pub(in crate::gui) history_capture: Option<crate::state::installation_state::HistoryCapture>,
    pub(in crate::gui) install_gate: std::sync::Arc<crate::state::installation_state::InstallGate>,
    pub(in crate::gui) pak_fix_download:
        Option<MessageHandle<crate::gui::dialogs::pak_fix_recommendations::DownloadJob>>,
    pub(in crate::gui) pak_fix_scan: Option<MessageHandle<()>>,
    pub(in crate::gui) pak_fix_identities:
        Option<crate::gui::dialogs::pak_fix_identity::IdentitySnapshot>,
    pub(in crate::gui) integrate_rid:
        Option<MessageHandle<HashMap<ModSpecification, SpecFetchProgress>>>,
    // Tracks only installations started by Update Cache, not manual installations.
    pub(in crate::gui) cache_install_rid: Option<RequestID>,
    pub(in crate::gui) cache_install_notice: Option<String>,
    pub(in crate::gui) cache_install_details: Option<String>,
    pub(in crate::gui) cache_install_locations: Vec<unavailable_mods::Location>,
    pub(in crate::gui) install_phase: message::InstallPhase,
    pub(in crate::gui) cache_recovery_progress: Option<(usize, usize)>,
    pub(in crate::gui) cache_recovery_last_advance: Option<Instant>,
    pub(in crate::gui) update_rid: Option<MessageHandle<()>>,
}

impl InstallUiState {
    pub(in crate::gui) fn operation_busy(&self) -> bool {
        self.integrate_rid.is_some() || self.update_rid.is_some()
    }
}

impl Default for InstallUiState {
    fn default() -> Self {
        Self {
            installation_tracker: Default::default(),
            history_capture: None,
            install_gate: Default::default(),
            integrate_rid: None,
            pak_fix_download: None,
            pak_fix_scan: None,
            pak_fix_identities: None,
            cache_install_rid: None,
            cache_install_notice: None,
            cache_install_details: None,
            cache_install_locations: Vec::new(),
            install_phase: message::InstallPhase::Resolving,
            cache_recovery_progress: None,
            cache_recovery_last_advance: None,
            update_rid: None,
        }
    }
}

#[derive(Default)]
pub(in crate::gui) struct SearchUiState {
    pub(in crate::gui) search_string: String,
    pub(in crate::gui) scroll_to_match: bool,
    pub(in crate::gui) focus_search: bool,
}

#[derive(Default)]
pub(in crate::gui) struct UpdateUiState {
    pub(in crate::gui) check_updates_rid: Option<MessageHandle<()>>,
    pub(in crate::gui) status: Option<message::ReleaseStatus>,
    pub(in crate::gui) error: Option<String>,
    pub(in crate::gui) last_checked: Option<SystemTime>,
    pub(in crate::gui) prefs: crate::gui::dialogs::update::UpdatePreferences,
    pub(in crate::gui) startup_checked: bool,
    pub(in crate::gui) pending_popup: bool,
    pub(in crate::gui) window_open: bool,
}

#[derive(Default)]
pub(in crate::gui) struct StatusUiState {
    pub(in crate::gui) last_action: Option<LastAction>,
    pub(in crate::gui) status_details: Option<String>,
    pub(in crate::gui) status_locations: Vec<unavailable_mods::Location>,
    pub(in crate::gui) unavailable_overview: unavailable_mods::Overview,
    pub(in crate::gui) live_unavailable_details: bool,
    pub(in crate::gui) show_mod_target: Option<unavailable_mods::ResolvedTarget>,
    pub(in crate::gui) problematic_mod_id: Option<u32>,
    problematic_mod_source: Option<ModSpecification>,
    problematic_mod_error: Option<String>,
    // mintfixed-multiple-mod-errors-v1
    additional_mod_errors: Vec<(ProblematicModKey, String)>,
}

// mintfixed-source-aware-mod-errors-v1
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gui) enum ProblematicModKey {
    Modio(u32),
    Source(ModSpecification),
}

impl ProblematicModKey {
    pub(in crate::gui) fn matches(&self, spec: &ModSpecification, modio_id: Option<u32>) -> bool {
        match self {
            Self::Modio(id) => modio_id == Some(*id),
            Self::Source(source) => source.url == spec.url,
        }
    }

    pub(in crate::gui) fn label(&self) -> String {
        match self {
            Self::Modio(id) => format!("mod.io ID: {id}"),
            Self::Source(spec) => spec.url.clone(),
        }
    }
}

impl StatusUiState {
    pub(in crate::gui) fn record_problematic_mod(&mut self, id: Option<u32>, message: String) {
        self.record_problematic_source(id, None, message);
    }

    pub(in crate::gui) fn record_problematic_source(
        &mut self,
        id: Option<u32>,
        source: Option<ModSpecification>,
        message: String,
    ) {
        self.additional_mod_errors.clear();
        self.problematic_mod_id = id;
        self.problematic_mod_source = if id.is_none() { source } else { None };
        self.problematic_mod_error = self.problematic_mod_key().map(|_| message);
    }

    pub(in crate::gui) fn problematic_errors(
        &self,
    ) -> impl Iterator<Item = (ProblematicModKey, &str)> + '_ {
        self.problematic_mod_key()
            .map(|key| {
                (
                    key,
                    self.problematic_mod_message()
                        .unwrap_or("This mod was flagged as problematic."),
                )
            })
            .into_iter()
            .chain(
                self.additional_mod_errors
                    .iter()
                    .map(|(key, message)| (key.clone(), message.as_str())),
            )
    }

    fn append_problematic_error(&mut self, key: ProblematicModKey, message: String) {
        if self.problematic_mod_key().as_ref() == Some(&key) {
            self.problematic_mod_error = Some(message);
        } else if let Some((_, existing)) = self
            .additional_mod_errors
            .iter_mut()
            .find(|(existing, _)| existing == &key)
        {
            *existing = message;
        } else if self.problematic_mod_key().is_none() {
            match key {
                ProblematicModKey::Modio(id) => self.problematic_mod_id = Some(id),
                ProblematicModKey::Source(source) => self.problematic_mod_source = Some(source),
            }
            self.problematic_mod_error = Some(message);
        } else {
            self.additional_mod_errors.push((key, message));
        }
    }

    pub(in crate::gui) fn record_integration_errors(
        &mut self,
        error: &crate::integrate::IntegrationError,
    ) {
        use crate::integrate::IntegrationError;
        self.record_problematic_mod(None, String::new());
        let errors = match error {
            IntegrationError::ArchiveErrors { errors } => errors.as_slice(),
            error => std::slice::from_ref(error),
        };
        for error in errors {
            let key = error
                .opt_mod_id()
                .map(ProblematicModKey::Modio)
                .or_else(|| {
                    error
                        .mod_info()
                        .map(|info| ProblematicModKey::Source(info.spec.clone()))
                });
            if let Some(key) = key {
                self.append_problematic_error(key, error.to_string());
            }
        }
    }

    pub(in crate::gui) fn remove_problematic_key(&mut self, removed: &ProblematicModKey) {
        let remaining: Vec<_> = self
            .problematic_errors()
            .filter(|(key, _)| key != removed)
            .map(|(key, message)| (key, message.to_owned()))
            .collect();
        self.record_problematic_mod(None, String::new());
        for (key, message) in remaining {
            self.append_problematic_error(key, message);
        }
    }

    pub(in crate::gui) fn append_matching_mod_errors(
        &self,
        spec: &ModSpecification,
        id: Option<u32>,
        messages: &mut Vec<String>,
    ) {
        for (key, message) in self.problematic_errors() {
            if key.matches(spec, id)
                && !messages.iter().any(|existing| existing.as_str() == message)
            {
                messages.push(message.to_owned());
            }
        }
    }

    pub(in crate::gui) fn problematic_mod_key(&self) -> Option<ProblematicModKey> {
        self.problematic_mod_id
            .map(ProblematicModKey::Modio)
            .or_else(|| {
                self.problematic_mod_source
                    .clone()
                    .map(ProblematicModKey::Source)
            })
    }

    pub(in crate::gui) fn problematic_mod_message(&self) -> Option<&str> {
        if self.problematic_mod_id.is_none() && self.problematic_mod_source.is_none() {
            return None;
        }
        self.problematic_mod_error.as_deref()
    }
}

#[cfg(test)]
mod problematic_mod_diagnostics_tests {
    use super::*;

    #[test]
    fn multiple_mod_errors_keep_distinct_sources_and_clear_individually() {
        let mut status = StatusUiState::default();
        let first = ProblematicModKey::Source(ModSpecification::new("C:/a/broken.zip".into()));
        let second = ProblematicModKey::Source(ModSpecification::new("C:/b/broken.zip".into()));
        status.append_problematic_error(first.clone(), "one".into());
        status.append_problematic_error(second.clone(), "two".into());
        status.append_problematic_error(ProblematicModKey::Modio(42), "three".into());
        assert_eq!(status.problematic_errors().count(), 3);
        let ProblematicModKey::Source(spec) = &second else {
            unreachable!()
        };
        let mut messages = Vec::new();
        status.append_matching_mod_errors(spec, None, &mut messages);
        assert_eq!(messages, vec!["two".to_owned()]);
        status.remove_problematic_key(&first);
        assert_eq!(status.problematic_errors().count(), 2);
        assert_eq!(status.problematic_mod_key(), Some(second));
        status.record_problematic_mod(None, String::new());
        assert_eq!(status.problematic_errors().count(), 0);
    }

    #[test]
    fn local_mod_error_matches_only_its_source_and_clears() {
        let mut status = StatusUiState::default();
        let local = ModSpecification::new("C:/mods/broken.zip".into());
        let other = ModSpecification::new("D:/mods/broken.zip".into());
        status.record_problematic_source(None, Some(local.clone()), "no pak".into());
        let key = status.problematic_mod_key().unwrap();
        assert!(key.matches(&local, None));
        assert!(!key.matches(&other, None));
        assert_eq!(status.problematic_mod_message(), Some("no pak"));
        status.record_problematic_mod(None, String::new());
        assert!(status.problematic_mod_key().is_none());
        assert!(status.problematic_mod_message().is_none());
        status.record_problematic_source(Some(42), Some(local.clone()), "mod.io error".into());
        assert!(
            status
                .problematic_mod_key()
                .unwrap()
                .matches(&other, Some(42))
        );
        assert!(!status.problematic_mod_key().unwrap().matches(&local, None));
    }

    #[test]
    fn error_details_follow_the_mod_badge_not_the_status_bar() {
        let mut status = StatusUiState::default();
        assert_eq!(status.problematic_mod_message(), None);
        status.record_problematic_mod(Some(6588703), "This mod requires UE4SS".into());
        assert_eq!(status.problematic_mod_id, Some(6588703));
        assert_eq!(
            status.problematic_mod_message(),
            Some("This mod requires UE4SS")
        );
        status.last_action = Some(LastAction::success("Copied URL".into()));
        assert_eq!(
            status.problematic_mod_message(),
            Some("This mod requires UE4SS")
        );
        status.problematic_mod_id = None;
        assert_eq!(status.problematic_mod_message(), None);
        status.record_problematic_mod(Some(42), "Another error".into());
        assert_eq!(status.problematic_mod_message(), Some("Another error"));
        status.record_problematic_mod(None, "Unattributed error".into());
        assert_eq!(status.problematic_mod_message(), None);
    }
}

#[derive(Default)]
pub(in crate::gui) struct ResolveUiState {
    pub(in crate::gui) resolve_mod: String,
    pub(in crate::gui) resolve_mod_rid: Option<MessageHandle<()>>,
    pub(in crate::gui) pending_replacement_addition: Option<PendingReplacementAddition>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn operation_lock_tracks_cache_and_install_until_completion_or_cancel() {
        let mut state = InstallUiState::default();
        let mut requests = crate::gui::request_counter::RequestCounter::default();
        assert!(!state.operation_busy());

        state.update_rid = Some(MessageHandle {
            rid: requests.next(),
            handle: tokio::spawn(std::future::pending::<()>()),
            state: (),
        });
        assert!(state.operation_busy());

        // The automatic integration starts before the next UI frame.
        state.update_rid.take().unwrap().handle.abort();
        state.integrate_rid = Some(MessageHandle {
            rid: requests.next(),
            handle: tokio::spawn(std::future::pending::<()>()),
            state: HashMap::new(),
        });
        state.cache_install_rid = state.integrate_rid.as_ref().map(|job| job.rid);
        assert!(state.operation_busy());
        state.integrate_rid.take().unwrap().handle.abort();
        assert!(!state.operation_busy());
        state.cache_install_rid = None;

        // An independent manual install uses the same lock.
        state.integrate_rid = Some(MessageHandle {
            rid: requests.next(),
            handle: tokio::spawn(std::future::pending::<()>()),
            state: HashMap::new(),
        });
        assert!(state.operation_busy());
        state.integrate_rid.take().unwrap().handle.abort();
        assert!(!state.operation_busy());
    }

    #[test]
    fn transient_states_start_idle() {
        let lint = LintUiState::default();
        assert!(lint.lint_rid.is_none());
        assert_eq!(lint.lint_scope, lint::LintScope::All);
        assert!(lint.lint_selected_mods.is_empty());
        assert!(lint.lint_report.is_none());
        assert!(lint.lint_report_window.is_none());

        let install = InstallUiState::default();
        assert!(install.integrate_rid.is_none());
        assert!(install.pak_fix_download.is_none());
        assert!(install.pak_fix_scan.is_none());
        assert!(install.pak_fix_identities.is_none());
        assert!(install.update_rid.is_none());
        assert!(install.cache_install_rid.is_none());
        assert!(matches!(
            install.install_phase,
            message::InstallPhase::Resolving
        ));

        let search = SearchUiState::default();
        assert!(search.search_string.is_empty());
        assert!(!search.scroll_to_match);
        assert!(!search.focus_search);

        let update = UpdateUiState::default();
        assert!(update.check_updates_rid.is_none());
        assert!(!update.window_open);
        assert!(!update.pending_popup);

        let resolve = ResolveUiState::default();
        assert!(resolve.resolve_mod.is_empty());
        assert!(resolve.resolve_mod_rid.is_none());
        assert!(resolve.pending_replacement_addition.is_none());

        let status = StatusUiState::default();
        assert!(status.last_action.is_none());
        assert!(status.status_locations.is_empty());
        assert!(status.problematic_mod_id.is_none());
    }
}
