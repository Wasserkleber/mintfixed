//! Bounded local change history of verified installation selections.
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    path::Path,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const FILE_NAME: &str = "installation_history.json";
const LOCK_NAME: &str = "installation_history.lock";
const MAX_ENTRIES: usize = 50;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const SCHEMA: u32 = 4;

// A single comparison baseline, not a history of full selections. Diagnostic
// identities and versions are hashed. Reversal data is stored separately below.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SelectedMod {
    key: String,
    version: String,
    label: String,
    #[serde(default)]
    config_key: String,
    #[serde(default)]
    lua: bool,
    #[serde(default)]
    installed_lua_digest: Option<[u8; 32]>,
}

impl SelectedMod {
    pub(super) fn new(spec: &str, resolved: Option<&str>, local_digest: Option<[u8; 32]>) -> Self {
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
        }
    }

    pub(super) fn with_lua(mut self, installed_digest: Option<[u8; 32]>) -> Self {
        self.lua = true;
        self.label = format!("Lua: {}", self.label);
        self.installed_lua_digest = installed_digest;
        self
    }
}

// The configured selection can include disabled entries without a resolved file.
// A mod.io version pin must not turn a membership change into add/remove events.
fn config_key(spec: &str) -> String {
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
pub(super) struct ConfiguredMod {
    key: String,
    label: String,
    lua: bool,
}

impl ConfiguredMod {
    pub(super) fn new(spec: &str, lua: bool) -> Self {
        let label = mod_label(spec);
        Self {
            key: config_key(spec),
            label: if lua { format!("Lua: {label}") } else { label },
            lua,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Context {
    // Stable profile ID, hashed for privacy. None means membership was not verified.
    profile: Option<String>,
    configured: Vec<ConfiguredMod>,
    bitfix_enabled: bool,
    #[serde(default)]
    reversal: Option<reversal::Snapshot>,
}

impl Context {
    pub(super) fn new(
        profile: Option<&str>,
        mut configured: Vec<ConfiguredMod>,
        bitfix_enabled: bool,
    ) -> Self {
        configured.sort();
        Self {
            profile: profile.map(|id| hex::encode(Sha256::digest(id.as_bytes()))),
            configured,
            bitfix_enabled,
            reversal: None,
        }
    }

    pub(super) fn with_reversal(mut self, state: &crate::state::State) -> Self {
        if self.profile.is_some() {
            self.reversal = reversal::Snapshot::capture(state);
        }
        self
    }
}

fn modio_identity(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    if !matches!(url.host_str(), Some("mod.io" | "www.mod.io")) {
        return None;
    }
    let id = url.fragment()?.split('/').next()?.parse::<u32>().ok()?;
    Some(format!("modio:{id}"))
}

/// Avoid recording absolute local paths or remote credentials in the history.
fn mod_label(value: &str) -> String {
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
    ProfileSwitched,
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
    // Hashed source identities for recency sorting, including read-only changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    changed_keys: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct History {
    schema: u32,
    baseline: Option<Vec<SelectedMod>>,
    #[serde(default)]
    context: Option<Context>,
    entries: Vec<Entry>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            baseline: None,
            context: None,
            entries: Vec::new(),
        }
    }
}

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
fn changed_selection_keys(before: &[SelectedMod], after: &[SelectedMod]) -> Vec<String> {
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
    let mut rank = 0;
    for (key, item) in &new {
        if let Some(previous) = old_map.get(key) {
            let lua_changed = previous
                .installed_lua_digest
                .zip(item.installed_lua_digest)
                .is_some_and(|(a, b)| a != b);
            if previous.version != item.version || lua_changed || old_ranks[key] != rank {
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

fn differences(before: &[SelectedMod], after: &[SelectedMod]) -> Vec<Change> {
    contextual_differences(before, after, None, None)
}

// Membership counts preserve duplicate occurrences without claiming that a
// profile switch removed a mod from its original profile. Consume membership
// deltas once, then record changes involving inactive entries as list changes.
fn contextual_differences(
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
type SourcedChange = (Change, Option<(bool, String)>);

fn sourced_differences(
    before: &[SelectedMod],
    after: &[SelectedMod],
    old_context: Option<&Context>,
    new_context: Option<&Context>,
) -> Vec<SourcedChange> {
    let contexts = old_context.zip(new_context);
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
    if let Some((a, b)) = contexts {
        if a.profile.is_some() && b.profile.is_some() && a.profile != b.profile {
            changes.push((Change::ProfileSwitched, None));
        }
        if a.bitfix_enabled != b.bitfix_enabled {
            changes.push((Change::BitfixChanged(b.bitfix_enabled), None));
        }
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
                    None,
                ));
            }
            let from = old_ranks[key];
            if from != rank {
                changes.push((
                    Change::Reordered {
                        name: m.label.clone(),
                        from,
                        to: rank,
                    },
                    None,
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

// Older versions wrote complete snapshots. Convert them to differences on read.
// Their labels lack reliable source identities and local digests, so establish a
// fresh baseline at the next verified installation instead of inventing changes.
#[derive(Deserialize)]
struct LegacyEntry {
    unix_seconds: u64,
    mintfixed_version: String,
    mods: Vec<String>,
}

fn read_history(dir: &Path) -> Result<History, String> {
    let file = match File::open(dir.join(FILE_NAME)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(History::default()),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Installation history exceeds its storage limit".into());
    }
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
        let legacy: Vec<LegacyEntry> =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let mut history = History::default();
        let mut previous: Option<Vec<SelectedMod>> = None;
        for entry in legacy {
            let mods: Vec<_> = entry
                .mods
                .iter()
                .map(|label| SelectedMod::new(label, None, None))
                .collect();
            if let Some(before) = previous.as_deref() {
                let changes = differences(before, &mods);
                if !changes.is_empty() {
                    history.entries.push(Entry {
                        unix_seconds: entry.unix_seconds,
                        mintfixed_version: entry.mintfixed_version,
                        changes,
                        changed_keys: Vec::new(),
                    });
                }
            }
            previous = Some(mods);
        }
        return Ok(history);
    }
    let mut history: History = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if history.schema == 2 {
        // Previous history has no complete configured membership or installed Lua digests.
        // Preserve the events, but do not infer classifications or script updates retroactively.
        history.schema = SCHEMA;
        history.baseline = None;
        history.context = None;
    }
    if history.schema == 3 {
        // Preserve older records. The next verified install establishes reversal data.
        history.schema = SCHEMA;
    }
    if history.schema != SCHEMA {
        return Err("Unsupported installation history schema".into());
    }
    Ok(history)
}

pub(crate) fn load(dir: &Path) -> Result<Vec<Entry>, String> {
    Ok(read_history(dir)?.entries)
}

/// Derived from the bounded history, not a second persistent tracking file.
#[derive(Default)]
pub(crate) struct RecentChanges {
    by_key: HashMap<String, usize>,
    by_id: HashMap<String, usize>,
}

impl RecentChanges {
    pub(crate) fn rank(&self, id: &str, spec: &str) -> Option<usize> {
        self.by_id
            .get(id)
            .copied()
            .max(self.by_key.get(&config_key(spec)).copied())
    }
}

fn recent_from_entries(entries: &[Entry]) -> RecentChanges {
    let mut recent = RecentChanges::default();
    for (index, entry) in entries.iter().enumerate() {
        // Index rather than timestamp also orders installations in the same second.
        for key in &entry.changed_keys {
            recent.by_key.insert(key.clone(), index);
        }
        for change in &entry.changes {
            // Old entries have no hashed identities. Exact stable action IDs and
            // mod.io URLs are recoverable; never guess local files by basename.
            let mut remember = |label: &str| {
                if entry.changed_keys.is_empty() && modio_identity(label).is_some() {
                    recent.by_key.insert(config_key(label), index);
                }
            };
            match change {
                Change::Added(name)
                | Change::Removed(name)
                | Change::Enabled(name)
                | Change::Disabled(name)
                | Change::AddedToList(name)
                | Change::RemovedFromList(name)
                | Change::Reordered { name, .. } => remember(name),
                Change::Updated { before, after } => {
                    remember(before);
                    remember(after);
                }
                Change::GroupReport { affected_keys, .. } => {
                    for key in affected_keys {
                        recent.by_key.insert(key.clone(), index);
                    }
                }
                Change::Reversible(action) => {
                    for key in &action.affected_keys {
                        recent.by_key.insert(key.clone(), index);
                    }
                    if let Some(id) = action.changed_id() {
                        recent.by_id.insert(id.to_owned(), index);
                    }
                }
                _ => {}
            }
        }
    }
    recent
}

pub(crate) fn recent_changes(dir: &Path) -> Result<RecentChanges, String> {
    Ok(recent_from_entries(&read_history(dir)?.entries))
}

// Pass None for a verified installation while recording is disabled. Break the
// comparison chain so re-enabling does not attribute unrecorded changes to a
// later installation. Never record the disabled selection itself.
pub(super) fn record_with_context(
    dir: &Path,
    selection: Option<(&str, Vec<SelectedMod>)>,
    context: Option<Context>,
) -> Result<(), String> {
    if selection.is_none() && !dir.join(FILE_NAME).exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(LOCK_NAME))
        .map_err(|error| error.to_string())?;
    // Independent lock file survives atomic JSON replacement.
    lock.try_lock().map_err(|error| error.to_string())?;
    let mut history = read_history(dir)?;
    match selection {
        Some((version, mods)) => {
            if history.baseline.as_ref() == Some(&mods) && history.context == context {
                return Ok(());
            }
            if let Some(before) = history.baseline.as_deref() {
                let mut changes = contextual_differences(
                    before,
                    &mods,
                    history.context.as_ref(),
                    context.as_ref(),
                );
                reversal::enrich(
                    &mut changes,
                    before,
                    &mods,
                    history.context.as_ref(),
                    context.as_ref(),
                );
                if !changes.is_empty() {
                    history.entries.push(Entry {
                        unix_seconds: SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        mintfixed_version: version.to_owned(),
                        changes,
                        changed_keys: changed_selection_keys(before, &mods),
                    });
                }
            }
            history.baseline = Some(mods);
            history.context = context;
        }
        None => {
            let had_context = history.context.take().is_some();
            if history.baseline.take().is_none() && !had_context {
                return Ok(());
            }
        }
    }
    if history.entries.len() > MAX_ENTRIES {
        history.entries.drain(..history.entries.len() - MAX_ENTRIES);
    }
    let bytes = loop {
        let bytes = serde_json::to_vec_pretty(&history).map_err(|error| error.to_string())?;
        if bytes.len() <= MAX_BYTES {
            break bytes;
        }
        if history.entries.len() <= 1 {
            return Err(
                "Installation history baseline or latest changes exceed storage limit".into(),
            );
        }
        history.entries.remove(0);
    };
    write_history_bytes(dir, &bytes)
}

/// The size check and the write use the same serialized bytes.
fn write_history_bytes(dir: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())?;
    file.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    file.persist(dir.join(FILE_NAME))
        .map_err(|error| error.error.to_string())?;
    Ok(())
}

// Reversal data is local only. Do not retain URL credentials or query tokens.
// Local file paths are required to restore a removed local mod, but never displayed.
mod reversal {
    use super::*;
    use crate::state::{ModData_v0_1_0, ModOrGroup, State};
    use serde_json::Value;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub(super) struct Snapshot {
        profile: String,
        rows: Vec<Row>,
        lua: Vec<Row>,
        members: Vec<Member>,
        // Missing on old baselines: never interpret an unknown catalog as empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group_catalog: Option<Vec<SharedGroup>>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct SharedGroup {
        id: String,
        name: String,
        mods_digest: [u8; 32],
        members: Vec<SharedMember>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct SharedMember {
        id: String,
        key: String,
        label: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Row {
        id: String,
        label: String,
        // Missing for sources that may contain credentials. Keep their order anchors.
        value: Option<Value>,
        group_id: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Member {
        attachment: String,
        group: String,
        id: String,
        spec_key: String,
        label: String,
        group_label: String,
        enabled: bool,
        group_enabled: bool,
    }

    fn safe_spec(spec: &str) -> bool {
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

    fn row_id(value: &Value) -> Option<&str> {
        value.get("id")?.as_str()
    }

    fn row_spec(value: &Value) -> Option<&str> {
        value.get("spec")?.get("url")?.as_str()
    }

    fn row(value: Value, lua: bool) -> Option<Row> {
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

    fn group_mods_digest(group: &crate::state::ModGroup) -> Result<[u8; 32], String> {
        let bytes = serde_json::to_vec(&group.mods).map_err(|error| error.to_string())?;
        Ok(Sha256::digest(bytes).into())
    }

    fn validate_group_digest(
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
            return Err(
                "Shared group configuration changed; revert the attachment manually".into(),
            );
        }
        Ok(())
    }

    impl Snapshot {
        pub(super) fn capture(state: &State) -> Option<Self> {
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

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum Scope {
        Profile(String),
        Lua,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Target {
        scope: Scope,
        id: String,
        group_id: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Position {
        previous: Option<String>,
        next: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum Edit {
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
        Profile {
            before: String,
            after: String,
        },
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub(crate) struct RevertAction {
        pub(crate) summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) reverted_at: Option<u64>,
        // None for old records and non-group changes; Some for a recorded group toggle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) affected_mods: Option<Vec<String>>,
        // Group member identities for Last changed, even when a selection delta
        // cannot be attributed uniquely to this group.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub(super) affected_keys: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group_digest: Option<[u8; 32]>,
        edit: Edit,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Added,
        Removed,
        Enabled,
        Disabled,
        Updated,
        Reordered,
        Profile,
    }

    struct Candidate {
        kind: Kind,
        aliases: Vec<String>,
        action: RevertAction,
    }

    fn position(ids: &[String], index: usize) -> Position {
        Position {
            previous: index.checked_sub(1).map(|i| ids[i].clone()),
            next: ids.get(index + 1).cloned(),
        }
    }

    fn aliases(row: &Row, selected: &[SelectedMod]) -> Vec<String> {
        let mut result = vec![row.label.clone()];
        if let Some(spec) = row.value.as_ref().and_then(row_spec) {
            let key = config_key(spec);
            for item in selected.iter().filter(|item| item.config_key == key) {
                if !result.contains(&item.label) {
                    result.push(item.label.clone());
                }
            }
        }
        result
    }

    fn candidate(kind: Kind, aliases: Vec<String>, summary: String, edit: Edit) -> Candidate {
        Candidate {
            kind,
            aliases,
            action: RevertAction {
                summary,
                edit,
                reverted_at: None,
                affected_mods: None,
                affected_keys: Vec::new(),
                group_digest: None,
            },
        }
    }

    fn field(value: &Value, name: &str) -> Value {
        // priority is omitted from serialization at zero; enabled can default true.
        value.get(name).cloned().unwrap_or_else(|| match name {
            "priority" => Value::from(0),
            "enabled" => Value::from(true),
            _ => Value::Null,
        })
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

    fn modio_pin(value: &str) -> bool {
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

    fn list_changes(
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
                        aliases(old, old_selected),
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
            let mut names = aliases(old, old_selected);
            for name in aliases(new, new_selected) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            let identity = row_spec(new_value).map(config_key);
            let same_spec = row_spec(old_value) == row_spec(new_value);
            for name in ["enabled", "priority", "spec"] {
                if name != "spec" && !same_spec {
                    continue;
                }
                if name == "spec"
                    && (row_spec(old_value).is_none() || row_spec(new_value).is_none())
                {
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
                    names.clone(),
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
                        names,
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
                    aliases(new, new_selected),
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
                        aliases(&after[to], new_selected),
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

    fn matches_change(candidate: &Candidate, change: &Change) -> bool {
        let (kind, name) = match change {
            Change::Added(name) | Change::AddedToList(name) => (Kind::Added, Some(name)),
            Change::Removed(name) | Change::RemovedFromList(name) => (Kind::Removed, Some(name)),
            Change::Enabled(name) => (Kind::Enabled, Some(name)),
            Change::Disabled(name) => (Kind::Disabled, Some(name)),
            Change::Updated { after, .. } => (Kind::Updated, Some(after)),
            Change::Reordered { name, .. } => (Kind::Reordered, Some(name)),
            Change::ProfileSwitched => (Kind::Profile, None),
            Change::BitfixChanged(_) | Change::GroupReport { .. } => return false,
            Change::Reversible(_) => return false,
        };
        candidate.kind == kind && name.is_none_or(|name| candidate.aliases.contains(name))
    }

    // The configuration snapshot determines membership details. Installed
    // selection identities are used only to decide whether to hide a duplicate
    // diagnostic row; they may differ for local sources or simultaneous edits.
    fn affected_attachment_members(
        snapshot: &Snapshot,
        attachment: &str,
        group: &str,
    ) -> (Vec<String>, Vec<String>) {
        snapshot
            .members
            .iter()
            .filter(|member| {
                member.attachment == attachment
                    && member.group == group
                    && member.enabled
                    && member.group_enabled
            })
            .map(|member| (member.label.clone(), member.spec_key.clone()))
            .unzip()
    }

    // Attaching/detaching a group changes its configured membership even for
    // disabled entries. Do not describe those entries as installed mods.
    fn attachment_members(
        snapshot: &Snapshot,
        attachment: &str,
        group: &str,
    ) -> (Vec<String>, Vec<String>) {
        snapshot
            .members
            .iter()
            .filter(|member| member.attachment == attachment && member.group == group)
            .map(|member| {
                let label = if member.enabled && member.group_enabled {
                    member.label.clone()
                } else {
                    format!("{} (disabled)", member.label)
                };
                (label, member.spec_key.clone())
            })
            .unzip()
    }

    // A row may be removed only if every actual diagnostic with this kind and
    // label is covered. Unchanged sources never enter the evidence set. If an
    // independent edit has the same label, preserve all ambiguous rows. The
    // count guard also prevents removal after another candidate consumed a row.
    fn suppress_group_diagnostics(
        changes: &mut Vec<Change>,
        evidence: &[SourcedChange],
        covered: impl Fn(&Change, &str) -> bool,
    ) {
        fn diagnostic_key(change: &Change) -> Option<(std::mem::Discriminant<Change>, String)> {
            let label = match change {
                Change::Added(name)
                | Change::Removed(name)
                | Change::AddedToList(name)
                | Change::RemovedFromList(name)
                | Change::Enabled(name)
                | Change::Disabled(name) => name,
                _ => return None,
            };
            Some((std::mem::discriminant(change), label.clone()))
        }
        let mut totals = HashMap::<_, (usize, usize)>::new();
        for (change, source) in evidence {
            if let Some(key) = diagnostic_key(change) {
                let counts = totals.entry(key).or_default();
                counts.0 += 1;
                if source
                    .as_ref()
                    .is_some_and(|(lua, key)| !*lua && covered(change, key))
                {
                    counts.1 += 1;
                }
            }
        }
        let mut remaining = HashMap::<_, usize>::new();
        for change in changes.iter() {
            if let Some(key) = diagnostic_key(change) {
                *remaining.entry(key).or_default() += 1;
            }
        }
        changes.retain(|change| {
            let Some(key) = diagnostic_key(change) else {
                return true;
            };
            !totals.get(&key).is_some_and(|&(total, covered)| {
                total == covered && remaining.get(&key) == Some(&total)
            })
        });
    }

    fn coalesce_group_toggles(
        changes: &mut Vec<Change>,
        before: &[SelectedMod],
        after: &[SelectedMod],
        a: &Snapshot,
        b: &Snapshot,
        candidates: &mut [Candidate],
        evidence: &[SourcedChange],
    ) {
        use std::collections::HashSet;
        let same_member = |x: &Member, y: &Member| {
            x.attachment == y.attachment
                && x.group == y.group
                && x.id == y.id
                && x.spec_key == y.spec_key
        };
        // Use the enabled side of the historical attachment, independently of
        // the conservative suppression checks below. Already disabled members
        // are excluded; overlapping individual changes remain separate.
        for candidate in candidates.iter_mut() {
            if let Edit::Field {
                target,
                field,
                after,
                ..
            } = &candidate.action.edit
                && field == "enabled"
                && let Some(group) = target.group_id.as_deref()
                && let Some(enabled) = after.as_bool()
            {
                let (names, keys) =
                    affected_attachment_members(if enabled { b } else { a }, &target.id, group);
                candidate.action.affected_mods = Some(names);
                candidate.action.affected_keys = keys;
            }
        }
        let mut deltas: HashMap<&str, (usize, usize)> = HashMap::new();
        let mut blocked = HashSet::new();
        for old in &a.members {
            let mut matching = b.members.iter().filter(|new| same_member(old, new));
            let Some(new) = matching.next() else {
                blocked.insert(old.spec_key.as_str());
                continue;
            };
            if matching.next().is_some() || old.enabled != new.enabled {
                blocked.insert(old.spec_key.as_str());
                continue;
            }
            if old.group_enabled == new.group_enabled || !old.enabled {
                continue;
            }
            let group_action = candidates.iter().any(|c| matches!(
                &c.action.edit,
                Edit::Field { target, field, before, after, .. }
                    if target.id == old.attachment && target.group_id.as_ref() == Some(&old.group)
                    && field == "enabled" && before.as_bool() == Some(old.group_enabled)
                    && after.as_bool() == Some(new.group_enabled)
            ));
            if !group_action {
                blocked.insert(old.spec_key.as_str());
                continue;
            }
            let delta = deltas.entry(old.spec_key.as_str()).or_default();
            if new.group_enabled {
                delta.1 += 1;
            } else {
                delta.0 += 1;
            }
        }
        for new in &b.members {
            if a.members.iter().filter(|old| same_member(old, new)).count() != 1 {
                blocked.insert(new.spec_key.as_str());
            }
        }
        // An independent standalone edit of the same source must remain visible.
        let standalone = |snapshot: &Snapshot, key: &str| {
            let mut rows = snapshot
                .rows
                .iter()
                .filter_map(|row| {
                    let value = row.value.as_ref()?;
                    (config_key(row_spec(value)?) == key)
                        .then(|| (row.id.clone(), field(value, "enabled")))
                })
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            rows
        };
        let mut suppressed = HashMap::new();
        for (key, (removed, added)) in deltas {
            if blocked.contains(key)
                || (removed > 0 && added > 0)
                || standalone(a, key) != standalone(b, key)
            {
                continue;
            }
            let old_count = before
                .iter()
                .filter(|m| !m.lua && m.config_key == key)
                .count();
            let new_count = after
                .iter()
                .filter(|m| !m.lua && m.config_key == key)
                .count();
            let direction = if removed > 0 && old_count.checked_sub(new_count) == Some(removed) {
                Some(false)
            } else if added > 0 && new_count.checked_sub(old_count) == Some(added) {
                Some(true)
            } else {
                None
            };
            if let Some(direction) = direction {
                suppressed.insert(key, direction);
            }
        }
        if !suppressed.is_empty() {
            suppress_group_diagnostics(changes, evidence, |change, key| match change {
                Change::Enabled(_) => suppressed.get(key) == Some(&true),
                Change::Disabled(_) => suppressed.get(key) == Some(&false),
                _ => false,
            });
        }
    }

    pub(super) fn enrich(
        changes: &mut Vec<Change>,
        before: &[SelectedMod],
        after: &[SelectedMod],
        old: Option<&Context>,
        new: Option<&Context>,
    ) {
        let Some((old, new)) = old.zip(new) else {
            return;
        };
        let Some((a, b)) = old.reversal.as_ref().zip(new.reversal.as_ref()) else {
            return;
        };
        let mut candidates = Vec::new();
        if a.profile == b.profile {
            list_changes(
                Scope::Profile(b.profile.clone()),
                &a.rows,
                &b.rows,
                before,
                after,
                &mut candidates,
            );
            for member in &b.members {
                if let Some(previous) = a.members.iter().find(|m| {
                    m.attachment == member.attachment
                        && m.group == member.group
                        && m.id == member.id
                        && m.spec_key == member.spec_key
                }) && previous.group_enabled
                    && member.group_enabled
                    && previous.enabled != member.enabled
                {
                    let kind = if member.enabled {
                        Kind::Enabled
                    } else {
                        Kind::Disabled
                    };
                    let mut names = vec![member.label.clone()];
                    for selected in before
                        .iter()
                        .chain(after)
                        .filter(|m| m.config_key == member.spec_key)
                    {
                        if !names.contains(&selected.label) {
                            names.push(selected.label.clone());
                        }
                    }
                    candidates.push(candidate(
                        kind,
                        names,
                        format!(
                            "{}: {} (group {})",
                            if member.enabled {
                                "Enabled"
                            } else {
                                "Disabled"
                            },
                            member.label,
                            member.group_label
                        ),
                        Edit::Member {
                            profile: b.profile.clone(),
                            before: Box::new(previous.clone()),
                            after: Box::new(member.clone()),
                        },
                    ));
                }
            }
        } else {
            candidates.push(candidate(
                Kind::Profile,
                vec![],
                "Active profile changed".into(),
                Edit::Profile {
                    before: a.profile.clone(),
                    after: b.profile.clone(),
                },
            ));
        }
        list_changes(Scope::Lua, &a.lua, &b.lua, before, after, &mut candidates);
        let evidence = if a.profile == b.profile {
            sourced_differences(before, after, Some(old), Some(new))
        } else {
            Vec::new()
        };
        if a.profile == b.profile {
            coalesce_group_toggles(changes, before, after, a, b, &mut candidates, &evidence);
        }
        // Replace informational rows only when correspondence is unambiguous. Other
        // configuration changes (e.g. priority on a disabled mod) get their own row.
        let mut matched = std::collections::HashSet::new();
        for (i, change) in changes.iter().enumerate() {
            let matching: Vec<_> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| matches_change(c, change))
                .map(|(i, _)| i)
                .collect();
            if matching.len() == 1
                && changes
                    .iter()
                    .filter(|ch| matches_change(&candidates[matching[0]], ch))
                    .count()
                    == 1
            {
                matched.insert(i);
            }
        }
        let mut index = 0;
        changes.retain(|_| {
            let keep = !matched.contains(&index);
            index += 1;
            keep
        });
        // All actions carry exact IDs, not label-based targets. Ambiguous diagnostic
        // matches stay visible; their separately labeled actions remain safe.
        changes.extend(
            candidates
                .into_iter()
                .map(|c| Change::Reversible(Box::new(c.action))),
        );
        group_structure_changes(changes, before, after, old, new, a, b, &evidence);
    }

    // Structural group changes are keyed by stable attachment/group/member IDs.
    // Never use a display label alone to decide which diagnostics can disappear.
    #[allow(clippy::too_many_arguments)]
    fn group_structure_changes(
        changes: &mut Vec<Change>,
        before: &[SelectedMod],
        after: &[SelectedMod],
        old: &Context,
        new: &Context,
        a: &Snapshot,
        b: &Snapshot,
        evidence: &[SourcedChange],
    ) {
        use std::collections::{BTreeMap, BTreeSet};
        // A report may cover an entire shared group (including unattached members),
        // or a single attachment in the active profile. Keep those scopes separate.
        let mut events = Vec::<Change>::new();
        let mut shared_events = BTreeMap::<String, usize>::new();
        let mut shared_removed = BTreeSet::<String>::new();
        let mut shared_member_deltas = BTreeSet::<(String, String, String, bool)>::new();
        if let Some((old_catalog, new_catalog)) =
            a.group_catalog.as_ref().zip(b.group_catalog.as_ref())
        {
            for previous in old_catalog {
                if old_catalog.iter().filter(|g| g.id == previous.id).count() != 1 {
                    continue;
                }
                let mut matches = new_catalog.iter().filter(|g| g.id == previous.id);
                let current = matches.next();
                if matches.next().is_some() {
                    continue;
                }
                let mut details = Vec::new();
                let mut keys = BTreeSet::new();
                let summary = if let Some(current) = current {
                    // A change of source under the same ID counts as removing the old
                    // source and adding the new source. Reordering alone is not membership.
                    for (left, right, added) in [
                        (&previous.members, &current.members, false),
                        (&current.members, &previous.members, true),
                    ] {
                        for member in left {
                            if left.iter().filter(|m| m.id == member.id).count() != 1
                                || right.iter().filter(|m| m.id == member.id).count() > 1
                                || right
                                    .iter()
                                    .any(|m| m.id == member.id && m.key == member.key)
                            {
                                continue;
                            }
                            details.push(format!(
                                "{}: {}",
                                if added { "Added" } else { "Removed" },
                                member.label
                            ));
                            keys.insert(member.key.clone());
                            shared_member_deltas.insert((
                                previous.id.clone(),
                                member.id.clone(),
                                member.key.clone(),
                                added,
                            ));
                        }
                    }
                    format!("Updated: Group: {}", current.name)
                } else {
                    shared_removed.insert(previous.id.clone());
                    for member in &previous.members {
                        details.push(member.label.clone());
                        keys.insert(member.key.clone());
                    }
                    format!("Deleted: Group: {}", previous.name)
                };
                if current.is_none() || !details.is_empty() {
                    shared_events.insert(previous.id.clone(), events.len());
                    events.push(Change::GroupReport {
                        summary,
                        affected_mods: details,
                        affected_keys: keys.into_iter().collect(),
                    });
                }
            }
        }
        // Profile switching does not imply attaching or removing groups. Shared
        // definitions can still have changed between the two verified installations.
        if a.profile != b.profile {
            changes.extend(events);
            return;
        }
        let mut attachments = BTreeMap::<(String, String, bool), usize>::new();
        for (left, right, added) in [(&a.rows, &b.rows, false), (&b.rows, &a.rows, true)] {
            let ids = left.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
            for (index, row) in left.iter().enumerate() {
                let Some(group_id) = &row.group_id else {
                    continue;
                };
                if left.iter().filter(|r| r.id == row.id).count() != 1
                    || right.iter().filter(|r| r.id == row.id).count() > 1
                    || right
                        .iter()
                        .any(|r| r.id == row.id && r.group_id.as_ref() == Some(group_id))
                {
                    continue;
                }
                // A shared deletion gets a single report, not another detach row.
                if !added && shared_removed.contains(group_id) {
                    continue;
                }
                let summary = format!("{}: {}", if added { "Added" } else { "Removed" }, row.label);
                // Guard the full shared mod configuration, not just its name or
                // visible members. A renamed group still has the same stable ID.
                let find_digest = |snapshot: &Snapshot| -> Option<[u8; 32]> {
                    let mut groups = snapshot
                        .group_catalog
                        .as_ref()?
                        .iter()
                        .filter(|g| &g.id == group_id);
                    let digest = groups.next()?.mods_digest;
                    groups.next().is_none().then_some(digest)
                };
                let digest =
                    find_digest(b).filter(|digest| added || find_digest(a) == Some(*digest));
                let target = Target {
                    scope: Scope::Profile(b.profile.clone()),
                    id: row.id.clone(),
                    group_id: Some(group_id.clone()),
                };
                // The attachment existed on this side of the historical change.
                // Capture all configured members, including disabled ones, even if
                // the installed selection contains ambiguous or differently resolved sources.
                let (affected_mods, affected_keys) =
                    attachment_members(if added { b } else { a }, &row.id, group_id);
                let change = if let Some(value) = &row.value
                    && let Some(digest) = digest
                    && !right.iter().any(|r| r.id == row.id)
                {
                    let edit = if added {
                        Edit::Delete {
                            target,
                            expected: value.clone(),
                        }
                    } else {
                        Edit::Restore {
                            target,
                            value: value.clone(),
                            position: position(&ids, index),
                        }
                    };
                    let mut action = candidate(
                        if added { Kind::Added } else { Kind::Removed },
                        vec![],
                        summary,
                        edit,
                    )
                    .action;
                    action.affected_mods = Some(affected_mods);
                    action.affected_keys = affected_keys;
                    action.group_digest = Some(digest);
                    Change::Reversible(Box::new(action))
                } else {
                    Change::GroupReport {
                        summary,
                        affected_mods,
                        affected_keys,
                    }
                };
                attachments.insert((row.id.clone(), group_id.clone(), added), events.len());
                events.push(change);
            }
        }
        // A structural edit changes configured occurrences even if the resolved
        // file was already installed through another group (or remains disabled).
        // Separately verify effective selection changes before folding them.
        let same_member = |x: &Member, y: &Member| {
            x.attachment == y.attachment
                && x.group == y.group
                && x.id == y.id
                && x.spec_key == y.spec_key
        };
        let mut effects = Vec::<(&Member, bool)>::new();
        let mut blocked = BTreeSet::new();
        for (left, right, added) in [
            (&a.members, &b.members, false),
            (&b.members, &a.members, true),
        ] {
            for member in left {
                let mut matching = right.iter().filter(|m| same_member(m, member));
                if let Some(other) = matching.next() {
                    if matching.next().is_some()
                        || other.enabled != member.enabled
                        || other.group_enabled != member.group_enabled
                    {
                        blocked.insert(member.spec_key.clone());
                    }
                    continue;
                }
                if left.iter().filter(|m| same_member(m, member)).count() != 1 {
                    blocked.insert(member.spec_key.clone());
                    continue;
                }
                let attachment = attachments
                    .get(&(member.attachment.clone(), member.group.clone(), added))
                    .copied();
                let shared = if (!added && shared_removed.contains(&member.group))
                    || shared_member_deltas.contains(&(
                        member.group.clone(),
                        member.id.clone(),
                        member.spec_key.clone(),
                        added,
                    )) {
                    shared_events.get(&member.group).copied()
                } else {
                    None
                };
                // An attachment takes precedence over a simultaneous membership edit.
                if attachment.or(shared).is_some() {
                    effects.push((member, added));
                } else {
                    blocked.insert(member.spec_key.clone());
                }
            }
        }
        let standalone = |snapshot: &Snapshot, key: &str| {
            let mut rows = snapshot
                .rows
                .iter()
                .filter_map(|row| {
                    let value = row.value.as_ref()?;
                    (config_key(row_spec(value)?) == key).then(|| (row.id.clone(), value.clone()))
                })
                .collect::<Vec<_>>();
            rows.sort_by(|x, y| x.0.cmp(&y.0));
            rows
        };
        let mut deltas = BTreeMap::<String, (usize, usize, usize, usize)>::new();
        for (member, added) in &effects {
            let d = deltas.entry(member.spec_key.clone()).or_default();
            let enabled = member.enabled && member.group_enabled;
            if *added {
                d.1 += 1;
                d.3 += if enabled { 1 } else { 0 };
            } else {
                d.0 += 1;
                d.2 += if enabled { 1 } else { 0 };
            }
        }
        let mut confirmed_membership = BTreeMap::<String, bool>::new();
        let mut confirmed_selection = BTreeMap::<String, bool>::new();
        for (key, (removed, added, disabled, enabled)) in deltas {
            if blocked.contains(&key)
                || (removed > 0 && added > 0)
                || standalone(a, &key) != standalone(b, &key)
            {
                continue;
            }
            let old_count = before
                .iter()
                .filter(|m| !m.lua && m.config_key == key)
                .count();
            let new_count = after
                .iter()
                .filter(|m| !m.lua && m.config_key == key)
                .count();
            let old_config = old
                .configured
                .iter()
                .filter(|m| !m.lua && m.key == key)
                .count();
            let new_config = new
                .configured
                .iter()
                .filter(|m| !m.lua && m.key == key)
                .count();
            if removed > 0
                && old_config.checked_sub(new_config) == Some(removed)
                && old_count
                    .checked_sub(new_count)
                    .is_some_and(|count| count <= disabled)
            {
                if old_count.checked_sub(new_count) == Some(disabled) {
                    confirmed_selection.insert(key.clone(), false);
                }
                confirmed_membership.insert(key, false);
            } else if added > 0
                && new_config.checked_sub(old_config) == Some(added)
                && new_count
                    .checked_sub(old_count)
                    .is_some_and(|count| count <= enabled)
            {
                if new_count.checked_sub(old_count) == Some(enabled) {
                    confirmed_selection.insert(key.clone(), true);
                }
                confirmed_membership.insert(key, true);
            }
        }
        if !confirmed_membership.is_empty() {
            suppress_group_diagnostics(changes, evidence, |change, key| match change {
                // AddedToList/RemovedFromList already consume exact configured
                // occurrence deltas in sourced_differences. They do not require
                // a corresponding increase/decrease in deduplicated PAK count.
                Change::AddedToList(_) => confirmed_membership.get(key) == Some(&true),
                Change::RemovedFromList(_) => confirmed_membership.get(key) == Some(&false),
                Change::Added(_) | Change::Enabled(_) => {
                    confirmed_selection.get(key) == Some(&true)
                }
                Change::Removed(_) | Change::Disabled(_) => {
                    confirmed_selection.get(key) == Some(&false)
                }
                _ => false,
            });
        }
        changes.extend(events);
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

    fn current_rows(data: &ModData_v0_1_0, scope: &Scope) -> Result<Vec<Value>, String> {
        let value = match scope {
            Scope::Lua => serde_json::to_value(&data.bitfix_scripts),
            Scope::Profile(id) => {
                serde_json::to_value(&data.profiles[&profile_name(data, id)?].mods)
            }
        }
        .map_err(|error| error.to_string())?;
        match value {
            Value::Array(rows) => Ok(rows),
            _ => Err("Invalid mod list".into()),
        }
    }

    fn set_rows(data: &mut ModData_v0_1_0, scope: &Scope, rows: Vec<Value>) -> Result<(), String> {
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
                    .mods =
                    serde_json::from_value(Value::Array(rows)).map_err(|e| e.to_string())?;
                data.validate_profile_references(&name)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn apply_edit(data: &mut ModData_v0_1_0, edit: &Edit) -> Result<(), String> {
        let target = match edit {
            Edit::Profile { before, after } => {
                if data.active_profile != profile_name(data, after)? {
                    return Err("Active profile changed again".into());
                }
                let name = profile_name(data, before)?;
                data.validate_profile_references(&name)
                    .map_err(|e| e.to_string())?;
                data.active_profile = name;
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
                let mut attachments = profile.mods.iter_mut().filter(|item| matches!(&**item, ModOrGroup::Group { id, .. } if id == &after.attachment));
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
                    if let Some(overrides) =
                        value.get("member_overrides").and_then(Value::as_object)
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
        pub(super) fn changed_id(&self) -> Option<&str> {
            match &self.edit {
                Edit::Field { target, .. }
                | Edit::Restore { target, .. }
                | Edit::Delete { target, .. }
                | Edit::Move { target, .. } => Some(&target.id),
                Edit::Member { after, .. } => Some(&after.id),
                Edit::Profile { .. } => None,
            }
        }

        pub(crate) fn apply(&self, state: &mut State) -> Result<(), String> {
            if self.reverted_at.is_some() {
                return Err("This change has already been reverted".into());
            }
            if let Edit::Field {
                expected_version: Some(version),
                spec_key: Some(key),
                ..
            } = &self.edit
            {
                let history = read_history(&state.dirs.data_dir)?;
                let matching: Vec<_> = history
                    .baseline
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .filter(|m| &m.config_key == key)
                    .collect();
                if matching.len() != 1 || &matching[0].version != version {
                    return Err("Installed version changed again or is ambiguous".into());
                }
            }
            if let Some(expected) = &self.group_digest {
                let target = match &self.edit {
                    Edit::Restore { target, .. } | Edit::Delete { target, .. } => target,
                    _ => return Err("Invalid group restoration data".into()),
                };
                validate_group_digest(&state.mod_data, target, expected)?;
            }
            let restore_spec = match &self.edit {
                Edit::Restore { value, .. } => row_spec(value),
                Edit::Field { field, before, .. } if field == "spec" => {
                    before.get("url").and_then(Value::as_str)
                }
                _ => None,
            };
            if let Some(spec) = restore_spec
                && !spec.contains("://")
                && !Path::new(spec).is_file()
            {
                return Err("Original local source file is missing; restore it first".into());
            }
            let mut data = (**state.mod_data).clone();
            apply_edit(&mut data, &self.edit)?;
            let previous = std::mem::replace(&mut **state.mod_data, data);
            if let Err(error) = state.mod_data.save() {
                **state.mod_data = previous;
                return Err(error.to_string());
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::providers::ModSpecification;
        use crate::state::ModConfig;

        fn mod_config(id: &str, spec: &str, enabled: bool) -> ModConfig {
            ModConfig {
                id: id.into(),
                spec: ModSpecification::new(spec.into()),
                description: None,
                required: false,
                member_id: None,
                enabled,
                priority: 0,
            }
        }

        fn fixture() -> (ModData_v0_1_0, Scope) {
            let mut data = ModData_v0_1_0::default();
            let profile = data.profiles.get_mut("default").unwrap();
            profile.mods = vec![
                ModOrGroup::Individual(mod_config("a", "a.pak", true)),
                ModOrGroup::Individual(mod_config("b", "b.pak", true)),
            ];
            let scope = Scope::Profile(profile.id.clone());
            (data, scope)
        }

        #[test]
        fn revert_one_toggle_preserves_other_edits_and_rejects_repeat() {
            let (mut data, scope) = fixture();
            let edit = Edit::Field {
                target: Target {
                    scope: scope.clone(),
                    id: "a".into(),
                    group_id: None,
                },
                field: "enabled".into(),
                before: Value::from(false),
                after: Value::from(true),
                spec_key: Some(config_key("a.pak")),
                expected_version: None,
            };
            let mut rows = current_rows(&data, &scope).unwrap();
            rows[1]["priority"] = Value::from(12);
            set_rows(&mut data, &scope, rows).unwrap();
            apply_edit(&mut data, &edit).unwrap();
            let rows = current_rows(&data, &scope).unwrap();
            assert_eq!(field(&rows[0], "enabled"), Value::from(false));
            assert_eq!(field(&rows[1], "priority"), Value::from(12));
            assert!(apply_edit(&mut data, &edit).is_err());
        }

        #[test]
        fn restore_removed_entry_and_reject_duplicate() {
            let (mut data, scope) = fixture();
            let mut rows = current_rows(&data, &scope).unwrap();
            let removed = rows.remove(0);
            set_rows(&mut data, &scope, rows).unwrap();
            let edit = Edit::Restore {
                target: Target {
                    scope: scope.clone(),
                    id: "a".into(),
                    group_id: None,
                },
                value: removed,
                position: Position {
                    previous: None,
                    next: Some("b".into()),
                },
            };
            apply_edit(&mut data, &edit).unwrap();
            assert_eq!(row_id(&current_rows(&data, &scope).unwrap()[0]), Some("a"));
            assert!(apply_edit(&mut data, &edit).is_err());
        }

        #[test]
        fn undo_add_refuses_later_edit() {
            let (mut data, scope) = fixture();
            let mut rows = current_rows(&data, &scope).unwrap();
            let edit = Edit::Delete {
                target: Target {
                    scope: scope.clone(),
                    id: "a".into(),
                    group_id: None,
                },
                expected: rows[0].clone(),
            };
            rows[0]["priority"] = Value::from(1);
            set_rows(&mut data, &scope, rows).unwrap();
            assert!(apply_edit(&mut data, &edit).is_err());
        }

        #[test]
        fn lua_is_global_and_url_credentials_are_not_retained() {
            let (mut data, _) = fixture();
            data.bitfix_scripts
                .push(mod_config("lua", "fix.lua", false));
            let edit = Edit::Field {
                target: Target {
                    scope: Scope::Lua,
                    id: "lua".into(),
                    group_id: None,
                },
                field: "enabled".into(),
                before: Value::from(true),
                after: Value::from(false),
                spec_key: Some(config_key("fix.lua")),
                expected_version: None,
            };
            apply_edit(&mut data, &edit).unwrap();
            assert!(data.bitfix_scripts[0].enabled);
            assert!(!safe_spec("https://user:pass@example.com/fix.lua"));
            assert!(!safe_spec("https://example.com/fix.lua?token=secret"));
            assert!(modio_pin("https://mod.io/g/drg/m/a#12/34"));
        }

        #[test]
        fn generated_change_reverts_only_the_requested_toggle() {
            let (mut data, scope) = fixture();
            let before = current_rows(&data, &scope)
                .unwrap()
                .into_iter()
                .map(|value| row(value, false).unwrap())
                .collect::<Vec<_>>();
            let mut rows = current_rows(&data, &scope).unwrap();
            rows[0]["enabled"] = Value::from(false);
            rows[1]["priority"] = Value::from(5);
            set_rows(&mut data, &scope, rows).unwrap();
            let after = current_rows(&data, &scope)
                .unwrap()
                .into_iter()
                .map(|value| row(value, false).unwrap())
                .collect::<Vec<_>>();
            let mut actions = Vec::new();
            list_changes(scope.clone(), &before, &after, &[], &[], &mut actions);
            assert_eq!(actions.len(), 2);
            let action = &actions
                .iter()
                .find(|action| action.kind == Kind::Disabled)
                .unwrap()
                .action;
            let bytes = serde_json::to_vec(action).unwrap();
            let restored: RevertAction = serde_json::from_slice(&bytes).unwrap();
            apply_edit(&mut data, &restored.edit).unwrap();
            let rows = current_rows(&data, &scope).unwrap();
            assert_eq!(field(&rows[0], "enabled"), Value::from(true));
            assert_eq!(field(&rows[1], "priority"), Value::from(5));
        }

        #[test]
        fn known_modio_update_can_be_pinned_to_the_old_file() {
            let (data, scope) = fixture();
            let mut values = current_rows(&data, &scope).unwrap();
            let spec = "https://mod.io/g/drg/m/a#12";
            values[0]["spec"]["url"] = Value::from(spec);
            let rows = values
                .into_iter()
                .map(|value| row(value, false).unwrap())
                .collect::<Vec<_>>();
            let before = [SelectedMod::new(
                spec,
                Some("https://mod.io/g/drg/m/a#12/1"),
                None,
            )];
            let after = [SelectedMod::new(
                spec,
                Some("https://mod.io/g/drg/m/a#12/2"),
                None,
            )];
            let mut actions = Vec::new();
            list_changes(scope, &rows, &rows, &before, &after, &mut actions);
            assert_eq!(actions.len(), 1);
            let Edit::Field {
                before,
                expected_version,
                ..
            } = &actions[0].action.edit
            else {
                panic!("expected a pin change")
            };
            assert_eq!(before["url"], Value::from("https://mod.io/g/drg/m/a#12/1"));
            assert_eq!(expected_version.as_deref(), Some(after[0].version.as_str()));
        }

        #[test]
        fn reverted_status_round_trips_and_marks_only_the_selected_occurrence() {
            let (data, scope) = fixture();
            let edit = Edit::Field {
                target: Target {
                    scope,
                    id: "a".into(),
                    group_id: None,
                },
                field: "enabled".into(),
                before: Value::from(false),
                after: Value::from(true),
                spec_key: Some(config_key("a.pak")),
                expected_version: None,
            };
            let action = RevertAction {
                summary: "Enabled: a.pak".into(),
                edit,
                reverted_at: None,
                affected_mods: None,
                affected_keys: Vec::new(),
                group_digest: None,
            };
            let mut history = History::default();
            for unix_seconds in [10, 20] {
                history.entries.push(Entry {
                    unix_seconds,
                    mintfixed_version: "test".into(),
                    changes: vec![Change::Reversible(Box::new(action.clone()))],
                    changed_keys: Vec::new(),
                });
            }
            // Old JSON has no status field, and remains readable.
            let old = serde_json::to_string(&history).unwrap();
            assert!(!old.contains("reverted_at"));
            assert!(mark_reverted(&mut history, (0, 0, 20), &action, 30).is_err());
            mark_reverted(&mut history, (1, 0, 20), &action, 30).unwrap();
            assert!(mark_reverted(&mut history, (1, 0, 20), &action, 31).is_err());
            let dir = tempfile::tempdir().unwrap();
            crate::state::config::write_atomic(&dir.path().join(FILE_NAME), &history).unwrap();
            let entries = load(dir.path()).unwrap();
            for (index, expected) in [(0, None), (1, Some(30))] {
                let Change::Reversible(action) = &entries[index].changes[0] else {
                    panic!("expected action")
                };
                assert_eq!(action.reverted_at, expected);
            }
            assert!(data.profiles["default"].mods.len() == 2);
        }

        #[test]
        fn group_toggle_coalesces_only_its_own_selection_changes() {
            let snapshot = |enabled| {
                let mut attachment = row(
                    serde_json::json!({
                        "id": "attachment", "group_name": "Test", "enabled": enabled
                    }),
                    false,
                )
                .unwrap();
                attachment.group_id = Some("group-id".into());
                Snapshot {
                    profile: "profile".into(),
                    rows: vec![attachment],
                    lua: vec![],
                    group_catalog: None,
                    members: ["a.pak", "b.pak"]
                        .iter()
                        .map(|spec| Member {
                            attachment: "attachment".into(),
                            group: "group-id".into(),
                            id: (*spec).into(),
                            spec_key: config_key(spec),
                            label: (*spec).into(),
                            group_label: "Test".into(),
                            enabled: true,
                            group_enabled: enabled,
                        })
                        .collect(),
                }
            };
            let selected = vec![
                SelectedMod::new("a.pak", None, None),
                SelectedMod::new("b.pak", None, None),
            ];
            let context = |enabled| {
                let mut context = Context::new(
                    Some("profile"),
                    vec![
                        ConfiguredMod::new("a.pak", false),
                        ConfiguredMod::new("b.pak", false),
                    ],
                    false,
                );
                context.reversal = Some(snapshot(enabled));
                context
            };
            for enabled in [false, true] {
                let (before, after) = if enabled {
                    (&[][..], selected.as_slice())
                } else {
                    (selected.as_slice(), &[][..])
                };
                let old = context(!enabled);
                let new = context(enabled);
                let mut changes = contextual_differences(before, after, Some(&old), Some(&new));
                assert_eq!(changes.len(), 2);
                enrich(&mut changes, before, after, Some(&old), Some(&new));
                assert_eq!(changes.len(), 1);
                let Change::Reversible(action) = &changes[0] else {
                    panic!("expected group toggle")
                };
                assert_eq!(
                    action.summary,
                    if enabled {
                        "Enabled: Group: Test"
                    } else {
                        "Disabled: Group: Test"
                    }
                );
                assert_eq!(
                    action.affected_mods.as_deref(),
                    Some(&["a.pak".to_owned(), "b.pak".to_owned()][..])
                );
                let encoded = serde_json::to_value(action).unwrap();
                let restored: RevertAction = serde_json::from_value(encoded.clone()).unwrap();
                assert_eq!(&restored, action.as_ref());
                let mut legacy = encoded;
                legacy.as_object_mut().unwrap().remove("affected_mods");
                let legacy: RevertAction = serde_json::from_value(legacy).unwrap();
                assert!(legacy.affected_mods.is_none());
                assert_eq!(changed_selection_keys(before, after).len(), 2);
            }
            // A simultaneous independent member change must not be hidden.
            let old = context(true);
            let mut new = context(false);
            new.reversal.as_mut().unwrap().members[0].enabled = false;
            let mut changes = contextual_differences(&selected, &[], Some(&old), Some(&new));
            enrich(&mut changes, &selected, &[], Some(&old), Some(&new));
            assert!(changes.contains(&Change::Disabled("a.pak".into())));
            assert!(!changes.contains(&Change::Disabled("b.pak".into())));
            assert!(changes.iter().any(|change| matches!(change, Change::Reversible(action)
                if action.summary == "Disabled: Group: Test"
                    && action.affected_mods.as_deref() == Some(&["a.pak".to_owned(), "b.pak".to_owned()][..]))));
            let old = context(true);
            let new = context(false);
            // A retained unrelated source with the same basename is unchanged.
            let unrelated = SelectedMod::new("other/a.pak", None, None);
            let mut all = selected.clone();
            all.push(unrelated.clone());
            let mut changes = contextual_differences(
                &all,
                std::slice::from_ref(&unrelated),
                Some(&old),
                Some(&new),
            );
            enrich(
                &mut changes,
                &all,
                std::slice::from_ref(&unrelated),
                Some(&old),
                Some(&new),
            );
            assert!(
                matches!(changes.as_slice(), [Change::Reversible(action)] if action.summary == "Disabled: Group: Test")
            );
            // A simultaneous removal of that unrelated source remains visible.
            let mut changes = contextual_differences(&all, &[], Some(&old), Some(&new));
            enrich(&mut changes, &all, &[], Some(&old), Some(&new));
            assert!(changes.contains(&Change::Removed("a.pak".into())));
        }

        #[test]
        fn group_details_exclude_members_that_were_already_disabled() {
            let snapshot = |enabled| {
                let mut attachment = row(
                    serde_json::json!({
                        "id": "attachment", "group_name": "Test", "enabled": enabled
                    }),
                    false,
                )
                .unwrap();
                attachment.group_id = Some("group-id".into());
                Snapshot {
                    profile: "profile".into(),
                    rows: vec![attachment],
                    lua: vec![],
                    group_catalog: None,
                    members: [("a.pak", true), ("b.pak", false)]
                        .into_iter()
                        .map(|(spec, member_enabled)| Member {
                            attachment: "attachment".into(),
                            group: "group-id".into(),
                            id: spec.into(),
                            spec_key: config_key(spec),
                            label: spec.into(),
                            group_label: "Test".into(),
                            enabled: member_enabled,
                            group_enabled: enabled,
                        })
                        .collect(),
                }
            };
            let context = |enabled| {
                let mut context = Context::new(
                    Some("profile"),
                    vec![
                        ConfiguredMod::new("a.pak", false),
                        ConfiguredMod::new("b.pak", false),
                    ],
                    false,
                );
                context.reversal = Some(snapshot(enabled));
                context
            };
            let before = [SelectedMod::new("a.pak", None, None)];
            let old = context(true);
            let new = context(false);
            let mut changes = contextual_differences(&before, &[], Some(&old), Some(&new));
            enrich(&mut changes, &before, &[], Some(&old), Some(&new));
            let [Change::Reversible(action)] = changes.as_slice() else {
                panic!("expected one group change")
            };
            assert_eq!(
                action.affected_mods.as_deref(),
                Some(&["a.pak".to_owned()][..])
            );
            // The recency index still includes the affected mod even though its separate row is gone.
            let recent = recent_from_entries(&[Entry {
                unix_seconds: 1,
                mintfixed_version: "test".into(),
                changes,
                changed_keys: changed_selection_keys(&before, &[]),
            }]);
            assert_eq!(recent.rank("a", "a.pak"), Some(0));
            assert_eq!(recent.rank("b", "b.pak"), None);
        }

        #[test]
        fn group_attachment_reversal_checks_group_and_preserves_member_overrides() {
            let (mut data, scope) = fixture();
            let group = data.groups.get_mut("default").unwrap();
            let mut member = mod_config("member-row", "member.pak", true);
            member.member_id = Some("member-override".into());
            group.mods = vec![member];
            let digest = group_mods_digest(group).unwrap();
            let target = Target {
                scope: scope.clone(),
                id: "attachment".into(),
                group_id: Some(group.id.clone()),
            };
            let value = serde_json::json!({"id":"attachment", "group_name":"default", "enabled":true, "member_overrides":{"member-override":false}});
            let edit = Edit::Restore {
                target: target.clone(),
                value: value.clone(),
                position: Position {
                    previous: Some("b".into()),
                    next: None,
                },
            };
            validate_group_digest(&data, &target, &digest).unwrap();
            apply_edit(&mut data, &edit).unwrap();
            assert_eq!(current_rows(&data, &scope).unwrap()[2], value);
            assert!(apply_edit(&mut data, &edit).is_err());
            let remove = Edit::Delete {
                target: target.clone(),
                expected: value,
            };
            apply_edit(&mut data, &remove).unwrap();
            assert_eq!(current_rows(&data, &scope).unwrap().len(), 2);
            data.groups.get_mut("default").unwrap().mods[0].enabled = false;
            assert!(validate_group_digest(&data, &target, &digest).is_err());
        }

        #[test]
        fn group_lifecycle_records_attach_detach_delete_and_membership() {
            let catalog = |names: &[&str]| SharedGroup {
                id: "group-id".into(),
                name: "Test".into(),
                mods_digest: [1; 32],
                members: names
                    .iter()
                    .map(|name| SharedMember {
                        id: (*name).into(),
                        key: config_key(name),
                        label: (*name).into(),
                    })
                    .collect(),
            };
            let ctx = |attached: bool, group: Option<SharedGroup>| {
                let mut context = Context::new(
                    Some("profile"),
                    if attached {
                        group
                            .iter()
                            .flat_map(|g| &g.members)
                            .map(|m| ConfiguredMod::new(&m.label, false))
                            .collect()
                    } else {
                        vec![]
                    },
                    false,
                );
                let mut rows = Vec::new();
                let mut members = Vec::new();
                if attached && let Some(group) = &group {
                    let mut attachment = row(
                        serde_json::json!({"id":"attachment", "group_name":"Test", "enabled":true}),
                        false,
                    )
                    .unwrap();
                    attachment.group_id = Some(group.id.clone());
                    rows.push(attachment);
                    members.extend(group.members.iter().map(|m| Member {
                        attachment: "attachment".into(),
                        group: group.id.clone(),
                        id: m.id.clone(),
                        spec_key: m.key.clone(),
                        label: m.label.clone(),
                        group_label: "Test".into(),
                        enabled: m.label != "disabled.pak",
                        group_enabled: true,
                    }));
                }
                context.reversal = Some(Snapshot {
                    profile: "profile".into(),
                    rows,
                    lua: vec![],
                    members,
                    group_catalog: Some(group.into_iter().collect()),
                });
                context
            };
            let full = catalog(&["a.pak", "disabled.pak"]);
            let detached = ctx(false, Some(full.clone()));
            let attached = ctx(true, Some(full.clone()));
            let selected = vec![SelectedMod::new("a.pak", None, None)];
            let diff = |a: &Context, b: &Context, before: &[SelectedMod], after: &[SelectedMod]| {
                let mut changes = contextual_differences(before, after, Some(a), Some(b));
                enrich(&mut changes, before, after, Some(a), Some(b));
                changes
            };
            for (a, b, before, after, summary) in [
                (
                    &detached,
                    &attached,
                    &[][..],
                    selected.as_slice(),
                    "Added: Group: Test",
                ),
                (
                    &attached,
                    &detached,
                    selected.as_slice(),
                    &[][..],
                    "Removed: Group: Test",
                ),
            ] {
                let changes = diff(a, b, before, after);
                let [Change::Reversible(action)] = changes.as_slice() else {
                    panic!("expected a single attachment event: {changes:?}")
                };
                assert_eq!(action.summary, summary);
                assert_eq!(
                    action.affected_mods.as_deref(),
                    Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
                );
            }
            let mut old_copy = detached.clone();
            let mut new_copy = attached.clone();
            for context in [&mut old_copy, &mut new_copy] {
                context
                    .configured
                    .push(ConfiguredMod::new("disabled.pak", false));
                context.reversal.as_mut().unwrap().rows.push(
                    row(
                        serde_json::to_value(mod_config(
                            "existing-disabled",
                            "disabled.pak",
                            false,
                        ))
                        .unwrap(),
                        false,
                    )
                    .unwrap(),
                );
            }
            let changes = diff(&old_copy, &new_copy, &[], &selected);
            let [Change::Reversible(action)] = changes.as_slice() else {
                panic!(
                    "expected one group addition even with a pre-existing disabled copy: {changes:?}"
                );
            };
            assert_eq!(action.summary, "Added: Group: Test");
            assert_eq!(
                action.affected_mods.as_deref(),
                Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
            );
            // Reproduce two attached groups with the same disabled local PAK
            // basename, possibly stored in different directories. The existing
            // group also contains an already-installed duplicate of a.pak.
            for duplicate_spec in ["disabled.pak", "other/disabled.pak"] {
                let mut before_group = detached.clone();
                let mut after_group = attached.clone();
                for context in [&mut before_group, &mut after_group] {
                    let snapshot = context.reversal.as_mut().unwrap();
                    let mut existing = row(serde_json::json!({"id":"existing-attachment", "group_name":"Existing", "enabled":true}), false).unwrap();
                    existing.group_id = Some("existing-group".into());
                    snapshot.rows.push(existing);
                    let other = SharedGroup {
                        id: "existing-group".into(),
                        name: "Existing".into(),
                        mods_digest: [2; 32],
                        members: ["a.pak", duplicate_spec]
                            .iter()
                            .map(|spec| SharedMember {
                                id: (*spec).into(),
                                key: config_key(spec),
                                label: mod_label(spec),
                            })
                            .collect(),
                    };
                    for member in &other.members {
                        snapshot.members.push(Member {
                            attachment: "existing-attachment".into(),
                            group: other.id.clone(),
                            id: member.id.clone(),
                            spec_key: member.key.clone(),
                            label: member.label.clone(),
                            group_label: other.name.clone(),
                            enabled: member.id == "a.pak",
                            group_enabled: true,
                        });
                        context
                            .configured
                            .push(ConfiguredMod::new(&member.id, false));
                    }
                    snapshot.group_catalog.as_mut().unwrap().push(other);
                }
                // Selection count is unchanged: the existing group's a.pak is
                // already installed, and the same resolved file is deduplicated.
                for (a, b, summary) in [
                    (&before_group, &after_group, "Added: Group: Test"),
                    (&after_group, &before_group, "Removed: Group: Test"),
                ] {
                    let changes = diff(a, b, &selected, &selected);
                    let [Change::Reversible(action)] = changes.as_slice() else {
                        panic!("expected one group action with {duplicate_spec}: {changes:?}");
                    };
                    assert_eq!(action.summary, summary);
                    assert_eq!(
                        action.affected_mods.as_deref(),
                        Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
                    );
                }
            }
            let mut independent = attached.clone();
            independent
                .configured
                .push(ConfiguredMod::new("other/disabled.pak", false));
            // Independent same-name source added outside the group, no reversal
            // snapshot for it (e.g. unavailable restoration data).
            let changes = diff(&detached, &independent, &[], &selected);
            assert_eq!(changes.iter().filter(|change| matches!(change, Change::AddedToList(name) if name == "disabled.pak")).count(), 2);
            let deleted = ctx(false, None);
            let changes = diff(&attached, &deleted, &selected, &[]);
            let [
                Change::GroupReport {
                    summary,
                    affected_mods,
                    ..
                },
            ] = changes.as_slice()
            else {
                panic!("expected deletion report: {changes:?}")
            };
            assert_eq!(summary, "Deleted: Group: Test");
            assert_eq!(affected_mods.len(), 2);
            let updated = ctx(true, Some(catalog(&["b.pak", "disabled.pak"])));
            let changes = diff(
                &attached,
                &updated,
                &selected,
                &[SelectedMod::new("b.pak", None, None)],
            );
            let [
                Change::GroupReport {
                    summary,
                    affected_mods,
                    affected_keys,
                },
            ] = changes.as_slice()
            else {
                panic!("expected membership report: {changes:?}")
            };
            assert_eq!(summary, "Updated: Group: Test");
            assert_eq!(
                affected_mods,
                &["Removed: a.pak".to_owned(), "Added: b.pak".to_owned()]
            );
            assert_eq!(affected_keys.len(), 2);
            let entry = Entry {
                unix_seconds: 1,
                mintfixed_version: "test".into(),
                changes,
                changed_keys: vec![],
            };
            let recent = recent_from_entries(&[entry]);
            assert_eq!(recent.rank("b", "b.pak"), Some(0));

            // Shared changes are recorded even when the group is not attached.
            let inactive_update = ctx(false, Some(catalog(&["b.pak", "disabled.pak"])));
            let changes = diff(&detached, &inactive_update, &[], &[]);
            assert!(
                matches!(changes.as_slice(), [Change::GroupReport { summary, .. }] if summary == "Updated: Group: Test")
            );
            // Old baselines lack the catalog: no invented deletion of an unattached group.
            let mut legacy = detached.clone();
            legacy.reversal.as_mut().unwrap().group_catalog = None;
            assert!(diff(&legacy, &deleted, &[], &[]).is_empty());
            // An independently added standalone copy must not be hidden by the group.
            let mut simultaneous = attached.clone();
            simultaneous
                .configured
                .push(ConfiguredMod::new("a.pak", false));
            simultaneous.reversal.as_mut().unwrap().rows.push(
                row(
                    serde_json::to_value(mod_config("standalone", "a.pak", true)).unwrap(),
                    false,
                )
                .unwrap(),
            );
            let changes = diff(
                &detached,
                &simultaneous,
                &[],
                &[selected[0].clone(), selected[0].clone()],
            );
            assert!(
                changes
                    .iter()
                    .any(|ch| matches!(ch, Change::AddedToList(name) if name == "a.pak"))
            );
            assert!(changes.iter().any(|ch| matches!(ch, Change::Reversible(action)
                if action.summary == "Added: Group: Test"
                    && action.affected_mods.as_deref() == Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..]))));
            // Different local source identities can have the same displayed filename.
            // The group still lists the configured member, but the unverified
            // individual row must remain. Disabled members are listed as configuration changes.
            let different_source = [SelectedMod::new("other/a.pak", None, None)];
            for (a, b, before, after, summary) in [
                (
                    &detached,
                    &attached,
                    &[][..],
                    different_source.as_slice(),
                    "Added: Group: Test",
                ),
                (
                    &attached,
                    &detached,
                    different_source.as_slice(),
                    &[][..],
                    "Removed: Group: Test",
                ),
            ] {
                let changes = diff(a, b, before, after);
                let action = changes
                    .iter()
                    .find_map(|ch| match ch {
                        Change::Reversible(action) if action.summary == summary => Some(action),
                        _ => None,
                    })
                    .expect("group attachment action");
                assert_eq!(
                    action.affected_mods.as_deref(),
                    Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
                );
                assert!(changes.iter().any(|ch| matches!(ch,
                    Change::Added(name) | Change::Removed(name)
                    | Change::AddedToList(name) | Change::RemovedFromList(name) if name == "a.pak")));
                let entry = Entry {
                    unix_seconds: 1,
                    mintfixed_version: "test".into(),
                    changes,
                    changed_keys: vec![],
                };
                let recent = recent_from_entries(&[entry]);
                assert_eq!(recent.rank("unknown", "a.pak"), Some(0));
                assert_eq!(recent.rank("unknown", "disabled.pak"), Some(0));
            }
        }

        #[test]
        fn group_attribution_tracks_actual_changed_source_occurrences() {
            let old = Context::new(
                Some("profile"),
                vec![ConfiguredMod::new("other/logger.pak", false)],
                false,
            );
            let new = Context::new(
                Some("profile"),
                vec![
                    ConfiguredMod::new("other/logger.pak", false),
                    ConfiguredMod::new("group/logger.pak", false),
                ],
                false,
            );
            let evidence = sourced_differences(&[], &[], Some(&old), Some(&new));
            assert_eq!(
                evidence,
                vec![(
                    Change::AddedToList("logger.pak".into()),
                    Some((false, config_key("group/logger.pak")))
                )]
            );
            let mut changes = contextual_differences(&[], &[], Some(&old), Some(&new));
            let key = config_key("group/logger.pak");
            suppress_group_diagnostics(&mut changes, &evidence, |_, source| source == key.as_str());
            assert!(changes.is_empty());
        }

        #[test]
        fn recent_history_uses_exact_keys_and_stable_ids() {
            let a = SelectedMod::new("one/a.pak", None, None);
            let b = SelectedMod::new("two/a.pak", None, None);
            let c = SelectedMod::new("c.pak", None, None);
            let keys = changed_selection_keys(&[a.clone(), b.clone()], std::slice::from_ref(&b));
            assert_eq!(keys, vec![a.config_key.clone()]);
            let entries = vec![
                Entry {
                    unix_seconds: 10,
                    mintfixed_version: "test".into(),
                    changes: vec![],
                    changed_keys: keys,
                },
                Entry {
                    unix_seconds: 10,
                    mintfixed_version: "test".into(),
                    changes: vec![],
                    changed_keys: vec![c.config_key],
                },
            ];
            let recent = recent_from_entries(&entries);
            assert_eq!(recent.rank("unknown", "one/a.pak"), Some(0));
            assert_eq!(recent.rank("unknown", "two/a.pak"), None);
            assert_eq!(recent.rank("unknown", "c.pak"), Some(1));
        }

        #[test]
        fn reverse_single_move() {
            let (mut data, scope) = fixture();
            let mut rows = current_rows(&data, &scope).unwrap();
            rows.swap(0, 1);
            set_rows(&mut data, &scope, rows).unwrap();
            let edit = Edit::Move {
                target: Target {
                    scope: scope.clone(),
                    id: "a".into(),
                    group_id: None,
                },
                before: Position {
                    previous: None,
                    next: Some("b".into()),
                },
                after: Position {
                    previous: Some("b".into()),
                    next: None,
                },
            };
            apply_edit(&mut data, &edit).unwrap();
            assert_eq!(row_id(&current_rows(&data, &scope).unwrap()[0]), Some("a"));
        }
    }
}

pub(crate) use reversal::RevertAction;

// A history row is identified by its recorded position, timestamp and exact
// action. Reject stale UI selections instead of marking a different occurrence.
fn mark_reverted(
    history: &mut History,
    location: (usize, usize, u64),
    expected: &RevertAction,
    timestamp: u64,
) -> Result<(), String> {
    let (entry_index, change_index, unix_seconds) = location;
    let entry = history
        .entries
        .get_mut(entry_index)
        .filter(|entry| entry.unix_seconds == unix_seconds)
        .ok_or("History changed; refresh and select the change again")?;
    let Some(Change::Reversible(action)) = entry.changes.get_mut(change_index) else {
        return Err("History changed; refresh and select the change again".into());
    };
    if action.reverted_at.is_some() {
        return Err("This change has already been reverted".into());
    }
    if action.as_ref() != expected {
        return Err("History changed; refresh and select the change again".into());
    }
    action.reverted_at = Some(timestamp);
    Ok(())
}

/// Save the marker only after the configuration edit succeeds. A write failure
/// after that edit is a partial success: do not claim the edit itself failed.
pub(crate) fn revert_change(
    state: &mut crate::state::State,
    location: (usize, usize, u64),
    action: &RevertAction,
) -> Result<Option<String>, String> {
    let dir = state.dirs.data_dir.clone();
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(LOCK_NAME))
        .map_err(|error| error.to_string())?;
    lock.try_lock().map_err(|error| error.to_string())?;
    let mut history = read_history(&dir)?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    mark_reverted(&mut history, location, action, now)?;
    let bytes = serde_json::to_vec_pretty(&history).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Installation history is full; cannot save the reverted status".into());
    }
    let previous = (**state.mod_data).clone();
    action.apply(state)?;
    if let Err(error) = write_history_bytes(&dir, &bytes) {
        // If the marker fails, restore the original configuration when possible.
        // A failed rollback is a partial success; keep the reverted in-memory data.
        let reverted = std::mem::replace(&mut **state.mod_data, previous);
        if let Err(rollback) = state.mod_data.save() {
            **state.mod_data = reverted;
            return Ok(Some(format!(
                "Change reverted, but history status could not be saved: {error}; rollback failed: {rollback}"
            )));
        }
        return Err(format!(
            "Could not save reverted status; configuration restored: {error}"
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(dir: &Path, selection: Option<(&str, Vec<SelectedMod>)>) -> Result<(), String> {
        record_with_context(dir, selection, None)
    }

    fn context(profile: &str, mods: &[(&str, bool)], bitfix: bool) -> Context {
        Context::new(
            Some(profile),
            mods.iter()
                .map(|(spec, lua)| ConfiguredMod::new(spec, *lua))
                .collect(),
            bitfix,
        )
    }

    #[test]
    fn disabled_removed_and_reenabled_are_distinct() {
        let selected = selection(&["a.pak"]);
        let configured = context("p", &[("a.pak", false)], false);
        let empty = context("p", &[], false);
        assert_eq!(
            contextual_differences(&selected, &[], Some(&configured), Some(&configured)),
            [Change::Disabled("a.pak".into())]
        );
        assert_eq!(
            contextual_differences(&[], &selected, Some(&configured), Some(&configured)),
            [Change::Enabled("a.pak".into())]
        );
        assert_eq!(
            contextual_differences(&selected, &[], Some(&configured), Some(&empty)),
            [Change::RemovedFromList("a.pak".into())]
        );
        assert_eq!(
            contextual_differences(&[], &[], Some(&configured), Some(&empty)),
            [Change::RemovedFromList("a.pak".into())]
        );
        assert_eq!(
            contextual_differences(&[], &selected, Some(&empty), Some(&configured)),
            [Change::AddedToList("a.pak".into())]
        );
    }

    #[test]
    fn profile_switch_does_not_claim_removal() {
        let before = context("old", &[("a.pak", false)], false);
        let after = context("new", &[], false);
        assert_eq!(
            contextual_differences(&selection(&["a.pak"]), &[], Some(&before), Some(&after)),
            [Change::ProfileSwitched, Change::Removed("a.pak".into())]
        );
    }

    #[test]
    fn lua_content_change_and_global_toggle_are_detected() {
        let spec = "https://example.com/fix.lua";
        let before = SelectedMod::new(spec, None, None).with_lua(Some([1; 32]));
        let after = SelectedMod::new(spec, None, None).with_lua(Some([2; 32]));
        let enabled = context("p", &[(spec, true)], true);
        let disabled = context("p", &[(spec, true)], false);
        assert!(matches!(
            contextual_differences(
                std::slice::from_ref(&before),
                &[after],
                Some(&enabled),
                Some(&enabled)
            )
            .as_slice(),
            [Change::Updated { .. }]
        ));
        assert_eq!(
            contextual_differences(&[before], &[], Some(&enabled), Some(&disabled)),
            [
                Change::BitfixChanged(false),
                Change::Disabled(format!("Lua: {spec}"))
            ]
        );
    }

    #[test]
    fn schema_two_preserves_events_and_establishes_new_baseline() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), br#"{"schema":2,"baseline":[{"key":"old","version":"old","label":"a"}],"entries":[{"unix_seconds":1,"mintfixed_version":"old","changes":[{"Removed":"b"}]}]}"#).unwrap();
        let history = read_history(dir.path()).unwrap();
        assert!(history.baseline.is_none());
        assert_eq!(history.entries[0].changes, [Change::Removed("b".into())]);
        save(dir.path(), &["a"]);
        assert_eq!(load(dir.path()).unwrap().len(), 1);
    }

    fn selection(names: &[&str]) -> Vec<SelectedMod> {
        names
            .iter()
            .map(|name| SelectedMod::new(name, None, None))
            .collect()
    }

    fn save(dir: &Path, names: &[&str]) {
        record(dir, Some(("test", selection(names)))).unwrap();
    }

    #[test]
    fn baseline_and_unchanged_installations_do_not_create_entries() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &["a", "b"]);
        let path = dir.path().join(FILE_NAME);
        let before = fs::read(&path).unwrap();
        save(dir.path(), &["a", "b"]);
        assert_eq!(fs::read(path).unwrap(), before);
        assert!(load(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn only_differences_are_recorded_and_reopened() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &["a", "b", "c"]);
        save(dir.path(), &["b", "c", "d"]);
        let entries = load(dir.path()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].changes,
            [Change::Removed("a".into()), Change::Added("d".into())]
        );
        save(dir.path(), &["b", "c", "d"]);
        assert_eq!(load(dir.path()).unwrap().len(), 1);
        save(dir.path(), &[]);
        assert_eq!(load(dir.path()).unwrap()[1].changes.len(), 3);
    }

    #[test]
    fn changes_to_versions_local_contents_and_order_are_detected() {
        let a = SelectedMod::new(
            "https://mod.io/g/drg/m/a",
            Some("https://mod.io/g/drg/m/a#12/1"),
            None,
        );
        let updated_a = SelectedMod::new(
            "https://mod.io/g/drg/m/a#12/2",
            Some("https://mod.io/g/drg/m/a#12/2"),
            None,
        );
        let b = SelectedMod::new("b.pak", None, Some([1; 32]));
        let updated_b = SelectedMod::new("b.pak", None, Some([2; 32]));
        let changes = differences(&[a, b], &[updated_b, updated_a]);
        assert_eq!(
            changes
                .iter()
                .filter(|c| matches!(c, Change::Updated { .. }))
                .count(),
            2
        );
        assert_eq!(
            changes
                .iter()
                .filter(|c| matches!(c, Change::Reordered { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn duplicates_and_same_named_local_files_are_not_collapsed() {
        let a = SelectedMod::new("dir1/a.pak", None, Some([1; 32]));
        let b = SelectedMod::new("dir2/a.pak", None, Some([1; 32]));
        assert_ne!(a.key, b.key);
        assert_eq!(
            differences(&[a.clone(), b.clone(), a], &[b]),
            [
                Change::Removed("a.pak".into()),
                Change::Removed("a.pak".into())
            ]
        );
    }

    #[test]
    fn disabling_recording_breaks_the_comparison_chain() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &["a"]);
        save(dir.path(), &["b"]);
        record(dir.path(), None).unwrap();
        save(dir.path(), &["c"]);
        assert_eq!(load(dir.path()).unwrap().len(), 1);
        save(dir.path(), &["d"]);
        assert_eq!(load(dir.path()).unwrap().len(), 2);
    }

    #[test]
    fn retention_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..55 {
            save(dir.path(), &[&n.to_string()]);
        }
        let entries = load(dir.path()).unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries[49].changes[1], Change::Added("54".into()));
    }

    #[test]
    fn legacy_snapshots_are_converted_without_fabricating_a_baseline() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), br#"[{"unix_seconds":1,"mintfixed_version":"old","mods":["a","b"]},{"unix_seconds":2,"mintfixed_version":"old","mods":["a","c"]}]"#).unwrap();
        assert_eq!(
            load(dir.path()).unwrap()[0].changes,
            [Change::Removed("b".into()), Change::Added("c".into())]
        );
        save(dir.path(), &["a", "c"]);
        assert_eq!(load(dir.path()).unwrap().len(), 1);
        assert!(read_history(dir.path()).unwrap().baseline.is_some());
    }

    #[test]
    fn corruption_is_not_silently_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, b"invalid json").unwrap();
        assert!(record(dir.path(), Some(("test", vec![]))).is_err());
        assert_eq!(fs::read(path).unwrap(), b"invalid json");
    }

    #[test]
    fn labels_do_not_record_local_directories_or_url_credentials() {
        assert_eq!(mod_label(r"C:\Users\Name\Mods\Example.pak"), "Example.pak");
        assert_eq!(mod_label("/home/name/mods/Example.pak"), "Example.pak");
        assert_eq!(
            mod_label("https://user:password@example.com/mod.pak?token=secret#secret"),
            "https://example.com/mod.pak"
        );
        assert_eq!(
            mod_label("https://mod.io/g/drg/m/example#123/456"),
            "https://mod.io/g/drg/m/example#123/456"
        );
    }
}
