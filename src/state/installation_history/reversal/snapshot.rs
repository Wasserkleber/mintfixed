use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::state::installation_history) struct Snapshot {
    pub(super) profile: String,
    pub(super) rows: Vec<Row>,
    pub(super) lua: Vec<Row>,
    pub(super) members: Vec<Member>,
    // Missing on old baselines: never interpret an unknown catalog as empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_catalog: Option<Vec<SharedGroup>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SharedGroup {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) mods_digest: [u8; 32],
    pub(super) members: Vec<SharedMember>,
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

    pub(in crate::state::installation_history) fn capture(state: &State) -> Option<Self> {
        let data = &state.mod_data;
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
            group_catalog: Some(
                data.groups
                    .iter()
                    .map(|(name, group)| {
                        Some(SharedGroup {
                            id: group.id.clone(),
                            name: name.clone(),
                            mods_digest: group_mods_digest(group).ok()?,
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
