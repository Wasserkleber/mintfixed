//! Shared configuration observations are separate from verified installations.
use super::*;
use crate::state::{ModData_v0_1_0, ModOrGroup};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ObservedMember {
    id: String,
    key: String,
    label: String,
    digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ObservedGroup {
    name: String,
    members: Vec<ObservedMember>,
    attachments: BTreeMap<String, Vec<String>>,
}

pub(super) type Observations = BTreeMap<String, ObservedGroup>;

pub(super) fn observe(data: &ModData_v0_1_0) -> Observations {
    data.groups
        .iter()
        .map(|(name, group)| {
            let mut attachments = BTreeMap::<String, Vec<String>>::new();
            for profile in data.profiles.values() {
                for row in &profile.mods {
                    if let ModOrGroup::Group { id, group_name, .. } = row
                        && group_name == name
                    {
                        attachments
                            .entry(profile_key(&profile.id))
                            .or_default()
                            .push(id.clone());
                    }
                }
            }
            let members = group
                .mods
                .iter()
                .filter(|mc| !crate::bitfix::is_patch_spec(&mc.spec))
                .map(|mc| {
                    // Generated override IDs are not shared definition changes.
                    let fields = (
                        &mc.spec,
                        mc.enabled,
                        mc.required,
                        mc.priority,
                        &mc.description,
                    );
                    let bytes = serde_json::to_vec(&fields).expect("serializable mod config");
                    ObservedMember {
                        id: mc.id.clone(),
                        key: config_key(&mc.spec.url),
                        label: mod_label(&mc.spec.url),
                        digest: Sha256::digest(bytes).into(),
                    }
                })
                .collect();
            (
                group.id.clone(),
                ObservedGroup {
                    name: name.clone(),
                    members,
                    attachments,
                },
            )
        })
        .collect()
}

#[derive(Default)]
pub(super) struct ProfileChanges {
    pub(super) changes: Vec<Change>,
    pub(super) keys: BTreeSet<String>,
}

pub(super) fn differences(
    before: &Observations,
    after: &Observations,
) -> BTreeMap<String, ProfileChanges> {
    let ids: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let mut result = BTreeMap::<String, ProfileChanges>::new();
    for id in ids {
        let old = before.get(id);
        let new = after.get(id);
        if old
            .zip(new)
            .is_some_and(|(a, b)| a.name == b.name && a.members == b.members)
        {
            continue;
        }
        let group = new.or(old).expect("observed group");
        let old_members = old.map(|g| g.members.as_slice()).unwrap_or_default();
        let new_members = new.map(|g| g.members.as_slice()).unwrap_or_default();
        let old_ids: BTreeSet<_> = old_members.iter().map(|m| &m.id).collect();
        let new_ids: BTreeSet<_> = new_members.iter().map(|m| &m.id).collect();
        let same_membership = old_ids == new_ids;
        let mut affected = BTreeSet::new();
        let mut labels = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (left, right) in [(old_members, new_members), (new_members, old_members)] {
            for (index, member) in left.iter().enumerate() {
                let other = right.iter().position(|m| m.id == member.id);
                if other.is_none_or(|i| right[i] != *member || (same_membership && i != index)) {
                    affected.insert((&member.id, &member.key));
                    labels.insert(member.label.clone());
                    keys.insert(member.key.clone());
                }
            }
        }
        let summary = format!(
            "{}: Group: {}",
            match (old, new) {
                (None, _) => "Added",
                (_, None) => "Deleted",
                _ => "Updated",
            },
            group.name
        );
        let report = Change::GroupReport {
            summary,
            affected_mods: labels.into_iter().collect(),
            affected_keys: keys.iter().cloned().collect(),
        };
        let profiles: BTreeSet<_> = old
            .into_iter()
            .chain(new)
            .flat_map(|g| g.attachments.keys())
            .collect();
        for profile in profiles {
            let entry = result.entry(profile.clone()).or_default();
            entry.changes.push(report.clone());
            entry.keys.extend(keys.iter().cloned());
            for attachment in old
                .into_iter()
                .chain(new)
                .filter_map(|g| g.attachments.get(profile))
                .flatten()
            {
                for (member, key) in &affected {
                    entry
                        .keys
                        .insert(recency::row_marker(key, &format!("group:{attachment}:{member}")));
                }
            }
        }
    }
    result
}

/// Report changes in inactive profiles on the next verified installation,
/// without changing their last verified selection or claiming they were installed.
pub(super) fn record_observed(
    history: &mut History,
    data: &ModData_v0_1_0,
    active: &str,
    version: &str,
    now: u64,
) -> bool {
    let current = observe(data);
    if history.shared_groups.as_ref() == Some(&current) {
        return false;
    }
    if let Some(previous) = history.shared_groups.as_ref() {
        let live: BTreeSet<_> = data
            .profiles
            .values()
            .map(|p| profile_key(&p.id))
            .collect();
        for (profile, change) in differences(previous, &current) {
            if profile != active && live.contains(&profile) {
                history.entries.push(Entry {
                    unix_seconds: now,
                    mintfixed_version: version.to_owned(),
                    changes: change.changes,
                    profile_id: Some(profile),
                    global: false,
                    snapshot: None,
                    snapshot_note: Some("Shared groups changed".into()),
                    changed_keys: change.keys.into_iter().collect(),
                });
            }
        }
    }
    history.shared_groups = Some(current);
    true
}
