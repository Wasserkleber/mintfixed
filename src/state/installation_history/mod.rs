//! Bounded local change history of verified installation selections.
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Read},
    path::Path,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) const FILE_NAME: &str = "installation_history.json";
#[cfg(test)]
const MAX_ENTRIES: usize = 50;
const MAX_BYTES: usize = 128 * 1024 * 1024;
use crate::state::HistoryRetention;
/// 6: folders belong to one profile. Older files are moved aside, not converted.
const SCHEMA: u32 = 6;

mod diff;
mod folder_changes;
mod model;
mod persistence;
mod recency;
mod reversal;

pub(crate) use model::{Change, Entry, RestorePreview, SnapshotVersionNotice, profile_key};
pub(super) use model::{ConfiguredMod, Context, SelectedMod};
#[cfg(test)]
pub(super) use persistence::record_with_context;
pub(super) use persistence::record_with_context_policy;
pub(crate) use persistence::{
    ChangeLocation, historical_specs, load, record_cache_update, record_dll_history,
    restore_snapshot, revert_change, revert_event,
};
pub(crate) use recency::{RecentChanges, recent_changes};
pub(crate) use reversal::{CacheVersionCapture, RevertAction};

use diff::{SourcedChange, sourced_differences, sourced_keys};
#[cfg(test)]
use diff::{changed_selection_keys, contextual_differences, differences};
use model::{History, ProfileBaseline, config_key, mod_label, modio_identity};
#[cfg(test)]
use persistence::mark_reverted;
use persistence::read_history;
#[cfg(test)]
use recency::recent_from_entries;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod integration_tests;
