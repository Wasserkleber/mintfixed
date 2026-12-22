//! Cache metadata updates are not verified installations. Capture exact file
//! IDs before updating, then record only known changes after a successful save.
use super::*;
use crate::providers::{ModSpecification, ModStore, modio};

#[derive(Debug)]
pub(crate) struct CacheVersionCapture {
    profile: String,
    row: Option<String>,
    group: Option<(String, String, String)>,
    member: String,
    spec: ModSpecification,
    before: (u32, u32),
    old_hash: Option<String>,
}

pub(super) fn pinned_url(spec: &ModSpecification, pair: (u32, u32)) -> String {
    let slug = spec
        .url
        .split('#')
        .next()
        .unwrap_or(&spec.url)
        .trim_end_matches('/');
    format!("{slug}#{}/{}", pair.0, pair.1)
}

impl CacheVersionCapture {
    pub(crate) fn capture(state: &State) -> Vec<Self> {
        if !state.config.installation_history_enabled {
            return Vec::new();
        }
        let mut captures = Vec::new();
        for profile in state.mod_data.profiles.values() {
            let mut add = |mc: &crate::state::ModConfig,
                           group: Option<(String, String, String)>| {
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
                    row: group.is_none().then(|| mc.id.clone()),
                    group,
                    member: mc.id.clone(),
                    spec: mc.spec.clone(),
                    before,
                    old_hash: state.store.cached_modio_blob_hash(&pin),
                });
            };
            for row in &profile.mods {
                match row {
                    ModOrGroup::Individual(mc) => add(mc, None),
                    ModOrGroup::Group { id, group_name, .. } => {
                        if let Some(group) = profile.groups.get(group_name) {
                            for mc in &group.mods {
                                add(mc, Some((id.clone(), group.id.clone(), group_name.clone())));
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
        Self::changes_with(captures, |spec| store.cached_modio_file(spec))
    }

    fn changes_with(
        captures: Vec<Self>,
        resolve: impl Fn(&ModSpecification) -> Option<(u32, u32)>,
    ) -> std::collections::BTreeMap<String, Vec<(Change, String)>> {
        let mut result = std::collections::BTreeMap::<String, Vec<(Change, String)>>::new();
        for capture in captures {
            let Some(after) = resolve(&capture.spec) else {
                continue;
            };
            if after == capture.before || after.0 != capture.before.0 {
                continue;
            }
            let old = pinned_url(&capture.spec, capture.before);
            let new = pinned_url(&capture.spec, after);
            let key = config_key(&capture.spec.url);
            let change = match (capture.row, capture.group, capture.old_hash) {
                (Some(row), None, Some(old_hash)) => {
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
                    let mut action =
                        candidate(Kind::Updated, format!("Updated: {old} to {new}"), edit).action;
                    action.cache_guard = Some(CacheGuard {
                        current: after,
                        old_hash,
                    });
                    Change::Reversible(Box::new(action))
                }
                (None, Some((attachment, group, name)), Some(old_hash)) => {
                    let edit = Edit::GroupVersion {
                        profile: capture.profile.clone(),
                        attachment,
                        group,
                        member: capture.member,
                        before: old.clone(),
                        after: capture.spec.url.clone(),
                    };
                    let mut action = candidate(
                        Kind::Updated,
                        format!("Updated: {old} to {new} (folder {name})"),
                        edit,
                    )
                    .action;
                    action.cache_guard = Some(CacheGuard {
                        current: after,
                        old_hash,
                    });
                    Change::Reversible(Box::new(action))
                }
                _ => Change::Updated {
                    before: old,
                    after: new,
                },
            };
            let changes = result.entry(profile_key(&capture.profile)).or_default();
            if !changes.iter().any(|(existing, _)| existing == &change) {
                changes.push((change, key));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(profile: &str, row: Option<&str>, cached: bool) -> CacheVersionCapture {
        CacheVersionCapture {
            profile: profile.into(),
            row: row.map(str::to_owned),
            group: row
                .is_none()
                .then(|| ("attachment".into(), "group".into(), "Group".into())),
            member: "member".into(),
            spec: ModSpecification::new("https://mod.io/g/drg/m/example#12".into()),
            before: (12, 1),
            old_hash: cached.then(|| "a".repeat(64)),
        }
    }

    #[test]
    fn cache_updates_are_scoped_and_only_cached_files_are_revertible() {
        let changes = CacheVersionCapture::changes_with(
            vec![
                capture("one", Some("row"), true),
                capture("two", None, true),
                capture("three", Some("row"), false),
            ],
            |_| Some((12, 2)),
        );
        let one = &changes[&profile_key("one")];
        let Change::Reversible(action) = &one[0].0 else {
            panic!("expected cache version revert");
        };
        assert_eq!(
            action.historical_spec(),
            Some("https://mod.io/g/drg/m/example#12/1")
        );
        assert_eq!(action.cache_guard.as_ref().unwrap().current, (12, 2));
        let Change::Reversible(group_action) = &changes[&profile_key("two")][0].0 else {
            panic!("expected group cache revert");
        };
        assert!(matches!(group_action.edit, Edit::GroupVersion { .. }));
        assert!(matches!(
            changes[&profile_key("three")][0].0,
            Change::Updated { .. }
        ));
        for result in [Some((12, 1)), Some((99, 2)), None] {
            assert!(
                CacheVersionCapture::changes_with(vec![capture("one", Some("row"), true)], |_| {
                    result
                })
                .is_empty()
            );
        }
    }
    #[test]
    fn duplicate_capture_is_not_recorded_twice() {
        let changes = CacheVersionCapture::changes_with(
            vec![
                capture("one", Some("row"), true),
                capture("one", Some("row"), true),
            ],
            |_| Some((12, 2)),
        );
        assert_eq!(changes[&profile_key("one")].len(), 1);
    }

    #[test]
    fn same_source_in_distinct_rows_has_distinct_actions() {
        let changes = CacheVersionCapture::changes_with(
            vec![
                capture("one", Some("first"), true),
                capture("one", Some("second"), true),
            ],
            |_| Some((12, 2)),
        );
        assert_eq!(changes[&profile_key("one")].len(), 2);
    }
}
