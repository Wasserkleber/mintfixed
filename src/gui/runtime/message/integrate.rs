use super::{InstallPhase, Message, MessageHandle};
use crate::gui::app::state::{
    ArchiveErrorEvidence, ArchiveEvidenceList, ProblematicModKey, confirmed_archive_evidence,
    confirmed_archive_evidence_for,
};
use crate::gui::diagnostics::{DiagnosticFailure, DiagnosticTarget};
use crate::gui::{
    App, LastAction, SpecFetchProgress, WindowProviderParameters,
    request_counter::{RequestCounter, RequestID},
};
use crate::integrate::IntegrationError;
use crate::providers::{
    FetchProgress, ModInfo, ModResolution, ModSpecification, ModStore, ProviderError,
};
use crate::state::installation_state::{Fingerprint, Record};
use mint_lib::mod_info::MetaConfig;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};
use tokio::sync::mpsc::{self, Sender};
use tracing::{error, warn};

// Keep the full error tree separate from the deliberately compact GUI status.
// This is evaluated only on a failed job, never in the render loop.
fn integration_failure_log_details(
    error: &IntegrationError,
    entries: &[crate::state::InstallEntry],
    store: &ModStore,
) -> String {
    use std::fmt::Write as _;

    fn append(
        out: &mut String,
        error: &IntegrationError,
        entries: &[crate::state::InstallEntry],
        store: &ModStore,
        depth: usize,
    ) {
        let indent = "  ".repeat(depth);
        let _ = writeln!(out, "{indent}{error}");
        match error {
            IntegrationError::ArchiveErrors { errors }
            | IntegrationError::DownloadErrors { errors } => {
                for (index, child) in errors.iter().enumerate() {
                    let _ = writeln!(out, "{indent}Failure {}:", index + 1);
                    append(out, child, entries, store, depth + 1);
                }
                return;
            }
            _ => {}
        }
        if let Some(info) = error.mod_info() {
            let _ = writeln!(out, "{indent}Mod: {}", info.name);
            let _ = writeln!(out, "{indent}Source: {}", info.spec.url);
            let _ = writeln!(out, "{indent}Resolved: {}", info.resolution.url.0);
            let resolved_file = if info.provider == "modio" {
                crate::providers::modio::pinned_file(&info.resolution.url.0)
            } else {
                None
            };
            if let Some((id, file)) = resolved_file {
                let _ = writeln!(out, "{indent}mod.io mod ID: {id}; file ID: {file}");
            }
            for entry in entries.iter().filter(|entry| {
                if let Some(pair) = resolved_file {
                    store.cached_modio_file(&entry.spec) == Some(pair) || entry.spec == info.spec
                } else {
                    entry.spec == info.spec || entry.spec.url == info.resolution.url.0
                }
            }) {
                let _ = writeln!(
                    out,
                    "{indent}Selected entry: {} — {}",
                    entry.location, entry.spec.url
                );
            }
        } else if let Some(id) = error.opt_mod_id() {
            let _ = writeln!(out, "{indent}mod.io mod ID: {id}");
            for entry in entries.iter().filter(|entry| {
                entry.spec.dependency_identity().and_then(|(_, id)| id) == Some(id)
                    || store
                        .cached_modio_file(&entry.spec)
                        .is_some_and(|(mod_id, _)| mod_id == id)
            }) {
                let _ = writeln!(
                    out,
                    "{indent}Matching selected entry: {} — {}",
                    entry.location, entry.spec.url
                );
            }
        }
        // Display the underlying source chain, not Debug dumps of provider state.
        let mut source = std::error::Error::source(error);
        while let Some(cause) = source {
            let _ = writeln!(out, "{indent}Caused by: {cause}");
            source = cause.source();
        }
    }

    let mut details = String::new();
    append(&mut details, error, entries, store, 0);
    details
}

fn integration_error_keys(error: &IntegrationError) -> Vec<ProblematicModKey> {
    match error {
        IntegrationError::ArchiveErrors { errors }
        | IntegrationError::DownloadErrors { errors } => {
            errors.iter().flat_map(integration_error_keys).collect()
        }
        _ => error
            .mod_info()
            .map(ProblematicModKey::archive)
            .or_else(|| error.opt_mod_id().map(ProblematicModKey::Modio))
            .into_iter()
            .collect(),
    }
}

type IntegrationResult = (
    crate::installation::report::InstallReport,
    Option<Record>,
    Vec<ProblematicModKey>,
);

#[derive(Debug)]
pub struct Integrate {
    rid: RequestID,
    archive_evidence: ArchiveEvidenceList,
    recovered_downloads: Vec<ProblematicModKey>,
    result: Result<IntegrationResult, IntegrationError>,
}

impl Integrate {
    #[allow(clippy::too_many_arguments)]
    pub fn send(
        rc: &mut RequestCounter,
        store: Arc<ModStore>,
        entries: Vec<crate::state::InstallEntry>,
        refresh_updates: Vec<ModSpecification>,
        fsd_pak: PathBuf,
        config: MetaConfig,
        tx: Sender<Message>,
        ctx: egui::Context,
        gate: Arc<crate::state::installation_state::InstallGate>,
        conflict_request: (PathBuf, bool),
    ) -> MessageHandle<HashMap<ModSpecification, SpecFetchProgress>> {
        let rid = rc.next();
        MessageHandle {
            rid,
            handle: tokio::task::spawn(async move {
                let archive_evidence = Arc::new(std::sync::Mutex::new(Vec::new()));
                let mut recovered_downloads = Vec::new();
                let res = integrate_async(
                    Arc::clone(&store),
                    ctx.clone(),
                    entries.clone(),
                    refresh_updates,
                    fsd_pak,
                    config,
                    rid,
                    tx.clone(),
                    gate,
                    conflict_request,
                    Arc::clone(&archive_evidence),
                    &mut recovered_downloads,
                )
                .await;
                if let Err(error) = &res {
                    let details = integration_failure_log_details(error, &entries, &store);
                    error!("Installation failed:\n{details}");
                }
                let archive_evidence = std::mem::take(
                    &mut *archive_evidence
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()),
                );
                tx.send(Message::Integrate(Box::new(Integrate {
                    rid,
                    result: res,
                    archive_evidence,
                    recovered_downloads,
                })))
                .await
                .unwrap();
                ctx.request_repaint();
            }),
            state: Default::default(),
        }
    }

    pub(super) fn receive(self, app: &mut App) {
        if Some(self.rid) == app.install_state.integrate_rid.as_ref().map(|r| r.rid) {
            app.diagnostics.invalidate_conflict_report();
            let capture = app.install_state.history_capture.take();
            app.status_state
                .clear_recovered_downloads(&self.recovered_downloads);
            match self.result {
                Ok((report, mut record, validated)) => {
                    if let Some(record) = &mut record {
                        record.set_profile_id(app.install_state.install_profile_id.clone());
                    }
                    app.status_state
                        .clear_install_mod_errors(&validated, report.asset_conflicts.is_some());
                    for finding in &report.mod_inspection_warnings {
                        app.status_state.record_integration_errors(finding);
                    }
                    app.status_state
                        .attach_archive_evidence(self.archive_evidence);
                    let complete = app
                        .install_state
                        .installation_tracker
                        .set_record_with_history(&app.state, record, capture);
                    if complete {
                        app.mod_updates
                            .installed(app.install_state.install_profile_id.as_deref());
                    }
                    app.installation_history
                        .refresh_if_open(&app.state.dirs.data_dir);
                    let mut action = if complete && !report.mod_inspection_warnings.is_empty() {
                        let mut action =
                            LastAction::warning(format!("{} See Diagnostics.", report.summary()));
                        action.diagnostic_target = Some(DiagnosticTarget::ModErrors);
                        action
                    } else if complete {
                        LastAction::success(report.summary())
                    } else {
                        LastAction::warning(format!(
                            "{} Installation verification incomplete; retry Install mods.",
                            report.summary()
                        ))
                    };
                    action.details = Some(report.details());
                    app.status_state.last_action = Some(action);
                }
                Err(ref e)
                    if let IntegrationError::ProviderError { source } = e
                        && let ProviderError::NoProvider { url: _, factory } = source =>
                {
                    app.window_provider_parameters =
                        Some(WindowProviderParameters::new(factory, &app.state));
                    app.status_state.last_action =
                        Some(LastAction::failure("no provider".to_string()));
                }
                Err(IntegrationError::VersionConflicts { count, msg }) => {
                    // Resolution can change cached Latest identities. Rebuild the
                    // active profile's conflict index before displaying Diagnostics.
                    app.profile_issues.clear();
                    let mut action = LastAction::failure(format!(
                        "Installation blocked: {count} version {}. See Diagnostics.",
                        if count == 1 { "conflict" } else { "conflicts" },
                    ));
                    action.details = Some(msg);
                    action.diagnostic_target = Some(DiagnosticTarget::Versions);
                    let ids = crate::mod_identity::ProfileIssues::collect(
                        &app.state.mod_data,
                        &app.state.mod_data.active_profile,
                        &app.state.store,
                    )
                    .version_conflicts
                    .into_iter()
                    .map(|conflict| conflict.mod_id)
                    .collect::<std::collections::BTreeSet<_>>();
                    if !ids.is_empty() {
                        action.diagnostic_failure = Some(DiagnosticFailure::Versions(ids));
                    }
                    app.status_state.last_action = Some(action);
                }
                Err(IntegrationError::IoError { source })
                    if crate::gui::is_game_file_sharing_violation(&source) =>
                {
                    // The worker has already logged the full original error.
                    app.status_state.last_action = Some(LastAction::game_files_in_use(&source));
                }
                Err(IntegrationError::ProviderError { source })
                    if source.network_failure_message().is_some() =>
                {
                    tracing::error!("Installation failed: {source}");
                    app.status_state.last_action = Some(LastAction::failure(
                        source.network_failure_message().unwrap().into(),
                    ));
                }
                Err(e) => {
                    let expired_token = match &e {
                        IntegrationError::ProviderError { source } => {
                            app.report_expired_modio_token(source)
                        }
                        _ => false,
                    };
                    if !expired_token
                        && let IntegrationError::ProviderError { source } = &e
                        && let Some(action) = app.modio_not_found_action(source)
                    {
                        app.status_state.last_action = Some(action);
                    } else if !expired_token {
                        if let IntegrationError::ProviderError { source } = &e {
                            app.status_state
                                .record_problematic_mod(source.opt_mod_id(), e.to_string());
                        } else {
                            app.status_state.record_integration_errors(&e);
                        }
                        app.status_state
                            .attach_archive_evidence(self.archive_evidence);
                        let mut summary = e.to_string();
                        let aggregate = match &e {
                            IntegrationError::ArchiveErrors { errors }
                            | IntegrationError::DownloadErrors { errors } => Some(errors),
                            _ => None,
                        };
                        let active = app.active_install_specs();
                        let keys: Vec<_> = integration_error_keys(&e)
                            .into_iter()
                            .filter(|key| {
                                active.iter().any(|spec| {
                                    key.matches(spec, app.state.store.get_mod_info(spec).as_ref())
                                })
                            })
                            .collect();
                        if !keys.is_empty() {
                            let count = keys.len();
                            let noun = if count == 1 { "mod" } else { "mods" };
                            summary = format!(
                                "Installation blocked: {count} {noun} with errors. See Diagnostics."
                            );
                        } else if let Some(message) = summary.strip_suffix(" See Diagnostics.") {
                            summary = message.to_owned();
                        }
                        let mut action = LastAction::failure(summary);
                        if !keys.is_empty() {
                            action.details = Some(e.to_string());
                            action.diagnostic_target = Some(DiagnosticTarget::ModErrors);
                            action.diagnostic_failure = Some(DiagnosticFailure::ModErrors(keys));
                        }
                        if let Some(errors) = aggregate {
                            action.details = Some(
                                errors
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join("\n\n"),
                            );
                        }
                        app.status_state.last_action = Some(action);
                    }
                }
            }
            if let Some(action) = &mut app.status_state.last_action {
                action.profile_id = app.install_state.install_profile_id.take();
            } else {
                app.install_state.install_profile_id = None;
            }
            app.install_state.integrate_rid = None;
        }
    }
}

#[derive(Debug)]
pub struct FetchModProgress {
    pub(super) rid: RequestID,
    pub(super) spec: ModSpecification,
    pub(super) progress: SpecFetchProgress,
}

impl FetchModProgress {
    pub(super) fn receive(self, app: &mut App) {
        if let Some(MessageHandle { rid, state, .. }) = &mut app.install_state.integrate_rid
            && *rid == self.rid
        {
            state.insert(self.spec, self.progress);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn integrate_async(
    store: Arc<ModStore>,
    ctx: egui::Context,
    entries: Vec<crate::state::InstallEntry>,
    refresh_updates: Vec<ModSpecification>,
    fsd_pak: PathBuf,
    config: MetaConfig,
    rid: RequestID,
    message_tx: Sender<Message>,
    gate: Arc<crate::state::installation_state::InstallGate>,
    conflict_request: (PathBuf, bool),
    archive_evidence: Arc<std::sync::Mutex<ArchiveEvidenceList>>,
    recovered_downloads: &mut Vec<ProblematicModKey>,
) -> Result<IntegrationResult, IntegrationError> {
    let mut entries = entries;
    if !config.bitfix_enabled {
        entries.retain(|entry| !crate::bitfix::is_patch_spec(&entry.spec));
    }
    if !config.native_mods_enabled {
        entries.retain(|entry| !crate::native_mods::is_native_spec(&entry.spec));
    }
    // This is the explicit installation path, never the startup checker.
    if !refresh_updates.is_empty() {
        for spec in refresh_updates {
            store.resolve_mod(spec, true).await?;
        }
        store.save_cache_metadata()?;
    }
    let mut refreshed = HashSet::new();
    let (selection, paths, resolved) = loop {
        match prepare_installation(
            &store,
            ctx.clone(),
            &entries,
            rid,
            message_tx.clone(),
            recovered_downloads,
        )
        .await
        {
            Ok(prepared) => break prepared,
            Err(error) => {
                let Some(spec) = missing_file_refresh_spec(&error, &mut refreshed) else {
                    return Err(error);
                };
                warn!(
                    "{error}; refreshing {} and resolving the original profile again",
                    spec.url
                );
                // Bypass the event cursor and refresh only the affected mod. Keep the
                // original entries unchanged: explicit pins must never follow Latest.
                store.resolve_mod(spec, true).await?;
                store.save_cache_metadata()?;
            }
        }
    };
    // Commit the non-cancellable phase before spawning the blocking writer.
    if !gate.begin_writes() {
        return Err(IntegrationError::GenericError {
            msg: "Installation cancelled before writing game files".into(),
        });
    }
    message_tx
        .send(Message::InstallPhase {
            rid,
            phase: InstallPhase::Integrating,
        })
        .await
        .ok();
    ctx.request_repaint();

    tokio::task::spawn_blocking(move || {
        let fingerprint = Fingerprint::capture(&fsd_pak, &config, &entries, |spec| {
            resolved.get(spec).map(|info| info.resolution.url.0.clone())
        });
        let validated: Vec<_> = selection
            .mods
            .iter()
            .flat_map(|info| {
                std::iter::once(ProblematicModKey::archive(info))
                    .chain(info.modio_id.map(ProblematicModKey::Modio))
            })
            .collect();
        let candidates: Vec<_> = selection
            .mods
            .iter()
            .zip(&paths)
            .filter_map(|(info, path)| {
                Some((
                    ProblematicModKey::archive(info),
                    ArchiveErrorEvidence::capture(info, path)?,
                ))
            })
            .collect();
        let report = match crate::integrate::integrate_with_report(
            fsd_pak,
            config,
            selection.mods.into_iter().zip(paths).collect(),
            selection.locations,
            selection.skipped,
            Some(store.cache_dir()),
            Some((conflict_request.0.as_path(), conflict_request.1)),
        ) {
            Ok(report) => report,
            Err(error) => {
                let evidence = confirmed_archive_evidence(&error, candidates);
                *archive_evidence
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = evidence;
                return Err(error);
            }
        };
        *archive_evidence
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            confirmed_archive_evidence_for(&report.mod_inspection_warnings, candidates);
        let record = if report.diagnostics_errors.is_empty() {
            fingerprint.and_then(Record::capture)
        } else {
            None
        };
        Ok((report, record, validated))
    })
    .await?
}

/// Claim one targeted refresh per mod, not per file, for this installation.
fn missing_file_refresh_spec(
    error: &IntegrationError,
    refreshed: &mut HashSet<u32>,
) -> Option<ModSpecification> {
    if let IntegrationError::DownloadErrors { errors } = error {
        return errors
            .iter()
            .find_map(|error| missing_file_refresh_spec(error, refreshed));
    }
    let provider = match error {
        IntegrationError::ProviderError { source } => source,
        IntegrationError::CtxtDownloadError { source, .. } => source.as_ref(),
        _ => return None,
    };
    let ProviderError::DrgModioError { source } = provider else {
        return None;
    };
    let (mod_id, file_id, url) = source.missing_file()?;
    if crate::providers::modio::pinned_file(url) != Some((mod_id, file_id)) {
        return None;
    }
    let (base, _) = url.split_once('#')?;
    if !refreshed.insert(mod_id) {
        return None;
    }
    Some(ModSpecification::new(format!("{base}#{mod_id}")))
}

/// Keep path ordering and reject the entire selection if any download failed.
fn collect_download_results(
    infos: &[ModInfo],
    results: Vec<Result<PathBuf, ProviderError>>,
) -> Result<Vec<PathBuf>, IntegrationError> {
    assert_eq!(infos.len(), results.len());
    let mut paths = Vec::with_capacity(results.len());
    let mut errors = Vec::new();
    for (info, result) in infos.iter().zip(results) {
        match result {
            Ok(path) => paths.push(path),
            Err(source) => {
                // Provider setup/authentication is global, not an archive failure.
                // Keep the existing token dialog and provider setup routing.
                if source.is_expired_modio_token()
                    || matches!(&source, ProviderError::NoProvider { .. })
                {
                    return Err(source.into());
                }
                errors.push(IntegrationError::CtxtDownloadError {
                    source: Box::new(source),
                    mod_info: Box::new(info.clone()),
                });
            }
        }
    }
    match errors.len() {
        0 => Ok(paths),
        1 => Err(errors.pop().expect("one download error")),
        _ => Err(IntegrationError::DownloadErrors { errors }),
    }
}

async fn prepare_installation(
    store: &ModStore,
    ctx: egui::Context,
    entries: &[crate::state::InstallEntry],
    rid: RequestID,
    message_tx: Sender<Message>,
    recovered_downloads: &mut Vec<ProblematicModKey>,
) -> Result<
    (
        crate::installation::validation::InstallSelection,
        Vec<PathBuf>,
        HashMap<ModSpecification, ModInfo>,
    ),
    IntegrationError,
> {
    let update = false;
    let mod_specs: Vec<_> = entries
        .iter()
        .filter(|entry| mint_lib::mod_replacements::removal_for(&entry.spec).is_none())
        .map(|entry| entry.spec.clone())
        .collect();

    let mods = store.resolve_mods(&mod_specs, update).await?;

    let selection = crate::installation::validation::select_installation_inputs(entries, &mods)?;
    let to_integrate = &selection.mods;
    // Report phases from the actual async operation, not from guessed download progress.
    message_tx
        .send(Message::InstallPhase {
            rid,
            phase: InstallPhase::Downloading,
        })
        .await
        .ok();
    ctx.request_repaint();
    // Index aliases once so every represented row receives fetch progress.
    let identity = |info: &ModInfo| {
        use crate::mod_identity::Artifact;
        match crate::providers::modio::pinned_file(&info.resolution.url.0) {
            Some((id, file)) if info.provider == "modio" => Artifact::Modio(id, file),
            _ => Artifact::Specification(ModSpecification {
                url: info.resolution.url.0.clone(),
            }),
        }
    };
    let mut aliases = HashMap::<_, Vec<ModSpecification>>::new();
    for spec in &mod_specs {
        let info = &mods[spec];
        aliases
            .entry((info.provider, identity(info)))
            .or_default()
            .push(spec.clone());
    }
    let res_map: HashMap<ModResolution, Vec<ModSpecification>> = to_integrate
        .iter()
        .map(|info| {
            (
                info.resolution.clone(),
                aliases
                    .remove(&(info.provider, identity(info)))
                    .unwrap_or_default(),
            )
        })
        .collect();
    let urls = to_integrate
        .iter()
        .map(|m| &m.resolution)
        .collect::<Vec<_>>();

    let (tx, mut rx) = mpsc::channel::<FetchProgress>(10);

    let progress_task = tokio::spawn(async move {
        while let Some(progress) = rx.recv().await {
            if let Some(specs) = res_map.get(progress.resolution()) {
                let progress: SpecFetchProgress = progress.into();
                for spec in specs {
                    message_tx
                        .send(Message::FetchModProgress(FetchModProgress {
                            rid,
                            spec: spec.clone(),
                            progress: progress.clone(),
                        }))
                        .await
                        .unwrap();
                }
                ctx.request_repaint();
            }
        }
    });

    let outcomes = store
        .fetch_mods_ordered_results(&urls, update, Some(tx))
        .await;
    // Drain the first attempt's progress before a retry can publish new progress.
    let _ = progress_task.await;
    recovered_downloads.extend(selection.mods.iter().zip(&outcomes).filter_map(
        |(info, outcome)| {
            outcome
                .as_ref()
                .ok()
                .map(|_| ProblematicModKey::archive(info))
        },
    ));
    let paths = collect_download_results(&selection.mods, outcomes)?;
    Ok((selection, paths, mods))
}

#[cfg(test)]
mod missing_file_recovery_tests {
    use super::*;
    use crate::providers::modio::DrgModioError;

    fn missing(file: u32) -> IntegrationError {
        ProviderError::DrgModioError {
            source: DrgModioError::ModFileNotFound {
                url: format!("https://mod.io/g/drg/m/example#7/{file}"),
                mod_id: 7,
                modfile_id: file,
            },
        }
        .into()
    }

    #[test]
    fn missing_file_refreshes_latest_only_once_per_mod() {
        let mut refreshed = HashSet::new();
        let spec = missing_file_refresh_spec(&missing(42), &mut refreshed).unwrap();
        assert_eq!(spec.url, "https://mod.io/g/drg/m/example#7");
        assert!(missing_file_refresh_spec(&missing(43), &mut refreshed).is_none());
    }

    #[test]
    fn unrelated_errors_do_not_trigger_refresh() {
        let mut refreshed = HashSet::new();
        let error = ProviderError::DrgModioError {
            source: DrgModioError::MissingOauthToken,
        }
        .into();
        assert!(missing_file_refresh_spec(&error, &mut refreshed).is_none());
        assert!(refreshed.is_empty());
    }
}

#[cfg(test)]
mod download_collection_tests {
    use super::*;

    fn info(name: &str) -> ModInfo {
        let url = format!("https://example.invalid/{name}.zip");
        ModInfo {
            provider: "http",
            name: name.into(),
            spec: ModSpecification::new(url.clone()),
            resolution: ModResolution::resolvable(url.into()),
            versions: vec![],
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_tags: None,
            modio_id: None,
        }
    }

    #[test]
    fn full_install_error_logging_retains_all_children_and_selected_locations() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
        let infos = [info("first"), info("second")];
        let entries = [
            crate::state::InstallEntry {
                spec: infos[0].spec.clone(),
                location: "profile test, standalone row 1".into(),
            },
            crate::state::InstallEntry {
                spec: infos[1].spec.clone(),
                location: "profile test, group Utilities, mod 2".into(),
            },
        ];
        let error = IntegrationError::ArchiveErrors {
            errors: vec![
                IntegrationError::CtxtGenericError {
                    source: Box::new(std::io::Error::other("first archive detail")),
                    mod_info: Box::new(infos[0].clone()),
                },
                IntegrationError::DownloadErrors {
                    errors: vec![IntegrationError::CtxtDownloadError {
                        source: Box::new(ProviderError::ProviderNotFound {
                            url: infos[1].spec.url.clone(),
                        }),
                        mod_info: Box::new(infos[1].clone()),
                    }],
                },
            ],
        };
        let details = integration_failure_log_details(&error, &entries, &store);
        for expected in [
            "first archive detail",
            "first.zip",
            "second.zip",
            "profile test, standalone row 1",
            "profile test, group Utilities, mod 2",
            "Failure 1:",
            "Failure 2:",
            "Caused by:",
        ] {
            assert!(details.contains(expected), "missing {expected}: {details}");
        }
    }

    #[test]
    fn full_install_error_logging_preserves_version_conflict_details() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
        let error = IntegrationError::VersionConflicts {
            count: 1,
            msg: "Preset Framework: file 123 in standalone; file 456 in Utilities".into(),
        };
        let details = integration_failure_log_details(&error, &[], &store);
        assert!(details.contains("file 123 in standalone"));
        assert!(details.contains("file 456 in Utilities"));
    }

    #[test]
    fn multiple_download_errors_keep_identity_and_order() {
        let infos = [info("first"), info("good"), info("last")];
        let fail = |i: usize| {
            Err(ProviderError::ProviderNotFound {
                url: infos[i].spec.url.clone(),
            })
        };
        let error = collect_download_results(
            &infos,
            vec![fail(0), Ok(PathBuf::from("good.zip")), fail(2)],
        )
        .unwrap_err();
        let IntegrationError::DownloadErrors { errors } = error else {
            panic!("expected aggregated errors")
        };
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].mod_info().unwrap().spec, infos[0].spec);
        assert_eq!(errors[1].mod_info().unwrap().spec, infos[2].spec);
    }

    #[test]
    fn multiple_download_errors_success_preserves_paths() {
        let infos = [info("first"), info("second")];
        let paths = vec![PathBuf::from("first.zip"), PathBuf::from("second.zip")];
        assert_eq!(
            collect_download_results(&infos, paths.iter().cloned().map(Ok).collect()).unwrap(),
            paths
        );
    }
}
