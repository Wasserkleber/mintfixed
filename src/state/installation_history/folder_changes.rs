//! Edits to the active profile's folders, for the record of a restore.
use super::*;
use crate::state::{ModData_v0_1_0, ModOrGroup};
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq)]
struct ObservedMember {
    id: String,
    key: String,
    label: String,
    digest: [u8; 32],
}

#[derive(PartialEq, Eq)]
pub(super) struct ObservedGroup {
    name: String,
    members: Vec<ObservedMember>,
    attachments: Vec<String>,
}

pub(super) type Observations = BTreeMap<String, ObservedGroup>;

pub(super) fn observe(data: &ModData_v0_1_0) -> Observations {
    let Some(profile) = data.try_get_active_profile() else {
        return Default::default();
    };
    profile
        .groups
        .iter()
        .map(|(name, group)| {
            let attachments = profile
                .mods
                .iter()
                .filter(
                    |row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == name),
                )
                .map(|row| row.id().to_owned())
                .collect();
            let members = group
                .mods
                .iter()
                .filter(|mc| !crate::bitfix::is_patch_spec(&mc.spec))
                .map(|mc| {
                    let fields = (
                        &mc.spec,
                        mc.enabled,
                        mc.required,
                        mc.priority,
                        &mc.description,
                        &mc.ignored_dependencies,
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

pub(super) fn differences(before: &Observations, after: &Observations) -> ProfileChanges {
    let ids: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let mut result = ProfileChanges::default();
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
            "{}: Folder: {}",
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
        result.changes.push(report);
        result.keys.extend(keys);
        for attachment in old
            .into_iter()
            .chain(new)
            .flat_map(|group| &group.attachments)
        {
            for (member, key) in &affected {
                result.keys.insert(recency::row_marker(
                    key,
                    &format!("group:{attachment}:{member}"),
                ));
            }
        }
    }
    result
}
