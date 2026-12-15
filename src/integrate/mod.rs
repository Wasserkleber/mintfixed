#[path = "assets/blueprint_guard.rs"]
mod blueprint_guard;
#[path = "pak/bundle_writer.rs"]
mod bundle_writer;

use self::bundle_writer::ModBundleWriter;
#[path = "assets/paths.rs"]
mod asset_paths;
mod assets;
pub(crate) mod conflict_report;
pub(crate) mod metadata_cache;
mod mod_inputs;
mod orchestration;
#[path = "pak/reader.rs"]
mod pak_reader;
mod patches;
mod unchanged;
mod uninstall;

use self::asset_paths::supported_registry_asset_path;
use self::assets::{collect_dir_files, format_soft_class};
pub use self::orchestration::integrate;
pub(crate) use self::orchestration::integrate_with_report;
pub(crate) use self::pak_reader::PakSource;
use self::patches::{
    SPAWN_MODS_PATH, hook_pcb, keep_untagged_session, patch, patch_modding_tab,
    patch_modding_tab_item, patch_server_list_entry, patch_spawn_mods,
};
pub use self::uninstall::uninstall;

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, BufWriter, Cursor, ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};

use fs_err as fs;

use serde::Deserialize;
use snafu::{Whatever, prelude::*};
use tracing::{info, warn};
use uasset_utils::asset_registry::{AssetRegistry, Readable as _, Writable as _};
use uasset_utils::paths::PakPath;
use uasset_utils::splice::{
    AssetVersion, TrackedStatement, extract_tracked_statements, inject_tracked_statements, walk,
};
use unreal_asset::AssetBuilder;
use unreal_asset::engine_version::EngineVersion;

use crate::mod_lints::LintError;
use crate::providers::{ModInfo, ProviderError};
use mint_lib::DRGInstallation;
use mint_lib::mod_info::MetaConfig;

use unreal_asset::{
    Asset,
    exports::ExportBaseTrait,
    flags::EObjectFlags,
    kismet::{
        EExprToken, ExByteConst, ExCallMath, ExLet, ExLetObj, ExLocalVariable, ExRotationConst,
        ExSelf, ExSoftObjectConst, ExStringConst, ExVectorConst, FieldPath, KismetPropertyPointer,
    },
    kismet::{ExFalse, KismetExpression},
    types::PackageIndex,
    types::vector::Vector,
};

static INTEGRATION_DIR: include_dir::Dir<'_> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/assets/integration");

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
pub enum IntegrationError {
    #[snafu(display("{} mod archives failed validation. See Diagnostics.", errors.len()))]
    ArchiveErrors { errors: Vec<IntegrationError> },
    #[snafu(display("{} mod downloads failed", errors.len()))]
    DownloadErrors { errors: Vec<IntegrationError> },
    #[snafu(display("mod {:?}: download failed: {source}", mod_info.name))]
    CtxtDownloadError {
        source: Box<ProviderError>,
        mod_info: Box<ModInfo>,
    },
    #[snafu(display("unable to determine DRG installation at provided path {}", path.display()))]
    DrgInstallationNotFound { path: PathBuf },
    #[snafu(transparent)]
    IoError { source: std::io::Error },
    #[snafu(transparent)]
    RepakError { source: repak::Error },
    #[snafu(transparent)]
    UnrealAssetError { source: unreal_asset::Error },
    #[snafu(display("mod {:?}: I/O error encountered during its processing", mod_info.name))]
    CtxtIoError {
        source: std::io::Error,
        mod_info: Box<ModInfo>,
    },
    #[snafu(display("mod {:?}: repak error encountered during its processing", mod_info.name))]
    CtxtRepakError {
        source: repak::Error,
        mod_info: Box<ModInfo>,
    },
    #[snafu(display(
        "mod {:?}: modfile {} contains unexpected prefix",
        mod_info.name,
        modfile_path
    ))]
    ModfileInvalidPrefix {
        mod_info: Box<ModInfo>,
        modfile_path: String,
    },
    #[snafu(display(
        "mod {:?}: invalid PAK asset path '{}' (mount point '{}'). The asset cannot be mapped to a supported Deep Rock Galactic content path. DRG game assets belong under 'FSD/Content/...'; engine content uses 'Engine/...'. The PAK may target another game or have an incorrect mount point. Use a DRG-compatible archive or contact the author. This is not a missing DRG installation path.",
        mod_info.name,
        asset_path,
        mount_point,
    ))]
    ModfileInvalidAssetPath {
        mod_info: Box<ModInfo>,
        asset_path: String,
        mount_point: String,
    },
    #[snafu(display(
        "mod {:?}: could not inspect {count} asset(s). Installation was allowed; compatibility is unverified. {details}",
        mod_info.name,
    ))]
    ModfileAssetInspection {
        mod_info: Box<ModInfo>,
        count: usize,
        details: String,
    },
    #[snafu(display(
        "mod {:?}: failed to integrate: {source}",
        mod_info.name,
    ))]
    CtxtGenericError {
        source: Box<dyn std::error::Error + Send + Sync>,
        mod_info: Box<ModInfo>,
    },
    #[snafu(transparent)]
    ProviderError { source: ProviderError },
    #[snafu(display(
        "This mod requires UE4SS and does not contain a PAK file. UE4SS mods are not supported by mintfixed."
    ))]
    UnsupportedUe4ss,
    #[snafu(display("ZIP archive does not contain a PAK file"))]
    ArchiveMissingPak,
    #[snafu(display("integration error: {msg}"))]
    VersionConflicts { count: usize, msg: String },
    #[snafu(display("integration error: {msg}"))]
    GenericError { msg: String },
    #[snafu(transparent)]
    JoinError { source: tokio::task::JoinError },
    #[snafu(transparent)]
    LintError { source: LintError },
    #[snafu(display("self update failed: {source:?}"))]
    SelfUpdateFailed {
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl IntegrationError {
    pub(crate) fn mod_info(&self) -> Option<&ModInfo> {
        match self {
            Self::CtxtIoError { mod_info, .. }
            | Self::CtxtRepakError { mod_info, .. }
            | Self::CtxtGenericError { mod_info, .. }
            | Self::CtxtDownloadError { mod_info, .. }
            | Self::ModfileInvalidPrefix { mod_info, .. }
            | Self::ModfileInvalidAssetPath { mod_info, .. }
            | Self::ModfileAssetInspection { mod_info, .. } => Some(mod_info.as_ref()),
            _ => None,
        }
    }

    pub fn opt_mod_id(&self) -> Option<u32> {
        match self {
            IntegrationError::CtxtIoError { mod_info, .. }
            | IntegrationError::CtxtRepakError { mod_info, .. }
            | IntegrationError::CtxtGenericError { mod_info, .. }
            | IntegrationError::CtxtDownloadError { mod_info, .. }
            | IntegrationError::ModfileInvalidPrefix { mod_info, .. }
            | IntegrationError::ModfileInvalidAssetPath { mod_info, .. }
            | IntegrationError::ModfileAssetInspection { mod_info, .. } => mod_info.modio_id,
            IntegrationError::ProviderError { source } => source.opt_mod_id(),
            _ => None,
        }
    }
}
