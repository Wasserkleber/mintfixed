use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::state::installation_history) struct Snapshot {
    pub(super) profile: String,
    pub(super) rows: Vec<Row>,
    pub(super) lua: Vec<Row>,
    pub(super) members: Vec<Member>,
    // Global history does not capture a profile's group catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_catalog: Option<Vec<RecordedFolder>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) files: Option<Vec<SelectedMod>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RecordedFolder {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) mods_digest: [u8; 32],
    pub(super) members: Vec<RecordedMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) definition: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RecordedMember {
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
    /// On in this profile, including every folder around it.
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
        format!("Folder: {name}")
    } else {
        let spec = row_spec(&value)?;
        if lua {
            format!("Lua: {}", mod_label(spec))
        } else {
            mod_label(spec)
        }
    };
    // A folder row keeps its own settings; restoration checks the folder ID.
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

fn scope_profile<'a>(
    data: &'a ModData_v0_1_0,
    scope: &Scope,
) -> Result<&'a crate::state::ModProfile_v0_1_0, String> {
    match scope {
        Scope::Profile(id) => data.profiles.values().find(|profile| &profile.id == id),
        Scope::Lua => None,
    }
    .ok_or_else(|| "Original profile no longer exists".to_owned())
}

pub(super) fn validate_group_digest(
    data: &ModData_v0_1_0,
    target: &Target,
    expected: &[u8; 32],
) -> Result<(), String> {
    let id = target
        .group_id
        .as_ref()
        .ok_or("Missing original folder identity")?;
    let profile = scope_profile(data, &target.scope)?;
    let mut groups = profile.groups.values().filter(|g| &g.id == id);
    let group = groups.next().ok_or("Original folder no longer exists")?;
    if groups.next().is_some() || &group_mods_digest(group)? != expected {
        return Err("The folder was changed afterwards; remove it manually".into());
    }
    Ok(())
}

impl Snapshot {
    /// Row IDs of the folders around a folder row, nearest first.
    pub(super) fn folders_around(&self, attachment: &str) -> Vec<&str> {
        let parent = |id: &str| {
            let row = self.rows.iter().find(|row| row.id == id)?;
            row.value.as_ref()?.get("parent")?.as_str()
        };
        let mut found = Vec::new();
        let mut next = parent(attachment);
        while let Some(id) = next.filter(|id| !found.contains(id)) {
            found.push(id);
            next = parent(id);
        }
        found
    }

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

    /// Keep folder definitions as well as their fingerprints.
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
                    .ok_or("Snapshot lacks the original folder fingerprint")?;
                let mut groups = active.groups.iter().filter(|(_, group)| &group.id == id);
                let current = groups.next();
                if groups.next().is_some() {
                    return Err("Duplicate folder identity".into());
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
                        .ok_or("The original folder changed and no definition was recorded")?;
                    let mut group: crate::state::ModGroup =
                        serde_json::from_value(definition).map_err(|error| error.to_string())?;
                    if group.id != *id || group_mods_digest(&group)? != expected.mods_digest {
                        return Err(
                            "Historical folder definition does not match its fingerprint".into(),
                        );
                    }
                    for mc in &group.mods {
                        if !safe_spec(&mc.spec.url) {
                            return Err("Historical folder contains an unsafe source".into());
                        }
                    }
                    let name = if let Some((name, current)) = current {
                        // Preserve the live group's name, identity and presentation.
                        group.description.clone_from(&current.description);
                        group.tint_color.clone_from(&current.tint_color);
                        name.clone()
                    } else {
                        // A deleted group is recreated with its historical identity.
                        // Never overwrite an unrelated group that reused its name.
                        available_group_name(&expected.name, |name| {
                            active.groups.contains_key(name) || updates.contains_key(name)
                        })
                    };
                    restored_names.insert(id.clone(), name.clone());
                    updates.insert(name.clone(), group);
                    name
                };
                if value.get("group_name").and_then(Value::as_str).is_none() {
                    return Err("Invalid folder attachment in snapshot".into());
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
        restored.get_active_profile_mut().groups.extend(updates);
        set_rows(&mut restored, &Scope::Profile(self.profile.clone()), values)?;
        // A disabled entry (including a disabled folder)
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

    #[cfg(test)]
    pub(in crate::state::installation_history) fn preview(
        &self,
        data: &ModData_v0_1_0,
    ) -> Result<super::super::model::RestorePreview, String> {
        self.preview_with(data, None)
    }

    /// The preview of going back, including the version locks it would add.
    pub(in crate::state::installation_history) fn preview_with(
        &self,
        data: &ModData_v0_1_0,
        store: Option<&crate::providers::ModStore>,
    ) -> Result<super::super::model::RestorePreview, String> {
        Self::capture_data(data)
            .and_then(|snapshot| snapshot.complete_configuration_backup())
            .ok_or("Current profile cannot be completely backed up; restore cancelled")?;
        let mut restored = data.clone();
        self.restore_configuration(&mut restored)?;
        if let Some(store) = store {
            self.pin_recorded_versions(&mut restored, store);
        }
        Ok(super::preview::compare(data, &restored))
    }

    /// Lock mod.io mods that follow "latest" to the exact file installed at
    /// this point, when they now resolve to a newer (or other) file of the same
    /// mod. Applies to the active profile's own rows and to members of the
    /// groups it uses. Mods with no single recorded file, already pinned mods,
    /// local files and Bitfix scripts are left alone. Returns how many mods
    /// were locked.
    pub(in crate::state::installation_history) fn pin_recorded_versions(
        &self,
        data: &mut ModData_v0_1_0,
        store: &crate::providers::ModStore,
    ) -> usize {
        use crate::providers::{ModSpecification, modio};
        let Some(files) = &self.files else {
            return 0;
        };
        let recorded = |spec: &ModSpecification| {
            if crate::bitfix::is_patch_spec(spec)
                || !modio::is_valid_modio_url(&spec.url)
                || modio::pinned_file(&spec.url).is_some()
            {
                return None;
            }
            let key = config_key(&spec.url);
            let mut candidates = files.iter().filter(|file| file.config_key == key);
            let file = candidates.next()?;
            if candidates.any(|other| other != file) {
                return None;
            }
            let before = modio::pinned_file(&file.label)?;
            let after = store.cached_modio_file(spec)?;
            (before != after && before.0 == after.0)
                .then(|| super::cache_versions::pinned_url(spec, before))
        };
        let mut locked = 0;
        let Some(profile) = data.profiles.get_mut(&data.active_profile) else {
            return locked;
        };
        let mut groups = Vec::new();
        for row in &mut profile.mods {
            match row {
                ModOrGroup::Individual(mc) => {
                    if let Some(url) = recorded(&mc.spec) {
                        mc.spec = ModSpecification::new(url);
                        locked += 1;
                    }
                }
                ModOrGroup::Group { group_name, .. } => groups.push(group_name.clone()),
            }
        }
        for name in groups {
            let Some(group) = profile.groups.get_mut(&name) else {
                continue;
            };
            for mc in &mut group.mods {
                if let Some(url) = recorded(&mc.spec) {
                    mc.spec = ModSpecification::new(url);
                    locked += 1;
                }
            }
        }
        locked
    }

    /// Compare actual profile configurations without claiming any file was installed.
    pub(in crate::state::installation_history) fn restoration_changes(
        &self,
        after: &Self,
    ) -> Vec<Change> {
        let context = |snapshot: &Self| {
            let mut configured = Vec::new();
            for row in &snapshot.rows {
                if let Some(spec) = row.value.as_ref().and_then(row_spec) {
                    configured.push(ConfiguredMod::new(spec, false));
                }
            }
            configured.extend(
                snapshot
                    .members
                    .iter()
                    .map(|member| ConfiguredMod::new(&member.label, false)),
            );
            let mut context = Context::new(Some(&snapshot.profile), configured, false);
            let mut snapshot = snapshot.clone();
            snapshot.for_history_scope(false);
            context.reversal = Some(snapshot);
            context
        };
        let old = context(self);
        let new = context(after);
        let (mut changes, _) = build_delta(&[], &[], Some(&old), Some(&new));

        // Some fields and complex permutations have no safe individual reversal.
        // Keep them inspectable instead of silently reporting zero changes.
        for row in &after.rows {
            let Some(previous) = self.rows.iter().find(|old| old.id == row.id) else {
                continue;
            };
            let Some((a, b)) = previous.value.as_ref().zip(row.value.as_ref()) else {
                continue;
            };
            let mut fields = Vec::new();
            for name in ["required", "description"] {
                if a.get(name) != b.get(name) {
                    fields.push(name.replace('_', " "));
                }
            }
            if a.get("parent") != b.get("parent") {
                fields.push("moved to another folder".into());
            }
            if previous.group_id != row.group_id {
                fields.push("folder attachment".into());
            }
            if !fields.is_empty() {
                changes.push(Change::GroupReport {
                    summary: format!("Updated: {} ({})", row.label, fields.join(", ")),
                    affected_mods: Vec::new(),
                    affected_keys: Vec::new(),
                });
            }
        }
        let old_order: Vec<_> = self
            .rows
            .iter()
            .filter(|row| after.rows.iter().any(|other| other.id == row.id))
            .map(|row| &row.id)
            .collect();
        let new_order: Vec<_> = after
            .rows
            .iter()
            .filter(|row| self.rows.iter().any(|other| other.id == row.id))
            .map(|row| &row.id)
            .collect();
        if old_order != new_order
            && !changes.iter().any(|change| match change {
                Change::Reordered { .. } => true,
                Change::Reversible(action) => action.summary.starts_with("Moved:"),
                _ => false,
            })
        {
            changes.push(Change::GroupReport {
                summary: "Reordered: Profile entries".into(),
                affected_mods: after
                    .rows
                    .iter()
                    .filter(|row| old_order.contains(&&row.id))
                    .map(|row| row.label.clone())
                    .collect(),
                affected_keys: Vec::new(),
            });
        }
        changes
    }

    pub(in crate::state::installation_history) fn with_files(
        mut self,
        files: Vec<SelectedMod>,
    ) -> Self {
        self.files = Some(files);
        self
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

    /// Compare the normal cached selection against the historical file IDs.
    /// This never modifies version preferences or requires old downloads.
    pub(in crate::state::installation_history) fn version_notice(
        &self,
        data: &ModData_v0_1_0,
        store: &crate::providers::ModStore,
    ) -> super::super::model::SnapshotVersionNotice {
        use crate::providers::modio;
        let mut notice = super::super::model::SnapshotVersionNotice::default();
        let Some(files) = &self.files else {
            return notice;
        };
        let mut checked = std::collections::BTreeSet::new();
        data.for_each_enabled_mod(&data.active_profile, |mc| {
            if crate::bitfix::is_patch_spec(&mc.spec) || !checked.insert(mc.spec.url.clone()) {
                return;
            }
            let key = config_key(&mc.spec.url);
            let mut candidates = files.iter().filter(|file| file.config_key == key);
            let Some(file) = candidates.next() else {
                return;
            };
            if candidates.any(|other| other != file) {
                notice.unknown += 1;
                return;
            }
            if modio::is_valid_modio_url(&mc.spec.url) {
                let Some(before) = modio::pinned_file(&file.label) else {
                    notice.unknown += 1;
                    return;
                };
                if modio::pinned_file(&mc.spec.url).is_some() {
                    return;
                }
                let Some(after) = store.cached_modio_file(&mc.spec) else {
                    notice.unknown += 1;
                    return;
                };
                if before != after {
                    let name = store
                        .cached_modio_name(after.0)
                        .unwrap_or_else(|| mod_label(&mc.spec.url));
                    let version = |id, file| {
                        store
                            .cached_modio_version_label(id, file)
                            .unwrap_or_else(|| format!("file {file}"))
                    };
                    notice.changed.push(format!(
                        "{name}: {} to {}",
                        version(before.0, before.1),
                        version(after.0, after.1)
                    ));
                }
            } else if !mc.spec.url.contains("://") {
                // Local sources are not archived by history; report modified bytes.
                let digest = File::open(&mc.spec.url).and_then(|mut source| {
                    let mut digest = Sha256::new();
                    std::io::copy(&mut source, &mut digest)?;
                    Ok(hex::encode(digest.finalize()))
                });
                match digest {
                    Ok(digest) if digest != file.version => {
                        notice
                            .changed
                            .push(format!("{}: local file changed", mod_label(&mc.spec.url)));
                    }
                    Ok(_) => {}
                    Err(_) => notice.unknown += 1,
                }
            } else {
                notice.unknown += 1;
            }
        });
        notice.changed.sort();
        notice.changed.dedup();
        notice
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
                    row.group_id = Some(profile.groups.get(group_name)?.id.clone());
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
        let active = crate::state::folders::active_rows(&profile.mods);
        for (item, active) in profile.mods.iter().zip(active) {
            if let ModOrGroup::Group { id, group_name, .. } = item {
                let group = profile.groups.get(group_name)?;
                for mc in &group.mods {
                    if !crate::bitfix::is_patch_spec(&mc.spec) {
                        members.push(Member {
                            attachment: id.clone(),
                            group: group.id.clone(),
                            id: mc.id.clone(),
                            spec_key: config_key(&mc.spec.url),
                            label: mod_label(&mc.spec.url),
                            group_label: group_name.clone(),
                            enabled: mc.enabled,
                            group_enabled: active,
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
                profile
                    .groups
                    .iter()
                    .map(|(name, group)| {
                        Some(RecordedFolder {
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
                                .map(|mc| RecordedMember {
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
