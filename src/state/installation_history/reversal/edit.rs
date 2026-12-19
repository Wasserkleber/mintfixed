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
    // Put a shared group's member list back as it was before a membership
    // edit. Applies only while the group is still exactly as it was after
    // that edit (`after` is its member-list digest); affects every profile
    // using the group.
    GroupMembers {
        group: String,
        before: Value,
        after: [u8; 32],
    },
    // Undo one member of a shared group edit: take back an added member
    // (`restore` is None), or put a removed member back with its recorded
    // settings next to its old neighbours.
    GroupMember {
        group: String,
        member: String,
        spec_key: String,
        restore: Option<(Value, Position)>,
    },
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
            data.profiles
                .get_mut(&name)
                .ok_or("Original profile no longer exists")?
                .mods = serde_json::from_value(Value::Array(rows)).map_err(|e| e.to_string())?;
            data.validate_profile_references(&name)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(super) fn apply_edit(data: &mut ModData_v0_1_0, edit: &Edit) -> Result<(), String> {
    let target = match edit {
        Edit::GroupMember {
            group,
            member,
            spec_key,
            restore,
        } => {
            let mut matching = data.groups.values_mut().filter(|g| &g.id == group);
            let current = matching
                .next()
                .ok_or("Original shared group no longer exists")?;
            if matching.next().is_some() {
                return Err("Duplicate shared group identity".into());
            }
            let Value::Array(mut rows) =
                serde_json::to_value(&current.mods).map_err(|error| error.to_string())?
            else {
                return Err("Invalid group member list".into());
            };
            let index = unique_index(&rows, member)?;
            match restore {
                None => {
                    let index = index.ok_or("Group member is no longer in the group")?;
                    if row_spec(&rows[index]).map(config_key).as_deref() != Some(spec_key.as_str())
                    {
                        return Err("Group member changed again".into());
                    }
                    rows.remove(index);
                }
                Some((value, position)) => {
                    if index.is_some() {
                        return Err("Group member is already back in the group".into());
                    }
                    if !row_spec(value).is_some_and(safe_spec) {
                        return Err("Historical group member has an unsafe source".into());
                    }
                    // Next to its old neighbours; at the end if both are gone.
                    let at = insertion_index(&rows, position).unwrap_or(rows.len());
                    rows.insert(at, value.clone());
                }
            }
            current.mods =
                serde_json::from_value(Value::Array(rows)).map_err(|error| error.to_string())?;
            return Ok(());
        }
        Edit::GroupMembers {
            group,
            before,
            after,
        } => {
            let mut matching = data.groups.values_mut().filter(|g| &g.id == group);
            let current = matching
                .next()
                .ok_or("Original shared group no longer exists")?;
            if matching.next().is_some() {
                return Err("Duplicate shared group identity".into());
            }
            if &group_mods_digest(current)? != after {
                return Err("Group changed again; select a newer history entry".into());
            }
            let mods: Vec<crate::state::ModConfig> =
                serde_json::from_value(before.clone()).map_err(|error| error.to_string())?;
            if mods.iter().any(|mc| !safe_spec(&mc.spec.url)) {
                return Err("Historical group contains an unsafe source".into());
            }
            current.mods = mods;
            return Ok(());
        }
        Edit::Member {
            profile,
            before,
            after,
        } => {
            let name = profile_name(data, profile)?;
            if data.active_profile != name {
                return Err("Switch to the original profile first".into());
            }
            let profile = data
                .profiles
                .get_mut(&name)
                .ok_or("Original profile no longer exists")?;
            let mut attachments = profile.mods.iter_mut().filter(
                |item| matches!(&**item, ModOrGroup::Group { id, .. } if id == &after.attachment),
            );
            let item = attachments
                .next()
                .ok_or("Group attachment no longer exists")?;
            if attachments.next().is_some() {
                return Err("Duplicate group attachment identity".into());
            }
            let ModOrGroup::Group {
                group_name,
                enabled,
                member_overrides,
                ..
            } = item
            else {
                return Err("Group attachment changed".into());
            };
            if !*enabled {
                return Err("Group is now disabled; enable it first".into());
            }
            let group = data
                .groups
                .get_mut(group_name)
                .ok_or("Original group no longer exists")?;
            if group.id != after.group {
                return Err("Group was replaced".into());
            }
            let mut members = group.mods.iter_mut().filter(|mc| mc.id == after.id);
            let member = members.next().ok_or("Group member no longer exists")?;
            if members.next().is_some()
                || config_key(&member.spec.url) != after.spec_key
                || member_overrides.enabled(member) != after.enabled
            {
                return Err("Group member changed again".into());
            }
            // This sets the profile's member override; it never changes the
            // shared member's enabled flag in other profiles.
            member_overrides.set(member, before.enabled);
            return Ok(());
        }
        Edit::GroupVersion {
            profile,
            attachment,
            group,
            member,
            before,
            after,
        } => {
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
                .ok_or("Original group attachment is missing")?;
            if matching.next().is_some() {
                return Err("Duplicate group attachment identity".into());
            }
            let ModOrGroup::Group { group_name, .. } = row else {
                return Err("Group attachment changed".into());
            };
            let mut copy = data
                .groups
                .get(group_name)
                .ok_or("Original group is missing")?
                .clone();
            if &copy.id != group {
                return Err("Original group was replaced".into());
            }
            let mut members = copy.mods.iter_mut().filter(|mc| &mc.id == member);
            let mc = members.next().ok_or("Original member is missing")?;
            if members.next().is_some()
                || &mc.spec.url != after
                || !modio_pin(before)
                || !crate::providers::modio::is_valid_modio_url(after)
                || config_key(before) != config_key(after)
                || modio_identity(after).is_some_and(|id| Some(id) != modio_identity(before))
            {
                return Err("Group member changed again".into());
            }
            mc.spec = crate::providers::ModSpecification::new(before.clone());
            data.groups.insert(group_name.clone(), copy);
            return Ok(());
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
            .groups
            .iter()
            .filter(|(_, group)| &group.id == group_id);
        let (group_name, _) = matching
            .next()
            .ok_or("Original shared group no longer exists")?;
        if matching.next().is_some() {
            return Err("Duplicate shared group identity".into());
        }
        // A restore has no current attachment. All other operations must still
        // refer to the original shared group (including after a group rename).
        if !matches!(edit, Edit::Restore { .. })
            && index
                .and_then(|i| rows[i].get("group_name"))
                .and_then(Value::as_str)
                != Some(group_name.as_str())
        {
            return Err("Original group attachment was replaced".into());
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
            let mut value = value.clone();
            if let Some(group_id) = &target.group_id {
                let (name, group) = data
                    .groups
                    .iter()
                    .find(|(_, group)| &group.id == group_id)
                    .ok_or("Original shared group no longer exists")?;
                if !matches!(target.scope, Scope::Profile(_))
                    || row_spec(&value).is_some()
                    || value.get("group_name").and_then(Value::as_str).is_none()
                    || rows.iter().any(|row| {
                        row.get("group_name").and_then(Value::as_str) == Some(name.as_str())
                    })
                {
                    return Err("Group attachment already exists or is invalid".into());
                }
                if let Some(overrides) = value.get("member_overrides").and_then(Value::as_object)
                    && overrides.keys().any(|id| {
                        !group
                            .mods
                            .iter()
                            .any(|mc| mc.member_id.as_ref() == Some(id))
                    })
                {
                    return Err("Group members changed; restore the attachment manually".into());
                }
                value["group_name"] = Value::from(name.clone());
            }
            let i = insertion_index(&rows, position)?;
            rows.insert(i, value);
        }
        Edit::Delete { expected, .. } => {
            let i = index.ok_or("Entry was already removed")?;
            if rows[i] != *expected {
                return Err("Added entry was edited afterwards; cannot safely remove it".into());
            }
            rows.remove(i);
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
    pub(in crate::state::installation_history) fn changed_id(&self) -> Option<&str> {
        match &self.edit {
            Edit::Field { target, .. }
            | Edit::Restore { target, .. }
            | Edit::Delete { target, .. }
            | Edit::Move { target, .. } => Some(&target.id),
            Edit::Member { after, .. } => Some(&after.id),
            Edit::GroupVersion { member, .. } => Some(member),
            Edit::GroupMembers { group, .. } => Some(group),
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

    pub(crate) fn edits_shared_group(&self) -> bool {
        matches!(
            &self.edit,
            Edit::GroupVersion { .. } | Edit::GroupMembers { .. } | Edit::GroupMember { .. }
        )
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
                _ => return Err("Invalid group restoration data".into()),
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
