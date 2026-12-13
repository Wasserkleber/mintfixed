use crate::gui::diagnostics::{DiagnosticFailure, DiagnosticTarget};
use crate::gui::*;

impl App {
    // NoModsForNameId has no numeric ID. Use the actual slug, not an invented
    // ID, and the same effective enabled scope used by installation preflight.
    pub(in crate::gui) fn modio_not_found_action(
        &mut self,
        error: &crate::providers::ProviderError,
    ) -> Option<LastAction> {
        let crate::providers::ProviderError::NoModsForNameId { name_id } = error else {
            return None;
        };
        let spec = ModSpecification::new(format!("https://mod.io/g/drg/m/{name_id}"));
        if !crate::providers::modio::is_valid_modio_url(&spec.url) {
            return None;
        }
        let data = &self.state.mod_data;
        let store = &self.state.store;
        let locations = unavailable_mods::install_blockers(
            data,
            &data.active_profile,
            |candidate| {
                self.eligible_install_spec(candidate) && modio_not_found_matches(candidate, name_id)
            },
            |candidate| {
                store
                    .get_mod_info(candidate)
                    .map(|info| info.name)
                    .unwrap_or_else(|| candidate.url.clone())
            },
        );
        let has_location = !locations.is_empty();
        let saved_reference = has_location
            || crate::mod_identity::all_specs(data)
                .iter()
                .any(|candidate| modio_not_found_matches(candidate, name_id));
        if saved_reference {
            // A confirmed empty lookup is already classified as unavailable by
            // the provider. Persist that state so the existing retry, badge and
            // cached-download logic can handle it even without numeric metadata.
            if !store.is_modio_unavailable(&spec) {
                store.mark_modio_unavailable(&spec);
                if let Err(save_error) = store.save_cache_metadata() {
                    tracing::error!(
                        "Could not save unavailable mod.io status for {}: {save_error}",
                        spec.url
                    );
                }
            }
            self.profile_issues.clear();
        }
        if has_location {
            // The original provider error is already logged by the operation.
            // Add the affected saved locations that could not be inferred from
            // a numeric mod ID in that error.
            tracing::error!(
                "mod.io lookup failed for selected entries:\n{}",
                unavailable_mods::describe(&locations)
            );
        }
        let mut action = LastAction::failure(if has_location {
            "Mod not found on mod.io. See Diagnostics.".into()
        } else {
            format!("Mod not found on mod.io: {name_id}.")
        });
        action.profile_id = self.active_profile_id();
        if has_location {
            action.diagnostic_target = Some(DiagnosticTarget::Unavailable);
            action.diagnostic_failure =
                Some(DiagnosticFailure::Unavailable(preflight_specs(&locations)));
        }
        let mut details = format!("{error}\n\nSource: {}", spec.url);
        if has_location {
            details.push_str("\n\n");
            details.push_str(&unavailable_mods::describe(&locations));
        }
        action.details = Some(details);
        action.unavailable_locations = locations;
        Some(action)
    }

    pub(in crate::gui) fn preflight_bitfix_sources(&mut self) -> bool {
        match crate::bitfix::persist_local_sources(&mut self.state) {
            Ok(()) => true,
            Err(error) => {
                tracing::error!("Could not preserve Bitfix sources: {error}");
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not preserve Bitfix sources: {error}"
                )));
                false
            }
        }
    }

    /// Check before starting either manual or post-cache installation.
    /// Never silently skip mods or change the user's selection.
    pub(in crate::gui) fn preflight_unavailable_mods(&mut self, after_cache_update: bool) -> bool {
        if !self.preflight_bitfix_sources() {
            return false;
        }
        let data = &self.state.mod_data;
        let store = &self.state.store;
        // Match the install selection: disabled members/groups are excluded by
        // install_blockers, and disabled optional subsystems are not installed.
        let eligible = |spec: &ModSpecification| self.eligible_install_spec(spec);
        let missing_files = unavailable_mods::install_blockers(
            data,
            &data.active_profile,
            |spec| eligible(spec) && missing_local_files::is_missing_local_path(&spec.url),
            |spec| spec.url.clone(),
        );
        let locations = unavailable_mods::install_blockers(
            data,
            &data.active_profile,
            |spec| {
                eligible(spec)
                    && store.is_modio_unavailable(spec)
                    && !store.has_cached_modio_download(spec)
            },
            |spec| {
                store
                    .get_mod_info(spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| spec.url.clone())
            },
        );
        // A historical error alone must never prevent an attempted repair.
        if missing_files.is_empty() && locations.is_empty() {
            return true;
        }
        let missing_specs = preflight_specs(&missing_files);
        let unavailable_specs = preflight_specs(&locations);
        let mut recorded = std::collections::BTreeMap::new();
        let recorded_locations = unavailable_mods::install_blockers(
            data,
            &data.active_profile,
            |spec| {
                if !eligible(spec)
                    || missing_specs.contains(spec)
                    || unavailable_specs.contains(spec)
                {
                    return false;
                }
                let messages = recorded.entry(spec.clone()).or_insert_with(|| {
                    let info = store.get_mod_info(spec);
                    let mut messages = Vec::new();
                    self.status_state.append_matching_mod_errors(
                        spec,
                        info.as_ref(),
                        &mut messages,
                    );
                    messages
                });
                !messages.is_empty()
            },
            |spec| {
                store
                    .get_mod_info(spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| spec.url.clone())
            },
        );
        let recorded_specs = preflight_specs(&recorded_locations);
        let Some(summary) = preflight_issue_summary(
            missing_specs.len(),
            unavailable_specs.len(),
            recorded_specs.len(),
        ) else {
            return true;
        };
        let mut details = format!(
            "{summary}.\n\nYour saved entries and existing installation have not been changed."
        );
        if !missing_files.is_empty() {
            details.push_str("\n\nMissing local files (restore, disable or replace):\n");
            details.push_str(
                &missing_files
                    .iter()
                    .map(|location| location.label.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            );
        }
        if !locations.is_empty() {
            details.push_str("\n\nUnavailable mods without cached downloads (disable, replace or update cache):\n");
            details.push_str(
                &locations
                    .iter()
                    .map(|location| location.label.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            );
        }
        if !recorded_locations.is_empty() {
            details.push_str("\n\nOther recorded mod errors (retry to verify):\n");
            for location in &recorded_locations {
                details.push_str(&format!(
                    "\n{}\n  {}\n",
                    location.label,
                    recorded[&location.spec].join("\n  ")
                ));
            }
        }
        if after_cache_update && let Some(previous) = &self.status_state.last_action {
            let previous = previous
                .details
                .as_deref()
                .unwrap_or(match &previous.status {
                    LastActionStatus::Success(message)
                    | LastActionStatus::Failure(message)
                    | LastActionStatus::Info(message)
                    | LastActionStatus::Warning(message) => message.as_str(),
                });
            details.push_str(&format!("\n\nCache update result:\n{previous}"));
        }
        tracing::error!(profile = %data.active_profile, after_cache_update, "Installation preflight failed:\n{details}");
        let mut action = LastAction::failure(format!("{summary}. See Diagnostics."));
        action.profile_id = self.active_profile_id();
        action.diagnostic_target = preflight_target(
            !missing_specs.is_empty() || !recorded_specs.is_empty(),
            !unavailable_specs.is_empty(),
        );
        action.diagnostic_failure = Some(DiagnosticFailure::Preflight {
            missing: missing_specs,
            unavailable: unavailable_specs,
        });
        action.details = Some(details);
        action.unavailable_locations = locations;
        self.status_state.last_action = Some(action);
        // Keep the earlier no-popup behavior. Details remain available in Diagnostics.
        self.status_state.status_details = None;
        self.status_state.status_locations.clear();
        self.status_state.live_unavailable_details = false;
        false
    }
}

// Count each exact selected specification once even when it occurs in several
// enabled group references. Retain all occurrence locations in the details.
fn preflight_specs(
    locations: &[unavailable_mods::Location],
) -> std::collections::BTreeSet<ModSpecification> {
    locations
        .iter()
        .map(|location| location.spec.clone())
        .collect()
}

fn preflight_target(mod_errors: bool, unavailable: bool) -> Option<DiagnosticTarget> {
    match (mod_errors, unavailable) {
        (true, true) => Some(DiagnosticTarget::ModErrorsAndUnavailable),
        (true, false) => Some(DiagnosticTarget::ModErrors),
        (false, true) => Some(DiagnosticTarget::Unavailable),
        (false, false) => None,
    }
}

fn preflight_issue_summary(missing: usize, uncached: usize, recorded: usize) -> Option<String> {
    if missing == 0 && uncached == 0 {
        return None;
    }
    let total = missing + uncached + recorded;
    let noun = if total == 1 { "mod" } else { "mods" };
    Some(format!("Installation blocked: {total} {noun} with errors"))
}

#[cfg(test)]
mod aggregate_preflight_errors_tests {
    use super::*;

    #[test]
    fn aggregate_preflight_errors_reports_all_categories() {
        assert_eq!(
            preflight_issue_summary(1, 2, 3).as_deref(),
            Some("Installation blocked: 6 mods with errors")
        );
    }

    #[test]
    fn aggregate_preflight_errors_omits_empty_categories() {
        assert_eq!(
            preflight_issue_summary(2, 0, 0).as_deref(),
            Some("Installation blocked: 2 mods with errors")
        );
        assert_eq!(
            preflight_issue_summary(0, 1, 1).as_deref(),
            Some("Installation blocked: 2 mods with errors")
        );
    }

    #[test]
    fn aggregate_preflight_errors_singular_summary() {
        assert_eq!(
            preflight_issue_summary(1, 0, 0).as_deref(),
            Some("Installation blocked: 1 mod with errors")
        );
    }

    #[test]
    fn aggregate_preflight_errors_historical_errors_do_not_block_retry() {
        assert_eq!(preflight_issue_summary(0, 0, 5), None);
        assert_eq!(preflight_issue_summary(0, 0, 0), None);
    }
}

fn modio_not_found_matches(spec: &ModSpecification, name_id: &str) -> bool {
    spec.dependency_identity()
        .is_some_and(|(slug, _)| slug == name_id)
}

#[cfg(test)]
mod modio_not_found_diagnostics_tests {
    use super::*;

    #[test]
    fn modio_not_found_diagnostics_matches_exact_slug_not_other_sources() {
        let spec = |url: &str| ModSpecification::new(url.into());
        assert!(modio_not_found_matches(
            &spec("https://mod.io/g/drg/m/example"),
            "example"
        ));
        assert!(modio_not_found_matches(
            &spec("https://mod.io/g/drg/m/example#42/123"),
            "example"
        ));
        assert!(!modio_not_found_matches(
            &spec("https://mod.io/g/drg/m/example-other"),
            "example"
        ));
        assert!(!modio_not_found_matches(
            &spec("C:/mods/example.pak"),
            "example"
        ));
    }
}

#[cfg(test)]
#[test]
fn preflight_routes_all_blocking_sections() {
    assert_eq!(
        preflight_target(true, true),
        Some(DiagnosticTarget::ModErrorsAndUnavailable)
    );
    assert_eq!(
        preflight_target(true, false),
        Some(DiagnosticTarget::ModErrors)
    );
    assert_eq!(
        preflight_target(false, true),
        Some(DiagnosticTarget::Unavailable)
    );
    assert_eq!(preflight_target(false, false), None);
}
