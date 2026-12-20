use super::*;

// Structural group changes are keyed by stable attachment/group/member IDs.
// Never use a display label alone to decide which diagnostics can disappear.
#[allow(clippy::too_many_arguments)]
pub(super) fn group_structure_changes(
    changes: &mut Vec<SourcedChange>,
    before: &[SelectedMod],
    after: &[SelectedMod],
    old: &Context,
    new: &Context,
    a: &Snapshot,
    b: &Snapshot,
) {
    use std::collections::{BTreeMap, BTreeSet};
    // A report may cover an entire shared group (including unattached members),
    // or a single attachment in the active profile. Keep those scopes separate.
    let mut events = Vec::<Change>::new();
    let mut shared_events = BTreeMap::<String, usize>::new();
    let mut shared_removed = BTreeSet::<String>::new();
    let mut shared_member_deltas = BTreeSet::<(String, String, String, bool)>::new();
    shared_catalog_events(
        a,
        b,
        &mut events,
        &mut shared_events,
        &mut shared_removed,
        &mut shared_member_deltas,
    );
    // Profile switching does not imply attaching or removing groups. Shared
    // definitions can still have changed between the two verified installations.
    if a.profile != b.profile {
        changes.extend(events.into_iter().map(|change| (change, None)));
        return;
    }
    let mut attachments = BTreeMap::<(String, String, bool), usize>::new();
    for (left, right, added) in [(&a.rows, &b.rows, false), (&b.rows, &a.rows, true)] {
        let ids = left.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        for (index, row) in left.iter().enumerate() {
            let Some(group_id) = &row.group_id else {
                continue;
            };
            if left.iter().filter(|r| r.id == row.id).count() != 1
                || right.iter().filter(|r| r.id == row.id).count() > 1
                || right
                    .iter()
                    .any(|r| r.id == row.id && r.group_id.as_ref() == Some(group_id))
            {
                continue;
            }
            // A shared deletion gets a single report, not another detach row.
            if !added && shared_removed.contains(group_id) {
                continue;
            }
            let summary = format!("{}: {}", if added { "Added" } else { "Removed" }, row.label);
            // Guard the full shared mod configuration, not just its name or
            // visible members. A renamed group still has the same stable ID.
            let find_digest = |snapshot: &Snapshot| -> Option<[u8; 32]> {
                let mut groups = snapshot
                    .group_catalog
                    .as_ref()?
                    .iter()
                    .filter(|g| &g.id == group_id);
                let digest = groups.next()?.mods_digest;
                groups.next().is_none().then_some(digest)
            };
            let digest = find_digest(b).filter(|digest| added || find_digest(a) == Some(*digest));
            let target = Target {
                scope: Scope::Profile(b.profile.clone()),
                id: row.id.clone(),
                group_id: Some(group_id.clone()),
            };
            // The attachment existed on this side of the historical change.
            // Capture all configured members, including disabled ones, even if
            // the installed selection contains ambiguous or differently resolved sources.
            let (affected_mods, affected_keys) =
                attachment_members(if added { b } else { a }, &row.id, group_id);
            let change = if let Some(value) = &row.value
                && let Some(digest) = digest
                && !right.iter().any(|r| r.id == row.id)
            {
                let edit = if added {
                    Edit::Delete {
                        target,
                        expected: value.clone(),
                    }
                } else {
                    Edit::Restore {
                        target,
                        value: value.clone(),
                        position: position(&ids, index),
                    }
                };
                let mut action = candidate(
                    if added { Kind::Added } else { Kind::Removed },
                    summary,
                    edit,
                )
                .action;
                action.affected_mods = Some(affected_mods);
                action.affected_keys = affected_keys;
                action.group_digest = Some(digest);
                Change::Reversible(Box::new(action))
            } else {
                Change::GroupReport {
                    summary,
                    affected_mods,
                    affected_keys,
                }
            };
            attachments.insert((row.id.clone(), group_id.clone(), added), events.len());
            events.push(change);
        }
    }
    // A structural edit changes configured occurrences even if the resolved
    // file was already installed through another group (or remains disabled).
    // Separately verify effective selection changes before folding them.
    let old_members = member_index(&a.members);
    let new_members = member_index(&b.members);
    let mut effects = Vec::<(&Member, bool)>::new();
    let mut blocked = BTreeSet::new();
    for (left, own_index, other_index, added) in [
        (&a.members, &old_members, &new_members, false),
        (&b.members, &new_members, &old_members, true),
    ] {
        for member in left {
            let key = member_key(member);
            if let Some(&(count, other)) = other_index.get(&key) {
                if count != 1
                    || other.enabled != member.enabled
                    || other.group_enabled != member.group_enabled
                {
                    blocked.insert(member.spec_key.clone());
                }
                continue;
            }
            if own_index.get(&key).is_none_or(|(count, _)| *count != 1) {
                blocked.insert(member.spec_key.clone());
                continue;
            }
            let attachment = attachments
                .get(&(member.attachment.clone(), member.group.clone(), added))
                .copied();
            let shared = if (!added && shared_removed.contains(&member.group))
                || shared_member_deltas.contains(&(
                    member.group.clone(),
                    member.id.clone(),
                    member.spec_key.clone(),
                    added,
                )) {
                shared_events.get(&member.group).copied()
            } else {
                None
            };
            // An attachment takes precedence over a simultaneous membership edit.
            if attachment.or(shared).is_some() {
                effects.push((member, added));
            } else {
                blocked.insert(member.spec_key.clone());
            }
        }
    }
    let standalone = |snapshot: &Snapshot, key: &str| {
        let mut rows = snapshot
            .rows
            .iter()
            .filter_map(|row| {
                let value = row.value.as_ref()?;
                (config_key(row_spec(value)?) == key).then(|| (row.id.clone(), value.clone()))
            })
            .collect::<Vec<_>>();
        rows.sort_by(|x, y| x.0.cmp(&y.0));
        rows
    };
    let mut deltas = BTreeMap::<String, (usize, usize, usize, usize)>::new();
    for (member, added) in &effects {
        let d = deltas.entry(member.spec_key.clone()).or_default();
        let enabled = member.enabled && member.group_enabled;
        if *added {
            d.1 += 1;
            d.3 += if enabled { 1 } else { 0 };
        } else {
            d.0 += 1;
            d.2 += if enabled { 1 } else { 0 };
        }
    }
    let mut confirmed_membership = BTreeMap::<String, bool>::new();
    let mut confirmed_selection = BTreeMap::<String, bool>::new();
    for (key, (removed, added, disabled, enabled)) in deltas {
        if blocked.contains(&key)
            || (removed > 0 && added > 0)
            || standalone(a, &key) != standalone(b, &key)
        {
            continue;
        }
        let old_count = before
            .iter()
            .filter(|m| !m.lua && m.config_key == key)
            .count();
        let new_count = after
            .iter()
            .filter(|m| !m.lua && m.config_key == key)
            .count();
        let old_config = old
            .configured
            .iter()
            .filter(|m| !m.lua && m.key == key)
            .count();
        let new_config = new
            .configured
            .iter()
            .filter(|m| !m.lua && m.key == key)
            .count();
        if removed > 0
            && old_config.checked_sub(new_config) == Some(removed)
            && old_count
                .checked_sub(new_count)
                .is_some_and(|count| count <= disabled)
        {
            if old_count
                .checked_sub(new_count)
                .is_some_and(|count| count > 0 && count <= disabled)
            {
                confirmed_selection.insert(key.clone(), false);
            }
            confirmed_membership.insert(key, false);
        } else if added > 0
            && new_config.checked_sub(old_config) == Some(added)
            && new_count
                .checked_sub(old_count)
                .is_some_and(|count| count <= enabled)
        {
            if new_count
                .checked_sub(old_count)
                .is_some_and(|count| count > 0 && count <= enabled)
            {
                confirmed_selection.insert(key.clone(), true);
            }
            confirmed_membership.insert(key, true);
        }
    }
    if !confirmed_membership.is_empty() {
        suppress_group_diagnostics(changes, |change, key| match change {
            // AddedToList/RemovedFromList already consume exact configured
            // occurrence deltas in sourced_differences. They do not require
            // a corresponding increase/decrease in deduplicated PAK count.
            Change::AddedToList(_) => confirmed_membership.get(key) == Some(&true),
            Change::RemovedFromList(_) => confirmed_membership.get(key) == Some(&false),
            Change::Added(_) | Change::Enabled(_) => confirmed_selection.get(key) == Some(&true),
            Change::Removed(_) | Change::Disabled(_) => {
                confirmed_selection.get(key) == Some(&false)
            }
            _ => false,
        });
    }
    changes.extend(events.into_iter().map(|change| (change, None)));
}

/// Changes to shared group definitions between the two snapshots: groups that were removed
/// and members added to or removed from a shared group, whichever profile they reach.
fn shared_catalog_events(
    a: &Snapshot,
    b: &Snapshot,
    events: &mut Vec<Change>,
    shared_events: &mut std::collections::BTreeMap<String, usize>,
    shared_removed: &mut std::collections::BTreeSet<String>,
    shared_member_deltas: &mut std::collections::BTreeSet<(String, String, String, bool)>,
) {
    use std::collections::BTreeSet;
    if let Some((old_catalog, new_catalog)) = a.group_catalog.as_ref().zip(b.group_catalog.as_ref())
    {
        for previous in old_catalog {
            if old_catalog.iter().filter(|g| g.id == previous.id).count() != 1 {
                continue;
            }
            let mut matches = new_catalog.iter().filter(|g| g.id == previous.id);
            let current = matches.next();
            if matches.next().is_some() {
                continue;
            }
            let mut details = Vec::new();
            let mut keys = BTreeSet::new();
            // The earlier member list, when recorded, lets each member be
            // reverted on its own (`None` disables per-member reverts).
            let previous_mods: Option<Vec<Value>> = previous
                .definition
                .as_ref()
                .and_then(|definition| definition.get("mods")?.as_array().cloned());
            let mut member_actions = Some(Vec::new());
            let summary = if let Some(current) = current {
                // A change of source under the same ID counts as removing the old
                // source and adding the new source. Reordering alone is not membership.
                for (left, right, added) in [
                    (&previous.members, &current.members, false),
                    (&current.members, &previous.members, true),
                ] {
                    for member in left {
                        if left.iter().filter(|m| m.id == member.id).count() != 1
                            || right.iter().filter(|m| m.id == member.id).count() > 1
                            || right
                                .iter()
                                .any(|m| m.id == member.id && m.key == member.key)
                        {
                            continue;
                        }
                        let restore = if added {
                            Some(None)
                        } else {
                            previous_mods.as_ref().and_then(|mods| {
                                let ids: Vec<String> = mods
                                    .iter()
                                    .filter_map(|mc| row_id(mc).map(str::to_owned))
                                    .collect();
                                let index = ids.iter().position(|id| id == &member.id)?;
                                let value = mods[index].clone();
                                safe_spec(row_spec(&value)?)
                                    .then(|| Some((value, position(&ids, index))))
                            })
                        };
                        match (restore, member_actions.as_mut()) {
                            (Some(restore), Some(actions)) => actions.push(
                                candidate(
                                    if added { Kind::Added } else { Kind::Removed },
                                    format!(
                                        "{}: {} (group {})",
                                        if added { "Added" } else { "Removed" },
                                        member.label,
                                        current.name
                                    ),
                                    Edit::GroupMember {
                                        group: previous.id.clone(),
                                        member: member.id.clone(),
                                        spec_key: member.key.clone(),
                                        restore,
                                    },
                                )
                                .action,
                            ),
                            _ => member_actions = None,
                        }
                        details.push(format!(
                            "{}: {}",
                            if added { "Added" } else { "Removed" },
                            member.label
                        ));
                        keys.insert(member.key.clone());
                        shared_member_deltas.insert((
                            previous.id.clone(),
                            member.id.clone(),
                            member.key.clone(),
                            added,
                        ));
                    }
                }
                format!("Updated: Group: {}", current.name)
            } else {
                shared_removed.insert(previous.id.clone());
                for member in &previous.members {
                    details.push(member.label.clone());
                    keys.insert(member.key.clone());
                }
                format!("Deleted: Group: {}", previous.name)
            };
            if current.is_none() || !details.is_empty() {
                shared_events.insert(previous.id.clone(), events.len());
                // A membership edit can be reverted when the earlier member
                // list was recorded and still matches its fingerprint.
                let before_mods = previous
                    .definition
                    .as_ref()
                    .and_then(|definition| {
                        serde_json::from_value::<crate::state::ModGroup>(definition.clone()).ok()
                    })
                    .filter(|group| {
                        group.id == previous.id
                            && group_mods_digest(group).ok() == Some(previous.mods_digest)
                            && group.mods.iter().all(|mc| safe_spec(&mc.spec.url))
                    })
                    .and_then(|group| serde_json::to_value(&group.mods).ok());
                let keys: Vec<String> = keys.into_iter().collect();
                let change = match (current, before_mods) {
                    (Some(current), Some(before)) => {
                        let mut action = candidate(
                            Kind::Updated,
                            summary,
                            Edit::GroupMembers {
                                group: previous.id.clone(),
                                before,
                                after: current.mods_digest,
                            },
                        )
                        .action;
                        action.affected_mods = Some(details);
                        action.affected_keys = keys;
                        action.member_actions = member_actions.unwrap_or_default();
                        Change::Reversible(Box::new(action))
                    }
                    _ => Change::GroupReport {
                        summary,
                        affected_mods: details,
                        affected_keys: keys,
                    },
                };
                events.push(change);
            }
        }
    }
}
