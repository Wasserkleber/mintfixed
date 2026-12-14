use super::*;

/// Derived from the bounded history, not a second persistent tracking file.
#[derive(Default)]
pub(crate) struct RecentChanges {
    by_key: HashMap<String, usize>,
    by_id: HashMap<String, usize>,
}

impl RecentChanges {
    pub(crate) fn rank(&self, id: &str, spec: &str) -> Option<usize> {
        self.by_id
            .get(id)
            .copied()
            .max(self.by_key.get(&config_key(spec)).copied())
    }
}

pub(super) fn recent_from_entries(entries: &[Entry]) -> RecentChanges {
    let mut recent = RecentChanges::default();
    for (index, entry) in entries.iter().enumerate() {
        // Index rather than timestamp also orders installations in the same second.
        for key in &entry.changed_keys {
            recent.by_key.insert(key.clone(), index);
        }
        for change in &entry.changes {
            // Old entries have no hashed identities. Exact stable action IDs and
            // mod.io URLs are recoverable; never guess local files by basename.
            let mut remember = |label: &str| {
                if entry.changed_keys.is_empty() && modio_identity(label).is_some() {
                    recent.by_key.insert(config_key(label), index);
                }
            };
            match change {
                Change::Added(name)
                | Change::Removed(name)
                | Change::Enabled(name)
                | Change::Disabled(name)
                | Change::AddedToList(name)
                | Change::RemovedFromList(name)
                | Change::Reordered { name, .. } => remember(name),
                Change::Updated { before, after } => {
                    remember(before);
                    remember(after);
                }
                Change::GroupReport { affected_keys, .. } => {
                    for key in affected_keys {
                        recent.by_key.insert(key.clone(), index);
                    }
                }
                Change::Reversible(action) => {
                    for key in &action.affected_keys {
                        recent.by_key.insert(key.clone(), index);
                    }
                    if let Some(id) = action.changed_id() {
                        recent.by_id.insert(id.to_owned(), index);
                    }
                }
                _ => {}
            }
        }
    }
    recent
}

pub(crate) fn recent_changes(dir: &Path, profile: &str) -> Result<RecentChanges, String> {
    let mut history = read_history(dir)?;
    let id = model::profile_key(profile);
    history
        .entries
        .retain(|entry| !entry.global && entry.profile_id.as_deref() == Some(id.as_str()));
    Ok(recent_from_entries(&history.entries))
}

/// Compare the real profile configuration before and after a successful history
/// operation. Shared groups can be copied with new row IDs during restoration;
/// pair their members by attachment, source identity and occurrence instead.
pub(super) fn configuration_changed_keys(
    before: &crate::state::ModData_v0_1_0,
    after: &crate::state::ModData_v0_1_0,
) -> Vec<String> {
    use crate::state::{ModConfig, ModData_v0_1_0, ModOrGroup};
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(PartialEq, Eq)]
    struct Row<'a> {
        spec: &'a str,
        enabled: bool,
        member_enabled: bool,
        priority: i32,
        required: bool,
        description: Option<&'a str>,
    }

    fn row(mc: &ModConfig, enabled: bool, member_enabled: bool) -> Row<'_> {
        Row {
            spec: &mc.spec.url,
            enabled,
            member_enabled,
            priority: mc.priority,
            required: mc.required,
            description: mc.description.as_deref(),
        }
    }

    fn rows(data: &ModData_v0_1_0) -> Vec<(String, Row<'_>)> {
        let Some(profile) = data.try_get_active_profile() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for item in &profile.mods {
            match item {
                ModOrGroup::Individual(mc) => {
                    rows.push((format!("row:{}", mc.id), row(mc, mc.enabled, mc.enabled)));
                }
                ModOrGroup::Group {
                    id,
                    group_name,
                    enabled,
                    member_overrides,
                } => {
                    let Some(group) = data.groups.get(group_name) else {
                        continue;
                    };
                    let mut occurrences = BTreeMap::new();
                    for mc in &group.mods {
                        let key = config_key(&mc.spec.url);
                        let occurrence = occurrences.entry(key.clone()).or_insert(0_usize);
                        let identity = format!("group:{id}:{key}:{occurrence}");
                        *occurrence += 1;
                        let member_enabled = member_overrides.enabled(mc);
                        rows.push((
                            identity,
                            row(mc, *enabled && member_enabled, member_enabled),
                        ));
                    }
                }
            }
        }
        rows
    }

    if before.try_get_active_profile().map(|p| &p.id)
        != after.try_get_active_profile().map(|p| &p.id)
    {
        return Vec::new();
    }
    let old = rows(before);
    let new = rows(after);
    let old_map: BTreeMap<_, _> = old.iter().map(|(id, row)| (id, row)).collect();
    let new_map: BTreeMap<_, _> = new.iter().map(|(id, row)| (id, row)).collect();
    let old_ranks: BTreeMap<_, _> = old
        .iter()
        .filter(|(id, _)| new_map.contains_key(id))
        .enumerate()
        .map(|(rank, (id, _))| (id, rank))
        .collect();
    let new_ranks: BTreeMap<_, _> = new
        .iter()
        .filter(|(id, _)| old_map.contains_key(id))
        .enumerate()
        .map(|(rank, (id, _))| (id, rank))
        .collect();
    let mut keys = BTreeSet::new();
    for (id, row) in &old {
        if new_map.get(id).copied() != Some(row) || old_ranks.get(id) != new_ranks.get(id) {
            keys.insert(config_key(row.spec));
            if let Some(next) = new_map.get(id) {
                keys.insert(config_key(next.spec));
            }
        }
    }
    for (id, row) in &new {
        if !old_map.contains_key(id) {
            keys.insert(config_key(row.spec));
        }
    }
    keys.into_iter().collect()
}


/// Record an inspectable, non-reversible summary of the affected sources.
pub(super) fn configuration_report(
    before: &crate::state::ModData_v0_1_0,
    after: &crate::state::ModData_v0_1_0,
    keys: &[String],
    summary: &str,
) -> Change {
    let mut labels = std::collections::BTreeMap::new();
    for data in [before, after] {
        data.for_each_mod(&data.active_profile, |mc| {
            let key = config_key(&mc.spec.url);
            if keys.contains(&key) {
                labels.insert(key, mod_label(&mc.spec.url));
            }
        });
    }
    Change::GroupReport {
        summary: summary.to_owned(),
        affected_mods: labels.into_values().collect(),
        affected_keys: keys.to_vec(),
    }
}
