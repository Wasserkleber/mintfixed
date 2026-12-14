//! Cache metadata updates are not verified installations. Capture exact file
//! IDs before updating, then record only known changes after a successful save.
use super::*;
use crate::providers::{ModSpecification, ModStore, modio};

#[derive(Debug)]
pub(crate) struct CacheVersionCapture {
    profile: String,
    row: Option<String>,
    spec: ModSpecification,
    before: (u32, u32),
    old_hash: Option<String>,
}

fn pinned_url(spec: &ModSpecification, pair: (u32, u32)) -> String {
    let slug = spec.url.split('#').next().unwrap_or(&spec.url).trim_end_matches('/');
    format!("{slug}#{}/{}", pair.0, pair.1)
}

impl CacheVersionCapture {
    pub(crate) fn capture(state: &State) -> Vec<Self> {
        if !state.config.installation_history_enabled {
            return Vec::new();
        }
        let mut captures = Vec::new();
        for profile in state.mod_data.profiles.values() {
            let mut add = |mc: &crate::state::ModConfig, individual: bool| {
                if !safe_spec(&mc.spec.url)
                    || !modio::is_valid_modio_url(&mc.spec.url)
                    || modio::pinned_file(&mc.spec.url).is_some()
                    || crate::bitfix::is_patch_spec(&mc.spec)
                {
                    return;
                }
                let Some(before) = state.store.cached_modio_file(&mc.spec) else {
                    return;
                };
                let pin = ModSpecification::new(pinned_url(&mc.spec, before));
                captures.push(Self {
                    profile: profile.id.clone(),
                    row: individual.then(|| mc.id.clone()),
                    spec: mc.spec.clone(),
                    before,
                    old_hash: state.store.cached_modio_blob_hash(&pin),
                });
            };
            for row in &profile.mods {
                match row {
                    ModOrGroup::Individual(mc) => add(mc, true),
                    ModOrGroup::Group { group_name, .. } => {
                        if let Some(group) = state.mod_data.groups.get(group_name) {
                            for mc in &group.mods {
                                add(mc, false);
                            }
                        }
                    }
                }
            }
        }
        captures
    }

    pub(in crate::state::installation_history) fn changes(
        captures: Vec<Self>,
        store: &ModStore,
    ) -> std::collections::BTreeMap<String, Vec<(Change, String)>> {
        let mut result = std::collections::BTreeMap::<String, Vec<(Change, String)>>::new();
        for capture in captures {
            let Some(after) = store.cached_modio_file(&capture.spec) else {
                continue;
            };
            if after == capture.before || after.0 != capture.before.0 {
                continue;
            }
            let old = pinned_url(&capture.spec, capture.before);
            let new = pinned_url(&capture.spec, after);
            let key = config_key(&capture.spec.url);
            let change = match (capture.row, capture.old_hash) {
                (Some(row), Some(old_hash)) => {
                    let before_spec = ModSpecification::new(old.clone());
                    let edit = Edit::Field {
                        target: Target {
                            scope: Scope::Profile(capture.profile.clone()),
                            id: row,
                            group_id: None,
                        },
                        field: "spec".into(),
                        before: serde_json::to_value(before_spec).expect("serializable mod spec"),
                        after: serde_json::to_value(&capture.spec).expect("serializable mod spec"),
                        spec_key: Some(key.clone()),
                        expected_version: None,
                    };
                    let mut action = candidate(
                        Kind::Updated,
                        format!("Updated: {old} to {new}"),
                        edit,
                    )
                    .action;
                    action.cache_guard = Some(CacheGuard {
                        current: after,
                        old_hash,
                    });
                    Change::Reversible(Box::new(action))
                }
                _ => Change::Updated { before: old, after: new },
            };
            let changes = result.entry(profile_key(&capture.profile)).or_default();
            if !changes.iter().any(|(existing, _)| existing == &change) {
                changes.push((change, key));
            }
        }
        result
    }
}
