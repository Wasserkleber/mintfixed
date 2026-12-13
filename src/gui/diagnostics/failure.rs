//! Status-bar routing and lifecycle for failures backed by live findings.
use super::*;
use crate::gui::app::state::ProblematicModKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gui) enum DiagnosticTarget {
    ModErrors,
    Unavailable,
    ModErrorsAndUnavailable,
    Versions,
    Metadata,
    MetadataAndUnavailable,
}

/// Evidence for the particular failed operation, rather than a blanket cache
/// revision. Unrelated edits do not erase a still-relevant installation error.
pub(in crate::gui) enum DiagnosticFailure {
    Preflight {
        missing: BTreeSet<ModSpecification>,
        unavailable: BTreeSet<ModSpecification>,
    },
    Unavailable(BTreeSet<ModSpecification>),
    Versions(BTreeSet<u32>),
    Metadata(BTreeSet<ModSpecification>),
    ModErrors(Vec<ProblematicModKey>),
}

impl DiagnosticFailure {
    fn still_present(
        &self,
        active: &BTreeSet<ModSpecification>,
        store: &ModStore,
        has_recorded: impl Fn(&ProblematicModKey) -> bool,
    ) -> bool {
        match self {
            Self::Preflight {
                missing,
                unavailable,
            } => {
                missing
                    .intersection(active)
                    .any(|spec| missing_local_files::is_missing_local_path(&spec.url))
                    || unavailable.intersection(active).any(|spec| {
                        store.is_modio_unavailable(spec) && !store.has_cached_modio_download(spec)
                    })
            }
            Self::Unavailable(specs) => specs.intersection(active).any(|spec| {
                store.is_modio_unavailable(spec)
                    && (!store.has_cached_modio_download(spec)
                        || !store.has_cached_modio_metadata(spec))
            }),
            Self::Versions(ids) => {
                let mut files = BTreeMap::new();
                active.iter().any(|spec| {
                    store.cached_modio_file(spec).is_some_and(|(id, file)| {
                        ids.contains(&id)
                            && files
                                .insert(id, file)
                                .is_some_and(|previous| previous != file)
                    })
                })
            }
            Self::Metadata(specs) => specs
                .intersection(active)
                .any(|spec| store.awaiting_modio_metadata(spec)),
            Self::ModErrors(keys) => keys.iter().any(|key| {
                has_recorded(key)
                    && active
                        .iter()
                        .any(|spec| key.matches(spec, store.get_mod_info(spec).as_ref()))
            }),
        }
    }
}

pub(in crate::gui) fn install_spec_eligible(
    spec: &ModSpecification,
    native_mods_enabled: bool,
    bitfix_enabled: bool,
) -> bool {
    (native_mods_enabled || !crate::native_mods::is_native_spec(spec))
        && (bitfix_enabled || !crate::bitfix::is_patch_spec(spec))
        && mint_lib::mod_replacements::removal_for(spec).is_none()
}

impl App {
    pub(in crate::gui) fn eligible_install_spec(&self, spec: &ModSpecification) -> bool {
        install_spec_eligible(
            spec,
            self.state.config.native_mods_enabled,
            self.state.config.bitfix_enabled,
        )
    }

    pub(in crate::gui) fn active_install_specs(&self) -> BTreeSet<ModSpecification> {
        let data = &self.state.mod_data;
        let mut specs = BTreeSet::new();
        data.for_each_enabled_mod(&data.active_profile, |member| {
            if self.eligible_install_spec(&member.spec) {
                specs.insert(member.spec.clone());
            }
        });
        specs
    }

    pub(in crate::gui) fn refresh_diagnostic_failure(&mut self, ctx: &egui::Context) {
        if self.install_operation_busy() || self.resolve_state.resolve_mod_rid.is_some() {
            return;
        }
        let Some(action) = self.status_state.last_action.as_ref() else {
            return;
        };
        let Some(failure) = &action.diagnostic_failure else {
            return;
        };
        let revision = self.state.mod_data.revision();
        let metadata = self.state.store.metadata_revision();
        if action
            .diagnostic_checked
            .is_some_and(|(data, cache, checked)| {
                data == revision && cache == metadata && checked.elapsed() < Duration::from_secs(1)
            })
        {
            return;
        }
        let active = self.active_install_specs();
        let store = &self.state.store;
        let unresolved = failure.still_present(&active, store, |key| {
            self.status_state
                .problematic_errors()
                .any(|(recorded, _)| &recorded == key)
        });
        if unresolved {
            if let Some(action) = self.status_state.last_action.as_mut() {
                action.diagnostic_checked = Some((revision, metadata, Instant::now()));
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        } else {
            self.status_state.last_action = None;
            self.status_state.status_details = None;
            self.status_state.status_locations.clear();
            self.status_state.live_unavailable_details = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_failure_survives_unrelated_edits_and_clears_after_repair() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
        let missing_path = dir.path().join("missing.pak");
        let missing = ModSpecification::new(missing_path.to_string_lossy().into_owned());
        let unavailable = ModSpecification::new("https://mod.io/g/drg/m/gone".into());
        store.mark_modio_unavailable(&unavailable);
        let failure = DiagnosticFailure::Preflight {
            missing: BTreeSet::from([missing.clone()]),
            unavailable: BTreeSet::from([unavailable.clone()]),
        };
        let mut active = BTreeSet::from([missing, unavailable.clone()]);
        assert!(failure.still_present(&active, &store, |_| false));
        active.insert(ModSpecification::new(
            "https://mod.io/g/drg/m/unrelated".into(),
        ));
        assert!(failure.still_present(&active, &store, |_| false));
        std::fs::write(&missing_path, b"restored").unwrap();
        assert!(failure.still_present(&active, &store, |_| false));
        active.remove(&unavailable);
        assert!(!failure.still_present(&active, &store, |_| false));
    }

    #[test]
    fn version_failure_only_tracks_original_conflicting_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
        let first = ModSpecification::new("https://mod.io/g/drg/m/example#7/41".into());
        let second = ModSpecification::new("https://mod.io/g/drg/m/example#7/42".into());
        let mut active = BTreeSet::from([first, second.clone()]);
        let failure = DiagnosticFailure::Versions(BTreeSet::from([7]));
        assert!(failure.still_present(&active, &store, |_| false));
        active.remove(&second);
        active.insert(ModSpecification::new(
            "https://mod.io/g/drg/m/other#8/41".into(),
        ));
        active.insert(ModSpecification::new(
            "https://mod.io/g/drg/m/other#8/42".into(),
        ));
        assert!(!failure.still_present(&active, &store, |_| false));
    }
}
