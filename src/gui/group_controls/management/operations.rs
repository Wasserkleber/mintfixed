use super::*;

/// Create an empty folder inside a folder row. Returns its name, or nothing when that row is gone.
pub(in crate::gui) fn create_folder_inside(
    data: &mut Data,
    profile: &str,
    parent_id: &str,
) -> Option<String> {
    let profile = data.profiles.get_mut(profile)?;
    let slot = profile
        .mods
        .iter()
        .position(|row| matches!(row, ModOrGroup::Group { id, .. } if id == parent_id))?;
    let name = profile.free_folder_name("New folder");
    profile.groups.insert(name.clone(), Default::default());
    profile.mods.insert(
        slot,
        ModOrGroup::Group {
            id: crate::state::new_id(),
            group_name: name.clone(),
            enabled: true,
            parent: Some(parent_id.to_owned()),
        },
    );
    crate::state::folders::tidy(&mut profile.mods);
    Some(name)
}

/// Remove a mod from a folder by its stable entry ID, never by a stale row index.
pub(in crate::gui) fn remove_group_member(
    data: &mut Data,
    profile: &str,
    group_name: &str,
    mod_id: &str,
) -> Result<(), &'static str> {
    let group = data
        .profiles
        .get_mut(profile)
        .and_then(|profile| profile.groups.get_mut(group_name))
        .ok_or("Folder no longer exists")?;
    let index = group
        .mods
        .iter()
        .position(|mc| mc.id == mod_id)
        .ok_or("Mod is no longer in the folder")?;
    group.mods.remove(index);
    Ok(())
}

/// Rename a folder of a profile, keeping its contents, place and order.
pub(in crate::gui) fn rename_group(
    data: &mut Data,
    profile: &str,
    old: &str,
    requested: &str,
) -> Result<bool, &'static str> {
    let profile = data
        .profiles
        .get_mut(profile)
        .ok_or("The profile no longer exists")?;
    let name = requested.trim();
    if name.is_empty() {
        return Err("Enter a folder name");
    }
    if !profile.groups.contains_key(old) {
        return Err("That folder no longer exists");
    }
    if name == old {
        return Ok(false);
    }
    if profile.groups.contains_key(name) {
        return Err("A folder with that name already exists");
    }
    if let Some(group) = profile.groups.remove(old) {
        profile.groups.insert(name.to_owned(), group);
    }
    for item in &mut profile.mods {
        if let ModOrGroup::Group { group_name, .. } = item
            && group_name == old
        {
            *group_name = name.to_owned();
        }
    }
    Ok(true)
}

/// Copy a folder, with the folders inside it, to the top of a profile. The copies are
/// independent of the originals. Names already taken there get a number. Returns the
/// name of the outermost copy.
pub(in crate::gui) fn copy_folder(
    data: &mut Data,
    from: &str,
    row_id: &str,
    to: &str,
) -> Result<String, &'static str> {
    let source = data
        .profiles
        .get(from)
        .ok_or("The source profile no longer exists")?;
    let top = source
        .mods
        .iter()
        .position(|row| matches!(row, ModOrGroup::Group { id, .. } if id == row_id))
        .ok_or("That folder no longer exists")?;
    let mut picked = crate::state::folders::descendants(&source.mods, top);
    picked.push(top);
    let copies: Vec<_> = picked
        .into_iter()
        .filter_map(|index| match &source.mods[index] {
            ModOrGroup::Group { group_name, .. } => Some((
                source.mods[index].clone(),
                source.groups.get(group_name)?.duplicate(),
                index == top,
            )),
            ModOrGroup::Individual(_) => None,
        })
        .collect();

    let target = data
        .profiles
        .get_mut(to)
        .ok_or("The destination profile no longer exists")?;
    let mut new_ids = std::collections::HashMap::new();
    let mut top_name = String::new();
    let mut rows = Vec::new();
    for (mut row, group, is_top) in copies {
        if let ModOrGroup::Group {
            id,
            group_name,
            parent,
            ..
        } = &mut row
        {
            let old = std::mem::replace(id, crate::state::new_id());
            new_ids.insert(old, id.clone());
            *group_name = target.free_folder_name(group_name);
            if is_top {
                *parent = None;
                top_name.clone_from(group_name);
            }
            target.groups.insert(group_name.clone(), group);
        }
        rows.push(row);
    }
    crate::state::folders::remap_parents(&mut rows, &new_ids);
    target.mods.splice(0..0, rows);
    crate::state::folders::tidy(&mut target.mods);
    Ok(top_name)
}

/// Duplicate a folder, with everything in it, right after the original. Returns its name.
pub(in crate::gui) fn duplicate_folder(
    data: &mut Data,
    profile: &str,
    row_id: &str,
) -> Result<String, &'static str> {
    let name = copy_folder(data, profile, row_id, profile)?;
    let target = data
        .profiles
        .get_mut(profile)
        .ok_or("The profile no longer exists")?;
    let original = target.mods.iter().position(|row| row.id() == row_id);
    if let (Some(copy), Some(original)) = (target.folder_index(&name), original) {
        let parent = crate::state::folders::parent_index(&target.mods, original);
        crate::state::folders::move_folder(&mut target.mods, copy, parent, original + 1)?;
    }
    Ok(name)
}
