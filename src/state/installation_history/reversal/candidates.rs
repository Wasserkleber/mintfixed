use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Added,
    Removed,
    Enabled,
    Disabled,
    Updated,
    Reordered,
}

pub(super) struct Candidate {
    pub(super) kind: Kind,
    pub(super) action: RevertAction,
}

pub(super) fn candidate(kind: Kind, summary: String, edit: Edit) -> Candidate {
    Candidate {
        kind,
        action: RevertAction {
            summary,
            edit,
            reverted_at: None,
            affected_mods: None,
            affected_keys: Vec::new(),
            group_digest: None,
            cache_guard: None,
            member_actions: Vec::new(),
        },
    }
}

fn unique_selected<'a>(selected: &'a [SelectedMod], spec: &str) -> Option<&'a SelectedMod> {
    let key = config_key(spec);
    let mut items = selected.iter().filter(|m| m.config_key == key);
    let item = items.next()?;
    if items.next().is_some() {
        None
    } else {
        Some(item)
    }
}

pub(super) fn modio_pin(value: &str) -> bool {
    safe_spec(value)
        && url::Url::parse(value).is_ok_and(|url| {
            matches!(url.host_str(), Some("mod.io" | "www.mod.io"))
                && url.fragment().is_some_and(|fragment| {
                    let mut parts = fragment.split('/');
                    parts.next().is_some_and(|p| p.parse::<u32>().is_ok())
                        && parts.next().is_some_and(|p| p.parse::<u32>().is_ok())
                        && parts.next().is_none()
                })
        })
}

pub(super) fn list_changes(
    scope: Scope,
    before: &[Row],
    after: &[Row],
    old_selected: &[SelectedMod],
    new_selected: &[SelectedMod],
    out: &mut Vec<Candidate>,
) {
    let old_ids: Vec<_> = before.iter().map(|row| row.id.clone()).collect();
    let new_ids: Vec<_> = after.iter().map(|row| row.id.clone()).collect();
    // Never guess if a malformed profile contains duplicate stable IDs.
    if old_ids
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != old_ids.len()
        || new_ids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != new_ids.len()
    {
        return;
    }
    let target = |row: &Row| Target {
        scope: scope.clone(),
        id: row.id.clone(),
        group_id: row.group_id.clone(),
    };
    for (i, old) in before.iter().enumerate() {
        let Some(old_value) = &old.value else {
            continue;
        };
        let Some(new) = after.iter().find(|row| row.id == old.id) else {
            if row_spec(old_value).is_some() {
                out.push(candidate(
                    Kind::Removed,
                    format!("Removed: {}", old.label),
                    Edit::Restore {
                        target: target(old),
                        value: old_value.clone(),
                        position: position(&old_ids, i),
                    },
                ));
            }
            continue;
        };
        let Some(new_value) = &new.value else {
            continue;
        };
        // A stable group attachment must still point to the same group.
        if old.group_id != new.group_id {
            continue;
        }
        let identity = row_spec(new_value).map(config_key);
        let same_spec = row_spec(old_value) == row_spec(new_value);
        for name in ["enabled", "priority", "spec"] {
            if name != "spec" && !same_spec {
                continue;
            }
            if name == "spec" && (row_spec(old_value).is_none() || row_spec(new_value).is_none()) {
                continue;
            }
            let a = field(old_value, name);
            let b = field(new_value, name);
            if a == b {
                continue;
            }
            let (kind, summary) = match name {
                "enabled" if b.as_bool() == Some(true) => {
                    (Kind::Enabled, format!("Enabled: {}", new.label))
                }
                "enabled" => (Kind::Disabled, format!("Disabled: {}", new.label)),
                "priority" => (
                    Kind::Reordered,
                    format!("Priority: {} ({} → {})", new.label, a, b),
                ),
                _ => (
                    Kind::Updated,
                    format!("Source/version: {} → {}", old.label, new.label),
                ),
            };
            out.push(candidate(
                kind,
                summary,
                Edit::Field {
                    target: target(new),
                    field: name.into(),
                    before: a,
                    after: b,
                    spec_key: identity.clone(),
                    expected_version: None,
                },
            ));
        }
        // Automatic mod.io update: pin the old verified file, not just its display name.
        // Only unique, credential-free sources with exact numeric file IDs qualify.
        if same_spec
            && field(old_value, "enabled").as_bool() == Some(true)
            && field(new_value, "enabled").as_bool() == Some(true)
            && let Some(spec) = row_spec(new_value)
            && let (Some(a), Some(b)) = (
                unique_selected(old_selected, spec),
                unique_selected(new_selected, spec),
            )
            && a.version != b.version
            && !a.lua
            && !b.lua
            && modio_pin(&a.label)
            && modio_pin(&b.label)
            && modio_identity(&a.label) == modio_identity(&b.label)
            && config_key(&a.label) == config_key(spec)
            && config_key(&b.label) == config_key(spec)
        {
            let mut pinned = field(new_value, "spec");
            if let Some(object) = pinned.as_object_mut() {
                object.insert("url".into(), Value::from(a.label.clone()));
                out.push(candidate(
                    Kind::Updated,
                    format!("Updated: {} → {}", a.label, b.label),
                    Edit::Field {
                        target: target(new),
                        field: "spec".into(),
                        before: pinned,
                        after: field(new_value, "spec"),
                        spec_key: identity,
                        expected_version: Some(b.version.clone()),
                    },
                ));
            }
        }
    }
    for new in after {
        if !old_ids.contains(&new.id)
            && let Some(value) = &new.value
            && row_spec(value).is_some()
        {
            out.push(candidate(
                Kind::Added,
                format!("Added: {}", new.label),
                Edit::Delete {
                    target: target(new),
                    expected: value.clone(),
                },
            ));
        }
    }
    // A single row move with no insertions/deletions can be inverted using its
    // old and new neighboring IDs. Never guess a multi-row permutation.
    if old_ids != new_ids
        && old_ids.len() == new_ids.len()
        && old_ids.iter().all(|id| new_ids.contains(id))
        // Moving a folder into another one is not a change of neighbours alone.
        && before.iter().all(|old| {
            let parent = |row: &Row| row.value.as_ref().and_then(|v| v.get("parent").cloned());
            after.iter().find(|new| new.id == old.id).map(parent) == Some(parent(old))
        })
    {
        let first = old_ids
            .iter()
            .zip(&new_ids)
            .position(|(a, b)| a != b)
            .unwrap();
        for id in [&old_ids[first], &new_ids[first]] {
            let from = old_ids.iter().position(|v| v == id).unwrap();
            let to = new_ids.iter().position(|v| v == id).unwrap();
            let mut check = old_ids.clone();
            let moved = check.remove(from);
            check.insert(to, moved);
            if check == new_ids && after[to].value.is_some() {
                out.push(candidate(
                    Kind::Reordered,
                    format!("Moved: {} ({} → {})", after[to].label, from + 1, to + 1),
                    Edit::Move {
                        target: target(&after[to]),
                        before: position(&old_ids, from),
                        after: position(&new_ids, to),
                    },
                ));
                break;
            }
        }
    }
}

// The source is recovered from the edit, not from its human-readable summary.
// A group move/toggle has no single source and cannot claim a mod's diagnostic.
fn action_source(edit: &Edit, snapshot: &Snapshot) -> Option<(bool, String)> {
    let (target, key) = match edit {
        Edit::Field {
            target, spec_key, ..
        } => (target, spec_key.clone()?),
        Edit::Restore { target, value, .. } => (target, config_key(row_spec(value)?)),
        Edit::Delete { target, expected } => (target, config_key(row_spec(expected)?)),
        Edit::Move { target, .. } => {
            let rows = match &target.scope {
                Scope::Profile(_) => &snapshot.rows,
                Scope::Lua => &snapshot.lua,
            };
            let mut rows = rows.iter().filter(|row| row.id == target.id);
            let row = rows.next()?;
            if rows.next().is_some() {
                return None;
            }
            (target, config_key(row_spec(row.value.as_ref()?)?))
        }
        Edit::Member { after, .. } => return Some((false, after.spec_key.clone())),
        Edit::GroupVersion { .. }
        | Edit::GroupMembers { .. }
        | Edit::GroupMember { .. }
        | Edit::RestoreFolder { .. } => {
            return None;
        }
    };
    if target.group_id.is_some() {
        return None;
    }
    Some((matches!(&target.scope, Scope::Lua), key))
}

pub(super) type AttributionKey = (Kind, Option<(bool, String)>);

pub(super) fn diagnostic_key(sourced: &SourcedChange) -> Option<AttributionKey> {
    let kind = match &sourced.0 {
        Change::Added(_) | Change::AddedToList(_) => Kind::Added,
        Change::Removed(_) | Change::RemovedFromList(_) => Kind::Removed,
        Change::Enabled(_) => Kind::Enabled,
        Change::Disabled(_) => Kind::Disabled,
        Change::Updated { .. } => Kind::Updated,
        Change::Reordered { .. } => Kind::Reordered,
        _ => return None,
    };
    let source = sourced.1.as_ref().filter(|(_, key)| !key.is_empty())?;
    Some((kind, Some(source.clone())))
}

pub(super) fn candidate_key(candidate: &Candidate, snapshot: &Snapshot) -> Option<AttributionKey> {
    if candidate.kind == Kind::Reordered
        || (candidate.kind == Kind::Updated
            && !matches!(
                &candidate.action.edit,
                Edit::Field {
                    expected_version: Some(_),
                    ..
                }
            ))
    {
        return None;
    }
    let source = action_source(&candidate.action.edit, snapshot)?;
    if source.1.is_empty() {
        return None;
    }
    Some((candidate.kind, Some(source)))
}
