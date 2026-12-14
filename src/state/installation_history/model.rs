use super::*;

// A single comparison baseline, not a history of full selections. Diagnostic
// identities and versions are hashed. Reversal data is stored separately below.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::state) struct SelectedMod {
    pub(super) key: String,
    pub(super) version: String,
    pub(super) label: String,
    #[serde(default)]
    pub(super) config_key: String,
    #[serde(default)]
    pub(super) lua: bool,
    #[serde(default)]
    pub(super) installed_lua_digest: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) blob_hash: Option<String>,
}

impl SelectedMod {
    pub(in crate::state) fn new(
        spec: &str,
        resolved: Option<&str>,
        local_digest: Option<[u8; 32]>,
    ) -> Self {
        let source = resolved.unwrap_or(spec);
        let identity = modio_identity(source)
            .or_else(|| modio_identity(spec))
            .unwrap_or_else(|| format!("spec:{spec}"));
        let version = match local_digest {
            Some(digest) => hex::encode(digest),
            None => hex::encode(Sha256::digest(source.as_bytes())),
        };
        Self {
            key: hex::encode(Sha256::digest(identity.as_bytes())),
            version,
            label: mod_label(source),
            config_key: config_key(spec),
            lua: false,
            installed_lua_digest: None,
            blob_hash: None,
        }
    }

    pub(in crate::state) fn with_blob_hash(mut self, hash: Option<String>) -> Self {
        self.blob_hash = hash;
        self
    }

    pub(in crate::state) fn with_lua(mut self, installed_digest: Option<[u8; 32]>) -> Self {
        self.lua = true;
        self.label = format!("Lua: {}", self.label);
        self.installed_lua_digest = installed_digest;
        self
    }
}

// The configured selection can include disabled entries without a resolved file.
// A mod.io version pin must not turn a membership change into add/remove events.
pub(super) fn config_key(spec: &str) -> String {
    let identity = if let Ok(mut url) = url::Url::parse(spec)
        && matches!(url.host_str(), Some("mod.io" | "www.mod.io"))
    {
        url.set_fragment(None);
        url.set_query(None);
        url.to_string().trim_end_matches('/').to_owned()
    } else {
        spec.to_owned()
    };
    hex::encode(Sha256::digest(identity.as_bytes()))
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(in crate::state) struct ConfiguredMod {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) lua: bool,
}

impl ConfiguredMod {
    pub(in crate::state) fn new(spec: &str, lua: bool) -> Self {
        let label = mod_label(spec);
        Self {
            key: config_key(spec),
            label: if lua { format!("Lua: {label}") } else { label },
            lua,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::state) struct Context {
    // Stable profile ID, hashed for privacy. None means membership was not verified.
    pub(super) profile: Option<String>,
    // Historical profile names are display metadata, not reversal identities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) profile_name: Option<String>,
    pub(super) configured: Vec<ConfiguredMod>,
    pub(super) bitfix_enabled: bool,
    #[serde(default)]
    pub(super) reversal: Option<reversal::Snapshot>,
}

impl Context {
    pub(in crate::state) fn new(
        profile: Option<&str>,
        mut configured: Vec<ConfiguredMod>,
        bitfix_enabled: bool,
    ) -> Self {
        configured.sort();
        Self {
            profile: profile.map(profile_key),
            profile_name: None,
            configured,
            bitfix_enabled,
            reversal: None,
        }
    }

    pub(in crate::state) fn with_profile_name(mut self, name: &str) -> Self {
        if self.profile.is_some() && !name.trim().is_empty() {
            self.profile_name = Some(name.to_owned());
        }
        self
    }

    pub(in crate::state) fn with_reversal(mut self, state: &crate::state::State) -> Self {
        if self.profile.is_some() {
            self.reversal = reversal::Snapshot::capture(state);
        }
        self
    }
}

pub(crate) fn profile_key(id: &str) -> String {
    hex::encode(Sha256::digest(id.as_bytes()))
}

pub(super) fn modio_identity(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    if !matches!(url.host_str(), Some("mod.io" | "www.mod.io")) {
        return None;
    }
    let id = url.fragment()?.split('/').next()?.parse::<u32>().ok()?;
    Some(format!("modio:{id}"))
}

/// Avoid recording absolute local paths or remote credentials in the history.
pub(super) fn mod_label(value: &str) -> String {
    if value.contains("://") {
        let Ok(mut url) = url::Url::parse(value) else {
            return "Remote mod".into();
        };
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.set_query(None);
        if !matches!(url.host_str(), Some("mod.io" | "www.mod.io")) {
            url.set_fragment(None);
        }
        return url.to_string();
    }
    value.rsplit(['/', '\\']).next().unwrap_or(value).to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Change {
    Added(String),
    Removed(String),
    Enabled(String),
    Disabled(String),
    AddedToList(String),
    RemovedFromList(String),
    BitfixChanged(bool),
    Updated {
        before: String,
        after: String,
    },
    Reordered {
        name: String,
        from: usize,
        to: usize,
    },
    // A shared-group edit is diagnostic: reversing it would affect other profiles.
    GroupReport {
        summary: String,
        affected_mods: Vec<String>,
        affected_keys: Vec<String>,
    },
    Reversible(Box<RevertAction>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) unix_seconds: u64,
    pub(crate) mintfixed_version: String,
    pub(crate) changes: Vec<Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) profile_id: Option<String>,
    #[serde(default)]
    pub(crate) global: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) snapshot: Option<reversal::Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) snapshot_note: Option<String>,
    // Hashed source identities and tagged occurrence IDs for recency sorting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) changed_keys: Vec<String>,
}

#[derive(Default)]
pub(crate) struct RestorePreview {
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
    pub(crate) changed: Vec<String>,
    pub(crate) groups_to_restore: Vec<String>,
    pub(crate) reordered: bool,
    pub(crate) recorded_files: Option<usize>,
}

impl Entry {
    pub(crate) fn is_dll_history(&self) -> bool {
        self.global
            && self
                .profile_id
                .as_deref()
                .is_some_and(|id| id.starts_with("dll:"))
    }

    pub(crate) fn restore_preview(
        &self,
        state: &crate::state::State,
    ) -> Result<RestorePreview, String> {
        self.snapshot
            .as_ref()
            .ok_or("No restorable snapshot")?
            .preview(&state.mod_data)
    }

    /// Mark at most one snapshot: the newest one matching the active profile.
    pub(crate) fn current_snapshot_index(
        entries: &[Self],
        data: &crate::state::ModData_v0_1_0,
    ) -> Option<usize> {
        let current = super::reversal::Snapshot::capture_data(data)?;
        entries.iter().rposition(|entry| {
            !entry.global
                && entry
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.matches_configuration(&current))
        })
    }

    pub(crate) fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(crate) fn has_recorded_files(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.has_recorded_files())
    }

    pub(crate) fn historical_file_counts(
        &self,
        store: &crate::providers::ModStore,
        data: &mut crate::state::ModData_v0_1_0,
    ) -> Result<(usize, usize), String> {
        self.snapshot
            .as_ref()
            .ok_or("No restorable snapshot")?
            .validate_recorded_selection(data)?;
        let requests = self.recovery_requests()?;
        let missing = requests
            .iter()
            .filter(|(spec, hash)| !store.verify_cached_modio_blob(spec, Some(hash)))
            .count();
        Ok((requests.len(), missing))
    }

    pub(crate) fn recovery_requests(
        &self,
    ) -> Result<Vec<(crate::providers::ModSpecification, String)>, String> {
        use crate::providers::{ModSpecification, modio};
        let files = self
            .snapshot
            .as_ref()
            .ok_or("No restorable snapshot")?
            .recorded_files()?;
        let mut requests = std::collections::BTreeMap::new();
        for file in files {
            if !modio::is_valid_modio_url(&file.label) {
                continue;
            }
            if modio::pinned_file(&file.label).is_none() {
                return Err("Snapshot contains a mod.io source without an exact file ID".into());
            }
            let hash = file
                .blob_hash
                .ok_or("Historical file hash was not recorded")?;
            if requests
                .insert(file.label, hash.clone())
                .is_some_and(|old| old != hash)
            {
                return Err("Snapshot contains conflicting historical file hashes".into());
            }
        }
        Ok(requests
            .into_iter()
            .map(|(url, hash)| (ModSpecification::new(url), hash))
            .collect())
    }

    pub(crate) fn same_snapshot(&self, other: &Self) -> bool {
        self.snapshot == other.snapshot && self.snapshot_note == other.snapshot_note
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ProfileBaseline {
    pub(super) mods: Vec<SelectedMod>,
    pub(super) context: Context,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DllBaseline {
    pub(super) enabled: bool,
    // Source identities are hashed; never persist trust tokens or full source paths.
    pub(super) files: std::collections::BTreeMap<String, (String, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct History {
    pub(super) schema: u32,
    pub(super) entries: Vec<Entry>,
    #[serde(default)]
    pub(super) profiles: std::collections::BTreeMap<String, ProfileBaseline>,
    #[serde(default)]
    pub(super) global_baseline: Option<ProfileBaseline>,
    #[serde(default)]
    pub(super) dll_baselines: std::collections::BTreeMap<String, DllBaseline>,
    #[serde(default)]
    pub(super) shared_groups: Option<super::shared_groups::Observations>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            entries: Vec::new(),
            profiles: Default::default(),
            global_baseline: None,
            dll_baselines: Default::default(),
            shared_groups: None,
        }
    }
}
