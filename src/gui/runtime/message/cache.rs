use super::{Message, MessageHandle};
use crate::gui::app::state::ProblematicModKey;
use crate::gui::diagnostics::{DiagnosticFailure, DiagnosticTarget};
use crate::gui::dialogs::cache_updates::{self, VersionChange};
use crate::gui::{App, LastAction, WindowProviderParameters, request_counter::RequestID};
use crate::providers::{ModSpecification, ModStore, ProviderError};
use std::collections::BTreeSet;
use tracing::{error, info, warn};

#[derive(Debug)]
pub struct UpdateCache {
    rid: RequestID,
    recovered_metadata: Vec<u32>,
    version_changes: Vec<VersionChange>,
    history_capture: Vec<crate::state::installation_history::CacheVersionCapture>,
    // (references still missing metadata, cached mods, unavailable mod.io slugs)
    result: Result<(usize, usize, usize), ProviderError>,
}

impl UpdateCache {
    pub fn send(app: &mut App, ctx: &egui::Context) {
        let rid = app.request_counter.next();
        let tx = app.tx.clone();
        let ctx = ctx.clone();
        let store = app.state.store.clone();
        let history_capture =
            crate::state::installation_history::CacheVersionCapture::capture(&app.state);
        let referenced = crate::mod_identity::all_specs(&app.state.mod_data);
        let before = cache_updates::capture(&referenced, &store);
        let strict = app.state.config.strict_cache_update;
        let mut retry_metadata = Vec::new();
        for id in app.status_state.metadata_failure_ids() {
            let key = ProblematicModKey::Modio(id);
            if let Some(spec) = referenced.iter().find_map(|spec| {
                let info = store.get_mod_info(spec);
                key.matches(spec, info.as_ref())
                    .then(|| info.map_or_else(|| spec.clone(), |info| info.spec))
            }) {
                retry_metadata.push((id, spec));
            }
        }
        let active_specs = app.active_install_specs();
        let update = crate::providers::CacheUpdate {
            strict,
            referenced: active_specs.iter().cloned().collect(),
        };
        let handle = tokio::spawn(async move {
            let mut recovered_metadata = Vec::new();
            let res = async {
                store.update_cache(&update).await?;
                let mut missing = referenced
                    .iter()
                    .filter(|spec| crate::providers::modio::is_valid_modio_url(&spec.url))
                    .filter(|spec| !store.has_cached_modio_metadata(spec))
                    // An unavailable mod is asked about on the same retry
                    // interval as in update_cache.
                    .filter(|spec| store.modio_retry_due(spec))
                    .cloned()
                    .collect::<Vec<_>>();
                missing.sort_by(|a, b| a.url.cmp(&b.url));
                info!("recovering metadata for {} mod.io entries", missing.len());
                tx.send(Message::CacheRecoveryProgress {
                    rid,
                    completed: 0,
                    total: missing.len(),
                })
                .await
                .ok();
                ctx.request_repaint();
                for (index, spec) in missing.iter().enumerate() {
                    info!(
                        "recovering metadata {}/{}: {}",
                        index + 1,
                        missing.len(),
                        spec.url
                    );
                    let recheck = store.is_modio_unavailable(spec);
                    match store.resolve_mod(spec.clone(), recheck).await {
                        Ok(_) => store.clear_modio_unavailable(spec),
                        Err(error) if crate::providers::modio::is_unavailable_error(&error) => {
                            warn!(
                                "mod.io mod unavailable during metadata recovery: {} ({error})",
                                spec.url
                            );
                            store.mark_modio_unavailable(spec);
                        }
                        Err(error)
                            if error.is_expired_modio_token()
                                || (strict && active_specs.contains(spec)) =>
                        {
                            return Err(error);
                        }
                        // Counted in `remaining` below and reported there.
                        Err(error) => {
                            warn!("could not recover metadata for {} ({error})", spec.url);
                        }
                    }
                    tx.send(Message::CacheRecoveryProgress {
                        rid,
                        completed: index + 1,
                        total: missing.len(),
                    })
                    .await
                    .ok();
                    ctx.request_repaint();
                }
                for (id, spec) in retry_metadata {
                    if !store.modio_retry_due(&spec) {
                        continue;
                    }
                    let active = active_specs
                        .iter()
                        .any(|candidate| candidate.matches_identity(&spec));
                    match store.resolve_mod(spec.clone(), true).await {
                        Ok(_) => {
                            store.clear_modio_unavailable(&spec);
                            recovered_metadata.push(id);
                        }
                        Err(error) if crate::providers::modio::is_unavailable_error(&error) => {
                            warn!(
                                "mod.io mod unavailable during metadata retry: {} ({error})",
                                spec.url
                            );
                            store.mark_modio_unavailable(&spec);
                        }
                        Err(error) if error.is_expired_modio_token() || (strict && active) => {
                            return Err(error);
                        }
                        Err(error) => warn!("could not retry metadata for {} ({error})", spec.url),
                    }
                }
                let remaining = pending_metadata(&active_specs, &store).len();
                let (cached, unavailable) = store.modio_cache_counts();
                store.save_cache_metadata()?;
                Ok::<(usize, usize, usize), ProviderError>((remaining, cached, unavailable))
            }
            .await;
            let version_changes = if res.is_ok() {
                cache_updates::changes(before, cache_updates::capture(&referenced, &store))
            } else {
                Vec::new()
            };
            tx.send(Message::UpdateCache(UpdateCache {
                rid,
                result: res,
                recovered_metadata,
                version_changes,
                history_capture,
            }))
            .await
            .unwrap();
            ctx.request_repaint();
        });
        app.install_state.cache_version_updates.clear();
        app.install_state.cache_recovery_progress = None;
        app.install_state.cache_recovery_last_advance = None;
        app.status_state.last_action = None;
        app.install_state.update_rid = Some(MessageHandle {
            rid,
            handle,
            state: (),
        });
    }

    pub(super) fn receive(self, app: &mut App) {
        if Some(self.rid) == app.install_state.update_rid.as_ref().map(|r| r.rid) {
            app.install_state.cache_version_updates = self.version_changes;
            if self.result.is_ok() && app.state.config.installation_history_enabled {
                match crate::state::installation_history::record_cache_update(
                    &app.state.dirs.data_dir,
                    self.history_capture,
                    &app.state.store,
                    app.state.config.installation_history_retention,
                    &app.state.mod_data,
                ) {
                    Ok(true) => app
                        .installation_history
                        .refresh_if_open(&app.state.dirs.data_dir),
                    Ok(false) => {}
                    Err(error) => warn!(%error, "Could not record cache update history"),
                }
            }
            app.status_state
                .clear_recovered_metadata(&self.recovered_metadata);
            let unavailable_details = match &self.result {
                Ok((_, _, unavailable)) if *unavailable > 0 => {
                    Some(crate::gui::unavailable_mods::install_blockers(
                        &app.state.mod_data,
                        &app.state.mod_data.active_profile,
                        |spec| {
                            app.eligible_install_spec(spec)
                                && app.state.store.is_modio_unavailable(spec)
                                && !(app.state.store.is_kept_modio_version(spec)
                                    && app.state.store.has_cached_modio_download(spec))
                        },
                        |spec| {
                            app.state
                                .store
                                .get_mod_info(spec)
                                .map(|info| info.name)
                                .unwrap_or_else(|| spec.url.clone())
                        },
                    ))
                }
                _ => None,
            };
            let reported_unavailable = unavailable_details.as_ref().map_or(0, |details| {
                details
                    .iter()
                    .filter_map(|location| {
                        location.spec.dependency_identity().map(|(slug, _)| slug)
                    })
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            });
            match self
                .result
                .map(|(remaining, cached, _)| (remaining, cached, reported_unavailable))
            {
                Ok((0, cached, 0)) => {
                    info!("cache update complete; referenced mod.io metadata recovered");
                    app.status_state.last_action = Some(LastAction::success(format!(
                        "Cache updated: {cached} cached mod.io mods ready"
                    )));
                }
                Ok((0, cached, unavailable)) => {
                    warn!("cache updated with {unavailable} unavailable mod.io mods");
                    app.status_state.last_action = Some(LastAction::success(format!(
                        "Cache updated: {cached} cached mod.io mods, {unavailable} unavailable (cached files preserved)"
                    )));
                }
                Ok((remaining, cached, unavailable)) => {
                    warn!(
                        "cache updated: {cached} cached mods, {remaining} active entries awaiting metadata, {unavailable} unavailable mods"
                    );
                    let pending = pending_metadata(&app.active_install_specs(), &app.state.store);
                    let mut action = LastAction::failure(format!(
                        "Cache updated: {remaining} enabled entries awaiting metadata. See Diagnostics."
                    ));
                    action.profile_id = app.active_profile_id();
                    action.diagnostic_target = Some(if unavailable > 0 {
                        DiagnosticTarget::MetadataAndUnavailable
                    } else {
                        DiagnosticTarget::Metadata
                    });
                    action.diagnostic_failure = Some(DiagnosticFailure::Metadata(pending));
                    app.status_state.last_action = Some(action);
                }
                Err(ProviderError::NoProvider { url, factory }) => {
                    error!("Cache update failed: no configured provider for {url}");
                    app.window_provider_parameters =
                        Some(WindowProviderParameters::new(factory, &app.state));
                    app.status_state.last_action =
                        Some(LastAction::failure("no provider".to_string()));
                }
                Err(e) => {
                    error!("{}", e);
                    if let Some(message) = e.network_failure_message() {
                        app.status_state.last_action = Some(LastAction::failure(message.into()));
                    } else if let Some(action) = app.modio_not_found_action(&e) {
                        app.status_state.last_action = Some(action);
                    } else if !app.report_expired_modio_token(&e) {
                        let id = e.opt_mod_id();
                        app.status_state.record_problematic_mod(id, e.to_string());
                        let mut action = LastAction::failure(e.to_string());
                        if let Some(id) = id {
                            let key = ProblematicModKey::Modio(id);
                            if app.active_install_specs().iter().any(|spec| {
                                key.matches(spec, app.state.store.get_mod_info(spec).as_ref())
                            }) {
                                action.diagnostic_target = Some(DiagnosticTarget::ModErrors);
                                action.diagnostic_failure =
                                    Some(DiagnosticFailure::ModErrors(vec![key]));
                                action.profile_id = app.active_profile_id();
                            }
                        }
                        app.status_state.last_action = Some(action);
                    }
                }
            }
            for location in unavailable_details.iter().flatten() {
                warn!(
                    "Unavailable mod.io entry ({}): {}",
                    if app.state.store.has_cached_modio_download(&location.spec) {
                        "cached download available"
                    } else {
                        "no cached download"
                    },
                    location.label.replace('\n', " ")
                );
            }
            if let (Some(details), Some(action)) = (
                unavailable_details.filter(|details| !details.is_empty()),
                app.status_state.last_action.as_mut(),
            ) {
                let summary = match &action.status {
                    crate::gui::LastActionStatus::Success(message)
                    | crate::gui::LastActionStatus::Failure(message)
                    | crate::gui::LastActionStatus::Info(message)
                    | crate::gui::LastActionStatus::Warning(message) => message,
                };
                action.details = Some(format!(
                    "{summary}\n\n{}",
                    crate::gui::unavailable_mods::describe(&details)
                ));
                action.unavailable_locations = details;
            }
            app.install_state.update_rid = None;
        }
    }
}

fn pending_metadata(
    active: &BTreeSet<ModSpecification>,
    store: &ModStore,
) -> BTreeSet<ModSpecification> {
    active
        .iter()
        .filter(|spec| store.awaiting_modio_metadata(spec))
        .cloned()
        .collect()
}

#[cfg(test)]
#[test]
fn metadata_recovery_counts_unique_active_sources_not_confirmed_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &std::collections::HashMap::new()).unwrap();
    let missing = ModSpecification::new("https://mod.io/g/drg/m/example#12/4".into());
    let gone = ModSpecification::new("https://mod.io/g/drg/m/gone".into());
    let local = ModSpecification::new("C:/mods/example.pak".into());
    store.mark_modio_unavailable(&gone);
    let active = BTreeSet::from([missing.clone(), gone.clone(), local]);
    assert_eq!(pending_metadata(&active, &store), BTreeSet::from([missing]));
    store.clear_modio_unavailable(&gone);
    assert_eq!(pending_metadata(&active, &store).len(), 2);
    assert!(pending_metadata(&BTreeSet::new(), &store).is_empty());
}
