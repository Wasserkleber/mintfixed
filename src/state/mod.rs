//! Persistent state models, profile resolution, and safe startup/loading.
//!
//! Keep the public `state::*` API stable; implementations live in focused modules.
pub mod compatibility;
pub mod config;
pub(crate) mod folders;
mod groups;
pub(crate) mod installation_history;
pub(crate) mod installation_state;
pub(crate) use groups::attach_group;
#[cfg(test)]
pub(crate) use migration::from_shared;
pub(crate) use migration::own_exported_folders;
pub(crate) mod local_consolidation;
pub(crate) mod local_files;
pub(crate) use groups::palette as group_palette;
mod migration;
mod models;
mod operations;
mod persistence;
mod preinstall;
mod profiles;
mod validation;

pub use self::config::*;
pub use self::models::*;
pub use self::operations::{InstallEntry, SelectionError};
pub use self::persistence::State;

/// Whether `spec` belongs to a component that is switched on: Bitfix scripts need Bitfix,
/// DLL mods need native mod support. Everything else always does.
pub(crate) fn component_enabled(
    spec: &crate::providers::ModSpecification,
    bitfix_enabled: bool,
    native_mods_enabled: bool,
) -> bool {
    (bitfix_enabled || !crate::bitfix::is_patch_spec(spec))
        && (native_mods_enabled || !crate::native_mods::is_native_spec(spec))
}

/// Whether the next installation installs `spec`. The one rule shared by installation,
/// verification, update detection and Diagnostics, so they cannot disagree.
pub(crate) fn install_eligible(
    spec: &crate::providers::ModSpecification,
    bitfix_enabled: bool,
    native_mods_enabled: bool,
) -> bool {
    component_enabled(spec, bitfix_enabled, native_mods_enabled)
        && mint_lib::mod_replacements::removal_for(spec).is_none()
}

/// Persisted identity; independent of names, list positions and mod URLs.
pub fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

use std::{
    collections::{BTreeMap, HashMap},
    ops::{Deref, DerefMut},
    path::PathBuf,
    sync::Arc,
};

use fs_err as fs;
use serde::{Deserialize, Serialize};
use snafu::prelude::*;

use crate::{
    Dirs,
    gui::GuiTheme,
    providers::{ModSpecification, ModStore},
};
use crate::{gui::SortBy, providers::ProviderError};
use mint_lib::{DRGInstallation, mod_info::MetaConfig};

pub(crate) fn default_true() -> bool {
    true
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[derive(Debug, Snafu)]
pub enum StateError {
    #[snafu(display("failed to deserialize user config"))]
    CfgDeserializationFailed { source: serde_json::Error },
    #[snafu(display("unsupported config version"))]
    UnsupportedCfgVersion,
    #[snafu(display("failed to read config.json"))]
    CfgReadFailed { source: std::io::Error },
    #[snafu(display("failed to save config"))]
    CfgSaveFailed { source: std::io::Error },
    #[snafu(display("failed to write configuration at {}: {source}", path.display()))]
    CfgWriteAtPathFailed {
        path: PathBuf,
        source: Box<StateError>,
    },
    #[snafu(display("failed to serialize user config"))]
    CfgSerializationFailed { source: serde_json::Error },
    #[snafu(transparent)]
    IoError { source: std::io::Error },
    #[snafu(transparent)]
    PersistError { source: tempfile::PersistError },
    #[snafu(transparent)]
    ProviderError { source: ProviderError },
    #[snafu(display("failed to deserialize mod data"))]
    ModDataDeserializationFailed { source: serde_json::Error },
    #[snafu(display("unsupported mod data version: {version}"))]
    UnsupportedModDataVersion { version: String },
    #[snafu(display("invalid mod data: {reason}"))]
    InvalidModData { reason: String },
    #[snafu(display("failed to deserialize legacy profiles"))]
    LegacyProfilesDeserializationFailed { source: serde_json::Error },
    #[snafu(display("invalid bundled mod.io preset: {reason}"))]
    InvalidBundledPreset { reason: String },
}
