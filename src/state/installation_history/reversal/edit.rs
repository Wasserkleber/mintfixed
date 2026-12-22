use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Scope {
    Profile(String),
    Lua,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Target {
    pub(super) scope: Scope,
    pub(super) id: String,
    pub(super) group_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Position {
    pub(super) previous: Option<String>,
    pub(super) next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Edit {
    Field {
        target: Target,
        field: String,
        before: Value,
        after: Value,
        spec_key: Option<String>,
        expected_version: Option<String>,
    },
    Restore {
        target: Target,
        value: Value,
        position: Position,
    },
    Delete {
        target: Target,
        expected: Value,
    },
    Move {
        target: Target,
        before: Position,
        after: Position,
    },
    Member {
        profile: String,
        before: Box<Member>,
        after: Box<Member>,
    },
    GroupVersion {
        profile: String,
        attachment: String,
        group: String,
        member: String,
        before: String,
        after: String,
    },
    // Put a folder's mod list back as it was before a membership edit. Applies
    // only while the folder is still exactly as it was after that edit
    // (`after` is its mod-list digest).
    GroupMembers {
        group: String,
        before: Value,
        after: [u8; 32],
    },
    // Undo one member of a folder edit: take back an added member
    // (`restore` is None), or put a removed member back with its recorded
    // settings next to its old neighbours.
    GroupMember {
        group: String,
        member: String,
        spec_key: String,
        restore: Option<(Value, Position)>,
    },
    // Bring a deleted folder back with everything that was inside it.
    // The folder itself is last, after the folders inside it.
    RestoreFolder {
        profile: String,
        folders: Vec<DeletedFolder>,
        position: Position,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DeletedFolder {
    pub(super) row: Value,
    pub(super) definition: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CacheGuard {
    pub(super) current: (u32, u32),
    pub(super) old_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RevertAction {
    pub(crate) summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reverted_at: Option<u64>,
    // Present for a recorded group toggle or other grouped change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) affected_mods: Option<Vec<String>>,
    // Group member identities for Last changed, even when a selection delta
    // cannot be attributed uniquely to this group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::state::installation_history) affected_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_digest: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cache_guard: Option<CacheGuard>,
    // For a group edit: one action per entry in `affected_mods`, in the same
    // order, so each member can be reverted on its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) member_actions: Vec<RevertAction>,
    pub(super) edit: Edit,
}

pub(super) fn position(ids: &[String], index: usize) -> Position {
    Position {
        previous: index.checked_sub(1).map(|i| ids[i].clone()),
        next: ids.get(index + 1).cloned(),
    }
}

pub(super) fn field(value: &Value, name: &str) -> Value {
    // priority is omitted from serialization at zero; enabled can default true.
    value.get(name).cloned().unwrap_or_else(|| match name {
        "priority" => Value::from(0),
        "enabled" => Value::from(true),
        _ => Value::Null,
    })
}

fn unique_index(rows: &[Value], id: &str) -> Result<Option<usize>, String> {
    let mut matches = rows
        .iter()
        .enumerate()
        .filter(|(_, value)| row_id(value) == Some(id));
    let first = matches.next().map(|(i, _)| i);
    if matches.next().is_some() {
        return Err("Duplicate entry identity; cannot safely revert".into());
    }
    Ok(first)
}

fn insertion_index(rows: &[Value], p: &Position) -> Result<usize, String> {
    let previous = p
        .previous
        .as_deref()
        .map(|id| unique_index(rows, id))
        .transpose()?
        .flatten();
    let next = p
        .next
        .as_deref()
        .map(|id| unique_index(rows, id))
        .transpose()?
        .flatten();
    match (previous, next) {
        (Some(a), Some(b)) if a < b => Ok(b),
        (Some(a), None) => Ok(a + 1),
        (None, Some(b)) => Ok(b),
        (None, None) if rows.is_empty() => Ok(0),
        _ => Err("Original position no longer exists; restore this entry manually".into()),
    }
}

fn profile_name(data: &ModData_v0_1_0, id: &str) -> Result<String, String> {
    let mut matching = data.profiles.iter().filter(|(_, profile)| profile.id == id);
    let name = matching
        .next()
        .map(|(name, _)| name.clone())
        .ok_or("Original profile no longer exists")?;
    if matching.next().is_some() {
        return Err("Duplicate profile identity".into());
    }
    Ok(name)
}

pub(super) fn current_rows(data: &ModData_v0_1_0, scope: &Scope) -> Result<Vec<Value>, String> {
    let value = match scope {
        Scope::Lua => serde_json::to_value(&data.bitfix_scripts),
        Scope::Profile(id) => serde_json::to_value(&data.profiles[&profile_name(data, id)?].mods),
    }
    .map_err(|error| error.to_string())?;
    match value {
        Value::Array(rows) => Ok(rows),
        _ => Err("Invalid mod list".into()),
    }
}

pub(super) fn set_rows(
    data: &mut ModData_v0_1_0,
    scope: &Scope,
    rows: Vec<Value>,
) -> Result<(), String> {
    match scope {
        Scope::Lua => {
            data.bitfix_scripts =
                serde_json::from_value(Value::Array(rows)).map_err(|e| e.to_string())?
        }
        Scope::Profile(id) => {
            let name = profile_name(data, id)?;
            let rows: Vec<ModOrGroup> =
                serde_json::from_value(Value::Array(rows)).map_err(|e| e.to_string())?;
            // The folder a restored row was in may be gone, or its order may have changed.
            let profile = data
                .profiles
                .get_mut(&name)
                .ok_or("Original profile no longer exists")?;
            profile.mods = rows;
            profile.tidy();
            data.validate_profile_references(&name)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Restore or remove one mod of a folder in the active profile.
fn apply_group_member_edit(
    data: &mut ModData_v0_1_0,
    group: &str,
    member: &str,
    spec_key: &str,
    restore: &Option<(Value, Position)>,
) -> Result<(), String> {
    let mut matching = data
        .try_get_active_profile_mut()
        .ok_or("Active profile is missing")?
        .groups
        .values_mut()
        .filter(|g| g.id == group);
    let current = matching.next().ok_or("Original folder no longer exists")?;
    if matching.next().is_some() {
        return Err("Duplicate folder identity".into());
    }
    let Value::Array(mut rows) =
        serde_json::to_value(&current.mods).map_err(|error| error.to_string())?
    else {
        return Err("Invalid folder member list".into());
    };
    let index = unique_index(&rows, member)?;
    match restore {
        None => {
            let index = index.ok_or("Folder member is no longer in the folder")?;
            if row_spec(&rows[index]).map(config_key).as_deref() != Some(spec_key) {
                return Err("Folder member changed again".into());
            }
            rows.remove(index);
        }
        Some((value, position)) => {
            if index.is_some() {
                return Err("Folder member is already back in the folder".into());
            }
            if !row_spec(value).is_some_and(safe_spec) {
                return Err("Historical folder member has an unsafe source".into());
            }
            // Next to its old neighbours; at the end if both are gone.
            let at = insertion_index(&rows, position).unwrap_or(rows.len());
            rows.insert(at, value.clone());
        }
    }
    current.mods = serde_json::from_value(Value::Array(rows)).map_err(|error| error.to_string())?;
    Ok(())
}

/// Bring back a deleted folder and the folders inside it.
fn apply_restore_folder(
    data: &mut ModData_v0_1_0,
    profile_id: &str,
    folders: &[DeletedFolder],
    position: &Position,
) -> Result<(), String> {
    let scope = Scope::Profile(profile_id.to_owned());
    let name = profile_name(data, profile_id)?;
    if data.active_profile != name {
        return Err("Switch to the original profile first".into());
    }
    let mut rows = current_rows(data, &scope)?;
    let profile = data
        .profiles
        .get_mut(&name)
        .ok_or("Original profile no longer exists")?;
    // Mods moved elsewhere since then stay where they are now.
    let present: std::collections::HashSet<String> = profile
        .groups
        .values()
        .flat_map(|group| &group.mods)
        .chain(profile.mods.iter().filter_map(|row| match row {
            ModOrGroup::Individual(mc) => Some(mc),
            ModOrGroup::Group { .. } => None,
        }))
        .map(|mc| mc.id.clone())
        .collect();
    let mut restored = Vec::new();
    for folder in folders {
        let mut group: crate::state::ModGroup =
            serde_json::from_value(folder.definition.clone()).map_err(|error| error.to_string())?;
        let id = row_id(&folder.row).ok_or("Invalid folder restoration data")?;
        if rows.iter().any(|row| row_id(row) == Some(id))
            || profile
                .groups
                .values()
                .any(|current| current.id == group.id)
        {
            return Err("The folder is already back".into());
        }
        if group.mods.iter().any(|mc| !safe_spec(&mc.spec.url)) {
            return Err("Historical folder contains an unsafe source".into());
        }
        group.mods.retain(|mc| !present.contains(&mc.id));
        let mut row = folder.row.clone();
        let original = row
            .get("group_name")
            .and_then(Value::as_str)
            .ok_or("Invalid folder restoration data")?;
        let free = available_group_name(original, |name| profile.groups.contains_key(name));
        row["group_name"] = Value::from(free.clone());
        profile.groups.insert(free, group);
        restored.push(row);
    }
    // Next to its old neighbours; at the end if both are gone.
    let at = insertion_index(&rows, position).unwrap_or(rows.len());
    rows.splice(at..at, restored);
    set_rows(data, &scope, rows)
}

/// Put back the whole mod list of a folder in the active profile.
fn apply_group_members_edit(
    data: &mut ModData_v0_1_0,
    group: &str,
    before: &Value,
    after: &[u8; 32],
) -> Result<(), String> {
    let mut matching = data
        .try_get_active_profile_mut()
        .ok_or("Active profile is missing")?
        .groups
        .values_mut()
        .filter(|g| g.id == group);
    let current = matching.next().ok_or("Original folder no longer exists")?;
    if matching.next().is_some() {
        return Err("Duplicate folder identity".into());
    }
    if &group_mods_digest(current)? != after {
        return Err("Folder changed again; select a newer history entry".into());
    }
    let mods: Vec<crate::state::ModConfig> =
        serde_json::from_value(before.clone()).map_err(|error| error.to_string())?;
    if mods.iter().any(|mc| !safe_spec(&mc.spec.url)) {
        return Err("Historical folder contains an unsafe source".into());
    }
    current.mods = mods;
    Ok(())
}

/// Restore the switch of one mod in a folder.
fn apply_member_edit(
    data: &mut ModData_v0_1_0,
    profile: &str,
    before: &Member,
    after: &Member,
) -> Result<(), String> {
    let name = profile_name(data, profile)?;
    if data.active_profile != name {
        return Err("Switch to the original profile first".into());
    }
    let profile = data
        .profiles
        .get_mut(&name)
        .ok_or("Original profile no longer exists")?;
    let active = crate::state::folders::active_rows(&profile.mods);
    let mut attachments = profile.mods.iter_mut().zip(active).filter(
        |(item, _)| matches!(&**item, ModOrGroup::Group { id, .. } if id == &after.attachment),
    );
    let (item, active) = attachments
        .next()
        .ok_or("Folder attachment no longer exists")?;
    if attachments.next().is_some() {
        return Err("Duplicate folder attachment identity".into());
    }
    let ModOrGroup::Group { group_name, .. } = item else {
        return Err("Folder attachment changed".into());
    };
    if !active {
        return Err("Folder is now disabled; enable it first".into());
    }
    let group = profile
        .groups
        .get_mut(group_name)
        .ok_or("Original folder no longer exists")?;
    if group.id != after.group {
        return Err("Folder was replaced".into());
    }
    let mut members = group.mods.iter_mut().filter(|mc| mc.id == after.id);
    let member = members.next().ok_or("Folder member no longer exists")?;
    if members.next().is_some()
        || config_key(&member.spec.url) != after.spec_key
        || member.enabled != after.enabled
    {
        return Err("Folder member changed again".into());
    }
    member.enabled = before.enabled;
    Ok(())
}

/// Put back the pinned version of one group member.
fn apply_group_version_edit(
    data: &mut ModData_v0_1_0,
    profile: &str,
    attachment: &str,
    group: &str,
    member: &str,
    before: &str,
    after: &str,
) -> Result<(), String> {
    let name = profile_name(data, profile)?;
    if data.active_profile != name {
        return Err("Switch to the original profile first".into());
    }
    let rows = &data.profiles[&name].mods;
    let mut matching = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, ModOrGroup::Group { id, .. } if id == attachment));
    let (_, row) = matching
        .next()
        .ok_or("Original folder attachment is missing")?;
    if matching.next().is_some() {
        return Err("Duplicate folder attachment identity".into());
    }
    let ModOrGroup::Group { group_name, .. } = row else {
        return Err("Folder attachment changed".into());
    };
    let mut copy = data.profiles[&name]
        .groups
        .get(group_name)
        .ok_or("Original folder is missing")?
        .clone();
    if copy.id != group {
        return Err("Original folder was replaced".into());
    }
    let mut members = copy.mods.iter_mut().filter(|mc| mc.id == member);
    let mc = members.next().ok_or("Original member is missing")?;
    if members.next().is_some()
        || mc.spec.url != after
        || !modio_pin(before)
        || !crate::providers::modio::is_valid_modio_url(after)
        || config_key(before) != config_key(after)
        || modio_identity(after).is_some_and(|id| Some(id) != modio_identity(before))
    {
        return Err("Folder member changed again".into());
    }
    mc.spec = crate::providers::ModSpecification::new(before.to_owned());
    let group_name = group_name.clone();
    data.profiles
        .get_mut(&name)
        .ok_or("Original profile no longer exists")?
        .groups
        .insert(group_name, copy);
    Ok(())
}

pub(super) fn apply_edit(data: &mut ModData_v0_1_0, edit: &Edit) -> Result<(), String> {
    let target = match edit {
        Edit::GroupMember {
            group,
            member,
            spec_key,
            restore,
        } => return apply_group_member_edit(data, group, member, spec_key, restore),
        Edit::GroupMembers {
            group,
            before,
            after,
        } => return apply_group_members_edit(data, group, before, after),
        Edit::RestoreFolder {
            profile,
            folders,
            position,
        } => return apply_restore_folder(data, profile, folders, position),
        Edit::Member {
            profile,
            before,
            after,
        } => return apply_member_edit(data, profile, before, after),
        Edit::GroupVersion {
            profile,
            attachment,
            group,
            member,
            before,
            after,
        } => {
            return apply_group_version_edit(
                data, profile, attachment, group, member, before, after,
            );
        }
        Edit::Field { target, .. }
        | Edit::Restore { target, .. }
        | Edit::Delete { target, .. }
        | Edit::Move { target, .. } => target,
    };
    if let Scope::Profile(id) = &target.scope
        && data.active_profile != profile_name(data, id)?
    {
        return Err("Switch to the original profile first".into());
    }
    let mut rows = current_rows(data, &target.scope)?;
    let index = unique_index(&rows, &target.id)?;
    if let Some(group_id) = &target.group_id {
        let mut matching = data
            .get_active_profile()
            .groups
            .iter()
            .filter(|(_, group)| &group.id == group_id);
        let (group_name, _) = matching.next().ok_or("Original folder no longer exists")?;
        if matching.next().is_some() {
            return Err("Duplicate folder identity".into());
        }
        // A restore has no current attachment. All other operations must still
        // refer to the original folder (including after a rename).
        if !matches!(edit, Edit::Restore { .. })
            && index
                .and_then(|i| rows[i].get("group_name"))
                .and_then(Value::as_str)
                != Some(group_name.as_str())
        {
            return Err("Original folder attachment was replaced".into());
        }
    }
    match edit {
        Edit::Field {
            field: name,
            before,
            after,
            spec_key,
            ..
        } => {
            let row = &mut rows[index.ok_or("Original mod no longer exists")?];
            if !matches!(name.as_str(), "enabled" | "priority" | "spec")
                || spec_key
                    .as_ref()
                    .is_some_and(|key| row_spec(row).map(config_key).as_ref() != Some(key))
                || field(row, name) != *after
            {
                return Err("This field changed again; cannot safely revert".into());
            }
            if name == "spec"
                && before
                    .get("url")
                    .and_then(Value::as_str)
                    .is_none_or(|url| !safe_spec(url))
            {
                return Err("Original source is not safe to restore automatically".into());
            }
            row.as_object_mut()
                .ok_or("Invalid mod entry")?
                .insert(name.clone(), before.clone());
        }
        Edit::Restore {
            value, position, ..
        } => {
            if index.is_some()
                || row_id(value) != Some(target.id.as_str())
                || (target.group_id.is_none()
                    && row_spec(value).is_none_or(|spec| !safe_spec(spec)))
            {
                return Err("Entry already exists or is not restorable".into());
            }
            // Don't restore a duplicate of a mod the user re-added with a new ID.
            if rows.iter().any(|row| {
                row_spec(row)
                    .zip(row_spec(value))
                    .is_some_and(|(a, b)| config_key(a) == config_key(b))
            }) {
                return Err("A matching mod already exists in this list".into());
            }
            // Removing a folder removes its mods too; only a snapshot can bring both back.
            if target.group_id.is_some() {
                return Err("A removed folder can't be restored on its own; use Go back".into());
            }
            let i = insertion_index(&rows, position)?;
            rows.insert(i, value.clone());
        }
        Edit::Delete { expected, .. } => {
            let i = index.ok_or("Entry was already removed")?;
            if rows[i] != *expected {
                return Err("Added entry was edited afterwards; cannot safely remove it".into());
            }
            rows.remove(i);
            // Folders put inside it since then move up to where it was, off if it was off.
            let outer = expected.get("parent").cloned();
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                if row.get("parent").and_then(Value::as_str) != Some(target.id.as_str()) {
                    continue;
                }
                match &outer {
                    Some(outer) => row.insert("parent".into(), outer.clone()),
                    None => row.remove("parent"),
                };
                if field(expected, "enabled") == false {
                    row.insert("enabled".into(), Value::from(false));
                }
            }
        }
        Edit::Move { before, after, .. } => {
            let i = index.ok_or("Moved entry no longer exists")?;
            let ids = rows
                .iter()
                .map(|v| row_id(v).map(str::to_owned).ok_or("Invalid row identity"))
                .collect::<Result<Vec<_>, _>>()?;
            if position(&ids, i) != *after {
                return Err("Entry order changed again".into());
            }
            let value = rows.remove(i);
            let insert = insertion_index(&rows, before)?;
            rows.insert(insert, value);
        }
        _ => unreachable!(),
    }
    set_rows(data, &target.scope, rows)
}

impl RevertAction {
    pub(in crate::state::installation_history) fn restores_folder(&self) -> bool {
        matches!(self.edit, Edit::RestoreFolder { .. })
    }

    pub(in crate::state::installation_history) fn changed_id(&self) -> Option<&str> {
        match &self.edit {
            Edit::Field { target, .. }
            | Edit::Restore { target, .. }
            | Edit::Delete { target, .. }
            | Edit::Move { target, .. } => Some(&target.id),
            Edit::Member { after, .. } => Some(&after.id),
            Edit::GroupVersion { member, .. } => Some(member),
            Edit::GroupMembers { group, .. } => Some(group),
            Edit::RestoreFolder { folders, .. } => row_id(&folders.last()?.row),
            Edit::GroupMember { member, .. } => Some(member),
        }
    }

    /// A concrete occurrence, not all entries sharing its source. Group
    /// attachments use their own identity even when they share member rows.
    pub(in crate::state::installation_history) fn recency_row(
        &self,
    ) -> Option<(String, Vec<String>)> {
        match &self.edit {
            Edit::Field {
                target,
                field,
                before,
                spec_key,
                ..
            } if target.group_id.is_none() => {
                let mut keys: Vec<_> = spec_key.iter().cloned().collect();
                if field == "spec"
                    && let Some(url) = before.get("url").and_then(Value::as_str)
                {
                    keys.push(config_key(url));
                }
                Some((target.id.clone(), keys))
            }
            Edit::Restore { target, value, .. }
            | Edit::Delete {
                target,
                expected: value,
            } if target.group_id.is_none() => Some((
                target.id.clone(),
                row_spec(value).map(config_key).into_iter().collect(),
            )),
            Edit::Move { target, .. } if target.group_id.is_none() => {
                Some((target.id.clone(), Vec::new()))
            }
            Edit::Member { after, .. } => Some((
                format!("group:{}:{}", after.attachment, after.id),
                vec![after.spec_key.clone()],
            )),
            Edit::GroupVersion {
                attachment,
                member,
                before,
                after,
                ..
            } => Some((
                format!("group:{attachment}:{member}"),
                vec![config_key(before), config_key(after)],
            )),
            _ => None,
        }
    }

    pub(in crate::state::installation_history) fn historical_spec(&self) -> Option<&str> {
        match &self.edit {
            Edit::Field { field, before, .. } if field == "spec" => {
                before.get("url")?.as_str().filter(|url| modio_pin(url))
            }
            Edit::Restore { value, .. } => row_spec(value).filter(|url| modio_pin(url)),
            Edit::GroupVersion { before, .. } => Some(before.as_str()).filter(|url| modio_pin(url)),
            _ => None,
        }
    }

    /// Identify an automatic installed-file transition without interpreting
    /// the human-readable summary or conflating an explicit source edit.
    pub(in crate::state::installation_history) fn installed_update_pair(
        &self,
        installed: &[SelectedMod],
    ) -> Option<(&str, &str, String)> {
        let Edit::Field {
            target,
            field,
            spec_key: Some(key),
            expected_version: Some(version),
            ..
        } = &self.edit
        else {
            return None;
        };
        if field != "spec" || target.group_id.is_some() {
            return None;
        }
        let mut files = installed
            .iter()
            .filter(|file| &file.config_key == key && &file.version == version && !file.lua);
        let file = files.next()?;
        if files.next().is_some() || !modio_pin(&file.label) {
            return None;
        }
        Some((&target.id, self.historical_spec()?, file.label.clone()))
    }

    pub(in crate::state::installation_history) fn cached_after_spec(&self) -> Option<String> {
        let guard = self.cache_guard.as_ref()?;
        let source = self.historical_spec()?.split('#').next()?;
        Some(format!("{source}#{}/{}", guard.current.0, guard.current.1))
    }

    pub(crate) fn recovery_request(&self) -> Option<(crate::providers::ModSpecification, String)> {
        let guard = self.cache_guard.as_ref()?;
        let url = self.historical_spec()?;
        Some((
            crate::providers::ModSpecification::new(url.to_owned()),
            guard.old_hash.clone(),
        ))
    }

    pub(in crate::state::installation_history) fn apply_to(
        &self,
        state: &State,
        data: &mut ModData_v0_1_0,
    ) -> Result<(), String> {
        if self.reverted_at.is_some() {
            return Err("This change has already been reverted".into());
        }
        if let Edit::Field {
            expected_version: Some(version),
            spec_key: Some(key),
            target,
            ..
        } = &self.edit
        {
            let history = read_history(&state.dirs.data_dir)?;
            let selected = match &target.scope {
                Scope::Profile(id) => history.profiles.get(&model::profile_key(id)),
                Scope::Lua => history.global_baseline.as_ref(),
            };
            let matching: Vec<_> = selected
                .map(|baseline| baseline.mods.as_slice())
                .unwrap_or_default()
                .iter()
                .filter(|m| &m.config_key == key)
                .collect();
            if matching.len() != 1 || &matching[0].version != version {
                return Err("Installed version changed again or is ambiguous".into());
            }
        }
        if let Some(guard) = &self.cache_guard {
            let current = match &self.edit {
                Edit::Field { after, .. } => after.get("url").and_then(Value::as_str),
                Edit::GroupVersion { after, .. } => Some(after.as_str()),
                _ => None,
            }
            .ok_or("Missing current mod source")?;
            let current = crate::providers::ModSpecification::new(current.to_owned());
            if state.store.cached_modio_file(&current) != Some(guard.current) {
                return Err("Cached version changed again; select a newer history entry".into());
            }
            let old = self.historical_spec().ok_or("Missing original file ID")?;
            let old = crate::providers::ModSpecification::new(old.to_owned());
            if !state
                .store
                .verify_cached_modio_blob(&old, Some(&guard.old_hash))
            {
                return Err("Original cached file is missing or corrupted".into());
            }
        }
        if let Some(expected) = &self.group_digest {
            let target = match &self.edit {
                Edit::Restore { target, .. } | Edit::Delete { target, .. } => target,
                _ => return Err("Invalid folder restoration data".into()),
            };
            validate_group_digest(data, target, expected)?;
        }
        let restore_spec = match &self.edit {
            Edit::Restore { value, .. } => row_spec(value),
            Edit::Field { field, before, .. } if field == "spec" => {
                before.get("url").and_then(Value::as_str)
            }
            _ => None,
        };
        if let Some(spec) = restore_spec
            && matches!(
                &self.edit,
                Edit::Field {
                    expected_version: Some(_),
                    ..
                }
            )
            && !state.store.verify_cached_modio_blob(
                &crate::providers::ModSpecification::new(spec.to_owned()),
                None,
            )
        {
            return Err("Original cached file is missing or corrupted".into());
        }
        if let Some(spec) = restore_spec
            && !spec.contains("://")
            && !Path::new(spec).is_file()
        {
            return Err("Original local source file is missing; restore it first".into());
        }
        apply_edit(data, &self.edit)
    }
}
