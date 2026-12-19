use super::*;

// Pair duplicate selections by occurrence. Preserve ordering, but do not report
// every shifted index when a mod is added or removed.
fn indexed(mods: &[SelectedMod]) -> Vec<((String, usize), &SelectedMod)> {
    let mut counts = HashMap::new();
    mods.iter()
        .map(|m| {
            let count = counts.entry(m.key.as_str()).or_insert(0);
            let key = (m.key.clone(), *count);
            *count += 1;
            (key, m)
        })
        .collect()
}

// Use the same occurrence pairing and relative ranks as the history diff.
// A removed or inserted mod must not mark every later row as changed.
/// Which retained mods moved, given their old ranks in new order. Everything
/// outside one longest run that kept its relative order counts as moved, so a
/// single mod jumping far reports one move, not every mod it passed.
fn moved_flags(old_ranks: &[usize]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![None; old_ranks.len()];
    for (index, rank) in old_ranks.iter().enumerate() {
        let position = tails.partition_point(|&tail| old_ranks[tail] < *rank);
        if position > 0 {
            previous[index] = Some(tails[position - 1]);
        }
        if position == tails.len() {
            tails.push(index);
        } else {
            tails[position] = index;
        }
    }
    let mut moved = vec![true; old_ranks.len()];
    let mut current = tails.last().copied();
    while let Some(index) = current {
        moved[index] = false;
        current = previous[index];
    }
    moved
}

#[cfg(test)]
pub(super) fn changed_selection_keys(before: &[SelectedMod], after: &[SelectedMod]) -> Vec<String> {
    let old = indexed(before);
    let new = indexed(after);
    let old_map: HashMap<_, _> = old.iter().map(|(key, m)| (key, *m)).collect();
    let new_map: HashMap<_, _> = new.iter().map(|(key, m)| (key, *m)).collect();
    let old_ranks: HashMap<_, _> = old
        .iter()
        .filter(|(key, _)| new_map.contains_key(key))
        .enumerate()
        .map(|(rank, (key, _))| (key, rank))
        .collect();
    let mut keys = std::collections::BTreeSet::new();
    for (key, item) in &old {
        if !new_map.contains_key(key) {
            keys.insert(item.config_key.clone());
        }
    }
    let moved = moved_flags(
        &new.iter()
            .filter_map(|(key, _)| old_ranks.get(key).copied())
            .collect::<Vec<_>>(),
    );
    let mut rank = 0;
    for (key, item) in &new {
        if let Some(previous) = old_map.get(key) {
            let lua_changed = previous
                .installed_lua_digest
                .zip(item.installed_lua_digest)
                .is_some_and(|(a, b)| a != b);
            if previous.version != item.version || lua_changed || moved[rank] {
                keys.insert(item.config_key.clone());
            }
            rank += 1;
        } else {
            keys.insert(item.config_key.clone());
        }
    }
    keys.remove("");
    keys.into_iter().collect()
}

#[cfg(test)]
mod moved_tests {
    #[test]
    fn one_mod_jumping_far_is_one_move() {
        // Mod at old rank 2 now loads last; everything else kept its order.
        let moved = super::moved_flags(&[1, 3, 4, 5, 6, 2]);
        assert_eq!(moved, [false, false, false, false, false, true]);
    }

    #[test]
    fn unchanged_order_has_no_moves() {
        assert!(super::moved_flags(&[1, 2, 3]).iter().all(|moved| !moved));
        assert!(super::moved_flags(&[]).is_empty());
    }

    #[test]
    fn a_swap_is_one_move() {
        assert_eq!(
            super::moved_flags(&[2, 1]).iter().filter(|m| **m).count(),
            1
        );
    }
}

#[cfg(test)]
pub(super) fn differences(before: &[SelectedMod], after: &[SelectedMod]) -> Vec<Change> {
    contextual_differences(before, after, None, None)
}

// Membership counts preserve duplicate occurrences without claiming that a
// profile switch removed a mod from its original profile. Consume membership
// deltas once, then record changes involving inactive entries as list changes.
#[cfg(test)]
pub(super) fn contextual_differences(
    before: &[SelectedMod],
    after: &[SelectedMod],
    old_context: Option<&Context>,
    new_context: Option<&Context>,
) -> Vec<Change> {
    sourced_differences(before, after, old_context, new_context)
        .into_iter()
        .map(|(change, _)| change)
        .collect()
}

// Keep source identities until group attribution finishes. Display names alone
// cannot distinguish local files with the same basename. Nothing new is stored
// on disk; these identities are already present in the comparison snapshots.
pub(super) type SourcedChange = (Change, Option<(bool, String)>);

pub(super) fn sourced_differences(
    before: &[SelectedMod],
    after: &[SelectedMod],
    old_context: Option<&Context>,
    new_context: Option<&Context>,
) -> Vec<SourcedChange> {
    let contexts = old_context.zip(new_context);
    if contexts.is_some_and(|(a, b)| a.profile != b.profile) {
        return Vec::new();
    }
    let same_profile = contexts.is_some_and(|(a, b)| a.profile.is_some() && a.profile == b.profile);
    let known_membership = |lua: bool| {
        contexts.is_some_and(|(a, b)| {
            a.profile.is_some() && b.profile.is_some() && (lua || same_profile)
        })
    };
    let mut membership: std::collections::BTreeMap<(bool, String), (usize, usize, String)> =
        std::collections::BTreeMap::new();
    if let Some((a, b)) = contexts {
        for (is_new, context) in [(false, a), (true, b)] {
            for m in &context.configured {
                if !known_membership(m.lua) {
                    continue;
                }
                let item = membership
                    .entry((m.lua, m.key.clone()))
                    .or_insert_with(|| (0, 0, m.label.clone()));
                if is_new {
                    item.1 += 1;
                } else {
                    item.0 += 1;
                }
            }
        }
    }
    let mut deltas: std::collections::BTreeMap<_, _> = membership
        .iter()
        .map(|(key, (old, new, label))| {
            (
                key.clone(),
                (
                    old.saturating_sub(*new),
                    new.saturating_sub(*old),
                    label.clone(),
                ),
            )
        })
        .collect();
    let old = indexed(before);
    let new = indexed(after);
    let old_map: HashMap<_, _> = old.iter().map(|(key, m)| (key, *m)).collect();
    let new_map: HashMap<_, _> = new.iter().map(|(key, m)| (key, *m)).collect();
    let old_ranks: HashMap<_, _> = old
        .iter()
        .filter(|(key, _)| new_map.contains_key(key))
        .enumerate()
        .map(|(i, (key, _))| (key, i + 1))
        .collect();
    let mut changes = Vec::new();
    if let Some((a, b)) = contexts
        && a.bitfix_enabled != b.bitfix_enabled
    {
        changes.push((Change::BitfixChanged(b.bitfix_enabled), None));
    }
    for (key, m) in &old {
        if !new_map.contains_key(key) {
            let membership_key = (m.lua, m.config_key.clone());
            let change = if known_membership(m.lua) {
                match deltas.get_mut(&membership_key) {
                    Some((removed, _, _)) if *removed > 0 => {
                        *removed -= 1;
                        Change::RemovedFromList(m.label.clone())
                    }
                    _ if membership
                        .get(&membership_key)
                        .is_some_and(|(a, b, _)| *a > 0 && *b > 0) =>
                    {
                        Change::Disabled(m.label.clone())
                    }
                    _ => Change::Removed(m.label.clone()),
                }
            } else {
                Change::Removed(m.label.clone())
            };
            changes.push((change, Some(membership_key)));
        }
    }
    let moved = moved_flags(
        &new.iter()
            .filter_map(|(key, _)| old_ranks.get(key).copied())
            .collect::<Vec<_>>(),
    );
    let mut rank = 0;
    for (key, m) in &new {
        if let Some(previous) = old_map.get(key) {
            rank += 1;
            let lua_changed = previous
                .installed_lua_digest
                .zip(m.installed_lua_digest)
                .is_some_and(|(a, b)| a != b);
            if previous.version != m.version || lua_changed {
                changes.push((
                    Change::Updated {
                        before: previous.label.clone(),
                        after: m.label.clone(),
                    },
                    Some((m.lua, m.config_key.clone())),
                ));
            }
            let from = old_ranks[key];
            if moved[rank - 1] {
                changes.push((
                    Change::Reordered {
                        name: m.label.clone(),
                        from,
                        to: rank,
                    },
                    Some((m.lua, m.config_key.clone())),
                ));
            }
        } else {
            let membership_key = (m.lua, m.config_key.clone());
            let change = if known_membership(m.lua) {
                match deltas.get_mut(&membership_key) {
                    Some((_, added, _)) if *added > 0 => {
                        *added -= 1;
                        Change::AddedToList(m.label.clone())
                    }
                    _ if membership
                        .get(&membership_key)
                        .is_some_and(|(a, b, _)| *a > 0 && *b > 0) =>
                    {
                        Change::Enabled(m.label.clone())
                    }
                    _ => Change::Added(m.label.clone()),
                }
            } else {
                Change::Added(m.label.clone())
            };
            changes.push((change, Some(membership_key)));
        }
    }
    for (source, (removed, added, label)) in deltas {
        for _ in 0..removed {
            changes.push((Change::RemovedFromList(label.clone()), Some(source.clone())));
        }
        for _ in 0..added {
            changes.push((Change::AddedToList(label.clone()), Some(source.clone())));
        }
    }
    changes
}

// Recency includes configured membership deltas and actual selection changes.
// Identities are captured before attribution consumes the diagnostic records.
pub(super) fn sourced_keys(changes: &[SourcedChange]) -> Vec<String> {
    changes
        .iter()
        .filter_map(|(_, source)| source.as_ref().map(|(_, key)| key))
        .filter(|key| !key.is_empty())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}
