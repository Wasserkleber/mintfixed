use super::*;

/// Derived from the bounded history, not a second persistent tracking file.
#[derive(Default)]
pub(crate) struct RecentChanges {
    by_key: HashMap<String, usize>,
    by_id: HashMap<String, usize>,
    any_by_key: HashMap<String, usize>,
}

impl RecentChanges {
    pub(crate) fn rank(&self, id: &str, spec: &str) -> Option<usize> {
        let key = config_key(spec);
        if id.is_empty() {
            return self.any_by_key.get(&key).copied();
        }
        self.by_id
            .get(id)
            .copied()
            .max(self.by_key.get(&key).copied())
    }

    fn remember_source(&mut self, key: &str, index: usize, source_wide: bool) {
        self.any_by_key.insert(key.to_owned(), index);
        if source_wide {
            self.by_key.insert(key.to_owned(), index);
        }
    }
}

pub(super) fn row_marker(key: &str, id: &str) -> String {
    format!("row:{key}:{id}")
}

fn parse_row_marker(marker: &str) -> Option<(&str, &str)> {
    marker.strip_prefix("row:")?.split_once(':')
}

pub(super) fn recent_from_entries(entries: &[Entry]) -> RecentChanges {
    use std::collections::HashSet;
    let mut recent = RecentChanges::default();
    for (index, entry) in entries.iter().enumerate() {
        // Row-specific attribution takes precedence over source-wide fallbacks.
        // Old records and genuinely unattributed changes still use source keys.
        let mut tagged_keys = HashSet::new();
        let mut precise_keys = HashSet::new();
        for marker in &entry.changed_keys {
            if let Some((key, id)) = parse_row_marker(marker) {
                tagged_keys.insert(key.to_owned());
                precise_keys.insert(key.to_owned());
                recent.by_id.insert(id.to_owned(), index);
                recent.remember_source(key, index, false);
            }
        }
        for change in &entry.changes {
            if let Change::Reversible(action) = change
                && let Some((id, keys)) = action.recency_row()
            {
                recent.by_id.insert(id, index);
                for key in keys {
                    recent.remember_source(&key, index, false);
                    precise_keys.insert(key);
                }
            }
        }
        for key in &entry.changed_keys {
            if parse_row_marker(key).is_none() {
                recent.remember_source(key, index, !precise_keys.contains(key));
            }
        }
        for change in &entry.changes {
            let mut remember = |label: &str| {
                if entry.changed_keys.is_empty() && modio_identity(label).is_some() {
                    let key = config_key(label);
                    recent.remember_source(&key, index, !precise_keys.contains(&key));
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
                        recent.remember_source(key, index, !tagged_keys.contains(key));
                    }
                }
                Change::Reversible(action) => {
                    let source_wide = action.recency_row().is_none();
                    for key in &action.affected_keys {
                        recent.remember_source(
                            key,
                            index,
                            source_wide && !tagged_keys.contains(key),
                        );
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
#[cfg(test)]
pub(super) fn configuration_changed_keys(
    before: &crate::state::ModData_v0_1_0,
    after: &crate::state::ModData_v0_1_0,
) -> Vec<String> {
    configuration_change_details(before, after).0
}

/// Return source keys for the report and precise row markers for sorting.
pub(super) fn configuration_change_details(
    before: &crate::state::ModData_v0_1_0,
    after: &crate::state::ModData_v0_1_0,
) -> (Vec<String>, Vec<String>) {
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

    fn rows(data: &ModData_v0_1_0) -> Vec<(String, String, Row<'_>)> {
        let Some(profile) = data.try_get_active_profile() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for item in &profile.mods {
            match item {
                ModOrGroup::Individual(mc) => {
                    rows.push((
                        format!("row:{}", mc.id),
                        mc.id.clone(),
                        row(mc, mc.enabled, mc.enabled),
                    ));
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
                            format!("group:{id}:{}", mc.id),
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
        return (Vec::new(), Vec::new());
    }
    let old = rows(before);
    let new = rows(after);
    let old_map: BTreeMap<_, _> = old.iter().map(|(id, _, row)| (id, row)).collect();
    let new_map: BTreeMap<_, _> = new
        .iter()
        .map(|(id, row_id, row)| (id, (row_id, row)))
        .collect();
    let old_ranks: BTreeMap<_, _> = old
        .iter()
        .filter(|(id, _, _)| new_map.contains_key(id))
        .enumerate()
        .map(|(rank, (id, _, _))| (id, rank))
        .collect();
    let new_ranks: BTreeMap<_, _> = new
        .iter()
        .filter(|(id, _, _)| old_map.contains_key(id))
        .enumerate()
        .map(|(rank, (id, _, _))| (id, rank))
        .collect();
    let mut keys = BTreeSet::new();
    let mut markers = BTreeSet::new();
    let mut remember = |spec: &str, id: &str| {
        let key = config_key(spec);
        markers.insert(row_marker(&key, id));
        keys.insert(key);
    };
    for (id, row_id, row) in &old {
        let next = new_map.get(id);
        if next.map(|(_, row)| *row) != Some(row) || old_ranks.get(id) != new_ranks.get(id) {
            if let Some((next_id, next)) = next {
                // Shared group copies have fresh member IDs. Rank the new
                // occurrence, not an unchanged member in another attachment.
                remember(row.spec, next_id);
                remember(next.spec, next_id);
            } else {
                remember(row.spec, row_id);
            }
        }
    }
    for (id, row_id, row) in &new {
        if !old_map.contains_key(id) {
            remember(row.spec, row_id);
        }
    }
    (keys.into_iter().collect(), markers.into_iter().collect())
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
