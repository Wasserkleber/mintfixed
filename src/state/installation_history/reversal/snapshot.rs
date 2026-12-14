use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::state::installation_history) struct Snapshot {
    pub(super) profile: String,
    pub(super) rows: Vec<Row>,
    pub(super) lua: Vec<Row>,
    pub(super) members: Vec<Member>,
    // Global history does not capture a profile's group catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_catalog: Option<Vec<SharedGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) files: Option<Vec<SelectedMod>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SharedGroup {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) mods_digest: [u8; 32],
    pub(super) members: Vec<SharedMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) definition: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SharedMember {
    pub(super) id: String,
    pub(super) key: String,
    pub(super) label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Row {
    pub(super) id: String,
    pub(super) label: String,
    // Missing for sources that may contain credentials. Keep their order anchors.
    pub(super) value: Option<Value>,
    pub(super) group_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Member {
    pub(super) attachment: String,
    pub(super) group: String,
    pub(super) id: String,
    pub(super) spec_key: String,
    pub(super) label: String,
    pub(super) group_label: String,
    pub(super) enabled: bool,
    pub(super) group_enabled: bool,
}

pub(super) fn safe_spec(spec: &str) -> bool {
    if !spec.contains("://") {
        return true;
    }
    url::Url::parse(spec).is_ok_and(|url| {
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && (url.fragment().is_none()
                || (matches!(url.host_str(), Some("mod.io" | "www.mod.io"))
                    && url.fragment().is_some_and(|fragment| {
                        let parts: Vec<_> = fragment.split('/').collect();
                        (1..=2).contains(&parts.len())
                            && parts.iter().all(|part| part.parse::<u32>().is_ok())
                    })))
    })
}

pub(super) fn row_id(value: &Value) -> Option<&str> {
    value.get("id")?.as_str()
}

pub(super) fn row_spec(value: &Value) -> Option<&str> {
    value.get("spec")?.get("url")?.as_str()
}

pub(super) fn row(value: Value, lua: bool) -> Option<Row> {
    let id = row_id(&value)?.to_owned();
    let label = if let Some(name) = value.get("group_name").and_then(Value::as_str) {
        format!("Group: {name}")
    } else {
        let spec = row_spec(&value)?;
        if lua {
            format!("Lua: {}", mod_label(spec))
        } else {
            mod_label(spec)
        }
    };
    // Attachments retain their own settings; restoration checks the shared group ID.
    let value = if row_spec(&value).is_none_or(safe_spec) {
        Some(value)
    } else {
        None
    };
    Some(Row {
        id,
        label,
        value,
        group_id: None,
    })
}

pub(super) fn group_mods_digest(group: &crate::state::ModGroup) -> Result<[u8; 32], String> {
    let bytes = serde_json::to_vec(&group.mods).map_err(|error| error.to_string())?;
    Ok(Sha256::digest(bytes).into())
}

pub(super) fn validate_group_digest(
    data: &ModData_v0_1_0,
    target: &Target,
    expected: &[u8; 32],
) -> Result<(), String> {
    let id = target
        .group_id
        .as_ref()
        .ok_or("Missing original shared group identity")?;
    let mut groups = data.groups.values().filter(|g| &g.id == id);
    let group = groups
        .next()
        .ok_or("Original shared group no longer exists")?;
    if groups.next().is_some() || &group_mods_digest(group)? != expected {
        return Err("Shared group configuration changed; revert the attachment manually".into());
    }
    Ok(())
}

impl Snapshot {
    pub(in crate::state::installation_history) fn for_history_scope(&mut self, global: bool) {
        if global {
            self.profile = "global".into();
            self.rows.clear();
            self.members.clear();
            self.group_catalog = None;
        } else {
            self.lua.clear();
        }
    }

    /// Keep attached group definitions as well as their fingerprints.
    /// Shared definitions are restored globally, while attachments stay profile-specific.
    pub(in crate::state::installation_history) fn configuration_backup(&self) -> Option<Self> {
        if self.rows.iter().any(|row| row.value.is_none()) {
            return None;
        }
        let mut backup = self.clone();
        backup.lua.clear();
        backup.members.clear();
        backup.files = None;
        if let Some(catalog) = &mut backup.group_catalog {
            catalog.retain(|group| {
                backup
                    .rows
                    .iter()
                    .any(|row| row.group_id.as_ref() == Some(&group.id))
            });
            for group in catalog {
                group.members.clear();
            }
        }
        Some(backup)
    }

    pub(in crate::state::installation_history) fn restore_configuration(
        &self,
        data: &mut ModData_v0_1_0,
    ) -> Result<(), String> {
        let active = data
            .try_get_active_profile()
            .ok_or("Active profile is missing")?;
        if active.id != self.profile {
            return Err("Switch to the original profile first".into());
        }
        let mut seen = std::collections::HashSet::new();
        let mut values = Vec::new();
        let mut updates = std::collections::BTreeMap::new();
        let mut restored_names = std::collections::BTreeMap::<String, String>::new();
        for row in &self.rows {
            if !seen.insert(&row.id) {
                return Err("Snapshot contains duplicate row identities".into());
            }
            let mut value = row
                .value
                .clone()
                .ok_or("Snapshot contains a redacted source")?;
            if row_id(&value) != Some(row.id.as_str()) {
                return Err("Snapshot row identity is invalid".into());
            }
            if let Some(id) = &row.group_id {
                let expected = self
                    .group_catalog
                    .as_ref()
                    .and_then(|catalog| catalog.iter().find(|group| &group.id == id))
                    .ok_or("Snapshot lacks the original shared group fingerprint")?;
                let mut groups = data.groups.iter().filter(|(_, group)| &group.id == id);
                let current = groups.next();
                if groups.next().is_some() {
                    return Err("Duplicate shared group identity".into());
                }
                let name = if let Some((name, group)) = current
                    && group_mods_digest(group)? == expected.mods_digest
                {
                    name.clone()
                } else if let Some(name) = restored_names.get(id) {
                    name.clone()
                } else {
                    let definition = expected
                        .definition
                        .clone()
                        .ok_or("Original shared group changed and no definition was recorded")?;
                    let mut group: crate::state::ModGroup =
                        serde_json::from_value(definition).map_err(|error| error.to_string())?;
                    if group.id != *id || group_mods_digest(&group)? != expected.mods_digest {
                        return Err(
                            "Historical group definition does not match its fingerprint".into()
                        );
                    }
                    for mc in &group.mods {
                        if !safe_spec(&mc.spec.url) {
                            return Err("Historical group contains an unsafe source".into());
                        }
                    }
                    let name = if let Some((name, current)) = current {
                        // Preserve the live group's name, identity and presentation.
                        // A member may have gained an override identity since the
                        // snapshot; keep that identity for other profiles.
                        for member in &mut group.mods {
                            if let Some(live) = current.mods.iter().find(|mc| mc.id == member.id)
                                && member.member_id.is_none()
                            {
                                member.member_id.clone_from(&live.member_id);
                            }
                        }
                        group.description.clone_from(&current.description);
                        group.tint_color.clone_from(&current.tint_color);
                        name.clone()
                    } else {
                        // A deleted group is recreated with its historical identity.
                        // Never overwrite an unrelated group that reused its name.
                        available_group_name(&expected.name, |name| {
                            data.groups.contains_key(name) || updates.contains_key(name)
                        })
                    };
                    restored_names.insert(id.clone(), name.clone());
                    updates.insert(name.clone(), group);
                    name
                };
                if value.get("group_name").and_then(Value::as_str).is_none() {
                    return Err("Invalid group attachment in snapshot".into());
                }
                value["group_name"] = Value::from(name);
            } else {
                let spec = row_spec(&value).ok_or("Invalid mod source in snapshot")?;
                if !safe_spec(spec) {
                    return Err("Snapshot contains an unsafe source".into());
                }
            }
            values.push(value);
        }
        let mut restored = data.clone();
        restored.groups.extend(updates);
        set_rows(&mut restored, &Scope::Profile(self.profile.clone()), values)?;
        // A disabled entry (including a disabled group or member override)
        // does not need its source on disk for configuration restoration.
        let mut missing = None;
        restored.for_each_enabled_mod(&restored.active_profile, |mc| {
            if missing.is_none()
                && !mc.spec.url.contains("://")
                && !Path::new(&mc.spec.url).is_file()
            {
                missing = Some(mod_label(&mc.spec.url));
            }
        });
        if let Some(source) = missing {
            return Err(format!("Local source is missing: {source}"));
        }
        *data = restored;
        Ok(())
    }

    /// Compare top-level rows by persistent identity. Group definition changes
    /// are counted separately from the attachment's own enabled/priority state.
    pub(in crate::state::installation_history) fn complete_configuration_backup(
        &self,
    ) -> Option<Self> {
        let backup = self.configuration_backup()?;
        if backup.rows.iter().any(|row| {
            row.group_id.as_ref().is_some_and(|id| {
                !backup.group_catalog.as_ref().is_some_and(|groups| {
                    groups
                        .iter()
                        .any(|group| &group.id == id && group.definition.is_some())
                })
            })
        }) {
            return None;
        }
        Some(backup)
    }

    /// Compare only the profile configuration, not the recorded file versions
    /// or unrelated groups. A redacted row cannot establish an exact match.
    pub(in crate::state::installation_history) fn matches_configuration(
        &self,
        current: &Self,
    ) -> bool {
        if self.profile != current.profile
            || self.rows != current.rows
            || self.rows.iter().any(|row| row.value.is_none())
        {
            return false;
        }
        self.rows.iter().all(|row| {
            let Some(id) = &row.group_id else {
                return true;
            };
            let historical = self
                .group_catalog
                .as_ref()
                .and_then(|groups| groups.iter().find(|group| &group.id == id));
            let live = current
                .group_catalog
                .as_ref()
                .and_then(|groups| groups.iter().find(|group| &group.id == id));
            historical
                .zip(live)
                .is_some_and(|(a, b)| a.definition.is_some() && a.mods_digest == b.mods_digest)
        })
    }

    pub(in crate::state::installation_history) fn preview(
        &self,
        data: &ModData_v0_1_0,
    ) -> Result<super::super::model::RestorePreview, String> {
        let current = Self::capture_data(data).ok_or("Current profile cannot be captured")?;
        if self.profile != current.profile {
            return Err("Switch to the original profile first".into());
        }
        let old = current
            .rows
            .iter()
            .map(|row| (&row.id, row))
            .collect::<std::collections::BTreeMap<_, _>>();
        let target = self
            .rows
            .iter()
            .map(|row| (&row.id, row))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut result = super::super::model::RestorePreview::default();
        for row in &self.rows {
            match old.get(&row.id) {
                None => result.added.push(row.label.clone()),
                Some(previous)
                    if previous.value != row.value || previous.group_id != row.group_id =>
                {
                    result.changed.push(row.label.clone());
                }
                _ => {}
            }
        }
        for row in &current.rows {
            if !target.contains_key(&row.id) {
                result.removed.push(row.label.clone());
            }
        }
        let current_order: Vec<_> = current
            .rows
            .iter()
            .filter(|row| target.contains_key(&row.id))
            .map(|row| &row.id)
            .collect();
        let target_order: Vec<_> = self
            .rows
            .iter()
            .filter(|row| old.contains_key(&row.id))
            .map(|row| &row.id)
            .collect();
        result.reordered = current_order != target_order;
        if let Some(groups) = &self.group_catalog {
            for group in groups {
                let current_group = data
                    .groups
                    .values()
                    .find(|candidate| candidate.id == group.id);
                if current_group.is_none_or(|candidate| {
                    group_mods_digest(candidate).ok() != Some(group.mods_digest)
                }) {
                    result.groups_to_restore.push(group.name.clone());
                }
            }
        }
        result.recorded_files = self.files.as_ref().map(Vec::len);
        Ok(result)
    }

    pub(in crate::state::installation_history) fn with_files(
        mut self,
        files: Vec<SelectedMod>,
    ) -> Self {
        self.files = Some(files);
        self
    }

    pub(in crate::state::installation_history) fn recorded_files(
        &self,
    ) -> Result<Vec<SelectedMod>, String> {
        self.files
            .clone()
            .ok_or_else(|| "No historical files were recorded".into())
    }

    pub(in crate::state::installation_history) fn has_recorded_files(&self) -> bool {
        self.files.is_some()
    }

    pub(in crate::state::installation_history) fn historical_specs(
        &self,
    ) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .flatten()
            .map(|file| file.label.as_str())
            .chain(
                self.rows
                    .iter()
                    .filter_map(|row| row.value.as_ref().and_then(row_spec)),
            )
            .chain(
                self.group_catalog
                    .iter()
                    .flatten()
                    .filter_map(|group| group.definition.as_ref()?.get("mods")?.as_array())
                    .flatten()
                    .filter_map(row_spec),
            )
    }

    pub(in crate::state::installation_history) fn restore_recorded_files(
        &self,
        data: &mut ModData_v0_1_0,
        store: &crate::providers::ModStore,
    ) -> Result<(), String> {
        self.restore_recorded_files_with(data, |spec, hash| {
            store.verify_cached_modio_blob(spec, Some(hash))
        })
    }

    /// Validate the selection, including local file digests, on a disposable
    /// configuration. The caller separately counts missing mod.io downloads.
    pub(in crate::state::installation_history) fn validate_recorded_selection(
        &self,
        data: &mut ModData_v0_1_0,
    ) -> Result<(), String> {
        self.restore_configuration(data)?;
        self.restore_recorded_files_with(data, |_, _| true)
    }

    pub(super) fn restore_recorded_files_with(
        &self,
        data: &mut ModData_v0_1_0,
        verify: impl Fn(&crate::providers::ModSpecification, &str) -> bool,
    ) -> Result<(), String> {
        let files = self
            .files
            .as_ref()
            .ok_or("No historical file selection was recorded")?;
        let active = data.active_profile.clone();
        let mut rows = data
            .profiles
            .get(&active)
            .ok_or("Active profile is missing")?
            .mods
            .clone();
        let mut matched = std::collections::HashSet::new();
        let mut verified = std::collections::HashSet::new();
        let mut updated_groups =
            std::collections::BTreeMap::<String, crate::state::ModGroup>::new();
        for row in &mut rows {
            match row {
                ModOrGroup::Individual(mc) if mc.enabled => {
                    restore_file(mc, files, &verify, &mut matched, &mut verified)?;
                }
                ModOrGroup::Group {
                    group_name,
                    enabled,
                    member_overrides,
                    ..
                } if *enabled => {
                    // Multiple attachments can have different member overrides.
                    // Accumulate their enabled file pins in the same staged group.
                    let mut group = updated_groups
                        .remove(group_name)
                        .or_else(|| data.groups.get(group_name).cloned())
                        .ok_or("Original shared group no longer exists")?;
                    for mc in &mut group.mods {
                        if member_overrides.enabled(mc) {
                            restore_file(mc, files, &verify, &mut matched, &mut verified)?;
                        }
                    }
                    updated_groups.insert(group_name.clone(), group);
                }
                _ => {}
            }
        }
        if files.iter().any(|file| !matched.contains(&file.config_key)) {
            return Err(
                "Snapshot contains installed sources not represented by the saved profile".into(),
            );
        }
        let mut restored = data.clone();
        restored.groups.extend(updated_groups);
        restored
            .profiles
            .get_mut(&active)
            .ok_or("Active profile is missing")?
            .mods = rows;
        restored
            .validate_profile_references(&active)
            .map_err(|error| error.to_string())?;
        *data = restored;
        Ok(())
    }

    pub(in crate::state::installation_history) fn capture(state: &State) -> Option<Self> {
        Self::capture_data(&state.mod_data)
    }

    pub(in crate::state::installation_history) fn capture_data(
        data: &ModData_v0_1_0,
    ) -> Option<Self> {
        let profile = data.profiles.get(&data.active_profile)?;
        let rows = profile
            .mods
            .iter()
            .map(|item| {
                let mut row = row(serde_json::to_value(item).ok()?, false)?;
                if let ModOrGroup::Group { group_name, .. } = item {
                    row.group_id = Some(data.groups.get(group_name)?.id.clone());
                }
                Some(row)
            })
            .collect::<Option<Vec<_>>>()?;
        let lua = data
            .bitfix_scripts
            .iter()
            .map(|item| row(serde_json::to_value(item).ok()?, true))
            .collect::<Option<Vec<_>>>()?;
        let mut members = Vec::new();
        for item in &profile.mods {
            if let ModOrGroup::Group {
                id,
                group_name,
                enabled,
                member_overrides,
            } = item
            {
                let group = data.groups.get(group_name)?;
                for mc in &group.mods {
                    if !crate::bitfix::is_patch_spec(&mc.spec) {
                        members.push(Member {
                            attachment: id.clone(),
                            group: group.id.clone(),
                            id: mc.id.clone(),
                            spec_key: config_key(&mc.spec.url),
                            label: mod_label(&mc.spec.url),
                            group_label: group_name.clone(),
                            enabled: member_overrides.enabled(mc),
                            group_enabled: *enabled,
                        });
                    }
                }
            }
        }
        Some(Self {
            profile: profile.id.clone(),
            rows,
            lua,
            members,
            files: None,
            group_catalog: Some(
                data.groups
                    .iter()
                    .map(|(name, group)| {
                        Some(SharedGroup {
                            id: group.id.clone(),
                            name: name.clone(),
                            mods_digest: group_mods_digest(group).ok()?,
                            definition: (profile.mods.iter().any(|row| {
                                matches!(row, ModOrGroup::Group { group_name, .. } if group_name == name)
                            }) && group.mods.iter().all(|mc| safe_spec(&mc.spec.url)))
                            .then(|| serde_json::to_value(group).ok())
                            .flatten(),
                            members: group
                                .mods
                                .iter()
                                .filter(|mc| !crate::bitfix::is_patch_spec(&mc.spec))
                                .map(|mc| SharedMember {
                                    id: mc.id.clone(),
                                    key: config_key(&mc.spec.url),
                                    label: mod_label(&mc.spec.url),
                                })
                                .collect(),
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
            ),
        })
    }
}

pub(super) fn available_group_name(original: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(original) {
        return original.to_owned();
    }
    let base = format!("{original} (restored)");
    let mut name = base.clone();
    let mut suffix = 2;
    while exists(&name) {
        name = format!("{base} {suffix}");
        suffix += 1;
    }
    name
}

fn restore_file(
    mc: &mut crate::state::ModConfig,
    files: &[SelectedMod],
    verify: &impl Fn(&crate::providers::ModSpecification, &str) -> bool,
    matched: &mut std::collections::HashSet<String>,
    verified: &mut std::collections::HashSet<(String, String)>,
) -> Result<bool, String> {
    use crate::providers::{ModSpecification, modio};
    if crate::bitfix::is_patch_spec(&mc.spec) {
        return Ok(false);
    }
    let key = config_key(&mc.spec.url);
    let mut candidates = files.iter().filter(|file| file.config_key == key);
    let file = candidates.next().ok_or_else(|| {
        format!(
            "No verified historical file for {}",
            mod_label(&mc.spec.url)
        )
    })?;
    if candidates.any(|other| other != file) {
        return Err(format!(
            "Ambiguous historical versions for {}",
            mod_label(&mc.spec.url)
        ));
    }
    matched.insert(key);
    if modio::is_valid_modio_url(&mc.spec.url) {
        if modio::pinned_file(&file.label).is_none()
            || config_key(&file.label) != config_key(&mc.spec.url)
        {
            return Err(format!(
                "No exact historical file ID for {}",
                mod_label(&mc.spec.url)
            ));
        }
        let hash = file
            .blob_hash
            .as_ref()
            .ok_or("Historical file hash was not recorded")?;
        let pin = ModSpecification::new(file.label.clone());
        if verified.insert((file.label.clone(), hash.clone())) && !verify(&pin, hash) {
            return Err(format!(
                "Historical file is missing or corrupted: {}",
                file.label
            ));
        }
        if mc.spec.url == pin.url {
            return Ok(false);
        }
        mc.spec = pin;
        return Ok(true);
    }
    // Local files cannot be recovered from cache, but an unchanged file can
    // still satisfy the historical selection.
    if !mc.spec.url.contains("://") {
        use std::io::Read;
        let mut source = File::open(&mc.spec.url).map_err(|_| {
            format!(
                "Historical local file is missing: {}",
                mod_label(&mc.spec.url)
            )
        })?;
        let mut digest = Sha256::new();
        let mut buffer = [0; 65536];
        loop {
            let count = source
                .read(&mut buffer)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
        if hex::encode(digest.finalize()) == file.version {
            return Ok(false);
        }
    }
    Err(format!(
        "Historical contents cannot be verified: {}",
        mod_label(&mc.spec.url)
    ))
}
