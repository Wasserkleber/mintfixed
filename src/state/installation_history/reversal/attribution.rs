use super::*;

pub(super) type MemberKey<'a> = (&'a str, &'a str, &'a str, &'a str);

pub(super) fn member_key(member: &Member) -> MemberKey<'_> {
    (
        &member.attachment,
        &member.group,
        &member.id,
        &member.spec_key,
    )
}

// Duplicate occurrence IDs are ambiguous, not silently overwritten.
pub(super) fn member_index(members: &[Member]) -> HashMap<MemberKey<'_>, (usize, &Member)> {
    let mut index = HashMap::new();
    for member in members {
        let entry = index.entry(member_key(member)).or_insert((0, member));
        entry.0 += 1;
    }
    index
}

// The configuration snapshot determines membership details. Installed
// selection identities are used only to decide whether to hide a duplicate
// diagnostic row; they may differ for local sources or simultaneous edits.
fn affected_attachment_members(
    snapshot: &Snapshot,
    attachment: &str,
    group: &str,
) -> (Vec<String>, Vec<String>) {
    snapshot
        .members
        .iter()
        .filter(|member| {
            ((member.attachment == attachment && member.group == group)
                || snapshot
                    .folders_around(&member.attachment)
                    .contains(&attachment))
                && member.enabled
                && member.group_enabled
        })
        .map(|member| (member.label.clone(), member.spec_key.clone()))
        .unzip()
}

// Attaching/detaching a group changes its configured membership even for
// disabled entries. Do not describe those entries as installed mods.
pub(super) fn attachment_members(
    snapshot: &Snapshot,
    attachment: &str,
    group: &str,
) -> (Vec<String>, Vec<String>) {
    snapshot
        .members
        .iter()
        .filter(|member| member.attachment == attachment && member.group == group)
        .map(|member| {
            let label = if member.enabled && member.group_enabled {
                member.label.clone()
            } else {
                format!("{} (disabled)", member.label)
            };
            (label, member.spec_key.clone())
        })
        .unzip()
}

// Only remove records with a source that is actually covered by a group action.
// The group-level callers verify exact membership/effective-selection deltas
// and block simultaneous independent changes to the same source.
pub(super) fn suppress_group_diagnostics(
    changes: &mut Vec<SourcedChange>,
    covered: impl Fn(&Change, &str) -> bool,
) {
    changes.retain(|(change, source)| {
        !source
            .as_ref()
            .is_some_and(|(lua, key)| !*lua && covered(change, key))
    });
}

fn coalesce_group_toggles(
    changes: &mut Vec<SourcedChange>,
    before: &[SelectedMod],
    after: &[SelectedMod],
    a: &Snapshot,
    b: &Snapshot,
    candidates: &mut [Candidate],
) {
    use std::collections::HashSet;
    let old_members = member_index(&a.members);
    let new_members = member_index(&b.members);
    // Use the enabled side of the historical attachment, independently of
    // the conservative suppression checks below. Already disabled members
    // are excluded; overlapping individual changes remain separate.
    for candidate in candidates.iter_mut() {
        if let Edit::Field {
            target,
            field,
            after,
            ..
        } = &candidate.action.edit
            && field == "enabled"
            && let Some(group) = target.group_id.as_deref()
            && let Some(enabled) = after.as_bool()
        {
            let (names, keys) =
                affected_attachment_members(if enabled { b } else { a }, &target.id, group);
            candidate.action.affected_mods = Some(names);
            candidate.action.affected_keys = keys;
        }
    }
    let mut deltas: HashMap<&str, (usize, usize)> = HashMap::new();
    let mut blocked = HashSet::new();
    for old in &a.members {
        let key = member_key(old);
        let Some(&(count, new)) = new_members.get(&key) else {
            blocked.insert(old.spec_key.as_str());
            continue;
        };
        if count != 1
            || old_members.get(&key).is_none_or(|(count, _)| *count != 1)
            || old.enabled != new.enabled
        {
            blocked.insert(old.spec_key.as_str());
            continue;
        }
        if old.group_enabled == new.group_enabled || !old.enabled {
            continue;
        }
        let group_action = candidates.iter().any(|c| {
            matches!(
                &c.action.edit,
                Edit::Field { target, field, before, after, .. }
                    if ((target.id == old.attachment && target.group_id.as_ref() == Some(&old.group))
                        || a.folders_around(&old.attachment).contains(&target.id.as_str()))
                    && field == "enabled" && before.as_bool() == Some(old.group_enabled)
                    && after.as_bool() == Some(new.group_enabled)
            )
        });
        if !group_action {
            blocked.insert(old.spec_key.as_str());
            continue;
        }
        let delta = deltas.entry(old.spec_key.as_str()).or_default();
        if new.group_enabled {
            delta.1 += 1;
        } else {
            delta.0 += 1;
        }
    }
    for new in &b.members {
        if old_members
            .get(&member_key(new))
            .is_none_or(|(count, _)| *count != 1)
        {
            blocked.insert(new.spec_key.as_str());
        }
    }
    // An independent standalone edit of the same source must remain visible.
    let standalone = |snapshot: &Snapshot, key: &str| {
        let mut rows = snapshot
            .rows
            .iter()
            .filter_map(|row| {
                let value = row.value.as_ref()?;
                (config_key(row_spec(value)?) == key)
                    .then(|| (row.id.clone(), field(value, "enabled")))
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    };
    let mut suppressed = HashMap::new();
    for (key, (removed, added)) in deltas {
        if blocked.contains(key)
            || (removed > 0 && added > 0)
            || standalone(a, key) != standalone(b, key)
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
        let direction = if removed > 0
            && old_count
                .checked_sub(new_count)
                .is_some_and(|count| count > 0 && count <= removed)
        {
            Some(false)
        } else if added > 0
            && new_count
                .checked_sub(old_count)
                .is_some_and(|count| count > 0 && count <= added)
        {
            Some(true)
        } else {
            None
        };
        if let Some(direction) = direction {
            suppressed.insert(key, direction);
        }
    }
    if !suppressed.is_empty() {
        suppress_group_diagnostics(changes, |change, key| match change {
            Change::Enabled(_) => suppressed.get(key) == Some(&true),
            Change::Disabled(_) => suppressed.get(key) == Some(&false),
            _ => false,
        });
    }
}

pub(in crate::state::installation_history) fn build_delta(
    before: &[SelectedMod],
    after: &[SelectedMod],
    old: Option<&Context>,
    new: Option<&Context>,
) -> (Vec<Change>, Vec<String>) {
    if old.zip(new).is_some_and(|(a, b)| a.profile != b.profile) {
        return (Vec::new(), Vec::new());
    }
    let mut changes = sourced_differences(before, after, old, new);
    let mut keys = sourced_keys(&changes);
    let Some((old, new)) = old.zip(new) else {
        return (
            changes.into_iter().map(|(change, _)| change).collect(),
            keys,
        );
    };
    let Some((a, b)) = old.reversal.as_ref().zip(new.reversal.as_ref()) else {
        return (
            changes.into_iter().map(|(change, _)| change).collect(),
            keys,
        );
    };
    let mut candidates = Vec::new();
    if a.profile == b.profile {
        list_changes(
            Scope::Profile(b.profile.clone()),
            &a.rows,
            &b.rows,
            before,
            after,
            &mut candidates,
        );
        let old_members = member_index(&a.members);
        let new_members = member_index(&b.members);
        for member in &b.members {
            let key = member_key(member);
            if let Some(&(1, previous)) = old_members.get(&key)
                && new_members.get(&key).is_some_and(|(count, _)| *count == 1)
                && previous.group_enabled
                && member.group_enabled
                && previous.enabled != member.enabled
            {
                let kind = if member.enabled {
                    Kind::Enabled
                } else {
                    Kind::Disabled
                };
                candidates.push(candidate(
                    kind,
                    format!(
                        "{}: {} (folder {})",
                        if member.enabled {
                            "Enabled"
                        } else {
                            "Disabled"
                        },
                        member.label,
                        member.group_label
                    ),
                    Edit::Member {
                        profile: b.profile.clone(),
                        before: Box::new(previous.clone()),
                        after: Box::new(member.clone()),
                    },
                ));
            }
        }
    }
    list_changes(Scope::Lua, &a.lua, &b.lua, before, after, &mut candidates);
    candidates.retain(|candidate| {
        let Edit::Field {
            spec_key: Some(key),
            expected_version: Some(_),
            ..
        } = &candidate.action.edit
        else {
            return true;
        };
        a.profile == b.profile
            && [old, new].iter().all(|context| {
                context
                    .configured
                    .iter()
                    .filter(|m| !m.lua && &m.key == key)
                    .count()
                    == 1
            })
    });
    if a.profile == b.profile {
        coalesce_group_toggles(&mut changes, before, after, a, b, &mut candidates);
        // Group toggles have an exact attachment identity. Mark only members
        // of that attachment, not matching sources elsewhere in the profile.
        for candidate in &candidates {
            if let Edit::Field {
                target,
                field,
                after,
                ..
            } = &candidate.action.edit
                && field == "enabled"
                && let Some(group) = target.group_id.as_deref()
                && let Some(enabled) = after.as_bool()
            {
                let snapshot = if enabled { b } else { a };
                keys.extend(
                    snapshot
                        .members
                        .iter()
                        .filter(|member| {
                            member.attachment == target.id
                                && member.group == group
                                && member.enabled
                                && member.group_enabled
                        })
                        .map(|member| {
                            recency::row_marker(
                                &member.spec_key,
                                &format!("group:{}:{}", member.attachment, member.id),
                            )
                        }),
                );
            }
        }
        keys.sort();
        keys.dedup();
    }
    // Count exact source/kind keys once. A duplicate occurrence with the same
    // source remains ambiguous; a different source with the same label does not.
    let mut action_counts = HashMap::<AttributionKey, usize>::new();
    for key in candidates
        .iter()
        .filter_map(|candidate| candidate_key(candidate, b))
    {
        *action_counts.entry(key).or_default() += 1;
    }
    let mut diagnostic_counts = HashMap::<AttributionKey, usize>::new();
    for key in changes.iter().filter_map(diagnostic_key) {
        *diagnostic_counts.entry(key).or_default() += 1;
    }
    changes.retain(|change| {
        diagnostic_key(change).is_none_or(|key| {
            action_counts.get(&key) != Some(&1) || diagnostic_counts.get(&key) != Some(&1)
        })
    });
    // All actions carry exact IDs, not label-based targets. Ambiguous diagnostic
    // matches stay visible; their separately labeled actions remain safe.
    changes.extend(
        candidates
            .into_iter()
            .map(|c| (Change::Reversible(Box::new(c.action)), None)),
    );
    group_structure_changes(&mut changes, before, after, old, new, a, b);
    (
        changes.into_iter().map(|(change, _)| change).collect(),
        keys,
    )
}
