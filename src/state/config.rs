use std::io::Write;
use std::path::Path;

use serde::de::DeserializeOwned;

use super::*;

pub trait ConfigTrait: std::fmt::Debug + Default + Serialize + DeserializeOwned {}
impl<T> ConfigTrait for T where T: std::fmt::Debug + Default + Serialize + DeserializeOwned {}

pub(crate) type SharedWriter<C> = fn(&Path, &C) -> Result<(), StateError>;

/// Wrapper around an object that is written to a file when dropped
#[derive(Debug)]
pub struct ConfigWrapper<C: ConfigTrait> {
    shared_writer: Option<SharedWriter<C>>,
    save_revision: std::sync::atomic::AtomicU64,
    path: Option<PathBuf>,
    config: C,
}

impl<C: ConfigTrait> ConfigWrapper<C> {
    /// Creates a new file backed config object that is automatically saved when dropped
    pub fn new<P: AsRef<Path>>(path: P, config: C) -> Self {
        Self {
            config,
            save_revision: Default::default(),
            path: Some(path.as_ref().to_path_buf()),
            shared_writer: None,
        }
    }

    /// Create wrapper that lives only in memory and has no file backing
    pub fn memory(config: C) -> Self {
        Self {
            save_revision: Default::default(),
            config,
            path: None,
            shared_writer: None,
        }
    }

    /// Attach a compatibility writer to this file-backed native configuration.
    pub(crate) fn with_shared_writer(mut self, writer: SharedWriter<C>) -> Self {
        self.shared_writer = Some(writer);
        self
    }

    /// Try our best to ensure that the config written is complete to protect against partial
    /// or broken config writes if the tool crashes or is killed.
    ///
    /// This is achieved, best-effort, by writing to a temporary file then replacing the target file
    /// with the temporary file.
    ///
    /// See <https://stackoverflow.com/questions/70362352/atomic-file-create-write>.
    pub fn save(&self) -> Result<(), StateError> {
        if let Err(error) = self.save_with_shared_result()? {
            // Native persistence already succeeded. Returning a shared-write error
            // would cause callers to roll back memory while native disk state is committed.
            tracing::warn!(%error, "Native configuration saved; shared compatibility copy could not be synchronized");
        }
        Ok(())
    }

    pub(crate) fn save_with_shared_result(&self) -> Result<Result<(), StateError>, StateError> {
        if let Some(final_path) = &self.path {
            write_atomic(final_path, &self.config).map_err(|source| {
                StateError::CfgWriteAtPathFailed {
                    path: final_path.clone(),
                    source: Box::new(source),
                }
            })?;
        }
        self.save_revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(match (&self.path, self.shared_writer) {
            (Some(path), Some(write)) => write(path, &self.config),
            _ => Ok(()),
        })
    }

    /// A copy of the in-memory data to hand to [`Self::save_or_restore`].
    pub(crate) fn snapshot(&self) -> <C as std::ops::Deref>::Target
    where
        C: std::ops::Deref,
        <C as std::ops::Deref>::Target: Clone,
    {
        (*self.config).clone()
    }

    /// Save, or put `before` back when the save fails, so memory never holds an edit the
    /// file does not.
    pub(crate) fn save_or_restore(
        &mut self,
        before: <C as std::ops::Deref>::Target,
    ) -> Result<(), StateError>
    where
        C: std::ops::DerefMut,
        <C as std::ops::Deref>::Target: Sized,
    {
        let result = self.save();
        if result.is_err() {
            *self.config = before;
        }
        result
    }

    pub fn revision(&self) -> u64 {
        self.save_revision
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl<C: ConfigTrait> std::ops::Deref for ConfigWrapper<C> {
    type Target = C;
    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl<C: ConfigTrait> std::ops::DerefMut for ConfigWrapper<C> {
    fn deref_mut(&mut self) -> &mut C {
        &mut self.config
    }
}

impl<C: ConfigTrait> Drop for ConfigWrapper<C> {
    fn drop(&mut self) {
        if let Err(error) = self.save() {
            // Drop must not panic, especially while unwinding another error.
            let _ = writeln!(
                std::io::stderr(),
                "mintfixed: configuration auto-save failed: {error}"
            );
            tracing::error!(%error, "configuration auto-save failed");
        }
    }
}

/// Sync the complete temporary file before atomically replacing the destination.
pub(super) fn write_atomic(path: &Path, value: &impl Serialize) -> Result<(), StateError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&serde_json::to_vec_pretty(value).context(CfgSerializationFailedSnafu)?)
        .context(CfgSaveFailedSnafu)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[obake::versioned]
#[obake(version("0.0.0"))]
#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub provider_parameters: HashMap<String, HashMap<String, String>>,
    pub drg_pak_path: Option<PathBuf>,
    /// When configured, newly discovered local mods are added to the active profile.
    #[serde(default)]
    pub local_mod_folder: Option<PathBuf>,
    pub gui_theme: Option<GuiTheme>,
    pub sorting_config: Option<SortingConfig>,
    #[serde(default)]
    pub mod_tags: ModTagDisplay,
    // notag's config "0.1.0" adds these two; kept (unused here) so a notag install gets its settings back.
    #[serde(default = "default_true")]
    pub confirm_deletion: bool,
    #[serde(default = "default_true")]
    pub show_changelog: bool,
    /// Install and autolaunch the pinned BP-Crash-Reporter on integrate.
    #[serde(default = "default_true")]
    pub bundled_crash_reporter: bool,
    /// Native Lua binary patches are explicitly opt-in, including for existing configs.
    #[serde(default)]
    pub bitfix_enabled: bool,
    /// Global opt-in for DLL integration. Existing configs retain their previous behavior;
    /// newly created configs default to off.
    #[serde(default = "default_true")]
    pub native_mods_enabled: bool,
    /// Open a separate Windows console for GUI launches, on the next restart.
    #[serde(default)]
    pub show_startup_console: bool,
    /// Stop Update cache when a mod can't be refreshed for a reason that may
    /// pass (network, rate limit, auth) instead of warning and keeping its
    /// cached version. Mods mod.io has removed never stop it.
    #[serde(default)]
    pub strict_cache_update: bool,
    /// Before Update cache, move the cache entries of mods no profile or
    /// group references into deprecated_mods.json. Off by default: those
    /// mods stay cached and are refreshed best-effort like any other.
    #[serde(default)]
    pub archive_unused_on_update: bool,
    /// Keep a bounded, local history of changes between verified installations.
    #[serde(default = "default_true")]
    pub installation_history_enabled: bool,
    #[serde(default = "default_true")]
    pub check_mod_updates_on_startup: bool,
    #[serde(default)]
    pub installation_history_retention: HistoryRetention,
    /// Native (DLL) mods the user explicitly trusted: profile path -> SHA-256 of the file they
    /// reviewed. A changed file is untrusted again.
    #[serde(default)]
    pub native_mods_trusted: std::collections::BTreeMap<String, String>,
    /// Last explicitly confirmed ordered DLL snapshot; not a trust or authorization grant.
    #[serde(default)]
    pub native_mods_last_confirmation: Option<String>,
    /// When the UE4SS background library is staged: only while an enabled UE4SS mod needs it
    /// (`auto`, the default), always, or never. The library's own trust is the tree hash under
    /// `mint_lib::ue4ss_manifest::LIBRARY_TRUST_KEY` in `native_mods_trusted`.
    #[serde(default)]
    pub ue4ss_library_mode: mint_lib::ue4ss_manifest::LibraryMode,
    /// Lint checks left enabled in Diagnostics. None means the built-in defaults.
    #[serde(default)]
    pub lint_enabled_checks: Option<Vec<String>>,
}

/// User-selected bounds for history records. The physical mod
/// cache is shared, so this is not a cache-download storage limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryRetention {
    pub records_per_scope: u32,
    pub days: u32,
    pub history_mib: u32,
}

impl Default for HistoryRetention {
    fn default() -> Self {
        Self {
            records_per_scope: 50,
            days: 0,
            history_mib: 32,
        }
    }
}

impl HistoryRetention {
    pub(crate) fn normalized(self) -> Self {
        Self {
            records_per_scope: self.records_per_scope.clamp(1, 1000),
            days: self.days.min(3650),
            history_mib: self.history_mib.clamp(4, 128),
        }
    }

    pub(crate) fn byte_limit(self) -> usize {
        self.normalized().history_mib as usize * 1024 * 1024
    }
}

/// How the mod list shows a mod's mod.io tags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModTagDisplay {
    #[default]
    Full,
    /// Only approval and RequiredByAll, as one to three letters.
    Short,
    Off,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SortingConfig {
    pub sort_category: SortBy,
    pub is_ascending: bool,
}

impl Default for SortingConfig {
    fn default() -> Self {
        Self {
            sort_category: SortBy::Enabled,
            is_ascending: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "version")]
pub enum VersionAnnotatedConfig {
    // notag's "0.1.0" is this layout plus the two flags above; read it too. We still write our own "0.0.0".
    #[serde(rename = "0.0.0", alias = "0.1.0")]
    V0_0_0(Config!["0.0.0"]),
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MaybeVersionedConfig {
    Versioned(VersionAnnotatedConfig),
    Legacy(Config!["0.0.0"]),
}

impl Default for MaybeVersionedConfig {
    fn default() -> Self {
        MaybeVersionedConfig::Versioned(Default::default())
    }
}

impl Default for VersionAnnotatedConfig {
    fn default() -> Self {
        VersionAnnotatedConfig::V0_0_0(Default::default())
    }
}

impl Deref for VersionAnnotatedConfig {
    type Target = Config!["0.0.0"];

    fn deref(&self) -> &Self::Target {
        match self {
            VersionAnnotatedConfig::V0_0_0(cfg) => cfg,
            VersionAnnotatedConfig::Unsupported => unreachable!(),
        }
    }
}

impl DerefMut for VersionAnnotatedConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            VersionAnnotatedConfig::V0_0_0(cfg) => cfg,
            VersionAnnotatedConfig::Unsupported => unreachable!(),
        }
    }
}

impl Default for Config!["0.0.0"] {
    fn default() -> Self {
        Self {
            provider_parameters: Default::default(),
            drg_pak_path: DRGInstallation::find()
                .as_ref()
                .map(DRGInstallation::main_pak),
            local_mod_folder: None,
            gui_theme: Some(GuiTheme::Dark),
            sorting_config: None,
            mod_tags: Default::default(),
            confirm_deletion: true,
            show_changelog: true,
            bundled_crash_reporter: true,
            bitfix_enabled: false,
            native_mods_enabled: false,
            show_startup_console: false,
            strict_cache_update: false,
            archive_unused_on_update: false,
            installation_history_enabled: true,
            check_mod_updates_on_startup: true,
            installation_history_retention: Default::default(),
            native_mods_trusted: Default::default(),
            native_mods_last_confirmation: None,
            ue4ss_library_mode: Default::default(),
            lint_enabled_checks: None,
        }
    }
}

impl From<&VersionAnnotatedConfig> for MetaConfig {
    fn from(value: &VersionAnnotatedConfig) -> Self {
        MetaConfig {
            bundled_crash_reporter: value.bundled_crash_reporter,
            bitfix_enabled: value.bitfix_enabled,
            native_mods_enabled: value.native_mods_enabled,
            native_mods_trusted: value.native_mods_trusted.clone(),
            native_mods_approved: None,
            native_data_dir: None,
            ue4ss_mode: value.ue4ss_library_mode,
        }
    }
}

#[cfg(test)]
mod state_config_save_failure_tests {
    use super::*;

    #[test]
    fn ue4ss_library_mode_defaults_to_auto_for_new_and_legacy_configurations() {
        use mint_lib::ue4ss_manifest::LibraryMode;
        let fresh = <Config!["0.0.0"]>::default();
        assert_eq!(fresh.ue4ss_library_mode, LibraryMode::Auto);
        let mut legacy = serde_json::to_value(&fresh).unwrap();
        legacy.as_object_mut().unwrap().remove("ue4ss_library_mode");
        let loaded: Config!["0.0.0"] = serde_json::from_value(legacy).unwrap();
        assert_eq!(loaded.ue4ss_library_mode, LibraryMode::Auto);
        for (mode, text) in [
            (LibraryMode::Auto, "auto"),
            (LibraryMode::Always, "always"),
            (LibraryMode::Off, "off"),
        ] {
            assert_eq!(serde_json::to_value(mode).unwrap(), text);
        }
    }

    #[test]
    fn native_mods_master_switch_defaults_off_and_preserves_legacy_authorization() {
        let mut fresh = <Config!["0.0.0"]>::default();
        assert!(!fresh.native_mods_enabled);
        fresh
            .native_mods_trusted
            .insert("a.dll".into(), "hash".into());
        let mut old = serde_json::to_value(&fresh).unwrap();
        old.as_object_mut().unwrap().remove("native_mods_enabled");
        let loaded: Config!["0.0.0"] = serde_json::from_value(old).unwrap();
        assert!(loaded.native_mods_enabled);
        assert_eq!(loaded.native_mods_trusted, fresh.native_mods_trusted);
        let roundtrip: Config!["0.0.0"] =
            serde_json::from_value(serde_json::to_value(&fresh).unwrap()).unwrap();
        assert!(!roundtrip.native_mods_enabled);
        assert_eq!(roundtrip.native_mods_trusted, fresh.native_mods_trusted);
    }

    #[test]
    fn bitfix_defaults_to_off_for_new_and_legacy_configurations() {
        let fresh = <Config!["0.0.0"]>::default();
        assert!(!fresh.bitfix_enabled);
        let mut legacy = serde_json::to_value(&fresh).unwrap();
        legacy.as_object_mut().unwrap().remove("bitfix_enabled");
        let loaded: Config!["0.0.0"] = serde_json::from_value(legacy).unwrap();
        assert!(!loaded.bitfix_enabled);
    }

    #[test]
    fn native_confirmation_receipt_defaults_to_none_and_roundtrips() {
        let mut config = VersionAnnotatedConfig::default();
        assert!(config.native_mods_last_confirmation.is_none());
        config.native_mods_last_confirmation = Some("receipt".into());
        let value = serde_json::to_value(&config).unwrap();
        let loaded: VersionAnnotatedConfig = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(
            loaded.native_mods_last_confirmation.as_deref(),
            Some("receipt")
        );
        let mut legacy = value;
        legacy
            .as_object_mut()
            .unwrap()
            .remove("native_mods_last_confirmation");
        let loaded: VersionAnnotatedConfig = serde_json::from_value(legacy).unwrap();
        assert!(loaded.native_mods_last_confirmation.is_none());
    }

    #[test]
    fn startup_console_is_opt_in_and_persisted() {
        let mut config = VersionAnnotatedConfig::default();
        assert!(!config.show_startup_console);
        let mut old = serde_json::to_value(&config).unwrap();
        old.as_object_mut().unwrap().remove("show_startup_console");
        let old: VersionAnnotatedConfig = serde_json::from_value(old).unwrap();
        assert!(!old.show_startup_console);
        config.show_startup_console = true;
        let loaded: VersionAnnotatedConfig =
            serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
        assert!(loaded.show_startup_console);
    }

    #[test]
    fn installation_history_defaults_on_and_respects_explicit_opt_out() {
        let mut config = VersionAnnotatedConfig::default();
        assert!(config.installation_history_enabled);
        let mut legacy = serde_json::to_value(&config).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("installation_history_enabled");
        let loaded: VersionAnnotatedConfig = serde_json::from_value(legacy).unwrap();
        assert!(loaded.installation_history_enabled);
        config.installation_history_enabled = false;
        let loaded: VersionAnnotatedConfig =
            serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
        assert!(!loaded.installation_history_enabled);
    }

    #[test]
    fn legacy_elytras_pak_fix_preference_is_ignored() {
        let current = serde_json::to_value(VersionAnnotatedConfig::default()).unwrap();
        assert!(current.get("elytras_pak_fix_recommendations").is_none());
        for enabled in [false, true] {
            let mut legacy = current.clone();
            legacy.as_object_mut().unwrap().insert(
                "elytras_pak_fix_recommendations".to_owned(),
                serde_json::Value::Bool(enabled),
            );
            let loaded: VersionAnnotatedConfig = serde_json::from_value(legacy).unwrap();
            assert_eq!(serde_json::to_value(loaded).unwrap(), current);
        }
    }

    #[test]
    fn failed_save_reports_exact_file_and_drop_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("missing-parent").join("config.json");
        let wrapper = ConfigWrapper::new(&target, serde_json::Value::Null);
        let error = wrapper.save().unwrap_err();
        assert!(error.to_string().contains(&target.display().to_string()));
        assert_eq!(wrapper.revision(), 0);
        // This used to panic in Drop when its temporary file could not be created.
        drop(wrapper);
    }

    #[test]
    fn successful_explicit_save_advances_revision_and_persists_json() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("config.json");
        let wrapper = ConfigWrapper::new(&target, serde_json::Value::Null);
        wrapper.save().unwrap();
        assert_eq!(wrapper.revision(), 1);
        assert_eq!(std::fs::read_to_string(&target).unwrap().trim(), "null");
    }
}
