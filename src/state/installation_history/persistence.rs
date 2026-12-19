use super::*;

// Serialize read-modify-write transactions within this process. Atomic
// replacement still protects readers from partially written history files.
static HISTORY_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_history_writer() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    HISTORY_WRITER
        .lock()
        .map_err(|_| "History writer lock poisoned".to_owned())
}

fn history_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug)]
enum ReadError {
    /// The file could not be read at all; leave it alone and retry later.
    Io(String),
    /// Written by a newer Mintfixed. Keep it untouched for that version.
    Newer(u32),
    /// Readable bytes that this version can't use: corrupt JSON, an
    /// oversized file, invalid entries or an older schema.
    Unusable(String),
}

impl ReadError {
    fn message(&self) -> String {
        match self {
            Self::Io(error) => error.clone(),
            Self::Newer(schema) => format!(
                "Installation history was written by a newer Mintfixed (schema {schema}); \
                 update Mintfixed to use it"
            ),
            Self::Unusable(reason) => reason.clone(),
        }
    }
}

fn parse_history(bytes: &[u8]) -> Result<History, ReadError> {
    let unusable = ReadError::Unusable;
    if bytes.len() > MAX_BYTES {
        return Err(unusable(
            "Installation history exceeds its storage limit".into(),
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| unusable(format!("Installation history is corrupt: {error}")))?;
    let schema = value
        .get("schema")
        .and_then(serde_json::Value::as_u64)
        .and_then(|schema| u32::try_from(schema).ok())
        .ok_or_else(|| unusable("Installation history has no schema".into()))?;
    let mut history: History = match schema {
        SCHEMA => serde_json::from_value(value)
            .map_err(|error| unusable(format!("Installation history is corrupt: {error}")))?,
        newer if newer > SCHEMA => return Err(ReadError::Newer(newer)),
        older => {
            return Err(unusable(format!(
                "Installation history schema {older} is no longer supported"
            )));
        }
    };
    if history
        .entries
        .iter()
        .any(|entry| !entry.global && entry.profile_id.is_none())
    {
        return Err(unusable(
            "Installation history contains an entry without a profile".into(),
        ));
    }
    history.assign_ids();
    Ok(history)
}

fn read_history_inner(dir: &Path) -> Result<History, ReadError> {
    let file = match File::open(dir.join(FILE_NAME)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(History::default()),
        Err(error) => return Err(ReadError::Io(error.to_string())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ReadError::Io(error.to_string()))?;
    parse_history(&bytes)
}

/// Read without side effects. Callers that write must use `read_history_for_write`.
pub(super) fn read_history(dir: &Path) -> Result<History, String> {
    read_history_inner(dir).map_err(|error| error.message())
}

/// Read under the writer lock. An unusable file is moved aside (never deleted)
/// and history starts again, instead of failing every later record forever.
fn read_history_for_write(
    dir: &Path,
    _writer: &std::sync::MutexGuard<'static, ()>,
) -> Result<History, String> {
    match read_history_inner(dir) {
        Ok(history) => Ok(history),
        Err(ReadError::Unusable(reason)) => {
            let moved = quarantine(dir)
                .map_err(|error| format!("{reason}; could not move the file aside: {error}"))?;
            tracing::warn!(%reason, moved = %moved.display(), "Started a new installation history");
            Ok(History::default())
        }
        Err(error) => Err(error.message()),
    }
}

fn quarantine(dir: &Path) -> std::io::Result<std::path::PathBuf> {
    let stem = FILE_NAME.trim_end_matches(".json");
    let tag = format!("corrupt-{}", history_now());
    let mut target = dir.join(format!("{stem}.{tag}.json"));
    let mut attempt = 1;
    while target.exists() {
        attempt += 1;
        target = dir.join(format!("{stem}.{tag}-{attempt}.json"));
    }
    fs::rename(dir.join(FILE_NAME), &target)?;
    Ok(target)
}

fn scoped_baseline(mods: &[SelectedMod], context: &Context, global: bool) -> ProfileBaseline {
    let mut context = context.clone();
    context.configured.retain(|mod_| mod_.lua == global);
    if global {
        context.profile = Some("global".into());
        context.profile_name = None;
    } else {
        context.bitfix_enabled = false;
    }
    if let Some(snapshot) = &mut context.reversal {
        snapshot.for_history_scope(global);
    }
    ProfileBaseline {
        mods: mods
            .iter()
            .filter(|mod_| mod_.lua == global)
            .cloned()
            .collect(),
        context,
    }
}

fn scoped_entry(
    previous: Option<&ProfileBaseline>,
    next: &ProfileBaseline,
    version: &str,
    profile_id: Option<String>,
    global: bool,
) -> Option<Entry> {
    let snapshot = (!global)
        .then(|| next.context.reversal.as_ref()?.configuration_backup())
        .flatten()
        .map(|snapshot| snapshot.with_files(next.mods.clone()));
    let (changes, changed_keys) = previous.map_or_else(
        || (Vec::new(), Vec::new()),
        |previous| {
            reversal::build_delta(
                &previous.mods,
                &next.mods,
                Some(&previous.context),
                Some(&next.context),
            )
        },
    );
    // A real captured first installation is a restorable configuration.
    // An uncaptured first installation does not invent an entry.
    if changes.is_empty() {
        let previous_snapshot = previous.and_then(|previous| {
            previous
                .context
                .reversal
                .as_ref()?
                .configuration_backup()
                .map(|snapshot| snapshot.with_files(previous.mods.clone()))
        });
        if snapshot.is_none() || snapshot == previous_snapshot {
            return None;
        }
    }
    let snapshot_note = previous
        .is_none()
        .then(|| "Initial configuration".to_owned());
    Some(Entry {
        id: 0,
        unix_seconds: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        mintfixed_version: version.to_owned(),
        changes,
        profile_id,
        global,
        snapshot,
        snapshot_note,
        changed_keys,
    })
}

/// Cache metadata and verified installation are separate events. Avoid
/// reporting the identical version transition twice, but never suppress an
/// explicit source edit or a uniquely available reversal.
fn remove_duplicate_cache_updates(entry: &mut Entry, history: &[Entry], installed: &[SelectedMod]) {
    use crate::providers::modio;
    let recent: Vec<_> = history
        .iter()
        .rev()
        .filter(|old| !old.global && old.profile_id == entry.profile_id)
        .take_while(|old| {
            !matches!(
                old.snapshot_note.as_deref(),
                None | Some("Initial configuration" | "Installed cached updates")
            )
        })
        .filter(|old| old.snapshot_note.as_deref() == Some("Cache updated"))
        .flat_map(|old| old.changes.iter())
        .collect();
    let same_pair = |a: &str, b: &str| {
        modio::pinned_file(a).is_some()
            && modio::pinned_file(a) == modio::pinned_file(b)
            && config_key(a) == config_key(b)
    };
    let before_count = entry.changes.len();
    entry.changes.retain(|change| {
        let (row, before, after) = match change {
            Change::Updated { before, after } => (None, before.as_str(), after.clone()),
            Change::Reversible(action) => {
                let Some((row, before, after)) = action.installed_update_pair(installed) else {
                    return true;
                };
                (Some(row), before, after)
            }
            _ => return true,
        };
        !recent.iter().any(|old| match old {
            Change::Updated {
                before: a,
                after: b,
            } if row.is_none() => same_pair(before, a) && same_pair(&after, b),
            Change::Reversible(action) if action.reverted_at.is_none() => {
                row.is_none_or(|id| action.changed_id() == Some(id))
                    && action
                        .historical_spec()
                        .is_some_and(|a| same_pair(before, a))
                    && action
                        .cached_after_spec()
                        .is_some_and(|b| same_pair(&after, &b))
            }
            _ => false,
        })
    });
    if before_count != entry.changes.len() && entry.changes.is_empty() {
        entry.snapshot_note = Some("Installed cached updates".into());
    }
}

/// Loading may move an unusable file aside, so it shares the writer lock.
pub(crate) fn load(dir: &Path) -> Result<Vec<Entry>, String> {
    let writer = lock_history_writer()?;
    if !dir.join(FILE_NAME).exists() {
        return Ok(Vec::new());
    }
    Ok(read_history_for_write(dir, &writer)?.entries)
}

// Pass None for a verified installation while recording is disabled. Break the
// comparison chain so re-enabling does not attribute unrecorded changes to a
// later installation. Never record the disabled selection itself.
#[cfg(test)]
pub(in crate::state) fn record_with_context(
    dir: &Path,
    selection: Option<(&str, Vec<SelectedMod>)>,
    context: Option<Context>,
) -> Result<(), String> {
    record_with_context_policy(dir, selection, context, HistoryRetention::default(), None)
}

fn prune_deleted_profiles(history: &mut History, data: &crate::state::ModData_v0_1_0) -> bool {
    let live: std::collections::HashSet<_> = data
        .profiles
        .values()
        .map(|profile| profile_key(&profile.id))
        .collect();
    let before = history.profiles.len();
    history.profiles.retain(|id, _| live.contains(id));
    before != history.profiles.len()
}

pub(in crate::state) fn record_with_context_policy(
    dir: &Path,
    selection: Option<(&str, Vec<SelectedMod>)>,
    context: Option<Context>,
    policy: HistoryRetention,
    data: Option<&crate::state::ModData_v0_1_0>,
) -> Result<(), String> {
    let _writer = lock_history_writer()?;
    if selection.is_none() && !dir.join(FILE_NAME).exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mut history = read_history_for_write(dir, &_writer)?;
    let pruned = data.is_some_and(|data| prune_deleted_profiles(&mut history, data));
    match selection {
        Some((version, mods)) if context.as_ref().and_then(|c| c.profile.as_ref()).is_some() => {
            let context = context.as_ref().expect("verified context");
            let id = context.profile.clone().expect("verified profile");
            let shared_changed = data.is_some_and(|data| {
                shared_groups::record_observed(&mut history, data, &id, version, history_now())
            });
            let profile = scoped_baseline(&mods, context, false);
            let global = scoped_baseline(&mods, context, true);
            let previous = history.profiles.get(&id);
            let previous_global = history.global_baseline.as_ref();
            if previous.is_some_and(|p| p.mods == profile.mods && p.context == profile.context)
                && previous_global
                    .is_some_and(|p| p.mods == global.mods && p.context == global.context)
            {
                return if pruned || shared_changed {
                    save_bounded(dir, &mut history, policy)
                } else {
                    Ok(())
                };
            }
            if let Some(mut entry) =
                scoped_entry(previous, &profile, version, Some(id.clone()), false)
            {
                remove_duplicate_cache_updates(&mut entry, &history.entries, &profile.mods);
                history.entries.push(entry);
            }
            if let Some(entry) = scoped_entry(previous_global, &global, version, None, true) {
                history.entries.push(entry);
            }
            history.profiles.insert(id, profile);
            history.global_baseline = Some(global);
        }
        _ => {
            // Disabled or unverified installations break the comparison chain.
            // Never compare selections without a verified profile identity.
            let shared_changed = history.shared_groups.take().is_some();
            if history.profiles.is_empty() && history.global_baseline.is_none() {
                return if pruned || shared_changed {
                    save_bounded(dir, &mut history, policy)
                } else {
                    Ok(())
                };
            }
            history.profiles.clear();
            history.global_baseline = None;
        }
    }
    save_bounded(dir, &mut history, policy)
}

pub(crate) fn record_dll_history(state: &crate::state::State, pak: &Path, enabled: bool) {
    if let Err(error) = record_dll_history_inner(state, pak, enabled) {
        tracing::warn!(%error, "Could not save DLL history");
    }
}

fn record_dll_history_inner(
    state: &crate::state::State,
    pak: &Path,
    enabled: bool,
) -> Result<(), String> {
    let dir = &state.dirs.data_dir;
    let _writer = lock_history_writer()?;
    if !state.config.installation_history_enabled && !dir.join(FILE_NAME).exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mut history = read_history_for_write(dir, &_writer)?;
    let policy = state.config.installation_history_retention;
    let pruned = prune_deleted_profiles(&mut history, &state.mod_data);
    if !state.config.installation_history_enabled {
        if pruned || !history.dll_baselines.is_empty() {
            history.dll_baselines.clear();
            save_bounded(dir, &mut history, policy)?;
        }
        return Ok(());
    }
    let installation =
        mint_lib::DRGInstallation::from_pak_path(pak).map_err(|error| error.to_string())?;
    let id = format!("dll:{}", crate::native_mods::installation_id(&installation));
    let files = crate::native_mods::authorized_for_history(&installation, dir)?
        .into_iter()
        .map(|entry| {
            (
                config_key(&entry.source),
                (mod_label(&entry.source), entry.sha256),
            )
        })
        .collect();
    let next = super::model::DllBaseline { enabled, files };
    if history.dll_baselines.get(&id) == Some(&next) {
        return if pruned {
            save_bounded(dir, &mut history, policy)
        } else {
            Ok(())
        };
    }
    append_dll_history(&mut history, id, next);
    save_bounded(dir, &mut history, policy)
}

fn append_dll_history(history: &mut History, id: String, next: super::model::DllBaseline) {
    let previous = history.dll_baselines.get(&id);
    let mut changes = Vec::new();
    if let Some(previous) = previous {
        if previous.enabled != next.enabled {
            changes.push(if next.enabled {
                Change::Enabled("DLL mods (global setting)".into())
            } else {
                Change::Disabled("DLL mods (global setting)".into())
            });
        }
        for (key, (name, _)) in &previous.files {
            if !next.files.contains_key(key) {
                changes.push(Change::RemovedFromList(format!("DLL: {name}")));
            }
        }
    }
    for (key, (name, digest)) in &next.files {
        match previous.and_then(|previous| previous.files.get(key)) {
            None => changes.push(Change::AddedToList(format!("DLL: {name}"))),
            Some((old_name, old_digest)) if old_digest != digest || old_name != name => {
                changes.push(Change::Updated {
                    before: format!("DLL: {old_name}"),
                    after: format!("DLL: {name}"),
                });
            }
            _ => {}
        }
    }
    if !changes.is_empty() {
        history.entries.push(Entry {
            id: 0,
            unix_seconds: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            mintfixed_version: mint_lib::built_info::version().to_owned(),
            changes,
            profile_id: Some(id.clone()),
            global: true,
            snapshot: None,
            snapshot_note: None,
            changed_keys: Vec::new(),
        });
    }
    history.dll_baselines.insert(id, next);
}

fn save_bounded(dir: &Path, history: &mut History, policy: HistoryRetention) -> Result<(), String> {
    let bytes = bounded_bytes(history, policy, 1)?;
    write_history_bytes(dir, &bytes)
}

fn bounded_bytes(
    history: &mut History,
    policy: HistoryRetention,
    keep_tail: usize,
) -> Result<Vec<u8>, String> {
    history.assign_ids();
    let policy = policy.normalized();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let cutoff = now.saturating_sub(u64::from(policy.days) * 86400);
    // Keep an independent bounded event window for each scope.
    let mut counts = HashMap::new();
    history.entries.reverse();
    let mut position = 0;
    history.entries.retain(|entry| {
        position += 1;
        if position <= keep_tail {
            *counts
                .entry((entry.profile_id.clone(), entry.global))
                .or_insert(0) += 1;
            return true;
        }
        if policy.days != 0 && entry.unix_seconds < cutoff {
            return false;
        }
        let count = counts
            .entry((entry.profile_id.clone(), entry.global))
            .or_insert(0);
        *count += 1;
        *count <= policy.records_per_scope as usize
    });
    history.entries.reverse();
    loop {
        let bytes = serde_json::to_vec(history).map_err(|error| error.to_string())?;
        if bytes.len() <= policy.byte_limit() {
            return Ok(bytes);
        }
        if history.entries.len() <= keep_tail {
            return Err("Current history exceeds the storage limit; increase the limit".into());
        }
        history.entries.remove(0);
    }
}

/// Keep exact historical file mappings alive during opt-in cache archiving.
pub(crate) fn historical_specs(
    dir: &Path,
) -> Result<Vec<crate::providers::ModSpecification>, String> {
    use crate::providers::{ModSpecification, modio};
    let history = read_history(dir)?;
    let mut pins = std::collections::BTreeSet::new();
    for entry in &history.entries {
        if let Some(snapshot) = &entry.snapshot {
            pins.extend(
                snapshot
                    .historical_specs()
                    .filter(|source| modio::pinned_file(source).is_some())
                    .map(str::to_owned),
            );
        }
        for change in &entry.changes {
            if let Change::Updated { after, .. } = change
                && modio::pinned_file(after).is_some()
            {
                pins.insert(after.clone());
            }
            if let Change::Reversible(action) = change
                && let Some(source) = action.cached_after_spec()
            {
                pins.insert(source);
            }
            let source = match change {
                Change::Updated { before, .. } => Some(before.as_str()),
                Change::Reversible(action) => action.historical_spec(),
                _ => None,
            };
            if let Some(source) = source
                && modio::pinned_file(source).is_some()
            {
                pins.insert(source.to_owned());
            }
        }
    }
    for baseline in history.profiles.values() {
        for selected in &baseline.mods {
            if modio::pinned_file(&selected.label).is_some() {
                pins.insert(selected.label.clone());
            }
        }
    }
    Ok(pins.into_iter().map(ModSpecification::new).collect())
}

/// Record a cache update without changing the last verified installation.
pub(crate) fn record_cache_update(
    dir: &Path,
    captures: Vec<CacheVersionCapture>,
    store: &crate::providers::ModStore,
    policy: HistoryRetention,
    data: &crate::state::ModData_v0_1_0,
) -> Result<bool, String> {
    let changes = CacheVersionCapture::changes(captures, store);
    if changes.is_empty() {
        return Ok(false);
    }
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let _writer = lock_history_writer()?;
    let mut history = read_history_for_write(dir, &_writer)?;
    prune_deleted_profiles(&mut history, data);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for (profile, changes) in changes {
        let (changes, mut changed_keys): (Vec<_>, Vec<_>) = changes.into_iter().unzip();
        changed_keys.sort();
        changed_keys.dedup();
        history.entries.push(Entry {
            id: 0,
            unix_seconds: now,
            mintfixed_version: mint_lib::built_info::version().to_owned(),
            changes,
            profile_id: Some(profile),
            global: false,
            snapshot: None,
            snapshot_note: Some("Cache updated".into()),
            changed_keys,
        });
    }
    save_bounded(dir, &mut history, policy)?;
    Ok(true)
}

/// Restore a profile configuration. Mods that follow "latest" and were updated
/// since are pinned to the exact file installed at that point.
/// Shared group changes also apply to other profiles using those definitions.
pub(crate) fn restore_snapshot(
    state: &mut crate::state::State,
    expected: &Entry,
) -> Result<(), String> {
    let dir = state.dirs.data_dir.clone();
    let _writer = lock_history_writer()?;
    let mut history = read_history(&dir)?;
    let entry = history
        .position(expected.id)
        .map(|index| &history.entries[index])
        .filter(|entry| {
            entry.profile_id == expected.profile_id
                && entry.same_snapshot(expected)
                && !entry.global
        })
        .ok_or("History changed; refresh and select the snapshot again")?;
    let snapshot = entry
        .snapshot
        .clone()
        .ok_or("This entry has no restorable configuration")?;
    let before = reversal::Snapshot::capture(state).ok_or("Current profile cannot be captured")?;
    let backup = before
        .complete_configuration_backup()
        .ok_or("Current profile cannot be completely backed up; restore cancelled")?;
    let mut restored = (**state.mod_data).clone();
    snapshot.restore_configuration(&mut restored)?;
    // Updated mods go back to the exact file installed at that point.
    let locked = snapshot.pin_recorded_versions(&mut restored, &state.store);
    let after = reversal::Snapshot::capture_data(&restored)
        .ok_or("Restored profile could not be captured")?;
    // Compare the simulated result, not historical file selections. A no-op
    // restore still succeeds so the caller can start a normal installation.
    if before.matches_configuration(&after) {
        return Ok(());
    }
    let restored_snapshot = after
        .configuration_backup()
        .ok_or("Restored profile could not be captured")?;
    let mut restore_changes = before.restoration_changes(&after);
    let (mut changed_keys, row_markers) =
        recency::configuration_change_details(&state.mod_data, &restored);
    // Saving a backup precedes changing the actual configuration.
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let profile_id = entry.profile_id.clone();
    prune_deleted_profiles(&mut history, &state.mod_data);
    let version = mint_lib::built_info::version().to_owned();
    let active = profile_id.as_deref().ok_or("Missing profile identity")?;
    shared_groups::record_observed(&mut history, &state.mod_data, active, &version, now);
    let previous_observation = history.shared_groups.clone();
    let before_groups = shared_groups::observe(&state.mod_data);
    let after_groups = shared_groups::observe(&restored);
    let mut shared_changes = shared_groups::differences(&before_groups, &after_groups);
    let make_entry = |snapshot, note: &str, profile_id: Option<String>| Entry {
        id: 0,
        unix_seconds: now,
        mintfixed_version: version.clone(),
        changes: Vec::new(),
        profile_id,
        global: false,
        snapshot: Some(snapshot),
        snapshot_note: Some(note.to_owned()),
        changed_keys: Vec::new(),
    };
    // Back up each affected profile before changing any shared definitions.
    let mut backups = Vec::new();
    let mut completions = Vec::new();
    for (name, profile) in &restored.profiles {
        let id = profile_key(&profile.id);
        if id == active {
            continue;
        }
        let Some(change) = shared_changes.remove(&id) else {
            continue;
        };
        let mut before = (**state.mod_data).clone();
        before.active_profile = name.clone();
        let other_backup = reversal::Snapshot::capture_data(&before)
            .and_then(|snapshot| snapshot.complete_configuration_backup())
            .ok_or("Affected profile cannot be completely backed up; restore cancelled")?;
        let mut after = restored.clone();
        after.active_profile = name.clone();
        let other_restored = reversal::Snapshot::capture_data(&after)
            .and_then(|snapshot| snapshot.configuration_backup())
            .ok_or("Affected profile could not be captured")?;
        backups.push(make_entry(
            other_backup,
            "Backup before restore",
            Some(id.clone()),
        ));
        let mut completion = make_entry(other_restored, "Shared groups restored", Some(id));
        completion.changes = change.changes;
        completion.changed_keys = change.keys.into_iter().collect();
        completions.push(completion);
    }
    backups.push(make_entry(
        backup,
        "Backup before restore",
        profile_id.clone(),
    ));
    let mut restored_entry = make_entry(
        restored_snapshot,
        if locked == 0 {
            "Restored configuration"
        } else {
            "Restored configuration (recorded versions)"
        },
        profile_id.clone(),
    );
    changed_keys.extend(row_markers);
    if let Some(change) = shared_changes.remove(active) {
        // The shared-definition comparison covers member version/priority
        // changes that the structural install delta cannot see.
        for report in change.changes {
            if let Change::GroupReport { summary, .. } = &report {
                restore_changes.retain(|existing| {
                    !matches!(existing, Change::GroupReport { summary: old, .. } if old == summary)
                });
            }
            restore_changes.push(report);
        }
        changed_keys.extend(change.keys);
    }
    if restore_changes.is_empty() && !before.matches_configuration(&after) {
        restore_changes.push(recency::configuration_report(
            &state.mod_data,
            &restored,
            &changed_keys,
            "Updated: Configuration",
        ));
    }
    restored_entry.changes = restore_changes;
    changed_keys.sort();
    changed_keys.dedup();
    restored_entry.changed_keys = changed_keys;
    completions.push(restored_entry);
    let count = completions.len();
    history.entries.extend(backups);
    history.entries.extend(completions);
    history.shared_groups = Some(after_groups);
    let policy = state.config.installation_history_retention;
    let (backup_bytes, restored_bytes) =
        prepare_restore_records(&mut history, policy, count, previous_observation)?;
    write_history_bytes(&dir, &backup_bytes)?;
    let previous = std::mem::replace(&mut **state.mod_data, restored);
    if let Err(error) = state.mod_data.save() {
        **state.mod_data = previous;
        return Err(format!("Could not save restored configuration: {error}"));
    }
    if let Err(error) = write_history_bytes(&dir, &restored_bytes) {
        let restored = std::mem::replace(&mut **state.mod_data, previous);
        if let Err(rollback) = state.mod_data.save() {
            **state.mod_data = restored;
            return Err(format!(
                "Configuration restored, but recording it failed: {error}; rollback failed: {rollback}"
            ));
        }
        return Err(format!(
            "Could not record restoration; configuration rolled back: {error}"
        ));
    }
    Ok(())
}

/// Generate pre-commit and success records from the same retained history.
/// The pre-commit record never states that configuration restoration succeeded.
fn prepare_restore_records(
    history: &mut History,
    policy: HistoryRetention,
    count: usize,
    previous_observation: Option<shared_groups::Observations>,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let restored_bytes = bounded_bytes(history, policy, count * 2)?;
    let mut backup_history = history.clone();
    let end = backup_history.entries.len();
    let start = end
        .checked_sub(count * 2)
        .ok_or("Missing mandatory backup")?;
    backup_history.entries.truncate(end - count);
    for backup in &mut backup_history.entries[start..] {
        backup.snapshot_note = Some("Backup before restore (completion not recorded)".into());
    }
    backup_history.shared_groups = previous_observation;
    let backup_bytes = serde_json::to_vec(&backup_history).map_err(|error| error.to_string())?;
    if backup_bytes.len() > policy.byte_limit() {
        return Err("History storage limit reached; cannot create mandatory backup".into());
    }
    Ok((backup_bytes, restored_bytes))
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

/// Where a reversible change lives: the stable entry ID, the change's index
/// within that entry, and for one member of a group edit, its index.
/// Pruning older entries does not invalidate it.
pub(crate) type ChangeLocation = (u64, usize, Option<usize>);

// A history row is identified by its entry ID and exact action. Reject stale
// UI selections instead of marking a different occurrence.
pub(super) fn mark_reverted(
    history: &mut History,
    location: ChangeLocation,
    expected: &RevertAction,
    timestamp: u64,
) -> Result<(), String> {
    let (entry_id, change_index, member) = location;
    let entry = history
        .position(entry_id)
        .map(|index| &mut history.entries[index])
        .ok_or("History changed; refresh and select the change again")?;
    let Some(Change::Reversible(action)) = entry.changes.get_mut(change_index) else {
        return Err("History changed; refresh and select the change again".into());
    };
    if action.reverted_at.is_some() {
        return Err("This change has already been reverted".into());
    }
    let Some(member) = member else {
        if action.as_ref() != expected {
            return Err("History changed; refresh and select the change again".into());
        }
        if action
            .member_actions
            .iter()
            .any(|m| m.reverted_at.is_some())
        {
            return Err("Some members were already reverted; revert the rest one by one".into());
        }
        action.reverted_at = Some(timestamp);
        for member in &mut action.member_actions {
            member.reverted_at = Some(timestamp);
        }
        return Ok(());
    };
    let target = action
        .member_actions
        .get_mut(member)
        .ok_or("History changed; refresh and select the change again")?;
    if target.reverted_at.is_some() {
        return Err("This change has already been reverted".into());
    }
    if target != expected {
        return Err("History changed; refresh and select the change again".into());
    }
    target.reverted_at = Some(timestamp);
    // Reverting every member reverts the whole edit.
    if action
        .member_actions
        .iter()
        .all(|m| m.reverted_at.is_some())
    {
        action.reverted_at = Some(timestamp);
    }
    Ok(())
}

/// Save the marker only after the configuration edit succeeds. A write failure
/// after that edit is a partial success: do not claim the edit itself failed.
pub(crate) fn revert_change(
    state: &mut crate::state::State,
    location: ChangeLocation,
    action: &RevertAction,
) -> Result<Option<String>, String> {
    revert_actions(state, &[(location, action)], None)
}

/// Undo all remaining reversible actions from one event. Read-only actions are
/// intentionally excluded; a conflict in any remaining action aborts the batch.
pub(crate) fn revert_event(
    state: &mut crate::state::State,
    expected: &Entry,
) -> Result<Option<String>, String> {
    let actions: Vec<_> = expected
        .changes
        .iter()
        .enumerate()
        .rev()
        .flat_map(|(i, change)| match change {
            // A partly reverted group edit reverts its remaining members.
            Change::Reversible(action)
                if action.reverted_at.is_none()
                    && action
                        .member_actions
                        .iter()
                        .any(|m| m.reverted_at.is_some()) =>
            {
                action
                    .member_actions
                    .iter()
                    .enumerate()
                    .filter(|(_, member)| member.reverted_at.is_none())
                    .map(|(m, member)| ((expected.id, i, Some(m)), member))
                    .collect::<Vec<_>>()
            }
            Change::Reversible(action) if action.reverted_at.is_none() => {
                vec![((expected.id, i, None), action.as_ref())]
            }
            _ => Vec::new(),
        })
        .collect();
    if actions.is_empty() {
        return Err("No reversible changes remain".into());
    }
    revert_actions(state, &actions, Some(expected))
}

fn revert_actions(
    state: &mut crate::state::State,
    actions: &[(ChangeLocation, &RevertAction)],
    expected_event: Option<&Entry>,
) -> Result<Option<String>, String> {
    let dir = state.dirs.data_dir.clone();
    let _writer = lock_history_writer()?;
    let mut history = read_history(&dir)?;
    if let Some(expected) = expected_event {
        history
            .position(expected.id)
            .map(|index| &history.entries[index])
            .filter(|entry| {
                entry.profile_id == expected.profile_id
                    && entry.global == expected.global
                    && entry.same_snapshot(expected)
                    && entry.changes == expected.changes
            })
            .ok_or("History changed; refresh and select the event again")?;
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for (location, action) in actions {
        mark_reverted(&mut history, *location, action, now)?;
    }
    let previous = (**state.mod_data).clone();
    let active = previous
        .try_get_active_profile()
        .map(|profile| profile_key(&profile.id))
        .ok_or("Active profile is missing")?;
    let version = mint_lib::built_info::version().to_owned();
    shared_groups::record_observed(&mut history, &previous, &active, &version, now);
    // Stage every inverse on a clone. No config or history is saved unless
    // all existing individual safety checks succeed.
    let mut restored = previous.clone();
    for (_, action) in actions {
        action
            .apply_to(state, &mut restored)
            .map_err(|error| format!("{}: {error}", action.summary))?;
    }
    **state.mod_data = restored;
    if let Err(error) = state.mod_data.save() {
        **state.mod_data = previous;
        return Err(error.to_string());
    }
    let before_groups = shared_groups::observe(&previous);
    let after_groups = shared_groups::observe(&state.mod_data);
    let mut shared_changes = shared_groups::differences(&before_groups, &after_groups);
    shared_changes.remove(&active);
    for (profile, change) in shared_changes {
        history.entries.push(Entry {
            id: 0,
            unix_seconds: now,
            mintfixed_version: version.clone(),
            changes: change.changes,
            profile_id: Some(profile),
            global: false,
            snapshot: None,
            snapshot_note: Some("Shared group change reverted".into()),
            changed_keys: change.keys.into_iter().collect(),
        });
    }
    history.shared_groups = Some(after_groups);
    // Append a chronological recency event rather than moving the original
    // installation record (which would incorrectly promote unrelated mods).
    let (mut changed_keys, row_markers) =
        recency::configuration_change_details(&previous, &state.mod_data);
    if !changed_keys.is_empty()
        && let Some(profile) = state.mod_data.try_get_active_profile()
    {
        let report = recency::configuration_report(
            &previous,
            &state.mod_data,
            &changed_keys,
            "Reverted configuration change",
        );
        changed_keys.extend(row_markers);
        history.entries.push(Entry {
            id: 0,
            unix_seconds: now,
            mintfixed_version: mint_lib::built_info::version().to_owned(),
            changes: vec![report],
            profile_id: Some(profile_key(&profile.id)),
            global: false,
            snapshot: None,
            snapshot_note: Some("Reverted configuration change".into()),
            changed_keys,
        });
    }
    // The marker is retained if its original entry is still within the limit.
    prune_deleted_profiles(&mut history, &state.mod_data);
    let bytes = bounded_bytes(&mut history, state.config.installation_history_retention, 1);
    if let Err(error) = bytes.and_then(|bytes| write_history_bytes(&dir, &bytes)) {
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
mod retention_tests {
    use super::*;

    fn entry(timestamp: u64, profile: &str) -> Entry {
        Entry {
            id: 0,
            unix_seconds: timestamp,
            mintfixed_version: "test".into(),
            changes: Vec::new(),
            profile_id: Some(profile.into()),
            global: false,
            snapshot: None,
            snapshot_note: None,
            changed_keys: Vec::new(),
        }
    }

    #[test]
    fn age_limit_removes_old_records_except_current_write() {
        let mut history = History {
            entries: vec![
                entry(1, "one"),
                entry(2, "one"),
                entry(3, "two"),
                entry(4, "one"),
            ],
            ..Default::default()
        };
        let policy = HistoryRetention {
            records_per_scope: 1,
            days: 1,
            history_mib: 4,
        };
        bounded_bytes(&mut history, policy, 1).unwrap();
        assert_eq!(
            history
                .entries
                .iter()
                .map(|e| e.unix_seconds)
                .collect::<Vec<_>>(),
            vec![4]
        );
    }

    #[test]
    fn count_limit_applies_independently_per_scope() {
        let mut history = History {
            entries: vec![
                entry(1, "one"),
                entry(2, "two"),
                entry(3, "one"),
                entry(4, "two"),
            ],
            ..Default::default()
        };
        let policy = HistoryRetention {
            records_per_scope: 1,
            ..Default::default()
        };
        bounded_bytes(&mut history, policy, 1).unwrap();
        assert_eq!(
            history
                .entries
                .iter()
                .map(|e| e.unix_seconds)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
    }

    #[test]
    fn byte_limit_prunes_old_records_before_rejecting_current_write() {
        let mut old = entry(1, "one");
        old.snapshot_note = Some("a".repeat(4 * 1024 * 1024));
        let mut history = History {
            entries: vec![old, entry(2, "one")],
            ..Default::default()
        };
        let policy = HistoryRetention {
            history_mib: 4,
            ..Default::default()
        };
        bounded_bytes(&mut history, policy, 1).unwrap();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].unix_seconds, 2);
    }

    #[test]
    fn restore_transaction_retains_both_new_records_even_at_count_limit_one() {
        let mut history = History {
            entries: vec![entry(1, "one"), entry(2, "one"), entry(3, "one")],
            ..Default::default()
        };
        let policy = HistoryRetention {
            records_per_scope: 1,
            ..Default::default()
        };
        bounded_bytes(&mut history, policy, 2).unwrap();
        assert_eq!(
            history
                .entries
                .iter()
                .map(|e| e.unix_seconds)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
        bounded_bytes(&mut history, policy, 1).unwrap();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].unix_seconds, 3);
    }
}

#[cfg(test)]
mod restore_transaction_tests {
    use super::*;

    fn entry(note: Option<&str>, changes: Vec<Change>) -> Entry {
        Entry {
            id: 0,
            unix_seconds: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            mintfixed_version: "test".into(),
            changes,
            profile_id: Some("profile".into()),
            global: false,
            snapshot: None,
            snapshot_note: note.map(str::to_owned),
            changed_keys: Vec::new(),
        }
    }

    #[test]
    fn precommit_record_survives_restart_without_claiming_success() {
        let dir = tempfile::tempdir().unwrap();
        let backup = entry(Some("Backup before restore"), vec![]);
        let mut history = History {
            entries: vec![backup, entry(Some("Restored configuration"), vec![])],
            ..Default::default()
        };
        let (before, after) =
            prepare_restore_records(&mut history, HistoryRetention::default(), 1, None).unwrap();
        write_history_bytes(dir.path(), &before).unwrap();
        let reopened = read_history(dir.path()).unwrap();
        assert_eq!(reopened.entries.len(), 1);
        assert_eq!(
            reopened.entries[0].snapshot_note.as_deref(),
            Some("Backup before restore (completion not recorded)")
        );
        write_history_bytes(dir.path(), &after).unwrap();
        let reopened = read_history(dir.path()).unwrap();
        assert_eq!(reopened.entries.len(), 2);
        assert_eq!(
            reopened.entries[1].snapshot_note.as_deref(),
            Some("Restored configuration")
        );
    }

    #[test]
    fn install_deduplicates_only_exact_recent_cache_transition() {
        let old = "https://mod.io/g/drg/m/example#12/1";
        let new = "https://mod.io/g/drg/m/example#12/2";
        let update = Change::Updated {
            before: old.into(),
            after: new.into(),
        };
        let cache = entry(Some("Cache updated"), vec![update.clone()]);
        let mut installed = entry(None, vec![update.clone(), Change::Added("other".into())]);
        remove_duplicate_cache_updates(&mut installed, std::slice::from_ref(&cache), &[]);
        assert_eq!(installed.changes, [Change::Added("other".into())]);

        let mut installed = entry(None, vec![update.clone()]);
        let completed = entry(None, vec![update.clone()]);
        remove_duplicate_cache_updates(&mut installed, &[cache, completed], &[]);
        assert_eq!(installed.changes, [update]);
    }
}

#[cfg(test)]
mod dll_history_tests {
    use super::super::model::DllBaseline;
    use super::*;

    fn baseline(enabled: bool, files: &[(&str, &str, &str)]) -> DllBaseline {
        DllBaseline {
            enabled,
            files: files
                .iter()
                .map(|(key, name, hash)| ((*key).into(), ((*name).into(), (*hash).into())))
                .collect(),
        }
    }

    #[test]
    fn dll_history_records_only_actual_changes_and_never_grants_trust() {
        let mut history = History::default();
        let initial = baseline(true, &[("a", "a.dll", "first")]);
        append_dll_history(&mut history, "dll:game".into(), initial.clone());
        append_dll_history(&mut history, "dll:game".into(), initial);
        assert_eq!(history.entries.len(), 1);
        assert_eq!(
            history.entries[0].changes,
            [Change::AddedToList("DLL: a.dll".into())]
        );
        append_dll_history(
            &mut history,
            "dll:game".into(),
            baseline(true, &[("a", "a.dll", "second"), ("b", "b.dll", "first")]),
        );
        assert_eq!(
            history.entries[1].changes,
            [
                Change::Updated {
                    before: "DLL: a.dll".into(),
                    after: "DLL: a.dll".into(),
                },
                Change::AddedToList("DLL: b.dll".into()),
            ]
        );
        append_dll_history(&mut history, "dll:game".into(), baseline(false, &[]));
        assert_eq!(
            history.entries[2].changes,
            [
                Change::Disabled("DLL mods (global setting)".into()),
                Change::RemovedFromList("DLL: a.dll".into()),
                Change::RemovedFromList("DLL: b.dll".into()),
            ]
        );
        assert!(history.entries.iter().all(|entry| {
            entry.is_dll_history()
                && !entry.has_snapshot()
                && entry
                    .changes
                    .iter()
                    .all(|change| !matches!(change, Change::Reversible(_)))
        }));
    }

    #[test]
    fn dll_installations_are_isolated_and_survive_reopening_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::default();
        append_dll_history(
            &mut history,
            "dll:one".into(),
            baseline(true, &[("a", "a.dll", "hash")]),
        );
        append_dll_history(&mut history, "dll:two".into(), baseline(true, &[]));
        save_bounded(dir.path(), &mut history, HistoryRetention::default()).unwrap();
        let mut reopened = read_history(dir.path()).unwrap();
        assert_eq!(reopened.dll_baselines.len(), 2);
        assert_eq!(reopened.entries.len(), 1);
        append_dll_history(&mut reopened, "dll:two".into(), baseline(true, &[]));
        assert_eq!(reopened.entries.len(), 1);
        append_dll_history(&mut reopened, "dll:one".into(), baseline(true, &[]));
        assert_eq!(
            reopened.entries[1].changes,
            [Change::RemovedFromList("DLL: a.dll".into())]
        );
        assert!(reopened.profiles.is_empty());
        assert!(reopened.global_baseline.is_none());
    }
}

#[cfg(test)]
mod identity_and_recovery_tests {
    use super::*;

    fn entry(timestamp: u64, profile: &str) -> Entry {
        Entry {
            id: 0,
            unix_seconds: timestamp,
            mintfixed_version: "test".into(),
            changes: Vec::new(),
            profile_id: Some(profile.into()),
            global: false,
            snapshot: None,
            snapshot_note: None,
            changed_keys: Vec::new(),
        }
    }

    fn ids(history: &History) -> Vec<u64> {
        history.entries.iter().map(|entry| entry.id).collect()
    }

    #[test]
    fn ids_are_unique_within_one_second_and_survive_pruning() {
        let mut history = History {
            entries: vec![entry(5, "one"), entry(5, "one"), entry(5, "two")],
            ..Default::default()
        };
        let policy = HistoryRetention {
            records_per_scope: 1,
            ..Default::default()
        };
        bounded_bytes(&mut history, policy, 1).unwrap();
        // Positions shifted, IDs did not.
        assert_eq!(ids(&history), [2, 3]);
        history.entries.push(entry(6, "one"));
        bounded_bytes(&mut history, policy, 1).unwrap();
        assert_eq!(ids(&history), [3, 4]);
        assert_eq!(history.position(4), Some(1));
        assert_eq!(history.position(1), None);
        assert_eq!(history.position(0), None);
    }

    #[test]
    fn pruned_ids_are_never_reused() {
        let mut history = History {
            entries: vec![entry(1, "one"), entry(2, "one")],
            ..Default::default()
        };
        history.assign_ids();
        history.entries.clear();
        history.entries.push(entry(3, "one"));
        history.assign_ids();
        assert_eq!(ids(&history), [3]);
    }

    fn quarantined(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != FILE_NAME && !name.starts_with(".tmp"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn corrupt_file_is_moved_aside_and_history_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), b"{ not json").unwrap();
        // Plain reads report the problem and change nothing.
        assert!(read_history(dir.path()).is_err());
        assert!(quarantined(dir.path()).is_empty());
        // Loading under the lock recovers and keeps the original bytes.
        assert!(load(dir.path()).unwrap().is_empty());
        let moved = quarantined(dir.path());
        assert_eq!(moved.len(), 1);
        assert!(moved[0].starts_with("installation_history.corrupt-"));
        assert_eq!(fs::read(dir.path().join(&moved[0])).unwrap(), b"{ not json");
        // Recording works again.
        let mut history = read_history(dir.path()).unwrap();
        history.entries.push(entry(1, "p"));
        save_bounded(dir.path(), &mut history, HistoryRetention::default()).unwrap();
        assert_eq!(load(dir.path()).unwrap().len(), 1);
    }

    #[test]
    fn repeated_corruption_never_overwrites_an_earlier_copy() {
        let dir = tempfile::tempdir().unwrap();
        for bytes in [&b"first"[..], b"second"] {
            fs::write(dir.path().join(FILE_NAME), bytes).unwrap();
            load(dir.path()).unwrap();
        }
        let moved = quarantined(dir.path());
        assert_eq!(moved.len(), 2);
        let mut contents: Vec<_> = moved
            .iter()
            .map(|name| fs::read(dir.path().join(name)).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, [b"first".to_vec(), b"second".to_vec()]);
    }

    #[test]
    fn invalid_entries_and_old_schemas_are_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let invalid = serde_json::json!({
            "schema": SCHEMA,
            "entries": [{"unix_seconds": 1, "mintfixed_version": "x", "changes": []}],
        });
        fs::write(dir.path().join(FILE_NAME), invalid.to_string()).unwrap();
        assert!(load(dir.path()).unwrap().is_empty());
        fs::write(
            dir.path().join(FILE_NAME),
            serde_json::json!({"schema": SCHEMA - 1, "entries": []}).to_string(),
        )
        .unwrap();
        assert!(load(dir.path()).unwrap().is_empty());
        let moved = quarantined(dir.path());
        assert_eq!(moved.len(), 2);
        assert!(
            moved
                .iter()
                .all(|name| name.starts_with("installation_history.corrupt-"))
        );
    }

    #[test]
    fn newer_schema_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let newer = serde_json::json!({"schema": SCHEMA + 1, "entries": []}).to_string();
        fs::write(dir.path().join(FILE_NAME), &newer).unwrap();
        let error = load(dir.path()).unwrap_err();
        assert!(error.contains("newer Mintfixed"), "{error}");
        assert!(
            record_with_context(dir.path(), None, None).is_err()
                || fs::read_to_string(dir.path().join(FILE_NAME)).unwrap() == newer
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(FILE_NAME)).unwrap(),
            newer
        );
        assert!(quarantined(dir.path()).is_empty());
    }
}
