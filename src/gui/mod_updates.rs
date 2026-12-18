//! Informational mod.io update checks. Never mutate the provider cache or install state.
use super::App;
use crate::providers::{
    ModSpecification,
    modio::{self, LatestFile},
};
use crate::state::{State, installation_state::ModioUpdateCandidates as Candidates};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::mpsc,
};

const FILE_NAME: &str = "mod_updates.json";
const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AvailableUpdate {
    pub(super) mod_id: u32,
    installed_file: u32,
    #[serde(default)]
    installed_version: Option<String>,
    pub(super) latest: LatestFile,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum UpdateTooltip {
    Summary(String),
    VersionChange { installed: String, latest: String },
}

impl AvailableUpdate {
    pub(super) fn latest_label(&self) -> &str {
        self.latest
            .version
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("New file")
    }

    fn load_installed_label(&mut self, state: &State, spec: &str) {
        let url = format!(
            "{}#{}/{}",
            spec.split('#').next().unwrap_or(spec),
            self.mod_id,
            self.installed_file
        );
        if let Some(version) = state
            .store
            .get_version_name(&ModSpecification::new(url))
            .and_then(|label| {
                label
                    .split_once(" - ")
                    .map(|(_, version)| version.to_owned())
            })
            .filter(|s| !s.trim().is_empty())
        {
            self.installed_version = Some(version);
        }
    }

    pub(super) fn installed_label(&self) -> &str {
        self.installed_version
            .as_deref()
            .unwrap_or("Installed file")
    }

    pub(super) fn tooltip_reason(&self) -> UpdateTooltip {
        // Version labels come from mod.io; do not let embedded whitespace
        // introduce extra tooltip lines.
        let installed = self
            .installed_label()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let latest = self
            .latest_label()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if self.installed_label() == self.latest_label() {
            UpdateTooltip::Summary(format!("{latest} (new file, same version label)"))
        } else {
            UpdateTooltip::VersionChange { installed, latest }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Snapshot {
    schema: u32,
    profile_id: String,
    updates: BTreeMap<String, AvailableUpdate>,
}

impl Snapshot {
    fn new(
        profile_id: String,
        candidates: &Candidates,
        latest: &BTreeMap<u32, LatestFile>,
    ) -> Self {
        let updates = candidates
            .iter()
            .filter_map(|(spec, &(id, installed))| {
                let remote = latest.get(&id)?;
                (remote.id != installed).then(|| {
                    (
                        spec.clone(),
                        AvailableUpdate {
                            mod_id: id,
                            installed_file: installed,
                            installed_version: None,
                            latest: remote.clone(),
                        },
                    )
                })
            })
            .collect();
        Self {
            schema: SCHEMA,
            profile_id,
            updates,
        }
    }

    fn retain_verified(&mut self, profile_id: &str, candidates: &Candidates) -> bool {
        if self.schema != SCHEMA || self.profile_id != profile_id {
            return false;
        }
        self.updates.retain(|spec, update| {
            candidates.get(spec) == Some(&(update.mod_id, update.installed_file))
                && update.installed_file != update.latest.id
        });
        true
    }
}

fn save_snapshot(dir: &Path, snapshot: &Snapshot) -> anyhow::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(temp.as_file_mut(), snapshot)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(FILE_NAME))
        .map_err(|error| error.error)?;
    Ok(())
}

fn load_snapshot(dir: &Path, profile_id: &str, candidates: &Candidates) -> Option<Snapshot> {
    let bytes = std::fs::read(dir.join(FILE_NAME)).ok()?;
    let mut snapshot: Snapshot = serde_json::from_slice(&bytes).ok()?;
    snapshot
        .retain_verified(profile_id, candidates)
        .then_some(snapshot)
}

fn selected_specs(state: &State) -> Option<Vec<String>> {
    Some(
        state
            .mod_data
            .try_ordered_install_entries(&state.mod_data.active_profile)
            .ok()?
            .into_iter()
            .filter(|entry| {
                state.config.bitfix_enabled || !crate::bitfix::is_patch_spec(&entry.spec)
            })
            .filter(|entry| {
                state.config.native_mods_enabled || !crate::native_mods::is_native_spec(&entry.spec)
            })
            .filter(|entry| mint_lib::mod_replacements::removal_for(&entry.spec).is_none())
            .map(|entry| entry.spec.url)
            .collect(),
    )
}

fn has_token(parameters: Option<&HashMap<String, String>>) -> bool {
    parameters
        .and_then(|p| p.get("oauth"))
        .is_some_and(|s| !s.trim().is_empty())
}

struct CheckResult {
    snapshot: Option<Snapshot>,
    persist: bool,
    rejected: bool,
    profile_id: String,
}

async fn check(
    directory: PathBuf,
    game_pak: PathBuf,
    profile_id: String,
    selection: Vec<String>,
    parameters: HashMap<String, String>,
    previous: Option<Snapshot>,
) -> CheckResult {
    if !has_token(Some(&parameters)) {
        return CheckResult {
            snapshot: None,
            persist: false,
            rejected: false,
            profile_id,
        };
    }
    let dir = directory.clone();
    let owner = profile_id.clone();
    let candidates = tokio::task::spawn_blocking(move || {
        crate::state::installation_state::recorded_modio_update_candidates(
            &dir, &game_pak, &owner, &selection,
        )
    })
    .await
    .ok()
    .flatten();
    let Some(candidates) = candidates.filter(|c| !c.is_empty()) else {
        tracing::info!("Mod update check skipped: no verified eligible installation");
        return CheckResult {
            snapshot: None,
            persist: false,
            rejected: false,
            profile_id,
        };
    };
    let ids = candidates.values().map(|&(id, _)| id).collect();
    match modio::check_latest_files(&parameters, ids).await {
        Ok(latest) => {
            let snapshot = Snapshot::new(profile_id.clone(), &candidates, &latest);
            tracing::info!(count = snapshot.updates.len(), "Mod update check complete");
            CheckResult {
                snapshot: Some(snapshot),
                persist: true,
                rejected: false,
                profile_id,
            }
        }
        Err(error) if error.is_rejected_token() => {
            // No auth prompt, provider-state changes, or persisted result changes.
            tracing::info!("Mod update check skipped: mod.io credentials rejected");
            CheckResult {
                snapshot: None,
                persist: false,
                rejected: true,
                profile_id,
            }
        }
        Err(error) => {
            // Do not log request URLs or provider credentials from the HTTP client.
            tracing::warn!(kind = ?std::mem::discriminant(&error), "Mod update check failed; keeping verified saved results");
            let snapshot = load_snapshot(&directory, &profile_id, &candidates).or_else(|| {
                previous.and_then(|mut saved| {
                    saved
                        .retain_verified(&profile_id, &candidates)
                        .then_some(saved)
                })
            });
            CheckResult {
                snapshot,
                persist: false,
                rejected: false,
                profile_id,
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ModUpdates {
    startup_attempted: bool,
    worker: Option<(tokio::task::JoinHandle<()>, mpsc::Receiver<CheckResult>)>,
    snapshot: Option<Snapshot>,
    pub(super) visible: BTreeMap<String, AvailableUpdate>,
    view_revision: Option<(String, u64)>,
    game_path: Option<PathBuf>,
    account_parameters: Option<HashMap<String, String>>,
    auth_rejected: bool,
}

impl ModUpdates {
    /// Disabled or missing configuration consumes the launch opportunity. A busy
    /// startup does not: wait for readiness without rearming after installation.
    fn take_startup_check(&mut self, enabled: bool, ready: bool) -> bool {
        if self.startup_attempted {
            return false;
        }
        if !enabled {
            self.startup_attempted = true;
            return false;
        }
        if !ready {
            return false;
        }
        self.startup_attempted = true;
        true
    }

    pub(super) fn overview_status(&self, profile_id: Option<&str>) -> &'static str {
        if self.worker.is_some() {
            "Checking..."
        } else if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| Some(snapshot.profile_id.as_str()) == profile_id)
        {
            "No known updates"
        } else {
            "Not checked"
        }
    }

    pub(super) fn installed(&mut self, profile_id: Option<&str>, candidates: Option<&Candidates>) {
        self.view_revision = None;
        // A normal reinstall may have used exactly the same cached mod files.
        // Retain only comparisons that still match the actual installed file.
        if let (Some(snapshot), Some(profile_id), Some(candidates)) =
            (&mut self.snapshot, profile_id, candidates)
            && snapshot.retain_verified(profile_id, candidates)
        {
            self.visible
                .retain(|spec, _| snapshot.updates.contains_key(spec));
            return;
        }
        self.snapshot = None;
        self.visible.clear();
    }

    pub(super) fn clear(&mut self) {
        if let Some((task, _)) = self.worker.take() {
            task.abort();
        }
        self.snapshot = None;
        self.visible.clear();
        self.view_revision = None;
    }

    pub(super) fn begin_install(&mut self) {
        if let Some((task, _)) = self.worker.take() {
            task.abort();
        }
    }

    fn poll(&mut self, state: &State, profile_id: Option<String>, busy: bool, ctx: &egui::Context) {
        let parameters = state.config.provider_parameters.get("modio");
        let game_path = state.config.drg_pak_path.clone();
        // Configuration is already loaded. Missing token/path must still skip
        // the entire launch, while a busy initialized app can wait until idle.
        let startup_check = self.take_startup_check(
            state.config.check_mod_updates_on_startup,
            !busy || !has_token(parameters) || game_path.is_none(),
        );
        if self.game_path != game_path || self.account_parameters.as_ref() != parameters {
            self.clear();
            self.game_path = game_path.clone();
            self.account_parameters = parameters.cloned();
            self.auth_rejected = false;
        }
        if !has_token(parameters) {
            self.clear();
            if startup_check {
                tracing::info!("Mod update check skipped: no mod.io token configured");
            }
            return;
        }
        if self.auth_rejected {
            self.clear();
            return;
        }
        let (Some(profile_id), Some(game_pak)) = (profile_id, game_path) else {
            self.clear();
            if startup_check {
                tracing::info!("Mod update check skipped: no active profile or DRG path");
            }
            return;
        };
        if !busy {
            if let Some((_, receiver)) = &self.worker {
                match receiver.try_recv() {
                    Ok(result) => {
                        self.worker = None;
                        if let Some(mut snapshot) = result.snapshot {
                            for (spec, update) in &mut snapshot.updates {
                                update.load_installed_label(state, spec);
                            }
                            if result.persist
                                && let Err(error) = save_snapshot(&state.dirs.data_dir, &snapshot)
                            {
                                tracing::warn!(%error, "Could not save mod update results");
                            }
                            self.snapshot = Some(snapshot);
                            self.view_revision = None;
                        } else if result.rejected {
                            self.auth_rejected = true;
                            self.clear();
                            return;
                        } else if self
                            .snapshot
                            .as_ref()
                            .is_some_and(|s| s.profile_id == result.profile_id)
                        {
                            self.snapshot = None;
                            self.view_revision = None;
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => self.worker = None,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if startup_check && self.worker.is_none() {
                match selected_specs(state) {
                    Some(selection) => {
                        let directory = state.dirs.data_dir.clone();
                        let profile = profile_id.clone();
                        let parameters = parameters.expect("token checked").clone();
                        let repaint = ctx.clone();
                        let previous = self.snapshot.clone();
                        let (sender, receiver) = mpsc::channel();
                        tracing::info!("Starting mod update check");
                        let task = tokio::spawn(async move {
                            let result = check(
                                directory, game_pak, profile, selection, parameters, previous,
                            )
                            .await;
                            let _ = sender.send(result);
                            repaint.request_repaint();
                        });
                        self.worker = Some((task, receiver));
                    }
                    None => tracing::info!("Mod update check skipped: invalid profile selection"),
                }
            }
        }
        let revision = (profile_id.clone(), state.mod_data.revision());
        if self.view_revision.as_ref() != Some(&revision) {
            self.view_revision = Some(revision);
            self.visible.clear();
            if let Some(snapshot) = self
                .snapshot
                .as_ref()
                .filter(|s| s.profile_id == profile_id)
                && let Some(selection) = selected_specs(state)
            {
                self.visible
                    .extend(selection.into_iter().filter_map(|spec| {
                        snapshot
                            .updates
                            .get(&spec)
                            .map(|update| (spec, update.clone()))
                    }));
            }
        }
    }
}

impl App {
    pub(super) fn poll_mod_updates(&mut self, ctx: &egui::Context) {
        let profile = self.active_profile_id();
        let busy = self.install_operation_busy() || self.consolidation.is_some();
        self.mod_updates.poll(&self.state, profile, busy, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: u32) -> LatestFile {
        LatestFile {
            id,
            name: "Example".into(),
            version: Some("1.0".into()),
            changelog: None,
        }
    }
    fn candidates() -> Candidates {
        BTreeMap::from([("example".into(), (1, 10))])
    }

    #[test]
    fn update_tooltip_keeps_versions_separate_for_vector_arrow() {
        let mut update = AvailableUpdate {
            mod_id: 1,
            installed_file: 10,
            installed_version: Some("1.3.0".into()),
            latest: LatestFile {
                version: Some("1.4.0".into()),
                ..file(11)
            },
        };

        assert_eq!(
            update.tooltip_reason(),
            UpdateTooltip::VersionChange {
                installed: "1.3.0".into(),
                latest: "1.4.0".into(),
            }
        );

        update.installed_version = Some("1.4.0".into());
        assert_eq!(
            update.tooltip_reason(),
            UpdateTooltip::Summary("1.4.0 (new file, same version label)".into())
        );

        update.installed_version = None;
        update.latest.version = Some("1.4.0\n  Release".into());
        assert_eq!(
            update.tooltip_reason(),
            UpdateTooltip::VersionChange {
                installed: "Installed file".into(),
                latest: "1.4.0 Release".into(),
            }
        );

        update.latest.version = None;
        assert_eq!(
            update.tooltip_reason(),
            UpdateTooltip::VersionChange {
                installed: "Installed file".into(),
                latest: "New file".into(),
            }
        );
    }

    #[test]
    fn startup_check_waits_until_ready_then_runs_at_most_once() {
        let mut updates = ModUpdates::default();
        assert!(!updates.take_startup_check(true, false));
        assert!(!updates.take_startup_check(true, false));
        assert!(updates.take_startup_check(true, true));
        updates.begin_install();
        updates.installed(Some("p"), Some(&Candidates::new()));
        updates.clear();
        assert!(!updates.take_startup_check(true, true));
    }

    #[test]
    fn disabled_startup_check_is_not_rearmed_by_enabling_it_later() {
        let mut updates = ModUpdates::default();
        assert!(!updates.take_startup_check(false, false));
        assert!(!updates.take_startup_check(true, true));
    }

    #[test]
    fn reinstalling_the_same_cached_file_keeps_its_update_badge() {
        let snapshot = Snapshot::new("p".into(), &candidates(), &BTreeMap::from([(1, file(11))]));
        let mut updates = ModUpdates {
            visible: snapshot.updates.clone(),
            snapshot: Some(snapshot.clone()),
            ..Default::default()
        };
        updates.installed(Some("p"), Some(&candidates()));
        assert_eq!(updates.visible, snapshot.updates);
        assert_eq!(updates.snapshot, Some(snapshot));

        let installed = Candidates::from([("example".into(), (1, 11))]);
        updates.installed(Some("p"), Some(&installed));
        assert!(updates.visible.is_empty());
        assert!(updates.snapshot.as_ref().unwrap().updates.is_empty());
        assert_eq!(updates.overview_status(Some("p")), "No known updates");

        updates.installed(Some("other"), Some(&installed));
        assert_eq!(updates.overview_status(Some("other")), "Not checked");
        updates.installed(Some("other"), Some(&installed));
        assert_eq!(updates.overview_status(Some("other")), "Not checked");
    }

    #[test]
    fn missing_or_blank_token_disables_checks() {
        assert!(!has_token(None));
        assert!(!has_token(Some(&HashMap::new())));
        assert!(!has_token(Some(&HashMap::from([(
            "oauth".into(),
            "  ".into()
        )]))));
        assert!(has_token(Some(&HashMap::from([(
            "oauth".into(),
            "configured".into()
        )]))));
    }

    #[test]
    fn file_identity_not_version_name_controls_detection() {
        let same = Snapshot::new("p".into(), &candidates(), &BTreeMap::from([(1, file(10))]));
        assert!(same.updates.is_empty());
        let newer = Snapshot::new("p".into(), &candidates(), &BTreeMap::from([(1, file(11))]));
        assert_eq!(newer.updates.len(), 1);
        assert_eq!(newer.updates["example"].latest.id, 11);
    }

    #[test]
    fn persisted_updates_cannot_cross_profiles_or_installed_versions() {
        let directory = tempfile::tempdir().unwrap();
        let snapshot = Snapshot::new("p".into(), &candidates(), &BTreeMap::from([(1, file(11))]));
        save_snapshot(directory.path(), &snapshot).unwrap();
        assert_eq!(
            load_snapshot(directory.path(), "p", &candidates()),
            Some(snapshot)
        );
        assert!(load_snapshot(directory.path(), "other", &candidates()).is_none());
        let updated = BTreeMap::from([("example".into(), (1, 11))]);
        assert!(
            load_snapshot(directory.path(), "p", &updated)
                .unwrap()
                .updates
                .is_empty()
        );
    }

    #[tokio::test]
    async fn startup_without_token_or_record_never_creates_update_results() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("mods_P.pak");
        std::fs::write(&pak, b"preinstalled mods").unwrap();
        let selection = vec!["https://mod.io/g/drg/m/example#1".into()];
        for parameters in [
            HashMap::new(),
            HashMap::from([("oauth".into(), "configured".into())]),
        ] {
            let result = check(
                dir.path().to_owned(),
                pak.clone(),
                "p".into(),
                selection.clone(),
                parameters,
                None,
            )
            .await;
            assert!(result.snapshot.is_none());
            assert!(!result.persist);
        }
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn missing_record_never_reconstructs_a_baseline() {
        let directory = tempfile::tempdir().unwrap();
        let pak = directory.path().join("mods_P.pak");
        std::fs::write(&pak, b"preinstalled mods").unwrap();
        assert!(
            crate::state::installation_state::recorded_modio_update_candidates(
                directory.path(),
                &pak,
                "p",
                &["https://mod.io/g/drg/m/example#1".into()]
            )
            .is_none()
        );
        assert!(!directory.path().join(FILE_NAME).exists());
    }

    #[test]
    fn only_obsolete_update_badges_are_removed_after_installation() {
        let previous = Candidates::from([
            ("unchanged".into(), (1, 10)),
            ("updated".into(), (2, 20)),
            ("removed".into(), (3, 30)),
        ]);
        let latest = BTreeMap::from([(1, file(11)), (2, file(21)), (3, file(31))]);
        let snapshot = Snapshot::new("p".into(), &previous, &latest);
        let mut updates = ModUpdates {
            visible: snapshot.updates.clone(),
            snapshot: Some(snapshot),
            ..Default::default()
        };
        let installed =
            Candidates::from([("unchanged".into(), (1, 10)), ("updated".into(), (2, 21))]);
        updates.installed(Some("p"), Some(&installed));
        assert_eq!(updates.visible.len(), 1);
        assert!(updates.visible.contains_key("unchanged"));
        assert_eq!(updates.snapshot.as_ref().unwrap().updates, updates.visible);
    }

    #[test]
    fn unverifiable_installation_does_not_claim_a_checked_update_status() {
        let snapshot = Snapshot::new("p".into(), &candidates(), &BTreeMap::from([(1, file(11))]));
        let mut updates = ModUpdates {
            visible: snapshot.updates.clone(),
            snapshot: Some(snapshot),
            ..Default::default()
        };
        updates.installed(Some("p"), None);
        assert!(updates.visible.is_empty());
        assert!(updates.snapshot.is_none());
        assert_eq!(updates.overview_status(Some("p")), "Not checked");
    }
}
