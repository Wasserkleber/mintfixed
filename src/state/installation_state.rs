//! Persistent installation verification shared by the GUI and CLI.
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime},
};

use mint_lib::{DRGInstallation, mod_info::MetaConfig};
use serde::{Deserialize, Serialize};

use super::{InstallEntry, State, config::write_atomic};
use crate::providers::ModSpecification;

const SCHEMA: u32 = 2;
const FILE_NAME: &str = "installation_state.json";
const RECHECK_INTERVAL: Duration = Duration::from_secs(5);
type Revision = (u64, u64, (u64, u64));

/// One-way gate for a single job. Once integration starts, cancellation must
/// not detach a live spawn_blocking writer and permit another installation.
#[derive(Default)]
pub(crate) struct InstallGate(AtomicU8);
impl InstallGate {
    pub(crate) fn cancellable(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
    pub(crate) fn cancel(&self) -> bool {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    pub(crate) fn begin_writes(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp {
    size: u64,
    modified: SystemTime,
}

impl FileStamp {
    fn read(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self {
            size: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }
}

type Digest = [u8; 32];
type DigestCache = HashMap<PathBuf, (FileStamp, Digest)>;
static LOCAL_DIGESTS: OnceLock<Mutex<DigestCache>> = OnceLock::new();
static BUILD_DIGEST: OnceLock<Option<Digest>> = OnceLock::new();

fn build_digest() -> Option<Digest> {
    // Hash source/build inputs rather than nondeterministic executable bytes.
    *BUILD_DIGEST.get_or_init(|| {
        hex::decode(env!("MINTFIXED_INSTALL_BUILD_ID"))
            .ok()?
            .try_into()
            .ok()
    })
}

// Always hash actual source files for a completed install. UI background checks
// reuse the digest only while file metadata is unchanged. No archive reads on the GUI thread.
fn local_digest(path: &Path, force: bool) -> Option<Digest> {
    let stamp = FileStamp::read(path)?;
    let cache = LOCAL_DIGESTS.get_or_init(Default::default);
    if !force
        && let Some((old, digest)) = cache.lock().ok()?.get(path)
        && old == &stamp
    {
        return Some(*digest);
    }
    let digest = crate::mod_identity::local_digest(path).ok()?;
    if FileStamp::read(path)? != stamp {
        return None;
    }
    let mut cache = cache.lock().ok()?;
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(path.to_owned(), (stamp, digest));
    Some(digest)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    specification: String,
    resolved: Option<String>,
    local_digest: Option<Digest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Fingerprint {
    mintfixed_version: String,
    build_digest: Digest,
    game_pak: PathBuf,
    game_file: FileStamp,
    bundled_crash_reporter: bool,
    bitfix_enabled: bool,
    /// Old fingerprints predate the master switch and allowed native mods.
    #[serde(default = "legacy_native_mods_enabled")]
    native_mods_enabled: bool,
    /// Native DLL trust: a granted or revoked trust changes what an install would do.
    #[serde(default)]
    native_mods_trusted: std::collections::BTreeMap<String, String>,
    /// When the UE4SS library is staged. Old fingerprints predate it and mean the default.
    #[serde(default)]
    ue4ss_library_mode: mint_lib::ue4ss_manifest::LibraryMode,
    entries: Vec<Entry>,
}

fn legacy_native_mods_enabled() -> bool {
    true
}

impl Fingerprint {
    pub(crate) fn capture(
        game_pak: &Path,
        config: &MetaConfig,
        entries: &[InstallEntry],
        resolution: impl FnMut(&ModSpecification) -> Option<String>,
    ) -> Option<Self> {
        Self::capture_inner(game_pak, config, entries, resolution, true)
    }

    fn capture_inner(
        game_pak: &Path,
        config: &MetaConfig,
        entries: &[InstallEntry],
        mut resolution: impl FnMut(&ModSpecification) -> Option<String>,
        force: bool,
    ) -> Option<Self> {
        let entries = entries
            .iter()
            .filter(|entry| config.bitfix_enabled || !crate::bitfix::is_patch_spec(&entry.spec))
            .filter(|entry| {
                config.native_mods_enabled || !crate::native_mods::is_native_spec(&entry.spec)
            })
            .filter(|entry| mint_lib::mod_replacements::removal_for(&entry.spec).is_none())
            .map(|entry| {
                let local = !entry.spec.url.contains("://");
                Some(Entry {
                    specification: entry.spec.url.clone(),
                    resolved: if local {
                        None
                    } else {
                        Some(resolution(&entry.spec)?)
                    },
                    local_digest: if local {
                        Some(local_digest(Path::new(&entry.spec.url), force)?)
                    } else {
                        None
                    },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            mintfixed_version: mint_lib::built_info::version().to_owned(),
            build_digest: build_digest()?,
            game_pak: game_pak.to_owned(),
            game_file: FileStamp::read(game_pak)?,
            bundled_crash_reporter: config.bundled_crash_reporter,
            bitfix_enabled: config.bitfix_enabled,
            native_mods_enabled: config.native_mods_enabled,
            native_mods_trusted: config.native_mods_trusted.clone(),
            ue4ss_library_mode: config.ue4ss_mode,
            entries,
        })
    }
}

// Record only install-owned outputs or Lua scripts that actually affect Bitfix.
// Never include volatile logs, crash reports, or process/status files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ComponentStamp {
    metadata: FileStamp,
    digest: Option<Digest>,
}

fn same_component(
    old: Option<&Option<ComponentStamp>>,
    new: Option<&Option<ComponentStamp>>,
) -> bool {
    match (old.and_then(Option::as_ref), new.and_then(Option::as_ref)) {
        (None, None) => true,
        (Some(old), Some(new)) => match (old.digest, new.digest) {
            (Some(old_hash), Some(new_hash)) => old_hash == new_hash,
            (None, None) => old.metadata == new.metadata,
            _ => false,
        },
        _ => false,
    }
}

fn components(
    desired: &Fingerprint,
    force: bool,
) -> Option<BTreeMap<PathBuf, Option<ComponentStamp>>> {
    let installation = DRGInstallation::from_pak_path(&desired.game_pak).ok()?;
    let bin = installation.binaries_directory();
    let mut files = BTreeMap::new();
    let mut add = |path: PathBuf, required: bool| -> Option<()> {
        let stamp = match FileStamp::read(&path) {
            Some(metadata) => {
                // The merged PAK may be several GB; do not hash it for status checks.
                let digest = if path.file_name().is_some_and(|n| n == "mods_P.pak") {
                    None
                } else {
                    Some(local_digest(&path, force)?)
                };
                Some(ComponentStamp { metadata, digest })
            }
            None if required => return None,
            None => None,
        };
        files.insert(path, stamp);
        Some(())
    };
    add(installation.paks_path().join("mods_P.pak"), true)?;
    #[cfg(feature = "hook")]
    {
        add(
            bin.join(installation.installation_type.hook_dll_name()),
            true,
        )?;
        let reporter = bin.join("mintfixed-bpcrash");
        add(
            reporter.join("disabled"),
            !desired.bundled_crash_reporter && reporter.is_dir(),
        )?;
        if desired.bundled_crash_reporter {
            if reporter.join("disabled").exists() {
                return None;
            }
            add(reporter.join("bpcrash.exe"), true)?;
            add(crate::crash_reporter::installation_marker(&bin), true)?;
            add(reporter.join("crash_context.json"), true)?;
        }
    }
    // The native mod manifest and every DLL it lists: a revoke that removed one shows here.
    for (index, path) in crate::native_mods::installed_files(&bin)
        .into_iter()
        .enumerate()
    {
        add(path, index > 0)?;
    }
    if desired.bitfix_enabled {
        let dir = bin.join("bitfix");
        let mut has_lua = false;
        add(bin.join("d3d9.dll.disabled"), false)?;
        add(dir.join("mint_installed.txt"), false)?;
        match fs::read_dir(&dir) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry.ok()?.path();
                    if path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("lua"))
                    {
                        has_lua = true;
                        add(path, true)?;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        add(
            bin.join("d3d9.dll"),
            has_lua
                && matches!(
                    installation.installation_type,
                    mint_lib::DRGInstallationType::Steam
                ),
        )?;
    }
    Some(files)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_id: Option<String>,
    schema: u32,
    fingerprint: Fingerprint,
    components: BTreeMap<PathBuf, Option<ComponentStamp>>,
}

impl Record {
    pub(crate) fn set_profile_id(&mut self, profile_id: Option<String>) {
        self.profile_id = profile_id;
    }

    /// The new installation's actual Latest mod.io files, for reconciling
    /// informational update badges without refreshing provider metadata.
    pub(crate) fn installed_modio_update_candidates(&self) -> Option<ModioUpdateCandidates> {
        let selection: Vec<_> = self
            .fingerprint
            .entries
            .iter()
            .map(|entry| entry.specification.clone())
            .collect();
        verified_update_candidates(self, &self.fingerprint.game_pak, &selection)
    }

    pub(crate) fn capture(fingerprint: Fingerprint) -> Option<Self> {
        let components = components(&fingerprint, true)?;
        Some(Self {
            profile_id: None,
            schema: SCHEMA,
            fingerprint,
            components,
        })
    }

    fn reasons(
        &self,
        desired: &Fingerprint,
        actual: Option<BTreeMap<PathBuf, Option<ComponentStamp>>>,
    ) -> Vec<String> {
        let before = &self.fingerprint;
        let mut reasons = Vec::new();
        if before.build_digest != desired.build_digest
            || before.mintfixed_version != desired.mintfixed_version
        {
            reasons.push("Mintfixed build changed".into());
        }
        if before.game_pak != desired.game_pak {
            reasons.push("DRG installation changed".into());
        } else if before.game_file != desired.game_file {
            reasons.push("DRG game PAK changed".into());
        }
        if before.bundled_crash_reporter != desired.bundled_crash_reporter {
            reasons.push("BP-Crash-Reporter setting changed".into());
        }
        // Compare Bitfix scripts separately from normal mods, without changing
        // the stored fingerprint or the pending-installation check.
        let is_bitfix = |entry: &&Entry| {
            crate::bitfix::is_patch_spec(&ModSpecification::new(entry.specification.clone()))
        };
        let (old_bitfix, old_mods): (Vec<_>, Vec<_>) = before.entries.iter().partition(is_bitfix);
        let (new_bitfix, new_mods): (Vec<_>, Vec<_>) = desired.entries.iter().partition(is_bitfix);
        if before.bitfix_enabled != desired.bitfix_enabled
            || old_bitfix != new_bitfix
            || (old_mods == new_mods && before.entries != desired.entries)
        {
            reasons.push("Bitfix changed".into());
        }
        if before.native_mods_enabled != desired.native_mods_enabled {
            reasons.push("DLL Mods setting changed".into());
        }
        if before.native_mods_trusted != desired.native_mods_trusted {
            reasons.push("DLL trust changed".into());
        }
        if before.ue4ss_library_mode != desired.ue4ss_library_mode {
            reasons.push("UE4SS library mode changed".into());
        }
        let is_dll = |entry: &&Entry| {
            crate::native_mods::is_native_spec(&ModSpecification::new(entry.specification.clone()))
        };
        let (old_dlls, old_paks): (Vec<_>, Vec<_>) = old_mods.iter().copied().partition(is_dll);
        let (new_dlls, new_paks): (Vec<_>, Vec<_>) = new_mods.iter().copied().partition(is_dll);
        dll_change_reasons(&old_dlls, &new_dlls, &mut reasons);
        if old_dlls == new_dlls && old_paks == new_paks && old_mods != new_mods {
            reasons.push("Mod and DLL relative load order changed".into());
        }
        let (old_mods, new_mods) = (old_paks, new_paks);
        if old_mods != new_mods {
            let mut old = old_mods
                .iter()
                .map(|e| &e.specification)
                .collect::<Vec<_>>();
            let mut new = new_mods
                .iter()
                .map(|e| &e.specification)
                .collect::<Vec<_>>();
            old.sort();
            new.sort();
            if old != new {
                reasons.push("Enabled mod selection changed".into());
            } else {
                if old_mods
                    .iter()
                    .map(|e| &e.specification)
                    .ne(new_mods.iter().map(|e| &e.specification))
                {
                    reasons.push("Mod load order changed".into());
                }
                let mut old_versions = old_mods
                    .iter()
                    .map(|e| (&e.specification, &e.resolved, &e.local_digest))
                    .collect::<Vec<_>>();
                let mut new_versions = new_mods
                    .iter()
                    .map(|e| (&e.specification, &e.resolved, &e.local_digest))
                    .collect::<Vec<_>>();
                old_versions.sort();
                new_versions.sort();
                if old_versions != new_versions {
                    reasons.push("Mod versions or local file contents changed".into());
                }
            }
        }
        match actual {
            None => reasons.push("An installed component is missing or unreadable".into()),
            Some(actual) => {
                let mut native_component_changed = false;
                for path in self
                    .components
                    .keys()
                    .chain(actual.keys())
                    .collect::<std::collections::BTreeSet<_>>()
                {
                    if !same_component(self.components.get(path), actual.get(path)) {
                        if is_native_component(path) {
                            native_component_changed = true;
                            continue;
                        }
                        reasons.push(format!(
                            "Installed file changed: {}",
                            path.file_name()
                                .map(|name| name.to_string_lossy())
                                .unwrap_or_else(|| path.to_string_lossy())
                        ));
                    }
                }
                if native_component_changed {
                    reasons.push("Installed DLL files changed".into());
                }
            }
        }
        reasons
    }
}

// Report changes to the enabled DLL set, not to the unrelated PAK mod list.
// A fingerprint cannot distinguish a newly imported DLL from a newly enabled one.
fn dll_change_reasons(old: &[&Entry], new: &[&Entry], reasons: &mut Vec<String>) {
    let mut old_specs = old.iter().map(|e| &e.specification).collect::<Vec<_>>();
    let mut new_specs = new.iter().map(|e| &e.specification).collect::<Vec<_>>();
    old_specs.sort();
    new_specs.sort();
    if old_specs != new_specs {
        reasons.push("DLL selection changed".into());
    } else {
        if old
            .iter()
            .map(|e| &e.specification)
            .ne(new.iter().map(|e| &e.specification))
        {
            reasons.push("DLL load order changed".into());
        }
        let mut old_versions = old
            .iter()
            .map(|e| (&e.specification, &e.resolved, &e.local_digest))
            .collect::<Vec<_>>();
        let mut new_versions = new
            .iter()
            .map(|e| (&e.specification, &e.resolved, &e.local_digest))
            .collect::<Vec<_>>();
        old_versions.sort();
        new_versions.sort();
        if old_versions != new_versions {
            reasons.push("DLL file contents changed".into());
        }
    }
}

fn is_native_component(path: &Path) -> bool {
    use mint_lib::native_manifest::{BOOTSTRAP, DIR, LEGACY_DIR, MANIFEST, is_safe_name};
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.eq_ignore_ascii_case(BOOTSTRAP) {
        return true;
    }
    let parent = path.parent();
    let native_storage = parent
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(DIR));
    let legacy_storage = parent
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(LEGACY_DIR));
    (native_storage || legacy_storage)
        && (name.eq_ignore_ascii_case(MANIFEST) || is_safe_name(name))
}

// Read the actual post-filter integration manifest, not the desired profile fingerprint.
// A skipped entry can be present in the fingerprint but absent from the archive.
type InstalledModioFiles = std::collections::BTreeSet<(u32, u32)>;
pub(crate) type ModioUpdateCandidates = BTreeMap<String, (u32, u32)>;

fn verified_modio_files_from_pak(
    pak_path: &Path,
    expected: &FileStamp,
) -> Option<InstalledModioFiles> {
    if &FileStamp::read(pak_path)? != expected {
        return None;
    }
    let mut reader = std::io::BufReader::new(fs::File::open(pak_path).ok()?);
    let pak = repak::PakBuilder::new().reader(&mut reader).ok()?;
    let bytes = pak.get("meta", &mut reader).ok()?;
    let meta: mint_lib::mod_info::Meta = postcard::from_bytes(&bytes).ok()?;
    let files = meta
        .mods
        .iter()
        .filter_map(|entry| crate::providers::modio::pinned_file(&entry.url))
        .collect();
    // Reject a replaced, removed or concurrently modified archive.
    (&FileStamp::read(pak_path)? == expected).then_some(files)
}

fn verified_installed_modio_files(record: &Record, game_pak: &Path) -> Option<InstalledModioFiles> {
    if record.fingerprint.game_pak != game_pak
        || FileStamp::read(game_pak)? != record.fingerprint.game_file
    {
        return None;
    }
    let installation = DRGInstallation::from_pak_path(game_pak).ok()?;
    let pak_path = installation.paks_path().join("mods_P.pak");
    let stamp = &record.components.get(&pak_path)?.as_ref()?.metadata;
    verified_modio_files_from_pak(&pak_path, stamp)
}

fn read_record(path: &Path) -> Option<Record> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Option<Record>>(&bytes)
        .ok()
        .flatten()
        .filter(|r| r.schema == SCHEMA)
}

/// Read an existing verified installation only. Never infer a baseline from loose
/// archives, a provider cache, or an installation that predates the record.
/// Legacy records can be used only when their entire ordered selection matches.
pub(crate) fn recorded_modio_update_candidates(
    directory: &Path,
    game_pak: &Path,
    profile_id: &str,
    selection: &[String],
) -> Option<ModioUpdateCandidates> {
    let record = read_record(&directory.join(FILE_NAME))?;
    let matches_profile = match &record.profile_id {
        Some(owner) => owner == profile_id,
        None => record
            .fingerprint
            .entries
            .iter()
            .map(|entry| &entry.specification)
            .eq(selection),
    };
    if !matches_profile {
        return None;
    }
    verified_update_candidates(&record, game_pak, selection)
}

fn verified_update_candidates(
    record: &Record,
    game_pak: &Path,
    selection: &[String],
) -> Option<ModioUpdateCandidates> {
    let candidates = modio_update_candidates(&record.fingerprint.entries, selection);
    if candidates.is_empty() {
        return Some(candidates);
    }
    let verified = verified_installed_modio_files(record, game_pak)?;
    Some(
        candidates
            .into_iter()
            .filter(|(_, file)| verified.contains(file))
            .collect(),
    )
}

fn modio_update_candidates(entries: &[Entry], selection: &[String]) -> ModioUpdateCandidates {
    let enabled: std::collections::BTreeSet<_> = selection.iter().map(String::as_str).collect();
    entries
        .iter()
        .filter_map(|entry| {
            let spec = &entry.specification;
            if !enabled.contains(spec.as_str())
                || !crate::providers::modio::is_valid_modio_url(spec)
                || crate::providers::modio::pinned_file(spec).is_some()
            {
                return None;
            }
            let file = crate::providers::modio::pinned_file(entry.resolved.as_deref()?)?;
            Some((spec.clone(), file))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn mod_update_candidates_exclude_pins_disabled_uninstalled_and_unknown_versions() {
    let entry = |spec: &str, resolved: Option<&str>| Entry {
        specification: spec.to_owned(),
        resolved: resolved.map(str::to_owned),
        local_digest: None,
    };
    let latest = "https://mod.io/g/drg/m/latest#1";
    let pinned = "https://mod.io/g/drg/m/pinned#2/20";
    let disabled = "https://mod.io/g/drg/m/disabled#3";
    let unknown = "https://mod.io/g/drg/m/unknown#4";
    let uninstalled = "https://mod.io/g/drg/m/uninstalled#5";
    let local = "local.zip";
    let entries = [
        entry(latest, Some("https://mod.io/g/drg/m/latest#1/10")),
        entry(pinned, Some(pinned)),
        entry(disabled, Some("https://mod.io/g/drg/m/disabled#3/30")),
        entry(unknown, None),
        entry(local, None),
    ];
    let selection = [latest, pinned, unknown, uninstalled, local].map(str::to_owned);
    assert_eq!(
        modio_update_candidates(&entries, &selection),
        BTreeMap::from([(latest.to_owned(), (1, 10))])
    );
}

/// Immutable profile context at the moment an installation is requested.
pub(crate) struct HistoryCapture {
    specifications: Vec<String>,
    bitfix_enabled: bool,
    context: super::installation_history::Context,
}

impl HistoryCapture {
    pub(crate) fn capture(state: &State) -> Option<Self> {
        use super::installation_history::{ConfiguredMod, Context};
        if !state.config.installation_history_enabled {
            return None;
        }
        let data = &state.mod_data;
        let profile = &data.active_profile;
        let bitfix_enabled = state.config.bitfix_enabled;
        let specifications = data
            .try_ordered_install_entries(profile)
            .ok()?
            .into_iter()
            .filter(|entry| bitfix_enabled || !crate::bitfix::is_patch_spec(&entry.spec))
            .filter(|entry| {
                state.config.native_mods_enabled || !crate::native_mods::is_native_spec(&entry.spec)
            })
            .filter(|entry| mint_lib::mod_replacements::removal_for(&entry.spec).is_none())
            .map(|entry| entry.spec.url)
            .collect();
        let mut configured = Vec::new();
        data.for_each_mod(profile, |mc| {
            if !crate::bitfix::is_patch_spec(&mc.spec)
                && mint_lib::mod_replacements::removal_for(&mc.spec).is_none()
            {
                configured.push(ConfiguredMod::new(&mc.spec.url, false));
            }
        });
        for mc in &data.bitfix_scripts {
            if mint_lib::mod_replacements::removal_for(&mc.spec).is_none() {
                configured.push(ConfiguredMod::new(&mc.spec.url, true));
            }
        }
        let profile_id = data.profiles.get(profile)?.id.as_str();
        Some(Self {
            specifications,
            bitfix_enabled,
            context: Context::new(Some(profile_id), configured, bitfix_enabled)
                .with_profile_name(profile)
                .with_reversal(state),
        })
    }

    fn matches(&self, desired: &Fingerprint) -> bool {
        self.bitfix_enabled == desired.bitfix_enabled
            && self.specifications.iter().map(String::as_str).eq(desired
                .entries
                .iter()
                .map(|entry| entry.specification.as_str()))
    }
}

pub(crate) fn persist(state: &State, record: &Option<Record>) -> bool {
    // CLI callers hold an immutable State; GUI jobs supply the earlier snapshot.
    let capture = record.as_ref().and_then(|_| HistoryCapture::capture(state));
    persist_with_history(state, record, capture)
}

fn persist_with_history(
    state: &State,
    record: &Option<Record>,
    capture: Option<HistoryCapture>,
) -> bool {
    let path = state.dirs.data_dir.join(FILE_NAME);
    if let Err(error) = write_atomic(&path, record) {
        tracing::warn!(%error, path = %path.display(), "Could not persist installation state");
        if let Err(error) = fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "Could not remove stale installation state");
        }
        return false;
    }
    // Record changes only after the installation verification record is saved.
    // Invalidations and failed/unverified installations never create entries.
    if let Some(record) = record {
        use super::installation_history::{Context, SelectedMod};
        let desired = &record.fingerprint;
        let (selection, context) = if state.config.installation_history_enabled {
            // An unmatched or unavailable capture still records the actual verified
            // selection, but must never fabricate configuration-specific reversions.
            let context = capture
                .filter(|capture| capture.matches(desired))
                .map(|capture| capture.context)
                .unwrap_or_else(|| Context::new(None, Vec::new(), desired.bitfix_enabled));
            let mods = desired
                .entries
                .iter()
                .map(|entry| {
                    let spec = ModSpecification::new(entry.specification.clone());
                    let selected = SelectedMod::new(
                        &entry.specification,
                        entry.resolved.as_deref(),
                        entry.local_digest,
                    )
                    .with_blob_hash(entry.resolved.as_ref().and_then(|resolved| {
                        state
                            .store
                            .cached_modio_blob_hash(&ModSpecification::new(resolved.clone()))
                    }));
                    if crate::bitfix::is_patch_spec(&spec) {
                        // The verifier already hashes installed Lua files. Compare that digest,
                        // even if a remote script's URL is unchanged. Do not read files again.
                        let name = state
                            .store
                            .get_mod_info(&spec)
                            .map(|info| info.name)
                            .or_else(|| {
                                let source =
                                    entry.resolved.as_deref().unwrap_or(&entry.specification);
                                let path = if source.contains("://") {
                                    source.split(['?', '#']).next().unwrap_or(source)
                                } else {
                                    source
                                };
                                path.rsplit(['/', '\\']).next().map(str::to_owned)
                            });
                        let digest = name.as_deref().and_then(|name| {
                            // Only accept a unique exact installed script name, not unrelated files.
                            let mut matches = record.components.iter().filter(|(path, _)| {
                                path.parent()
                                    .and_then(Path::file_name)
                                    .is_some_and(|parent| parent == "bitfix")
                                    && path.file_name().and_then(|n| n.to_str()) == Some(name)
                                    && path
                                        .extension()
                                        .and_then(|n| n.to_str())
                                        .is_some_and(|n| n.eq_ignore_ascii_case("lua"))
                            });
                            let digest = matches.next()?.1.as_ref()?.digest;
                            if matches.next().is_some() {
                                None
                            } else {
                                digest
                            }
                        });
                        selected.with_lua(digest)
                    } else {
                        selected
                    }
                })
                .collect();
            (
                Some((desired.mintfixed_version.as_str(), mods)),
                Some(context),
            )
        } else {
            (None, None)
        };
        if let Err(error) = super::installation_history::record_with_context_policy(
            &state.dirs.data_dir,
            selection,
            context,
            state.config.installation_history_retention,
            Some(&state.mod_data),
        ) {
            tracing::warn!(%error, "Could not save installation history");
        }
        super::installation_history::record_dll_history(
            state,
            &desired.game_pak,
            desired.native_mods_enabled,
        );
    }
    true
}

/// Diagnostic presentation only; the existing reasons remain the installation gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeTone {
    Added,
    Removed,
    Modified,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PendingChange {
    pub(crate) group: &'static str,
    pub(crate) tone: ChangeTone,
    pub(crate) specification: Option<String>,
    pub(crate) description: String,
}

impl PendingChange {
    fn new(
        group: &'static str,
        tone: ChangeTone,
        specification: Option<&str>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            group,
            tone,
            specification: specification.map(str::to_owned),
            description: description.into(),
        }
    }
}

type VerificationResult = (Vec<String>, Vec<PendingChange>, Option<InstalledModioFiles>);

pub(crate) const PENDING_GROUPS: [&str; 5] = [
    "Mods",
    "Bitfix",
    "DLL Mods",
    "BP-Crash-Reporter",
    "Installation files and verification",
];

fn entry_group(entry: &Entry) -> &'static str {
    let spec = ModSpecification::new(entry.specification.clone());
    if crate::bitfix::is_patch_spec(&spec) {
        "Bitfix"
    } else if crate::native_mods::is_native_spec(&spec) {
        "DLL Mods"
    } else {
        "Mods"
    }
}

fn enabled_text(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}

fn entry_changes(
    group: &'static str,
    old: &[&Entry],
    new: &[&Entry],
    rows: &mut Vec<PendingChange>,
) {
    use ChangeTone::*;
    // Pair occurrences, not just unique URLs: duplicates may exist in a profile.
    let mut used = vec![false; old.len()];
    let mut paired = Vec::new();
    for entry in new {
        let index = old
            .iter()
            .enumerate()
            .position(|(i, previous)| !used[i] && *previous == *entry)
            .or_else(|| {
                old.iter().enumerate().position(|(i, previous)| {
                    !used[i] && previous.specification == entry.specification
                })
            });
        if let Some(i) = index {
            used[i] = true;
            paired.push((i, *entry));
            let previous = old[i];
            if previous.resolved != entry.resolved {
                let description = match (&previous.resolved, &entry.resolved) {
                    (Some(a), Some(b)) => format!("Resolved version changed: {a} -> {b}"),
                    _ => "Resolved version changed".into(),
                };
                rows.push(PendingChange::new(
                    group,
                    Modified,
                    Some(&entry.specification),
                    description,
                ));
            }
            if previous.local_digest != entry.local_digest {
                rows.push(PendingChange::new(
                    group,
                    Modified,
                    Some(&entry.specification),
                    "Local file contents changed",
                ));
            }
        } else {
            rows.push(PendingChange::new(
                group,
                Added,
                Some(&entry.specification),
                "Selected for installation",
            ));
        }
    }
    for (i, entry) in old.iter().enumerate() {
        if !used[i] {
            rows.push(PendingChange::new(
                group,
                Removed,
                Some(&entry.specification),
                "Removed from installation",
            ));
        }
    }
    // Relative order of retained entries only: inserting/removing a mod is not a reorder.
    if paired.windows(2).any(|w| w[0].0 > w[1].0) {
        let mut old_order: Vec<_> = paired.iter().map(|(i, _)| *i).collect();
        old_order.sort_unstable();
        for (new_rank, (old_index, entry)) in paired.iter().enumerate() {
            let old_rank = old_order
                .binary_search(old_index)
                .expect("paired index exists");
            if old_rank != new_rank {
                rows.push(PendingChange::new(
                    group,
                    Modified,
                    Some(&entry.specification),
                    format!("Relative load order: {} -> {}", old_rank + 1, new_rank + 1),
                ));
            }
        }
    }
}

fn detailed_changes(
    record: &Record,
    desired: &Fingerprint,
    actual: Option<&BTreeMap<PathBuf, Option<ComponentStamp>>>,
) -> Vec<PendingChange> {
    use ChangeTone::*;
    let before = &record.fingerprint;
    let mut rows = Vec::new();
    for (group, old, new) in [
        ("Bitfix", before.bitfix_enabled, desired.bitfix_enabled),
        (
            "DLL Mods",
            before.native_mods_enabled,
            desired.native_mods_enabled,
        ),
        (
            "BP-Crash-Reporter",
            before.bundled_crash_reporter,
            desired.bundled_crash_reporter,
        ),
    ] {
        if old != new {
            rows.push(PendingChange::new(
                group,
                if new { Added } else { Removed },
                None,
                format!("{} -> {}", enabled_text(old), enabled_text(new)),
            ));
        }
    }
    for group in ["Mods", "Bitfix", "DLL Mods"] {
        let old: Vec<_> = before
            .entries
            .iter()
            .filter(|e| entry_group(e) == group)
            .collect();
        let new: Vec<_> = desired
            .entries
            .iter()
            .filter(|e| entry_group(e) == group)
            .collect();
        entry_changes(group, &old, &new, &mut rows);
    }
    for path in before
        .native_mods_trusted
        .keys()
        .chain(desired.native_mods_trusted.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let old = before.native_mods_trusted.get(path);
        let new = desired.native_mods_trusted.get(path);
        if old != new {
            let (tone, description) = match (old, new) {
                (None, Some(_)) => (Added, "Trust granted"),
                (Some(_), None) => (Removed, "Trust revoked"),
                _ => (Modified, "Trusted file digest changed"),
            };
            let label = if path == mint_lib::ue4ss_manifest::LIBRARY_TRUST_KEY {
                "UE4SS library"
            } else {
                path.as_str()
            };
            rows.push(PendingChange::new(
                "DLL Mods",
                tone,
                Some(label),
                description,
            ));
        }
    }
    if before.mintfixed_version != desired.mintfixed_version {
        rows.push(PendingChange::new(
            "Installation files and verification",
            Modified,
            None,
            format!(
                "Mintfixed version: {} -> {}",
                before.mintfixed_version, desired.mintfixed_version
            ),
        ));
    } else if before.build_digest != desired.build_digest {
        rows.push(PendingChange::new(
            "Installation files and verification",
            Modified,
            None,
            "Mintfixed build changed",
        ));
    }
    if before.game_pak != desired.game_pak {
        rows.push(PendingChange::new(
            "Installation files and verification",
            Modified,
            None,
            format!(
                "DRG installation: {} -> {}",
                before.game_pak.display(),
                desired.game_pak.display()
            ),
        ));
    } else if before.game_file != desired.game_file {
        rows.push(PendingChange::new(
            "Installation files and verification",
            Modified,
            None,
            "DRG game PAK changed",
        ));
    }
    if let Some(actual) = actual {
        for path in record
            .components
            .keys()
            .chain(actual.keys())
            .collect::<std::collections::BTreeSet<_>>()
        {
            if !same_component(record.components.get(path), actual.get(path)) {
                let group = if is_native_component(path) {
                    "DLL Mods"
                } else if path
                    .components()
                    .any(|c| c.as_os_str() == "mintfixed-bpcrash")
                {
                    "BP-Crash-Reporter"
                } else if path.components().any(|c| c.as_os_str() == "bitfix")
                    || path
                        .file_name()
                        .is_some_and(|n| n == "d3d9.dll" || n == "d3d9.dll.disabled")
                {
                    "Bitfix"
                } else {
                    "Installation files and verification"
                };
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let (tone, description) = match (
                    record.components.get(path).and_then(Option::as_ref),
                    actual.get(path).and_then(Option::as_ref),
                ) {
                    (Some(_), None) => (Removed, "Installed file missing or unreadable"),
                    (None, Some(_)) => (Added, "Unexpected installed file"),
                    _ => (Modified, "Installed file changed"),
                };
                rows.push(PendingChange::new(
                    group,
                    tone,
                    None,
                    format!("{description}: {name}"),
                ));
            }
        }
    }
    rows
}

/// Generic reasons remain available for failed checks and relative cross-component ordering.
fn diagnostic_fallbacks(reasons: &[String], details: &[PendingChange]) -> Vec<PendingChange> {
    reasons
        .iter()
        .filter_map(|reason| {
            let (group, covered) = match reason.as_str() {
                "Bitfix changed" => ("Bitfix", details.iter().any(|d| d.group == "Bitfix")),
                "BP-Crash-Reporter setting changed" | "Crash reporter setting changed" => (
                    "BP-Crash-Reporter",
                    details.iter().any(|d| d.group == "BP-Crash-Reporter"),
                ),
                "DLL Mods setting changed"
                | "DLL trust changed"
                | "DLL selection changed"
                | "DLL load order changed"
                | "DLL file contents changed"
                | "Installed DLL files changed" => {
                    ("DLL Mods", details.iter().any(|d| d.group == "DLL Mods"))
                }
                "Enabled mod selection changed"
                | "Mod load order changed"
                | "Mod versions or local file contents changed" => {
                    ("Mods", details.iter().any(|d| d.group == "Mods"))
                }
                "Mintfixed build changed" => (
                    "Installation files and verification",
                    details
                        .iter()
                        .any(|d| d.description.starts_with("Mintfixed ")),
                ),
                "DRG installation changed" | "DRG game PAK changed" => (
                    "Installation files and verification",
                    details.iter().any(|d| d.description.starts_with("DRG ")),
                ),
                _ if reason.starts_with("Installed file changed: ") => (
                    "Installation files and verification",
                    details.iter().any(|d| {
                        d.description == *reason
                            || d.description.rsplit_once(": ").is_some_and(|(_, name)| {
                                name == reason.trim_start_matches("Installed file changed: ")
                            })
                    }),
                ),
                _ => ("Installation files and verification", false),
            };
            (!covered)
                .then(|| PendingChange::new(group, ChangeTone::Modified, None, reason.clone()))
        })
        .collect()
}

// Keep the full verification reasons and diagnostic rows intact. Only the
// toolbar presentation groups component files into a human-readable summary.
fn tooltip_component_file(detail: &PendingChange) -> Option<&str> {
    if detail.specification.is_some() {
        return None;
    }
    [
        "Installed file changed: ",
        "Installed file missing or unreadable: ",
        "Unexpected installed file: ",
    ]
    .iter()
    .find_map(|prefix| detail.description.strip_prefix(*prefix))
}

fn crash_reporter_marker_version(name: &str) -> Option<&str> {
    let version = name.strip_prefix("bpcrash-")?.strip_suffix(".installed")?;
    // Require a recognizable release version, not a temporary marker file.
    let core = version.split_once('-').map_or(version, |(core, _)| core);
    if core.split('.').count() != 3
        || !core
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return None;
    }
    Some(version)
}

fn component_tooltip_reasons(reasons: &[String], details: &[PendingChange]) -> Vec<String> {
    const REPORTER: &str = "BP-Crash-Reporter";
    let mut result = Vec::new();
    let mut emitted_files = std::collections::BTreeSet::new();
    for reason in reasons {
        let setting = match reason.as_str() {
            "BP-Crash-Reporter setting changed" | "Crash reporter setting changed" => {
                Some((REPORTER, "Crash Reporter"))
            }
            "DLL Mods setting changed" => Some(("DLL Mods", "DLL Mods")),
            "Bitfix changed" => Some(("Bitfix", "Bitfix")),
            _ => None,
        };
        if let Some((group, label)) = setting {
            let transition = details.iter().find(|detail| {
                detail.group == group
                    && detail.specification.is_none()
                    && matches!(
                        detail.description.as_str(),
                        "Disabled -> Enabled" | "Enabled -> Disabled"
                    )
            });
            if let Some(transition) = transition {
                let state = if transition.tone == ChangeTone::Added {
                    "enabled"
                } else {
                    "disabled"
                };
                result.push(format!("{label} {state}"));
                // Bitfix can have script changes as well as a setting transition.
                if group == "Bitfix"
                    && details
                        .iter()
                        .any(|d| d.group == group && d.specification.is_some())
                {
                    result.push("Bitfix scripts changed".into());
                }
                continue;
            }
        }
        let Some(name) = reason.strip_prefix("Installed file changed: ") else {
            result.push(reason.clone());
            continue;
        };
        // A basename alone is not sufficient to classify a file. Use the
        // path-derived groups in Diagnostics; preserve ambiguous reasons.
        let mut groups = details
            .iter()
            .filter(|detail| tooltip_component_file(detail) == Some(name))
            .map(|detail| detail.group);
        let Some(group) = groups.next() else {
            result.push(reason.clone());
            continue;
        };
        if !matches!(group, REPORTER | "Bitfix" | "DLL Mods") || groups.any(|other| other != group)
        {
            result.push(reason.clone());
            continue;
        }
        if !emitted_files.insert(group) {
            continue;
        }
        if group == REPORTER {
            let versions = |tone| {
                details
                    .iter()
                    .filter(|d| d.group == REPORTER && d.tone == tone)
                    .filter_map(tooltip_component_file)
                    .filter_map(crash_reporter_marker_version)
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let old = versions(ChangeTone::Removed);
            let new = versions(ChangeTone::Added);
            if old.len() == 1
                && new.len() == 1
                && old != new
                && !reasons.iter().any(|r| r == "DRG installation changed")
                && let (Some(old), Some(new)) = (old.first(), new.first())
            {
                result.push(format!("Crash Reporter updated ({old} -> {new})"));
            } else {
                result.push("Crash Reporter files changed".into());
            }
        } else {
            let summary = if group == "Bitfix" {
                "Bitfix files changed"
            } else {
                "Installed DLL files changed"
            };
            if !reasons.iter().any(|r| r == summary) {
                result.push(summary.into());
            }
        }
    }
    result
}

#[derive(Default)]
pub(crate) struct Tracker {
    record_path: Option<PathBuf>,
    persistence_failed: bool,
    last_checked: Option<Instant>,
    revisions: Option<Revision>,
    checking: Option<(Revision, mpsc::Receiver<VerificationResult>)>,
    verified_modio_files: Option<InstalledModioFiles>,
    reasons: Vec<String>,
    details: Vec<PendingChange>,
}

impl Tracker {
    pub(crate) fn is_verified_modio_file(&self, file: Option<(u32, u32)>) -> bool {
        file.is_some_and(|file| {
            self.verified_modio_files
                .as_ref()
                .is_some_and(|files| files.contains(&file))
        })
    }

    /// A pending verification is independent of the last confirmed result.
    fn installation_required(&self) -> bool {
        !self.reasons.is_empty()
    }

    pub(crate) fn diagnostic_changes(&self) -> impl Iterator<Item = &PendingChange> {
        self.details.iter()
    }

    /// Untruncated change categories shared by the toolbar tooltips.
    pub(crate) fn pending_reasons(&self) -> &[String] {
        &self.reasons
    }

    fn pending_tooltip(&self) -> Option<String> {
        const MAX_VISIBLE: usize = 8;
        let mut reasons = component_tooltip_reasons(self.pending_reasons(), &self.details);
        reasons
            .retain(|reason| reason != "A selected mod or installation file could not be verified");
        if reasons.is_empty() {
            return None;
        }
        let mut lines = vec!["Installation required".to_owned()];
        lines.extend(reasons.iter().take(MAX_VISIBLE).map(|reason| {
            let description = if reason == "No verified installation record" {
                "Previous installation could not be verified"
            } else {
                reason.as_str()
            };
            format!("- {description}")
        }));
        if reasons.len() > MAX_VISIBLE {
            let remaining = reasons.len() - MAX_VISIBLE;
            lines.push(format!("+{remaining} more (see Diagnostics)"));
        }
        Some(lines.join("\n"))
    }

    pub(crate) fn tooltip(&self) -> String {
        self.pending_tooltip()
            .unwrap_or_else(|| "Install all enabled mods in the active profile".into())
    }

    pub(crate) fn update_cache_tooltip(&self) -> String {
        "Check cached mods for updates.".into()
    }

    pub(crate) fn refresh(&mut self, state: &State, ctx: &egui::Context) -> bool {
        let path = state.dirs.data_dir.join(FILE_NAME);
        if self.record_path.as_ref() != Some(&path) {
            self.persistence_failed = false;
            self.verified_modio_files = None;
            self.record_path = Some(path);
            self.last_checked = None;
            self.checking = None;
            self.revisions = None;
            self.reasons.clear();
            self.details.clear();
        }
        let Some(game_pak) = state.config.drg_pak_path.clone() else {
            self.verified_modio_files = None;
            self.reasons.clear();
            self.details.clear();
            self.checking = None;
            self.last_checked = None;
            return false;
        };
        let revisions = (
            state.mod_data.revision(),
            state.config.revision(),
            state.store.metadata_revision(),
        );
        if self.revisions != Some(revisions) {
            self.verified_modio_files = None;
        }
        if let Some((revision, rx)) = &self.checking {
            match rx.try_recv() {
                Ok((reasons, details, installed_files)) => {
                    if *revision == revisions {
                        self.verified_modio_files = installed_files;
                        self.reasons = reasons;
                        self.details = details;
                    } else {
                        self.last_checked = None;
                    }
                    self.checking = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.verified_modio_files = None;
                    if *revision == revisions {
                        self.reasons = vec!["Installation verification failed".into()];
                        self.details = diagnostic_fallbacks(&self.reasons, &[]);
                    } else {
                        self.last_checked = None;
                    }
                    self.checking = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    // A worker being busy is not evidence that installation is required.
                    return self.installation_required();
                }
            }
        }
        if self.revisions != Some(revisions)
            || self
                .last_checked
                .is_none_or(|t| t.elapsed() >= RECHECK_INTERVAL)
        {
            let Ok(entries) = state
                .mod_data
                .try_ordered_install_entries(&state.mod_data.active_profile)
            else {
                self.reasons = vec!["Invalid profile references".into()];
                self.details = diagnostic_fallbacks(&self.reasons, &[]);
                return true;
            };
            let config: MetaConfig = (&*state.config).into();
            let resolutions: HashMap<_, _> = entries
                .iter()
                .filter_map(|e| {
                    state
                        .store
                        .get_mod_info(&e.spec)
                        .map(|info| (e.spec.clone(), info.resolution.url.0))
                })
                .collect();
            let record_path = self.record_path.clone().expect("record path initialized");
            let persistence_failed = self.persistence_failed;
            let store = state.store.clone();
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            // Keep the last confirmed result while the new check runs.
            // On startup there is no confirmed warning yet.
            self.revisions = Some(revisions);
            self.last_checked = Some(Instant::now());
            self.checking = Some((revisions, rx));
            std::thread::spawn(move || {
                let desired = Fingerprint::capture_inner(
                    &game_pak,
                    &config,
                    &entries,
                    |spec| resolutions.get(spec).cloned(),
                    false,
                );
                let known = record_path.exists();
                let record = read_record(&record_path);
                // The ordinary five-second worker owns all PAK reads. Do not scan
                // installed manifests at all when there are no unavailable mods.
                let installed_files = if !persistence_failed && store.modio_cache_counts().1 > 0 {
                    record
                        .as_ref()
                        .and_then(|record| verified_installed_modio_files(record, &game_pak))
                } else {
                    None
                };
                let mut details = Vec::new();
                let reasons = if persistence_failed {
                    vec!["Could not save installation verification state".into()]
                } else {
                    match desired {
                        None => {
                            vec!["A selected mod or installation file could not be verified".into()]
                        }
                        Some(desired) => match record {
                            Some(record) => {
                                let actual = components(&desired, false);
                                details = detailed_changes(&record, &desired, actual.as_ref());
                                record.reasons(&desired, actual)
                            }
                            None => {
                                let archive = DRGInstallation::from_pak_path(&game_pak)
                                    .ok()
                                    .is_some_and(|i| i.paks_path().join("mods_P.pak").exists());
                                if known || !desired.entries.is_empty() || archive {
                                    vec!["No verified installation record".into()]
                                } else {
                                    Vec::new()
                                }
                            }
                        },
                    }
                };
                if reasons.is_empty() {
                    details.clear();
                } else {
                    let fallback = diagnostic_fallbacks(&reasons, &details);
                    details.extend(fallback);
                }
                let _ = tx.send((reasons, details, installed_files));
                repaint.request_repaint();
            });
        }
        ctx.request_repaint_after(RECHECK_INTERVAL);
        self.installation_required()
    }

    /// Re-evaluate the installed baseline against the current profile and outputs.
    /// A trust or setting change is not a new installation: keep its old record
    /// so the tooltip can explain exactly what changed. Discard stale workers.
    pub(crate) fn recheck_preserving_record(&mut self) {
        self.verified_modio_files = None;
        self.last_checked = None;
        self.checking = None;
        self.revisions = None;
    }

    pub(crate) fn invalidate(&mut self, state: &State) {
        self.set_record(state, None);
    }

    pub(crate) fn set_record(&mut self, state: &State, record: Option<Record>) -> bool {
        self.set_record_with_history(state, record, None)
    }

    pub(crate) fn set_record_with_history(
        &mut self,
        state: &State,
        record: Option<Record>,
        capture: Option<HistoryCapture>,
    ) -> bool {
        self.record_path = Some(state.dirs.data_dir.join(FILE_NAME));
        self.last_checked = None;
        self.checking = None;
        self.verified_modio_files = None;
        self.persistence_failed = !persist_with_history(state, &record, capture);
        self.reasons = if self.persistence_failed {
            vec!["Could not save installation verification state".into()]
        } else if record.is_some() {
            Vec::new()
        } else {
            vec!["No verified installation record".into()]
        };
        self.details = diagnostic_fallbacks(&self.reasons, &[]);
        !self.persistence_failed && record.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_install_verification_reads_exact_versions_from_actual_pak() {
        use mint_lib::mod_info::{ApprovalStatus, Meta, MetaMod};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods_P.pak");
        let meta = Meta {
            version: "test".into(),
            mods: vec![
                MetaMod {
                    name: "Installed".into(),
                    version: "unused".into(),
                    url: "https://mod.io/g/drg/m/old-slug#42/100".into(),
                    author: "test".into(),
                    approval: ApprovalStatus::Verified,
                    required: false,
                },
                MetaMod {
                    name: "Unpinned".into(),
                    version: "unused".into(),
                    url: "https://mod.io/g/drg/m/other#43".into(),
                    author: "test".into(),
                    approval: ApprovalStatus::Verified,
                    required: false,
                },
            ],
            config: MetaConfig::default(),
            bitfix: false,
        };
        let mut writer = repak::PakBuilder::new().writer(
            fs::File::create(&path).unwrap(),
            repak::Version::V11,
            "../../../".to_owned(),
            None,
        );
        writer
            .write_file("meta", false, postcard::to_allocvec(&meta).unwrap())
            .unwrap();
        writer.write_index().unwrap();
        let stamp = FileStamp::read(&path).unwrap();
        let files = verified_modio_files_from_pak(&path, &stamp).unwrap();
        assert_eq!(files, InstalledModioFiles::from([(42, 100)]));
        let mut tracker = Tracker {
            verified_modio_files: Some(files),
            ..Default::default()
        };
        assert!(tracker.is_verified_modio_file(Some((42, 100))));
        assert!(!tracker.is_verified_modio_file(Some((42, 101))));
        assert!(!tracker.is_verified_modio_file(Some((43, 100))));
        assert!(!tracker.is_verified_modio_file(None));
        tracker.recheck_preserving_record();
        assert!(!tracker.is_verified_modio_file(Some((42, 100))));
        fs::write(&path, b"changed archive").unwrap();
        assert!(verified_modio_files_from_pak(&path, &stamp).is_none());
        fs::remove_file(&path).unwrap();
        assert!(verified_modio_files_from_pak(&path, &stamp).is_none());
    }

    #[test]
    fn unavailable_install_verification_rejects_unreadable_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods_P.pak");
        let mut writer = repak::PakBuilder::new().writer(
            fs::File::create(&path).unwrap(),
            repak::Version::V11,
            "../../../".to_owned(),
            None,
        );
        writer.write_file("not-meta", false, b"test").unwrap();
        writer.write_index().unwrap();
        let stamp = FileStamp::read(&path).unwrap();
        assert!(verified_modio_files_from_pak(&path, &stamp).is_none());
    }

    #[test]
    fn installation_state_tooltips_are_compact_and_action_specific() {
        let mut tracker = Tracker::default();
        assert_eq!(
            tracker.tooltip(),
            "Install all enabled mods in the active profile"
        );
        assert_eq!(
            tracker.update_cache_tooltip(),
            "Check cached mods for updates."
        );
        assert!(tracker.pending_reasons().is_empty());

        tracker.reasons = vec![
            "Bitfix changed".into(),
            "BP-Crash-Reporter setting changed".into(),
            "DLL Mods setting changed".into(),
        ];
        let pending = "Installation required\n- Bitfix changed\n- BP-Crash-Reporter setting changed\n- DLL Mods setting changed";
        assert_eq!(tracker.tooltip(), pending);
        assert_eq!(
            tracker.update_cache_tooltip(),
            "Check cached mods for updates."
        );
        assert!(!tracker.tooltip().contains("\n\n"));
        assert!(!tracker.update_cache_tooltip().contains("\n\n"));
    }

    #[test]
    fn installation_state_tooltips_limit_reasons_but_diagnostics_does_not() {
        let tracker = Tracker {
            reasons: (1..=10).map(|n| format!("Change {n}")).collect(),
            ..Default::default()
        };
        let tooltip = tracker.tooltip();
        assert!(tooltip.contains("- Change 8"));
        assert!(!tooltip.contains("- Change 9"));
        assert!(tooltip.ends_with("+2 more (see Diagnostics)"));
        assert_eq!(
            tracker.update_cache_tooltip(),
            "Check cached mods for updates."
        );
        assert_eq!(tracker.pending_reasons().len(), 10);
        assert_eq!(tracker.pending_reasons()[9], "Change 10");
    }

    #[test]
    fn installation_state_detailed_changes_show_individual_selection_version_and_trust() {
        let before = fixture();
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: BTreeMap::new(),
        };
        let mut desired = before;
        desired.entries[0].resolved = Some("first#2".into());
        desired.entries.remove(1);
        desired.bitfix_enabled = true;
        desired.bundled_crash_reporter = false;
        let dll = "C:/mods/example.dll";
        desired
            .native_mods_trusted
            .insert(dll.into(), "digest".into());
        desired.entries.push(Entry {
            specification: dll.into(),
            resolved: None,
            local_digest: Some([1; 32]),
        });
        let rows = detailed_changes(&record, &desired, Some(&BTreeMap::new()));
        assert!(
            rows.iter()
                .any(|r| r.specification.as_deref() == Some("first")
                    && r.description.contains("first#1 -> first#2"))
        );
        assert!(
            rows.iter()
                .any(|r| r.specification.as_deref() == Some("second")
                    && r.tone == ChangeTone::Removed)
        );
        assert!(
            rows.iter()
                .any(|r| r.group == "DLL Mods" && r.description == "Trust granted")
        );
        assert!(
            rows.iter()
                .any(|r| r.group == "DLL Mods" && r.description == "Selected for installation")
        );
        assert!(
            rows.iter()
                .any(|r| r.group == "Bitfix" && r.description == "Disabled -> Enabled")
        );
        assert!(
            rows.iter()
                .any(|r| r.group == "BP-Crash-Reporter" && r.description == "Enabled -> Disabled")
        );
        let reasons = record.reasons(&desired, Some(BTreeMap::new()));
        assert!(diagnostic_fallbacks(&reasons, &rows).is_empty());
    }

    #[test]
    fn installation_state_detailed_order_ignores_insertions_and_handles_duplicates() {
        let before = fixture();
        let mut desired = before.clone();
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before,
            components: BTreeMap::new(),
        };
        desired.entries.insert(0, desired.entries[1].clone());
        // A new duplicate is paired by occurrence. The count must remain accurate.
        let rows = detailed_changes(&record, &desired, Some(&BTreeMap::new()));
        assert_eq!(
            rows.iter().filter(|r| r.tone == ChangeTone::Added).count(),
            1
        );
        let mut desired = record.fingerprint.clone();
        desired.entries.insert(
            0,
            Entry {
                specification: "third".into(),
                resolved: None,
                local_digest: None,
            },
        );
        let rows = detailed_changes(&record, &desired, Some(&BTreeMap::new()));
        assert_eq!(rows.len(), 1);
        desired.entries.swap(1, 2);
        let rows = detailed_changes(&record, &desired, Some(&BTreeMap::new()));
        assert_eq!(
            rows.iter()
                .filter(|r| r.description.starts_with("Relative load order:"))
                .count(),
            2
        );
        assert!(detailed_changes(&record, &record.fingerprint, Some(&BTreeMap::new())).is_empty());
        assert_eq!(
            diagnostic_fallbacks(&["No verified installation record".into()], &[]).len(),
            1
        );
    }

    #[test]
    fn installation_state_tooltip_explains_missing_verification_record() {
        let tracker = Tracker {
            reasons: vec!["No verified installation record".into()],
            ..Default::default()
        };
        assert_eq!(
            tracker.tooltip(),
            "Installation required\n- Previous installation could not be verified"
        );
        assert_eq!(
            tracker.pending_reasons(),
            &["No verified installation record".to_owned()]
        );
    }

    #[test]
    fn installation_state_tooltip_groups_crash_reporter_version_update() {
        let reasons = [
            "Mintfixed build changed",
            "Installed file changed: bpcrash-1.8.1.installed",
            "Installed file changed: bpcrash-1.9.0.installed",
            "Installed file changed: bpcrash.exe",
        ]
        .map(str::to_owned)
        .to_vec();
        let details = vec![
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Removed,
                None,
                "Installed file missing or unreadable: bpcrash-1.8.1.installed",
            ),
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Added,
                None,
                "Unexpected installed file: bpcrash-1.9.0.installed",
            ),
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Modified,
                None,
                "Installed file changed: bpcrash.exe",
            ),
        ];
        let tracker = Tracker {
            reasons,
            details,
            ..Default::default()
        };
        assert_eq!(
            tracker.tooltip(),
            "Installation required\n- Mintfixed build changed\n- Crash Reporter updated (1.8.1 -> 1.9.0)"
        );
        assert_eq!(
            tracker.update_cache_tooltip(),
            "Check cached mods for updates."
        );
        assert_eq!(tracker.pending_reasons().len(), 4);
        assert_eq!(tracker.diagnostic_changes().count(), 3);
    }

    #[test]
    fn installation_state_tooltip_groups_component_files_without_guessing_versions() {
        let reasons = [
            "BP-Crash-Reporter setting changed",
            "Installed file changed: bpcrash.exe",
            "Installed file changed: bpcrash-1.9.0.installed",
            "Installed file changed: d3d9.dll",
            "Installed file changed: fix.lua",
            "Installed DLL files changed",
            "Installed file changed: mods_P.pak",
        ]
        .map(str::to_owned);
        let details = vec![
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Added,
                None,
                "Disabled -> Enabled",
            ),
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Modified,
                None,
                "Installed file changed: bpcrash.exe",
            ),
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Added,
                None,
                "Unexpected installed file: bpcrash-1.9.0.installed",
            ),
            PendingChange::new(
                "Bitfix",
                ChangeTone::Modified,
                None,
                "Installed file changed: d3d9.dll",
            ),
            PendingChange::new(
                "Bitfix",
                ChangeTone::Modified,
                None,
                "Installed file changed: fix.lua",
            ),
        ];
        assert_eq!(
            component_tooltip_reasons(&reasons, &details),
            [
                "Crash Reporter enabled",
                "Crash Reporter files changed",
                "Bitfix files changed",
                "Installed DLL files changed",
                "Installed file changed: mods_P.pak"
            ]
        );
        assert_eq!(component_tooltip_reasons(&reasons, &[]), reasons);
        assert_eq!(
            crash_reporter_marker_version("bpcrash-1.9.0.installed.new"),
            None
        );
    }

    #[test]
    fn installation_state_tooltip_preserves_ambiguous_file_changes() {
        let reasons = ["Installed file changed: shared.dll".to_owned()];
        let details = [
            PendingChange::new(
                "BP-Crash-Reporter",
                ChangeTone::Modified,
                None,
                "Installed file changed: shared.dll",
            ),
            PendingChange::new(
                "Installation files and verification",
                ChangeTone::Modified,
                None,
                "Installed file changed: shared.dll",
            ),
        ];
        assert_eq!(component_tooltip_reasons(&reasons, &details), reasons);
    }

    fn fixture() -> Fingerprint {
        Fingerprint {
            mintfixed_version: "v2.0".into(),
            build_digest: [1; 32],
            game_pak: "game.pak".into(),
            game_file: FileStamp {
                size: 1,
                modified: SystemTime::UNIX_EPOCH,
            },
            bundled_crash_reporter: true,
            bitfix_enabled: false,
            native_mods_enabled: true,
            native_mods_trusted: Default::default(),
            ue4ss_library_mode: Default::default(),
            entries: vec![
                Entry {
                    specification: "first".into(),
                    resolved: Some("first#1".into()),
                    local_digest: None,
                },
                Entry {
                    specification: "second".into(),
                    resolved: Some("second#1".into()),
                    local_digest: None,
                },
            ],
        }
    }

    #[test]
    fn installation_history_capture_matches_only_the_original_order_and_bitfix_state() {
        let mut desired = fixture();
        let capture = HistoryCapture {
            specifications: vec!["first".into(), "second".into()],
            bitfix_enabled: false,
            context: super::super::installation_history::Context::new(
                Some("profile"),
                Vec::new(),
                false,
            ),
        };
        assert!(capture.matches(&desired));
        desired.entries.swap(0, 1);
        assert!(!capture.matches(&desired));
        desired.entries.swap(0, 1);
        desired.bitfix_enabled = true;
        assert!(!capture.matches(&desired));
        desired.bitfix_enabled = false;
        desired.entries[0].specification = "another".into();
        assert!(!capture.matches(&desired));
    }

    #[test]
    fn installation_state_recheck_preserves_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: fixture(),
            components: BTreeMap::new(),
        };
        write_atomic(&path, &Some(record.clone())).unwrap();
        let mut tracker = Tracker {
            record_path: Some(path.clone()),
            last_checked: Some(Instant::now()),
            ..Default::default()
        };
        let revision = (1, 2, (3, 4));
        let (_tx, rx) = mpsc::channel();
        tracker.revisions = Some(revision);
        tracker.checking = Some((revision, rx));
        tracker.reasons.push("DLL trust changed".into());
        tracker.recheck_preserving_record();
        assert_eq!(read_record(&path), Some(record));
        assert_eq!(tracker.record_path, Some(path));
        assert!(tracker.last_checked.is_none());
        assert!(tracker.revisions.is_none());
        assert!(tracker.checking.is_none());
        assert!(tracker.installation_required());
    }

    #[test]
    fn installation_state_pending_verification_is_not_a_reinstall() {
        let mut tracker = Tracker::default();
        let revision = (1, 2, (3, 4));
        let (_tx, rx) = mpsc::channel();
        tracker.checking = Some((revision, rx));
        assert!(!tracker.installation_required());
        assert_eq!(
            tracker.tooltip(),
            "Install all enabled mods in the active profile"
        );
        tracker.reasons.push("Mintfixed build changed".into());
        assert!(tracker.installation_required());
        tracker.reasons.clear();
        assert!(!tracker.installation_required());
    }

    #[test]
    fn installation_state_component_content_not_timestamp() {
        let before = fixture();
        let old = Some(ComponentStamp {
            metadata: before.game_file.clone(),
            digest: Some([1; 32]),
        });
        let mut new = old.clone();
        new.as_mut().unwrap().metadata.modified += Duration::from_secs(10);
        assert!(same_component(Some(&old), Some(&new)));
        new.as_mut().unwrap().digest = Some([2; 32]);
        assert!(!same_component(Some(&old), Some(&new)));
        assert!(!same_component(Some(&old), None));
        let mut old_pak = old.clone();
        old_pak.as_mut().unwrap().digest = None;
        new.as_mut().unwrap().digest = None;
        assert!(!same_component(Some(&old_pak), Some(&new)));
    }

    #[test]
    fn installation_state_reasons_build_order_version_and_component_changes() {
        let before = fixture();
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: BTreeMap::new(),
        };
        assert!(record.reasons(&before, Some(BTreeMap::new())).is_empty());
        let mut after = before.clone();
        after.build_digest = [2; 32];
        after.entries.swap(0, 1);
        after.entries[0].resolved = Some("second#2".into());
        let reasons = record.reasons(&after, None).join("\n");
        for expected in [
            "build changed",
            "load order changed",
            "versions or local",
            "missing or unreadable",
        ] {
            assert!(reasons.contains(expected), "{reasons}");
        }
        assert!(record.reasons(&before, Some(BTreeMap::new())).is_empty());
    }

    #[test]
    fn installation_state_settings_selection_and_component_changes() {
        let before = fixture();
        let path: PathBuf = "hook.dll".into();
        let stamp = ComponentStamp {
            metadata: before.game_file.clone(),
            digest: Some([3; 32]),
        };
        let mut components = BTreeMap::new();
        components.insert(path.clone(), Some(stamp.clone()));
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: components.clone(),
        };
        let mut after = before.clone();
        after.game_pak = "other.pak".into();
        after.bitfix_enabled = true;
        after.bundled_crash_reporter = false;
        after.entries.pop();
        components.insert(path, None);
        let reasons = record.reasons(&after, Some(components)).join("\n");
        for expected in [
            "DRG installation changed",
            "Bitfix changed",
            "BP-Crash-Reporter setting changed",
            "Enabled mod selection changed",
            "hook.dll",
        ] {
            assert!(reasons.contains(expected), "{reasons}");
        }
    }

    #[test]
    fn installation_state_bitfix_changes_are_reported_separately() {
        let mut before = fixture();
        before.bitfix_enabled = true;
        for name in [
            r"\\?\C:\mods\first.lua",
            "https://example.test/second.LUA?download=1",
        ] {
            before.entries.push(Entry {
                specification: name.into(),
                resolved: None,
                local_digest: Some([1; 32]),
            });
        }
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: BTreeMap::new(),
        };
        let changes = |after: &Fingerprint| record.reasons(after, Some(BTreeMap::new()));

        let mut after = before.clone();
        after.entries.pop();
        assert_eq!(changes(&after), ["Bitfix changed"]);

        let mut after = before.clone();
        after.entries.remove(2);
        assert_eq!(changes(&after), ["Bitfix changed"]);

        let mut after = before.clone();
        after.entries.swap(2, 3);
        assert_eq!(changes(&after), ["Bitfix changed"]);

        let mut after = before.clone();
        after.entries[2].local_digest = Some([2; 32]);
        assert_eq!(changes(&after), ["Bitfix changed"]);

        after.entries.remove(0);
        assert_eq!(
            changes(&after),
            ["Bitfix changed", "Enabled mod selection changed"]
        );

        let mut after = before.clone();
        after.bitfix_enabled = false;
        after.entries.truncate(2);
        assert_eq!(changes(&after), ["Bitfix changed"]);

        let mut after = before.clone();
        after.entries.swap(1, 2);
        assert_eq!(changes(&after), ["Bitfix changed"]);
    }

    #[test]
    fn installation_state_dll_changes_are_reported_separately() {
        let mut before = fixture();
        before.native_mods_enabled = true;
        for name in [r"C:\mods\first.dll", r"C:\mods\second.dll"] {
            before.entries.push(Entry {
                specification: name.into(),
                resolved: None,
                local_digest: Some([1; 32]),
            });
        }
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: BTreeMap::new(),
        };
        let changes = |after: &Fingerprint| record.reasons(after, Some(BTreeMap::new()));
        let mut after = before.clone();
        after.entries.push(Entry {
            specification: r"C:\mods\third.dll".into(),
            resolved: None,
            local_digest: Some([1; 32]),
        });
        assert_eq!(changes(&after), ["DLL selection changed"]);
        let mut after = before.clone();
        after.entries.pop();
        assert_eq!(changes(&after), ["DLL selection changed"]);
        let mut after = before.clone();
        after.entries.swap(2, 3);
        assert_eq!(changes(&after), ["DLL load order changed"]);
        let mut after = before.clone();
        after.entries[2].local_digest = Some([2; 32]);
        assert_eq!(changes(&after), ["DLL file contents changed"]);
        let mut after = before.clone();
        after
            .native_mods_trusted
            .insert(r"C:\mods\first.dll".into(), "hash".into());
        assert_eq!(changes(&after), ["DLL trust changed"]);
        let mut after = before.clone();
        after.entries.swap(1, 2);
        assert_eq!(changes(&after), ["Mod and DLL relative load order changed"]);
    }

    #[test]
    fn installation_state_groups_native_component_changes() {
        let before = fixture();
        let stamp = Some(ComponentStamp {
            metadata: before.game_file.clone(),
            digest: Some([3; 32]),
        });
        let paths = [
            "game/Binaries/Win64/mint_native.txt",
            "data/native_mods/install-id/mint_installed.txt",
            "data/native_mods/install-id/mintmod_first.dll",
            "data/native_mods/install-id/mintmod_second.dll",
            "game/Binaries/Win64/bitfix/mint_installed.txt",
            "game/Binaries/Win64/d3d9.dll",
        ];
        let components: BTreeMap<_, _> = paths
            .iter()
            .map(|path| (PathBuf::from(path), stamp.clone()))
            .collect();
        let record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: before.clone(),
            components: components.clone(),
        };
        assert!(record.reasons(&before, Some(components.clone())).is_empty());
        let mut actual = components;
        for path in &paths[..4] {
            actual.remove(Path::new(path));
        }
        assert_eq!(
            record.reasons(&before, Some(actual.clone())),
            ["Installed DLL files changed"]
        );
        actual.remove(Path::new(paths[4]));
        actual.remove(Path::new(paths[5]));
        let reasons = record.reasons(&before, Some(actual));
        assert_eq!(reasons.len(), 3);
        assert!(reasons.contains(&"Installed DLL files changed".to_owned()));
        assert!(reasons.contains(&"Installed file changed: mint_installed.txt".to_owned()));
        assert!(reasons.contains(&"Installed file changed: d3d9.dll".to_owned()));
    }

    #[test]
    fn installation_state_gate_never_cancels_active_writer() {
        let active = InstallGate::default();
        assert!(active.cancellable());
        assert!(active.begin_writes());
        assert!(!active.cancel());
        assert!(!active.cancellable());
        let cancelled = InstallGate::default();
        assert!(cancelled.cancel());
        assert!(!cancelled.begin_writes());
    }

    #[test]
    fn installation_state_forced_digest_detects_same_size_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.pak");
        fs::write(&path, b"aaaa").unwrap();
        let first = local_digest(&path, true).unwrap();
        fs::write(&path, b"bbbb").unwrap();
        assert_ne!(first, local_digest(&path, true).unwrap());
    }

    #[test]
    fn installation_state_rejects_old_schema_and_invalidated_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut record = Record {
            profile_id: None,
            schema: SCHEMA,
            fingerprint: fixture(),
            components: BTreeMap::new(),
        };
        write_atomic(&path, &Some(record.clone())).unwrap();
        assert_eq!(read_record(&path), Some(record.clone()));
        record.schema = 1;
        write_atomic(&path, &Some(record)).unwrap();
        assert!(read_record(&path).is_none());
        write_atomic(&path, &Option::<Record>::None).unwrap();
        assert!(read_record(&path).is_none());
    }
}
