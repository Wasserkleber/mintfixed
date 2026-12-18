//! Runtime-only UI state grouped by responsibility. Persistent data stays in State.
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use crate::gui::{
    LastAction, PendingReplacementAddition, SpecFetchProgress,
    lint::{self, LintOptions},
    message::{self, MessageHandle},
    request_counter::RequestID,
    unavailable_mods,
};
use crate::mod_lints::LintReport;
use crate::providers::{ModInfo, ModSpecification};

#[derive(Default)]
pub(in crate::gui) struct LintUiState {
    pub(in crate::gui) lint_rid: Option<MessageHandle<()>>,
    pub(in crate::gui) lint_report: Option<LintReport>,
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
    pub(in crate::gui) install_profile_id: Option<String>,
    pub(in crate::gui) integrate_rid:
        Option<MessageHandle<HashMap<ModSpecification, SpecFetchProgress>>>,
    // Tracks only installations started by Update Cache, not manual installations.
    pub(in crate::gui) cache_install_rid: Option<RequestID>,
    pub(in crate::gui) cache_version_updates:
        Vec<crate::gui::dialogs::cache_updates::VersionChange>,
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
            install_profile_id: None,
            integrate_rid: None,
            pak_fix_download: None,
            pak_fix_scan: None,
            pak_fix_identities: None,
            cache_install_rid: None,
            cache_version_updates: Vec::new(),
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
    mod_errors: Vec<(ProblematicModKey, ModError)>,
    saved_archive_errors: Vec<SavedArchiveError>,
    last_archive_save: Option<Instant>,
    last_archive_check: Option<Instant>,
    archive_error_check: Option<std::sync::mpsc::Receiver<ArchiveEvidenceList>>,
    pub(in crate::gui) mod_error_revision: Option<(u64, (u64, u64))>,
}

/// Provider failures are mod-wide; archive failures refer to a particular file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::gui) enum ProblematicModKey {
    Modio(u32),
    ModioArchive(u32, u32),
    Source(ModSpecification),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::gui) enum ModErrorKind {
    UnsupportedUe4ss,
    MissingPak,
    Pak,
    PakInspection,
    FileAccess,
    Provider,
    ProviderMetadata,
    Other,
}

struct ModError {
    message: String,
    kind: ModErrorKind,
    evidence: Option<ArchiveErrorEvidence>,
}

impl ProblematicModKey {
    pub(in crate::gui) fn archive(info: &ModInfo) -> Self {
        if info.provider == "modio"
            && let Some((id, file)) = crate::providers::modio::pinned_file(&info.resolution.url.0)
        {
            return Self::ModioArchive(id, file);
        }
        Self::Source(info.spec.clone())
    }

    pub(in crate::gui) fn matches(&self, spec: &ModSpecification, info: Option<&ModInfo>) -> bool {
        match self {
            Self::Modio(id) => {
                info.and_then(|info| info.modio_id)
                    .or_else(|| spec.dependency_identity().and_then(|(_, id)| id))
                    == Some(*id)
            }
            Self::ModioArchive(id, file) => {
                // An explicit pin wins even if stale metadata describes Latest.
                let selected = crate::providers::modio::pinned_file(&spec.url).or_else(|| {
                    info.filter(|info| info.provider == "modio")
                        .and_then(|info| {
                            crate::providers::modio::pinned_file(&info.resolution.url.0)
                        })
                });
                selected == Some((*id, *file))
            }
            Self::Source(source) => source.url == spec.url,
        }
    }

    pub(in crate::gui) fn label(&self) -> String {
        match self {
            Self::Modio(_) | Self::ModioArchive(..) => "mod.io mod".to_owned(),
            Self::Source(spec) => spec.url.clone(),
        }
    }
}

/// The badge and Diagnostics use the same classification for invalid PAK paths.
pub(in crate::gui) fn invalid_pak_path_messages(
    message: &str,
) -> Option<(&'static str, &'static str)> {
    let (_, path) = message.split_once("invalid PAK asset path '")?;
    let rogue_core = path
        .split_once("'")
        .and_then(|(path, _)| path.split('/').next())
        .is_some_and(|root| root.eq_ignore_ascii_case("RogueCore"));
    Some(if rogue_core {
        (
            "Incompatible Rogue Core mod.",
            "Rogue Core mod; incompatible with DRG.",
        )
    } else {
        (
            "Invalid PAK asset path.",
            "Invalid asset path or mount point.",
        )
    })
}

impl ModErrorKind {
    fn badge_summary(self, message: &str) -> &'static str {
        match self {
            Self::UnsupportedUe4ss => "UE4SS mods are unsupported.",
            Self::MissingPak => "ZIP contains no PAK file.",
            Self::Pak => invalid_pak_path_messages(message)
                .map_or("PAK processing failed.", |(short, _)| short),
            Self::PakInspection => "Asset inspection incomplete.",
            Self::FileAccess => "Mod file access failed.",
            Self::Provider => "Mod provider error.",
            Self::ProviderMetadata => "Mod metadata unavailable.",
            Self::Other => "Mod processing failed.",
        }
    }

    fn from_integration(error: &crate::integrate::IntegrationError) -> Self {
        use crate::integrate::IntegrationError;
        match error {
            IntegrationError::UnsupportedUe4ss => Self::UnsupportedUe4ss,
            IntegrationError::ArchiveMissingPak => Self::MissingPak,
            IntegrationError::CtxtRepakError { .. }
            | IntegrationError::ModfileInvalidAssetPath { .. } => Self::Pak,
            IntegrationError::ModfileAssetInspection { .. } => Self::PakInspection,
            IntegrationError::CtxtIoError { .. } | IntegrationError::IoError { .. } => {
                Self::FileAccess
            }
            IntegrationError::ProviderError { .. } | IntegrationError::CtxtDownloadError { .. } => {
                Self::Provider
            }
            IntegrationError::CtxtGenericError { source, .. } => source
                .downcast_ref::<IntegrationError>()
                .map_or(Self::Other, Self::from_integration),
            _ => Self::Other,
        }
    }
}

impl StatusUiState {
    pub(in crate::gui) fn record_problematic_mod(&mut self, id: Option<u32>, message: String) {
        if let Some(id) = id {
            self.append_problematic_error(
                ProblematicModKey::Modio(id),
                message,
                ModErrorKind::ProviderMetadata,
            );
        }
    }

    pub(in crate::gui) fn problematic_errors(
        &self,
    ) -> impl Iterator<Item = (ProblematicModKey, &str)> + '_ {
        self.mod_errors
            .iter()
            .map(|(key, error)| (key.clone(), error.message.as_str()))
    }

    pub(in crate::gui) fn problematic_error_kind(&self, key: &ProblematicModKey) -> ModErrorKind {
        self.mod_errors
            .iter()
            .find(|(existing, _)| existing == key)
            .map_or(ModErrorKind::Other, |(_, error)| error.kind)
    }

    fn append_problematic_error(
        &mut self,
        key: ProblematicModKey,
        message: String,
        kind: ModErrorKind,
    ) {
        self.mod_error_revision = None;
        let error = ModError {
            message,
            kind,
            evidence: None,
        };
        if let Some((_, existing)) = self
            .mod_errors
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            // A temporary download failure must not discard confirmed archive evidence.
            if matches!(
                kind,
                ModErrorKind::Provider | ModErrorKind::ProviderMetadata
            ) && existing.evidence.is_some()
            {
                return;
            }
            *existing = error;
        } else {
            self.mod_errors.push((key, error));
        }
    }

    pub(in crate::gui) fn record_integration_errors(
        &mut self,
        error: &crate::integrate::IntegrationError,
    ) {
        use crate::integrate::IntegrationError;
        if let IntegrationError::ArchiveErrors { errors }
        | IntegrationError::DownloadErrors { errors } = error
        {
            for error in errors {
                self.record_integration_errors(error);
            }
            return;
        }
        let key = error
            .mod_info()
            .map(ProblematicModKey::archive)
            .or_else(|| error.opt_mod_id().map(ProblematicModKey::Modio));
        if let Some(key) = key {
            self.append_problematic_error(
                key,
                error.to_string(),
                ModErrorKind::from_integration(error),
            );
        }
    }

    pub(in crate::gui) fn metadata_failure_ids(&self) -> Vec<u32> {
        self.mod_errors
            .iter()
            .filter_map(|(key, error)| match key {
                ProblematicModKey::Modio(id) if error.kind == ModErrorKind::ProviderMetadata => {
                    Some(*id)
                }
                _ => None,
            })
            .collect()
    }

    pub(in crate::gui) fn clear_recovered_metadata(&mut self, recovered: &[u32]) {
        self.mod_errors.retain(|(key, error)| {
            !(error.kind == ModErrorKind::ProviderMetadata
                && matches!(key, ProblematicModKey::Modio(id) if recovered.contains(id)))
        });
    }

    pub(in crate::gui) fn clear_recovered_downloads(&mut self, recovered: &[ProblematicModKey]) {
        self.mod_errors.retain(|(key, error)| {
            error.kind != ModErrorKind::Provider || !recovered.contains(key)
        });
    }

    pub(in crate::gui) fn remove_problematic_key(&mut self, removed: &ProblematicModKey) {
        self.mod_errors.retain(|(key, _)| key != removed);
    }

    /// Successful installation validates only the archives actually selected for it.
    pub(in crate::gui) fn clear_validated_mod_errors(&mut self, validated: &[ProblematicModKey]) {
        self.mod_errors.retain(|(key, _)| !validated.contains(key));
    }

    /// A reused PAK was not scanned again. Keep its nonfatal inspection findings
    /// until a new scan validates the relevant archive or its evidence changes.
    pub(in crate::gui) fn clear_install_mod_errors(
        &mut self,
        validated: &[ProblematicModKey],
        rescanned: bool,
    ) {
        if rescanned {
            self.clear_validated_mod_errors(validated);
        } else {
            self.mod_errors.retain(|(key, error)| {
                !validated.contains(key) || error.kind == ModErrorKind::PakInspection
            });
        }
    }

    fn matching_mod_errors<'a>(
        &'a self,
        spec: &'a ModSpecification,
        info: Option<&'a ModInfo>,
    ) -> impl Iterator<Item = &'a ModError> + 'a {
        self.mod_errors
            .iter()
            .filter_map(move |(key, error)| key.matches(spec, info).then_some(error))
    }

    pub(in crate::gui) fn append_matching_mod_errors(
        &self,
        spec: &ModSpecification,
        info: Option<&ModInfo>,
        messages: &mut Vec<String>,
    ) {
        for error in self.matching_mod_errors(spec, info) {
            if !messages.contains(&error.message) {
                messages.push(error.message.clone());
            }
        }
    }

    /// Keep raw errors for logs, preflight and Diagnostics. Only the row badge
    /// receives these short, typed summaries. Count distinct original errors
    /// even when their summaries happen to be identical.
    pub(in crate::gui) fn matching_mod_error_summaries(
        &self,
        spec: &ModSpecification,
        info: Option<&ModInfo>,
    ) -> Vec<&'static str> {
        let mut seen = BTreeSet::new();
        self.matching_mod_errors(spec, info)
            .filter(|error| seen.insert(error.message.as_str()))
            .map(|error| error.kind.badge_summary(&error.message))
            .collect()
    }
}

#[cfg(test)]
mod problematic_mod_diagnostics_tests {
    use super::*;

    #[test]
    fn badge_summaries_are_short_and_use_the_recorded_error_kind() {
        let message = "mod \"Long_Name.zip\": failed to integrate: very long technical detail";
        for (kind, expected) in [
            (
                ModErrorKind::UnsupportedUe4ss,
                "UE4SS mods are unsupported.",
            ),
            (ModErrorKind::MissingPak, "ZIP contains no PAK file."),
            (ModErrorKind::Pak, "PAK processing failed."),
            (ModErrorKind::PakInspection, "Asset inspection incomplete."),
            (ModErrorKind::FileAccess, "Mod file access failed."),
            (ModErrorKind::Provider, "Mod provider error."),
            (ModErrorKind::ProviderMetadata, "Mod metadata unavailable."),
            (ModErrorKind::Other, "Mod processing failed."),
        ] {
            assert_eq!(kind.badge_summary(message), expected);
        }
        assert_eq!(
            ModErrorKind::Pak.badge_summary(
                "mod \"Example.pak\": invalid PAK asset path 'RogueCore/Content/Icon.uasset'"
            ),
            "Incompatible Rogue Core mod."
        );
        assert_eq!(
            ModErrorKind::Pak.badge_summary("invalid PAK asset path 'FSD/Broken.uasset'"),
            "Invalid PAK asset path."
        );
    }

    #[test]
    fn badge_summaries_preserve_matching_and_full_error_details() {
        let mut status = StatusUiState::default();
        let spec = ModSpecification::new("https://mod.io/g/drg/m/example#42/100".into());
        let other = ModSpecification::new("https://mod.io/g/drg/m/example#42/101".into());
        let raw = "mod \"Very_Long_Name.zip\": failed to integrate: ZIP archive does not contain a PAK file";
        status.append_problematic_error(
            ProblematicModKey::ModioArchive(42, 100),
            raw.into(),
            ModErrorKind::MissingPak,
        );
        status.append_problematic_error(
            ProblematicModKey::Modio(42),
            "metadata request failed".into(),
            ModErrorKind::ProviderMetadata,
        );
        assert_eq!(
            status.matching_mod_error_summaries(&spec, None),
            vec!["ZIP contains no PAK file.", "Mod metadata unavailable."]
        );
        assert_eq!(
            status.matching_mod_error_summaries(&other, None),
            vec!["Mod metadata unavailable."]
        );
        let mut messages = Vec::new();
        status.append_matching_mod_errors(&spec, None, &mut messages);
        assert_eq!(
            messages,
            vec![raw.to_owned(), "metadata request failed".to_owned()]
        );
    }

    #[test]
    fn multiple_mod_errors_keep_distinct_sources_and_clear_individually() {
        let mut status = StatusUiState::default();
        let a = ModSpecification::new("C:/a/broken.zip".into());
        let b = ModSpecification::new("C:/b/broken.zip".into());
        let first = ProblematicModKey::Source(a);
        let second = ProblematicModKey::Source(b.clone());
        status.append_problematic_error(first.clone(), "one".into(), ModErrorKind::MissingPak);
        status.append_problematic_error(second.clone(), "two".into(), ModErrorKind::MissingPak);
        status.record_problematic_mod(Some(42), "three".into());
        status.record_problematic_mod(None, "unrelated".into());
        assert_eq!(status.problematic_errors().count(), 3);
        let mut messages = Vec::new();
        status.append_matching_mod_errors(&b, None, &mut messages);
        assert_eq!(messages, vec!["two".to_owned()]);
        status.remove_problematic_key(&first);
        assert_eq!(status.problematic_errors().count(), 2);
        status.clear_validated_mod_errors(&[second]);
        assert_eq!(status.problematic_errors().count(), 1);
        assert_eq!(
            status.problematic_errors().next().unwrap().0,
            ProblematicModKey::Modio(42)
        );
    }

    #[test]
    fn local_mod_error_matches_only_its_source_and_clears() {
        let mut status = StatusUiState::default();
        let local = ModSpecification::new("C:/mods/broken.zip".into());
        let other = ModSpecification::new("D:/mods/broken.zip".into());
        let key = ProblematicModKey::Source(local.clone());
        status.append_problematic_error(key.clone(), "no pak".into(), ModErrorKind::MissingPak);
        assert!(key.matches(&local, None));
        assert!(!key.matches(&other, None));
        status.remove_problematic_key(&key);
        assert_eq!(status.problematic_errors().count(), 0);
    }

    #[test]
    fn mod_error_archive_version_is_not_mod_wide() {
        let first = ModSpecification::new("https://mod.io/g/drg/m/example#42/100".into());
        let second = ModSpecification::new("https://mod.io/g/drg/m/example#42/101".into());
        let key = ProblematicModKey::ModioArchive(42, 100);
        assert!(key.matches(&first, None));
        assert!(!key.matches(&second, None));
        assert!(ProblematicModKey::Modio(42).matches(&second, None));
    }

    #[test]
    fn error_details_follow_the_mod_badge_not_the_status_bar() {
        let mut status = StatusUiState::default();
        status.record_problematic_mod(Some(42), "old error".into());
        status.last_action = Some(LastAction::success("Copied URL".into()));
        status.record_problematic_mod(None, "unrelated error".into());
        assert_eq!(status.problematic_errors().next().unwrap().1, "old error");
        status.record_problematic_mod(Some(42), "updated error".into());
        assert_eq!(status.problematic_errors().count(), 1);
        assert_eq!(
            status.problematic_errors().next().unwrap().1,
            "updated error"
        );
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
        assert_eq!(status.problematic_errors().count(), 0);
    }
}

/// File metadata observed before and after the failed archive validation.
/// This deliberately does not hash every installed PAK again on the UI thread.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ArchiveErrorStamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl ArchiveErrorStamp {
    fn read(path: &std::path::Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::gui) struct ArchiveErrorEvidence {
    path: PathBuf,
    source: ModSpecification,
    stamp: ArchiveErrorStamp,
}

impl ArchiveErrorEvidence {
    pub(in crate::gui) fn capture(info: &ModInfo, path: &std::path::Path) -> Option<Self> {
        let path = std::path::absolute(path).ok()?;
        let stamp = ArchiveErrorStamp::read(&path)?;
        Some(Self {
            path,
            source: info.spec.clone(),
            stamp,
        })
    }

    fn is_current(&self) -> bool {
        ArchiveErrorStamp::read(&self.path).as_ref() == Some(&self.stamp)
    }
}

pub(in crate::gui) type ArchiveEvidenceList = Vec<(ProblematicModKey, ArchiveErrorEvidence)>;

/// The integration worker reports evidence only for attributable, stable archive failures.
pub(in crate::gui) fn confirmed_archive_evidence(
    error: &crate::integrate::IntegrationError,
    candidates: ArchiveEvidenceList,
) -> ArchiveEvidenceList {
    confirmed_archive_evidence_for(std::slice::from_ref(error), candidates)
}

pub(in crate::gui) fn confirmed_archive_evidence_for(
    errors: &[crate::integrate::IntegrationError],
    candidates: ArchiveEvidenceList,
) -> ArchiveEvidenceList {
    use crate::integrate::IntegrationError;
    fn matches_error(key: &ProblematicModKey, error: &IntegrationError) -> bool {
        if let IntegrationError::ArchiveErrors { errors } = error {
            return errors.iter().any(|error| matches_error(key, error));
        }
        ModErrorKind::from_integration(error).is_persistable()
            && error
                .mod_info()
                .is_some_and(|info| ProblematicModKey::archive(info) == *key)
    }
    candidates
        .into_iter()
        .filter(|(key, evidence)| {
            errors.iter().any(|error| matches_error(key, error)) && evidence.is_current()
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SavedArchiveError {
    key: ProblematicModKey,
    kind: ModErrorKind,
    message: String,
    evidence: ArchiveErrorEvidence,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedArchiveErrors {
    schema: u32,
    errors: Vec<SavedArchiveError>,
}

const ARCHIVE_ERROR_SCHEMA: u32 = 1;
const ARCHIVE_ERROR_FILE: &str = "mod_errors.json";
const ARCHIVE_ERROR_RECHECK: std::time::Duration = std::time::Duration::from_secs(3);

impl ModErrorKind {
    fn is_persistable(self) -> bool {
        matches!(
            self,
            Self::UnsupportedUe4ss | Self::MissingPak | Self::Pak | Self::PakInspection
        )
    }
}

impl StatusUiState {
    /// Archive evidence is captured in the installation worker, not guessed from a URL.
    pub(in crate::gui) fn attach_archive_evidence(&mut self, evidence: ArchiveEvidenceList) {
        for (key, evidence) in evidence {
            if let Some((_, error)) = self
                .mod_errors
                .iter_mut()
                .find(|(existing, _)| *existing == key)
                && error.kind.is_persistable()
            {
                error.evidence = Some(evidence);
            }
        }
    }

    /// Do not discard an archived error just because Latest has not been resolved yet.
    pub(in crate::gui) fn unresolved_archive_reference(
        &self,
        key: &ProblematicModKey,
        spec: &ModSpecification,
    ) -> bool {
        matches!(key, ProblematicModKey::ModioArchive(..))
            && crate::providers::modio::pinned_file(&spec.url).is_none()
            && self.mod_errors.iter().any(|(existing, error)| {
                existing == key
                    && error
                        .evidence
                        .as_ref()
                        .is_some_and(|evidence| spec.matches_identity(&evidence.source))
            })
    }

    pub(in crate::gui) fn load_archive_errors(directory: &std::path::Path) -> Self {
        let mut status = Self::default();
        let path = directory.join(ARCHIVE_ERROR_FILE);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return status,
            Err(error) => {
                tracing::warn!(%error, "Could not open saved mod errors");
                return status;
            }
        };
        let saved: SavedArchiveErrors = match serde_json::from_reader(std::io::BufReader::new(file))
        {
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(%error, "Could not read saved mod errors");
                return status;
            }
        };
        if saved.schema != ARCHIVE_ERROR_SCHEMA {
            return status;
        }
        status.saved_archive_errors = saved.errors;
        for item in status.saved_archive_errors.clone() {
            if item.kind.is_persistable()
                && !matches!(&item.key, ProblematicModKey::Modio(_))
                && item.evidence.is_current()
            {
                status.append_problematic_error(item.key.clone(), item.message, item.kind);
                status.attach_archive_evidence(vec![(item.key, item.evidence)]);
            }
        }
        status
    }

    fn archive_error_snapshot(&self) -> Vec<SavedArchiveError> {
        self.mod_errors
            .iter()
            .filter_map(|(key, error)| {
                if !error.kind.is_persistable() {
                    return None;
                }
                Some(SavedArchiveError {
                    key: key.clone(),
                    kind: error.kind,
                    message: error.message.clone(),
                    evidence: error.evidence.clone()?,
                })
            })
            .collect()
    }

    /// Write only changed snapshots; a failed write leaves the previous complete file intact.
    fn save_archive_errors(&mut self, directory: &std::path::Path) {
        let snapshot = self.archive_error_snapshot();
        if snapshot == self.saved_archive_errors {
            return;
        }
        let now = Instant::now();
        if self
            .last_archive_save
            .is_some_and(|last| now.duration_since(last) < std::time::Duration::from_secs(1))
        {
            return;
        }
        self.last_archive_save = Some(now);
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            std::fs::create_dir_all(directory)?;
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(
                temp.as_file_mut(),
                &SavedArchiveErrors {
                    schema: ARCHIVE_ERROR_SCHEMA,
                    errors: snapshot.clone(),
                },
            )?;
            temp.as_file().sync_all()?;
            temp.persist(directory.join(ARCHIVE_ERROR_FILE))
                .map_err(|error| error.error)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.saved_archive_errors = snapshot;
                self.last_archive_save = None;
            }
            Err(error) => tracing::warn!(%error, "Could not save mod errors"),
        }
    }

    /// Ignore stale worker results if a newer error replaced the evidence while checking.
    fn invalidate_changed_archive_errors(
        &mut self,
        changed: &[(ProblematicModKey, ArchiveErrorEvidence)],
    ) {
        self.mod_errors.retain(|(key, error)| {
            !changed.iter().any(|(old_key, old_evidence)| {
                old_key == key && error.evidence.as_ref() == Some(old_evidence)
            })
        });
    }

    pub(in crate::gui) fn maintain_archive_errors(
        &mut self,
        directory: &std::path::Path,
        ctx: &egui::Context,
    ) {
        use std::sync::mpsc::TryRecvError;
        if let Some(receiver) = &self.archive_error_check {
            match receiver.try_recv() {
                Ok(changed) => {
                    self.archive_error_check = None;
                    self.invalidate_changed_archive_errors(&changed);
                }
                Err(TryRecvError::Disconnected) => self.archive_error_check = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let now = Instant::now();
        let has_evidence = self
            .mod_errors
            .iter()
            .any(|(_, error)| error.evidence.is_some());
        if has_evidence
            && self.archive_error_check.is_none()
            && self
                .last_archive_check
                .is_none_or(|last| now.duration_since(last) >= ARCHIVE_ERROR_RECHECK)
        {
            self.last_archive_check = Some(now);
            let candidates: ArchiveEvidenceList = self
                .mod_errors
                .iter()
                .filter_map(|(key, error)| Some((key.clone(), error.evidence.clone()?)))
                .collect();
            let (sender, receiver) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            match std::thread::Builder::new()
                .name("mod-error-recheck".into())
                .spawn(move || {
                    let changed = candidates
                        .into_iter()
                        .filter(|(_, evidence)| !evidence.is_current())
                        .collect();
                    let _ = sender.send(changed);
                    ctx.request_repaint();
                }) {
                Ok(_) => self.archive_error_check = Some(receiver),
                Err(error) => tracing::warn!(%error, "Could not start mod error recheck"),
            }
        }
        self.save_archive_errors(directory);
        if has_evidence || self.archive_error_check.is_some() {
            ctx.request_repaint_after(ARCHIVE_ERROR_RECHECK);
        }
        if self.archive_error_snapshot() != self.saved_archive_errors {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod persistent_mod_error_tests {
    use super::*;

    fn evidence(path: &std::path::Path) -> ArchiveErrorEvidence {
        ArchiveErrorEvidence {
            path: path.to_owned(),
            source: ModSpecification::new(path.to_string_lossy().into_owned()),
            stamp: ArchiveErrorStamp::read(path).unwrap(),
        }
    }

    #[test]
    fn asset_inspection_warning_persists_on_pak_reuse_and_clears_after_rescan() {
        use crate::integrate::IntegrationError;
        use crate::providers::ModResolution;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unverified.pak");
        std::fs::write(&path, b"archive under inspection").unwrap();
        let source = ModSpecification::new(path.to_string_lossy().into_owned());
        let info = ModInfo {
            provider: "file",
            name: "unverified.pak".into(),
            spec: source.clone(),
            versions: vec![],
            resolution: ModResolution::unresolvable(
                source.url.clone().into(),
                "unverified.pak".into(),
            ),
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_tags: None,
            modio_id: None,
        };
        let finding = IntegrationError::ModfileAssetInspection {
            mod_info: Box::new(info.clone()),
            count: 2,
            details: "example parser error".into(),
        };
        let key = ProblematicModKey::archive(&info);
        let mut status = StatusUiState::default();
        status.record_integration_errors(&finding);
        status.attach_archive_evidence(confirmed_archive_evidence_for(
            &[finding],
            vec![(
                key.clone(),
                ArchiveErrorEvidence::capture(&info, &path).unwrap(),
            )],
        ));
        status.save_archive_errors(dir.path());
        let mut status = StatusUiState::load_archive_errors(dir.path());
        assert_eq!(
            status.problematic_error_kind(&key),
            ModErrorKind::PakInspection
        );
        status.clear_install_mod_errors(std::slice::from_ref(&key), false);
        assert_eq!(status.problematic_errors().count(), 1);
        status.clear_install_mod_errors(std::slice::from_ref(&key), true);
        assert_eq!(status.problematic_errors().count(), 0);
    }

    #[test]
    fn invalid_pak_asset_path_is_attributed_and_persisted_until_archive_changes() {
        use crate::integrate::IntegrationError;
        use crate::providers::ModResolution;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.pak");
        std::fs::write(&path, b"broken original archive").unwrap();
        let source = ModSpecification::new(path.to_string_lossy().into_owned());
        let info = ModInfo {
            provider: "file",
            name: "broken.pak".into(),
            spec: source.clone(),
            versions: vec![],
            resolution: ModResolution::unresolvable(source.url.clone().into(), "broken.pak".into()),
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_tags: None,
            modio_id: None,
        };
        let error = IntegrationError::ModfileInvalidAssetPath {
            mod_info: Box::new(info.clone()),
            asset_path: "FSD/Jellyfish/Broken.uasset".into(),
            mount_point: "../../../FSD/".into(),
        };

        assert_eq!(ModErrorKind::from_integration(&error), ModErrorKind::Pak);
        let key = ProblematicModKey::archive(&info);
        assert_eq!(key, ProblematicModKey::Source(source.clone()));
        let candidates = vec![(
            key.clone(),
            ArchiveErrorEvidence::capture(&info, &path).unwrap(),
        )];
        let evidence = confirmed_archive_evidence(&error, candidates);
        assert_eq!(evidence.len(), 1);

        let mut status = StatusUiState::default();
        status.record_integration_errors(&error);
        assert_eq!(status.problematic_error_kind(&key), ModErrorKind::Pak);
        let mut messages = Vec::new();
        status.append_matching_mod_errors(&source, Some(&info), &mut messages);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("invalid PAK asset path"));
        let other =
            ModSpecification::new(dir.path().join("other.pak").to_string_lossy().into_owned());
        let mut other_messages = Vec::new();
        status.append_matching_mod_errors(&other, None, &mut other_messages);
        assert!(other_messages.is_empty());

        status.attach_archive_evidence(evidence);
        status.save_archive_errors(dir.path());
        let restored = StatusUiState::load_archive_errors(dir.path());
        assert_eq!(restored.problematic_error_kind(&key), ModErrorKind::Pak);
        assert_eq!(restored.problematic_errors().count(), 1);

        std::fs::write(&path, b"replacement archive with different length").unwrap();
        assert_eq!(
            StatusUiState::load_archive_errors(dir.path())
                .problematic_errors()
                .count(),
            0
        );
    }

    #[test]
    fn persistent_mod_errors_round_trip_and_changed_archive_is_not_restored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.zip");
        std::fs::write(&path, b"broken").unwrap();
        let proof = evidence(&path);
        let key = ProblematicModKey::Source(proof.source.clone());
        let mut status = StatusUiState::default();
        status.append_problematic_error(
            key.clone(),
            "missing pak".into(),
            ModErrorKind::MissingPak,
        );
        status.attach_archive_evidence(vec![(key, proof)]);
        status.record_problematic_mod(Some(42), "temporary network error".into());
        status.save_archive_errors(dir.path());
        let restored = StatusUiState::load_archive_errors(dir.path());
        assert_eq!(restored.problematic_errors().count(), 1);
        assert_eq!(
            restored.problematic_errors().next().unwrap().1,
            "missing pak"
        );
        std::fs::write(&path, b"replacement archive with a different length").unwrap();
        assert_eq!(
            StatusUiState::load_archive_errors(dir.path())
                .problematic_errors()
                .count(),
            0
        );
    }

    #[test]
    fn persistent_mod_errors_ignore_stale_worker_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.zip");
        std::fs::write(&path, b"old").unwrap();
        let old = evidence(&path);
        let key = ProblematicModKey::Source(old.source.clone());
        let mut status = StatusUiState::default();
        status.append_problematic_error(key.clone(), "old".into(), ModErrorKind::MissingPak);
        status.attach_archive_evidence(vec![(key.clone(), old.clone())]);
        std::fs::write(&path, b"new broken archive").unwrap();
        assert!(!old.is_current());
        let new = evidence(&path);
        status.append_problematic_error(key.clone(), "new".into(), ModErrorKind::Pak);
        status.attach_archive_evidence(vec![(key.clone(), new.clone())]);
        status.invalidate_changed_archive_errors(&[(key.clone(), old)]);
        assert_eq!(status.problematic_errors().next().unwrap().1, "new");
        std::fs::remove_file(&path).unwrap();
        assert!(!new.is_current());
        status.invalidate_changed_archive_errors(&[(key, new)]);
        assert_eq!(status.problematic_errors().count(), 0);
    }

    #[test]
    fn persistent_mod_errors_success_removes_only_validated_archive() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.zip");
        let second = dir.path().join("second.zip");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(&second, b"two").unwrap();
        let mut status = StatusUiState::default();
        let a = evidence(&first);
        let b = evidence(&second);
        let first_key = ProblematicModKey::Source(a.source.clone());
        let second_key = ProblematicModKey::Source(b.source.clone());
        status.append_problematic_error(
            first_key.clone(),
            "first".into(),
            ModErrorKind::MissingPak,
        );
        status.append_problematic_error(second_key.clone(), "second".into(), ModErrorKind::Pak);
        status.attach_archive_evidence(vec![(first_key.clone(), a), (second_key.clone(), b)]);
        status.clear_validated_mod_errors(&[first_key]);
        status.save_archive_errors(dir.path());
        assert_eq!(
            StatusUiState::load_archive_errors(dir.path())
                .problematic_errors()
                .next()
                .unwrap()
                .0,
            second_key
        );
    }
}

#[cfg(test)]
mod final_diagnostics_correctness_tests {
    use super::*;

    #[test]
    fn final_correctness_recovery_clears_only_the_verified_error_kind() {
        let mut status = StatusUiState::default();
        let failed_download = ProblematicModKey::ModioArchive(42, 100);
        let broken_archive = ProblematicModKey::ModioArchive(42, 101);
        status.record_problematic_mod(Some(42), "metadata failed".into());
        status.record_problematic_mod(Some(43), "unrelated metadata failed".into());
        status.append_problematic_error(
            failed_download.clone(),
            "download failed".into(),
            ModErrorKind::Provider,
        );
        status.append_problematic_error(
            broken_archive.clone(),
            "missing pak".into(),
            ModErrorKind::MissingPak,
        );
        status.clear_recovered_metadata(&[42]);
        assert_eq!(status.metadata_failure_ids(), vec![43]);
        assert_eq!(
            status.problematic_error_kind(&failed_download),
            ModErrorKind::Provider
        );
        status.clear_recovered_downloads(&[failed_download, broken_archive.clone()]);
        assert_eq!(status.problematic_errors().count(), 2);
        assert_eq!(
            status.problematic_error_kind(&broken_archive),
            ModErrorKind::MissingPak
        );
    }
}
