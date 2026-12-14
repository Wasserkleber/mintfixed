//! Configuration snapshots, change ownership and checked reversals.
use super::*;
use crate::state::{ModData_v0_1_0, ModOrGroup, State};
use serde_json::Value;

mod attribution;
mod cache_versions;
mod candidates;
mod edit;
mod groups;
mod preview;
mod snapshot;

pub(super) use attribution::build_delta;
use attribution::{attachment_members, member_index, member_key, suppress_group_diagnostics};
pub(crate) use cache_versions::CacheVersionCapture;
use candidates::*;
pub(crate) use edit::RevertAction;
use edit::*;
use groups::group_structure_changes;
pub(super) use snapshot::Snapshot;
use snapshot::*;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod snapshot_tests;
