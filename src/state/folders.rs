//! Folder nesting inside one profile.
//!
//! A folder's mods live in the profile's `groups` map under the folder's name. Each folder row may
//! name the row it is inside (`parent`). Rows stay in one flat list, so the order on screen is
//! also the install order.
//!
//! Reading never trusts `parent`: a missing parent or a loop counts as the top level.
use super::ModOrGroup;
use std::collections::{HashMap, HashSet};

fn parent_of(row: &ModOrGroup) -> Option<&str> {
    match row {
        ModOrGroup::Group { parent, .. } => parent.as_deref(),
        ModOrGroup::Individual(_) => None,
    }
}

fn set_parent(row: &mut ModOrGroup, value: Option<String>) {
    if let ModOrGroup::Group { parent, .. } = row {
        *parent = value;
    }
}

fn folder_index(rows: &[ModOrGroup], id: &str) -> Option<usize> {
    rows.iter()
        .position(|row| matches!(row, ModOrGroup::Group { id: row_id, .. } if row_id == id))
}

/// The folder rows around `index`, nearest first. Stops at a missing parent or a loop.
pub(crate) fn ancestors(rows: &[ModOrGroup], index: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut current = index;
    while let Some(next) = rows
        .get(current)
        .and_then(parent_of)
        .and_then(|id| folder_index(rows, id))
    {
        if next == index || found.contains(&next) {
            break;
        }
        found.push(next);
        current = next;
    }
    found
}

/// Whether the row at `index` is somewhere inside the folder row `folder`.
pub(crate) fn is_inside(rows: &[ModOrGroup], index: usize, folder: usize) -> bool {
    ancestors(rows, index).contains(&folder)
}

/// The row a folder is directly inside, if any.
pub(crate) fn parent_index(rows: &[ModOrGroup], index: usize) -> Option<usize> {
    ancestors(rows, index).first().copied()
}

/// The folders inside `folder` at any depth, in list order.
pub(crate) fn descendants(rows: &[ModOrGroup], folder: usize) -> Vec<usize> {
    (0..rows.len())
        .filter(|index| is_inside(rows, *index, folder))
        .collect()
}

/// Per row: whether it is switched on together with every folder around it.
/// For a loose mod this is just its own switch.
pub(crate) fn active_rows(rows: &[ModOrGroup]) -> Vec<bool> {
    let own = |row: &ModOrGroup| match row {
        ModOrGroup::Group { enabled, .. } => *enabled,
        ModOrGroup::Individual(mc) => mc.enabled,
    };
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            own(row)
                && (parent_of(row).is_none()
                    || ancestors(rows, index).iter().all(|i| own(&rows[*i])))
        })
        .collect()
}

/// Turn a folder on so its mods really install, which needs every folder around it on too;
/// or turn off just this folder.
pub(crate) fn set_active(rows: &mut [ModOrGroup], index: usize, active: bool) {
    let mut targets = vec![index];
    if active {
        targets.extend(ancestors(rows, index));
    }
    for target in targets {
        if let Some(ModOrGroup::Group { enabled, .. }) = rows.get_mut(target) {
            *enabled = active;
        }
    }
}

/// Repair unusable parents and keep each folder's subfolders directly before it.
///
/// The list draws a folder's subfolders above its own mods; storing them in that order keeps
/// mods of equal priority installing exactly as shown.
pub(crate) fn tidy(rows: &mut Vec<ModOrGroup>) {
    if rows.iter().all(|row| parent_of(row).is_none()) {
        return;
    }
    for index in 0..rows.len() {
        let mut seen = HashSet::from([index]);
        let mut current = index;
        while let Some(id) = parent_of(&rows[current]) {
            match folder_index(rows, id) {
                // Only the broken link itself is cleared; folders further in keep their place.
                None => {
                    set_parent(&mut rows[current], None);
                    break;
                }
                Some(next) if !seen.insert(next) => {
                    set_parent(&mut rows[current], None);
                    break;
                }
                Some(next) => current = next,
            }
        }
    }
    let mut inside: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        let parent = parent_of(row).and_then(|id| folder_index(rows, id));
        inside.entry(parent).or_default().push(index);
    }
    // Children first, then the folder itself.
    let mut order = Vec::with_capacity(rows.len());
    let mut pending: Vec<(usize, bool)> = Vec::new();
    let push = |pending: &mut Vec<(usize, bool)>, parent: Option<usize>| {
        if let Some(children) = inside.get(&parent) {
            pending.extend(children.iter().rev().map(|index| (*index, false)));
        }
    };
    push(&mut pending, None);
    while let Some((index, expanded)) = pending.pop() {
        if expanded {
            order.push(index);
        } else {
            pending.push((index, true));
            push(&mut pending, Some(index));
        }
    }
    debug_assert_eq!(order.len(), rows.len());
    let mut taken: Vec<_> = std::mem::take(rows).into_iter().map(Some).collect();
    rows.extend(order.into_iter().filter_map(|index| taken[index].take()));
}

/// Take a row out of the profile, together with every folder inside it. Returns the row itself
/// and the folders that went with it.
pub(crate) fn remove_row(
    rows: &mut Vec<ModOrGroup>,
    index: usize,
) -> (ModOrGroup, Vec<ModOrGroup>) {
    let inside: HashSet<_> = descendants(rows, index).into_iter().collect();
    let mut removed = None;
    let mut contents = Vec::new();
    for (position, row) in std::mem::take(rows).into_iter().enumerate() {
        if position == index {
            removed = Some(row);
        } else if inside.contains(&position) {
            contents.push(row);
        } else {
            rows.push(row);
        }
    }
    (removed.expect("row index within the profile"), contents)
}

/// Move a folder, with everything in it, into `parent` (or to the top level) at list slot `slot`.
/// A folder leaving a switched-off folder is switched off itself, so moving never starts
/// installing mods that were off.
pub(crate) fn move_folder(
    rows: &mut Vec<ModOrGroup>,
    index: usize,
    parent: Option<usize>,
    slot: usize,
) -> Result<(), &'static str> {
    if !matches!(rows.get(index), Some(ModOrGroup::Group { .. })) {
        return Err("The dragged folder has changed");
    }
    let parent_id = match parent {
        None => None,
        Some(target) => {
            if target == index || is_inside(rows, target, index) {
                return Err("A folder can't be moved into itself");
            }
            match rows.get(target) {
                Some(ModOrGroup::Group { id, .. }) => Some(id.clone()),
                _ => return Err("The destination folder no longer exists"),
            }
        }
    };
    let active = active_rows(rows);
    let was_open = ancestors(rows, index).iter().all(|i| active[*i]);
    let will_be_open = parent.is_none_or(|i| active[i]);
    let mut row = rows.remove(index);
    if let ModOrGroup::Group {
        parent, enabled, ..
    } = &mut row
    {
        *parent = parent_id;
        if will_be_open && !was_open {
            *enabled = false;
        }
    }
    let slot = (slot - usize::from(index < slot)).min(rows.len());
    rows.insert(slot, row);
    tidy(rows);
    Ok(())
}

/// Give copied rows their new parents after their IDs were replaced.
pub(crate) fn remap_parents(rows: &mut [ModOrGroup], new_ids: &HashMap<String, String>) {
    for row in rows {
        let parent = parent_of(row).and_then(|old| new_ids.get(old)).cloned();
        set_parent(row, parent);
    }
}

#[cfg(test)]
#[path = "tests/folder_tests.rs"]
mod folder_tests;
