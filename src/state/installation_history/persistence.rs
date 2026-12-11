use super::*;

// Older versions wrote complete snapshots. Convert them to differences on read.
// Their labels lack reliable source identities and local digests, so establish a
// fresh baseline at the next verified installation instead of inventing changes.
#[derive(Deserialize)]
struct LegacyEntry {
    unix_seconds: u64,
    mintfixed_version: String,
    mods: Vec<String>,
}

pub(super) fn read_history(dir: &Path) -> Result<History, String> {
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
                        profile_transition: None,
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

// Pass None for a verified installation while recording is disabled. Break the
// comparison chain so re-enabling does not attribute unrecorded changes to a
// later installation. Never record the disabled selection itself.
pub(in crate::state) fn record_with_context(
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
                let (changes, changed_keys) = reversal::build_delta(
                    before,
                    &mods,
                    history.context.as_ref(),
                    context.as_ref(),
                );
                if !changes.is_empty() {
                    let profile_transition = history
                        .context
                        .as_ref()
                        .zip(context.as_ref())
                        .and_then(|(old, new)| old.profile_transition(new));
                    history.entries.push(Entry {
                        unix_seconds: SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        mintfixed_version: version.to_owned(),
                        changes,
                        profile_transition,
                        changed_keys,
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

// A history row is identified by its recorded position, timestamp and exact
// action. Reject stale UI selections instead of marking a different occurrence.
pub(super) fn mark_reverted(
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
