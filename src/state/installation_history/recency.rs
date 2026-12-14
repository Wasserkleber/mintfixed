use super::*;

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

pub(super) fn recent_from_entries(entries: &[Entry]) -> RecentChanges {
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

pub(crate) fn recent_changes(dir: &Path, profile: &str) -> Result<RecentChanges, String> {
    let mut history = read_history(dir)?;
    let id = model::profile_key(profile);
    history
        .entries
        .retain(|entry| !entry.global && entry.profile_id.as_deref() == Some(id.as_str()));
    Ok(recent_from_entries(&history.entries))
}
