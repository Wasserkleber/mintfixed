use rayon::prelude::*;

use super::*;

#[path = "asset_conflicts.rs"]
mod asset_conflicts;
use asset_conflicts::{AssetConflicts, ConflictRule};

#[tracing::instrument(skip_all)]
pub fn integrate<P: AsRef<Path>>(
    path_pak: P,
    config: MetaConfig,
    mods: Vec<(ModInfo, PathBuf)>,
) -> Result<(), IntegrationError> {
    integrate_with_report(path_pak, config, mods, Vec::new(), Vec::new(), None, None).map(|_| ())
}

#[tracing::instrument(skip_all)]
pub(crate) fn integrate_with_report<P: AsRef<Path>>(
    path_pak: P,
    config: MetaConfig,
    mods: Vec<(ModInfo, PathBuf)>,
    locations: Vec<String>,
    skipped: Vec<crate::installation::report::SkippedMod>,
    cache_dir: Option<&Path>,
    conflict_request: Option<(&Path, bool)>,
) -> Result<crate::installation::report::InstallReport, IntegrationError> {
    let mintfixed_crash_vanilla_pak = path_pak.as_ref().to_path_buf();
    let mut report = crate::installation::report::InstallReport {
        installed: 0,
        native_installed: 0,
        bitfix_scripts_installed: 0,
        skipped,
        diagnostics_errors: Vec::new(),
        mod_inspection_warnings: Vec::new(),
        bitfix_active: false,
        crash_reporter_installed: false,
        asset_conflicts: None,
        asset_conflict_groups: Vec::new(),
    };
    // Defense in depth for callers that supply already-resolved mod inputs.
    // Keep source locations aligned with the filtered inputs.
    let (mods, locations) = if config.bitfix_enabled && config.native_mods_enabled {
        (mods, locations)
    } else {
        let mut filtered_mods = Vec::new();
        let mut filtered_locations = Vec::new();
        for (index, item) in mods.into_iter().enumerate() {
            if (config.bitfix_enabled || !crate::bitfix::is_patch(&item.0))
                && (config.native_mods_enabled || !crate::native_mods::is_native(&item.0))
            {
                filtered_mods.push(item);
                if let Some(location) = locations.get(index) {
                    filtered_locations.push(location.clone());
                }
            }
        }
        (filtered_mods, filtered_locations)
    };
    let mods = crate::installation::validation::prepare_packer_inputs_with_report(
        mods,
        &locations,
        &mut report.skipped,
    )?;
    report.installed = mods.len();
    // Read now: `config` is moved into the pak's meta further down.
    #[cfg(feature = "hook")]
    let bundled_crash_reporter = config.bundled_crash_reporter;
    let native_data_dir = config.native_data_dir.clone();
    let (bitfix_patches, mods): (Vec<_>, Vec<_>) = mods
        .into_iter()
        .partition(|(info, _)| crate::bitfix::is_patch(info));
    // Native (DLL) mods never enter the pak: only trusted ones are copied beside the exe.
    let (native, mods): (Vec<_>, Vec<_>) = mods
        .into_iter()
        .partition(|(info, _)| crate::native_mods::is_native(info));
    let native_count = native.len();
    let native = crate::native_mods::filter_trusted(
        &config.native_mods_trusted,
        config.native_mods_approved.as_ref(),
        native,
        &mut report.skipped,
    )?;
    report.installed -= native_count - native.len();
    // UE4SS mods run on the UE4SS library, not beside the plain native mods; one that cannot run
    // (library off, missing or untrusted) is skipped loudly here, like an untrusted DLL.
    let trusted_count = native.len();
    let (native, ue4ss_mods, ue4ss_runtime) = crate::native_mods::ue4ss::split(
        native,
        config.native_data_dir.as_deref(),
        // With DLL mods switched off no native code runs, UE4SS included, whatever its mode.
        if config.native_mods_enabled {
            config.ue4ss_mode
        } else {
            mint_lib::ue4ss_manifest::LibraryMode::Off
        },
        &config.native_mods_trusted,
        &mut report.skipped,
    );
    report.installed -= trusted_count - native.len() - ue4ss_mods.len();
    report.native_installed = native.len() + ue4ss_mods.len();
    let Ok(installation) = DRGInstallation::from_pak_path(&path_pak) else {
        return Err(IntegrationError::DrgInstallationNotFound {
            path: path_pak.as_ref().to_path_buf(),
        });
    };
    let path_mod_pak = installation.paks_path().join("mods_P.pak");

    let mut fsd_pak_reader = BufReader::new(fs::File::open(path_pak.as_ref())?);
    let fsd_pak = repak::PakBuilder::new().reader(&mut fsd_pak_reader)?;

    #[derive(Debug, Default)]
    struct RawAsset {
        uasset: Option<Vec<u8>>,
        uexp: Option<Vec<u8>>,
    }

    impl RawAsset {
        fn parse(&self) -> Result<Asset<Cursor<&Vec<u8>>>, IntegrationError> {
            Ok(AssetBuilder::new(
                Cursor::new(self.uasset.as_ref().unwrap()),
                EngineVersion::VER_UE4_27,
            )
            .bulk(Cursor::new(self.uexp.as_ref().unwrap()))
            .build()?)
        }
    }

    let ar_path = "FSD/AssetRegistry.bin";
    let mut asset_registry =
        AssetRegistry::read(&mut Cursor::new(fsd_pak.get(ar_path, &mut fsd_pak_reader)?))
            .map_err(|e| IntegrationError::GenericError { msg: e.to_string() })?;

    let mut other_deferred = vec![];
    let mut deferred = |path| {
        other_deferred.push(path);
        path
    };

    let pcb_path = "FSD/Content/Game/BP_PlayerControllerBase";
    let patch_paths = [
        "FSD/Content/Game/BP_GameInstance",
        "FSD/Content/Game/SpaceRig/BP_PlayerController_SpaceRig",
        "FSD/Content/Game/StartMenu/Bp_StartMenu_PlayerController",
        "FSD/Content/UI/Menu_DeepDives/ITM_DeepDives_Join",
        "FSD/Content/UI/Menu_ServerList/_MENU_ServerList",
        "FSD/Content/UI/Menu_ServerList/WND_JoiningModded",
    ];
    let escape_menu_path = deferred("FSD/Content/UI/Menu_EscapeMenu/MENU_EscapeMenu");
    let modding_tab_path = deferred("FSD/Content/UI/Menu_EscapeMenu/Modding/MENU_Modding");
    let server_list_entry_path = deferred("FSD/Content/UI/Menu_ServerList/ITM_ServerList_Entry");

    let mut deferred_assets: HashMap<&str, RawAsset> = HashMap::from_iter(
        [pcb_path]
            .iter()
            .chain(patch_paths.iter())
            .chain(other_deferred.iter())
            .map(|path| (*path, RawAsset::default())),
    );

    // collect assets from game pak file
    for (path, asset) in &mut deferred_assets {
        // TODO repak should return an option...
        asset.uasset = match fsd_pak.get(&format!("{path}.uasset"), &mut fsd_pak_reader) {
            Ok(file) => Ok(Some(file)),
            Err(repak::Error::MissingEntry(_)) => Ok(None),
            Err(e) => Err(e),
        }?;
        asset.uexp = match fsd_pak.get(&format!("{path}.uexp"), &mut fsd_pak_reader) {
            Ok(file) => Ok(Some(file)),
            Err(repak::Error::MissingEntry(_)) => Ok(None),
            Err(e) => Err(e),
        }?;
    }

    // The fingerprint needs the expected lobby tag, not a game-side write.
    // Delay component mutations until the PAK has been fully prepared and verified.
    let bitfix_enabled = config.bitfix_enabled;
    let bitfix_active =
        crate::bitfix::preview_active(&installation, bitfix_enabled, !bitfix_patches.is_empty())?;
    let apply_components =
        |report: &mut crate::installation::report::InstallReport| -> Result<(), IntegrationError> {
            // Never allow native execution while the new PAK and DLL set are being published.
            // finish_install republishes the approved allowlist last.
            crate::native_mods::disable(&installation)?;
            let actual = if bitfix_enabled {
                let patches: Vec<_> = bitfix_patches
                    .iter()
                    .map(|(info, path)| (info.name.as_str(), path.as_path()))
                    .collect();
                crate::bitfix::sync(&installation, &patches)?
            } else {
                crate::bitfix::disable(&installation)?;
                false
            };
            if actual != bitfix_active {
                return Err(IntegrationError::GenericError {
                    msg:
                        "Bitfix state changed during installation; retry before publishing the PAK"
                            .into(),
                });
            }
            report.bitfix_active = actual;
            if actual {
                report.bitfix_scripts_installed = bitfix_patches.len();
            }
            #[cfg(feature = "hook")]
            {
                let path_hook_dll = installation
                    .binaries_directory()
                    .join(installation.installation_type.hook_dll_name());
                let hook_dll = include_bytes!(env!("CARGO_CDYLIB_FILE_HOOK_hook"));
                // Replace the hook whenever its contents change, even at the same size.
                let needs_update = match fs::read(&path_hook_dll) {
                    Ok(installed) => installed.as_slice() != hook_dll.as_slice(),
                    Err(err) if err.kind() == ErrorKind::NotFound => true,
                    Err(err) => return Err(err.into()),
                };
                if needs_update {
                    info!(
                        "Mintfixed: updating hook DLL (contents changed): {}",
                        path_hook_dll.display()
                    );
                    fs::write(&path_hook_dll, hook_dll)?;
                }
            }
            Ok(())
        };

    // Keep the installed mods_P.pak when nothing that goes into it changed. Every mod file
    // is still hashed; a failure to hash only means the pak is rebuilt.
    let native_files: Vec<crate::native_mods::NativeFile> = native
        .iter()
        .map(|m| (m.info.spec.url.clone(), m.path.clone(), m.sha256.clone()))
        .collect();
    let ue4ss_plan = crate::native_mods::ue4ss::Plan {
        mods: ue4ss_mods
            .iter()
            .map(|m| (m.info.spec.url.clone(), m.path.clone(), m.sha256.clone()))
            .collect(),
        runtime: ue4ss_runtime,
    };
    // Native mods, UE4SS mods included, are listed (as Sandbox) so the lobby shows them and is
    // tagged [MODDED].
    let meta_mods: Vec<_> = mods
        .iter()
        .cloned()
        .chain(native.into_iter().map(|m| (m.info, m.path)))
        .chain(ue4ss_mods.into_iter().map(|m| (m.info, m.path)))
        .collect();
    let meta = bundle_writer::meta_bytes(config, bitfix_active, &meta_mods);
    let cache_root = cache_dir.filter(|root| metadata_cache::enabled(root));
    let fingerprint_started = std::time::Instant::now();
    let fingerprint_result = match unchanged::key(
        &meta,
        path_pak.as_ref(),
        &mods,
        cache_root.is_some(),
    ) {
        Err(err) if cache_root.is_some() => {
            warn!(
                "cannot retain verified mod handles ({err}); retrying the ordinary uncached fingerprint"
            );
            unchanged::key(&meta, path_pak.as_ref(), &mods, false)
        }
        result => result,
    };
    let (key, cache_build, fingerprints) = match fingerprint_result {
        Ok(fingerprints) => (
            Some(fingerprints.key),
            fingerprints.sources.as_ref().map(|_| fingerprints.build),
            fingerprints.sources,
        ),
        Err(err) => {
            warn!(
                "cannot fingerprint the mod set ({err}); rebuilding mods_P.pak without metadata cache"
            );
            (None, None, None)
        }
    };
    info!(
        elapsed_ms = fingerprint_started.elapsed().as_millis() as u64,
        "Integration fingerprint timing"
    );
    #[cfg(feature = "hook")]
    let ownership_requested = bundled_crash_reporter;
    #[cfg(not(feature = "hook"))]
    let ownership_requested = false;
    let ownership_reuse = if key
        .is_some_and(|key| unchanged::installed_key(&path_mod_pak).as_deref() == Some(&key[..]))
    {
        crate::crash_context::check_package_ownership(
            &mintfixed_crash_vanilla_pak,
            &path_mod_pak,
            &mods,
            ownership_requested,
        )
    } else {
        crate::crash_context::OwnershipReuse::Rebuild
    };
    let reuse_pak = !matches!(
        &ownership_reuse,
        crate::crash_context::OwnershipReuse::Rebuild
    );
    if reuse_pak {
        if let Some(sources) = &fingerprints {
            for (source, (_, path)) in sources.iter().zip(&mods) {
                source.verify(path)?;
            }
        }
        info!("mods_P.pak is up to date (same MINT, game pak, settings and mod files): kept");
        if !conflict_report::needs_scan(conflict_request, &path_mod_pak) {
            apply_components(&mut report)?;
            return finish_install(
                &installation,
                #[cfg(feature = "hook")]
                bundled_crash_reporter,
                &mods,
                &mintfixed_crash_vanilla_pak,
                &path_mod_pak,
                (&native_files, native_data_dir.as_deref(), &ue4ss_plan),
                InstallAttribution {
                    prepared: None,
                    ownership: None,
                    verified: match ownership_reuse {
                        crate::crash_context::OwnershipReuse::Verified(proof) => Some(proof),
                        _ => None,
                    },
                },
                report,
            );
        }
        info!("Recovering asset conflict diagnostics without rewriting mods_P.pak");
    }

    let mut ownership = crate::crash_context::PackageOwnership::default();

    let mut init_spacerig_assets = HashSet::new();
    let mut init_cave_assets = HashSet::new();

    // Reuse the pre-existing whole-archive hashes for metadata lookups, but
    // always rebuild the actual PAK index and current conflict decisions.
    let cache = cache_root
        .zip(cache_build)
        .map(|(root, build)| metadata_cache::ModCache::new(root, build));
    let prepass_started = std::time::Instant::now();
    let paks = mod_inputs::open_all(&mods, fingerprints, cache.as_ref())?;
    let hits = paks.iter().filter(|pak| pak.cache_hit).count();
    let misses = paks
        .iter()
        .filter(|pak| pak.source_hash().is_some() && !pak.cache_hit)
        .count();
    info!(
        cache_enabled = cache.is_some(),
        hits,
        misses,
        mods = paks.len(),
        elapsed_ms = prepass_started.elapsed().as_millis() as u64,
        "Integration metadata prepass timing"
    );
    let assembly_started = std::time::Instant::now();
    // Capture the exact files and ZIP member that the integration reader opened.
    // No second archive probe or directory scan on a rebuilt mods_P.pak.
    let crash_indexes: Vec<crate::crash_context::PreparedModIndex> = paks
        .iter()
        .map(|mod_pak| {
            crate::crash_context::indexed_from_prepass(
                mod_pak.source.selected_member(),
                mod_pak.files.keys().map(|path| path.as_str()),
            )
        })
        .collect();

    // Blueprint dependency preflight. Resolve first-wins assets before emitting
    // anything into mods_P.pak, then inspect actual exported SuperIndex edges.
    // Do not use the old "all vanilla exports must survive" ABI heuristic:
    // intentionally simplified UI/level Blueprints legitimately remove functions.
    let vanilla_files: HashMap<String, String> = fsd_pak
        .files()
        .into_iter()
        .map(|path| (path.to_ascii_lowercase(), path))
        .collect();
    let mut selected_blueprints: HashMap<String, (usize, &blueprint_guard::BlueprintScan)> =
        HashMap::new();
    let mut seen_packages = HashSet::new();
    for (mod_index, m) in paks.iter().enumerate() {
        for (normalized, package) in &m.packages {
            let stem = normalized.with_extension("").as_str().to_ascii_lowercase();
            if !seen_packages.insert(stem.clone()) {
                continue; // The writer also gives the earlier mod precedence.
            }
            match package {
                Ok(package) => {
                    selected_blueprints.insert(stem, (mod_index, &package.scan));
                }
                Err(error) => {
                    tracing::debug!(
                        "Blueprint dependency guard: cannot inspect {} from '{}': {}; no verdict",
                        normalized,
                        m.info.name,
                        error
                    );
                }
            }
        }
    }

    // Dependencies are keyed by *target* package, while source identifies the
    // selected mod package with the cooked reference. This includes packages
    // appearing later in mod priority order (such as Elytras vs OBNC).
    let mut required_by: HashMap<String, Vec<(String, blueprint_guard::Dependency)>> =
        HashMap::new();
    for (source, (_, scan)) in &selected_blueprints {
        for dependency in &scan.dependencies {
            required_by
                .entry(dependency.target.clone())
                .or_default()
                .push((source.clone(), dependency.clone()));
        }
    }
    let mut rejected_blueprints = HashSet::new();
    let mut blueprint_errors = std::collections::BTreeMap::<usize, Vec<String>>::new();
    let mut candidates = selected_blueprints.keys().cloned().collect::<Vec<_>>();
    candidates.sort();
    for stem in candidates {
        let Some(references) = required_by.get(&stem) else {
            continue; // No *installed* package has a hard reference to this one.
        };
        let Some(vanilla_asset_path) = vanilla_files.get(&format!("{stem}.uasset")) else {
            continue; // No vanilla Blueprint is replaced.
        };
        let Some(vanilla_exp_path) = vanilla_files.get(&format!("{stem}.uexp")) else {
            continue;
        };
        let Some((mod_index, replacement)) = selected_blueprints.get(&stem) else {
            continue;
        };
        let needed = references
            .iter()
            .filter(|(source, _)| !rejected_blueprints.contains(source))
            .map(|(_, dep)| dep)
            .collect::<Vec<_>>();
        if needed.is_empty() {
            continue;
        }
        let original_uasset = fsd_pak.get(vanilla_asset_path, &mut fsd_pak_reader)?;
        let original_uexp = fsd_pak.get(vanilla_exp_path, &mut fsd_pak_reader)?;
        let original = match blueprint_guard::scan(&original_uasset, &original_uexp) {
            Ok(original) => original,
            Err(error) => {
                warn!(
                    "Blueprint dependency guard: cannot inspect vanilla {}: {}; no verdict",
                    stem, error
                );
                continue;
            }
        };
        let missing = blueprint_guard::broken_references(&original, replacement, needed);
        if !missing.is_empty() {
            let referers = references
                .iter()
                .filter(|(source, _)| !rejected_blueprints.contains(source))
                .map(|(source, _)| source.as_str())
                .collect::<HashSet<_>>();
            let mut referers: Vec<_> = referers.into_iter().collect();
            referers.sort_unstable();
            let detail = format!(
                "Incompatible Blueprint replacement {stem}: missing imported SuperIndex symbol(s) [{}] required by {}",
                missing.join(", "),
                referers.join(", ")
            );
            warn!(mod_name = %paks[*mod_index].info.name, "{detail}");
            blueprint_errors.entry(*mod_index).or_default().push(detail);
            rejected_blueprints.insert(stem);
        }
    }
    info!(
        "Blueprint dependency guard: scanned {} winning mod package(s); rejected {} conflicting vanilla replacement(s)",
        selected_blueprints.len(),
        rejected_blueprints.len()
    );

    // These failures depend on the enabled mod set and current game assets, so use
    // the existing contextual mod error, not persisted archive-only evidence.
    if !blueprint_errors.is_empty() {
        let mut errors: Vec<_> = blueprint_errors
            .into_iter()
            .map(|(index, details)| IntegrationError::CtxtGenericError {
                source: details.join("; ").into(),
                mod_info: paks[index].info.clone().into(),
            })
            .collect();
        return Err(if errors.len() == 1 {
            errors.pop().expect("one Blueprint error")
        } else {
            IntegrationError::ArchiveErrors { errors }
        });
    }

    // Decide, in mod order, which file of which mod wins (first mod wins; the patched
    // vanilla packages keep their old last-wins handling) and add the registry rows.
    // Reading the winners happens after, in parallel.
    enum Target<'p> {
        Write,
        DeferredUasset(&'p str),
        DeferredUexp(&'p str),
    }
    struct Op<'m, 'p> {
        mod_index: usize,
        pak_path: &'m str,
        normalized: &'m str,
        target: Target<'p>,
    }
    let deferred_keys: Vec<&str> = deferred_assets.keys().copied().collect();
    let deferred_key =
        |path: Option<&str>| path.and_then(|p| deferred_keys.iter().copied().find(|k| *k == p));
    // Track the owner of each first-wins path for diagnostics.
    let mut added_paths = HashMap::<String, usize>::new();
    // Internally patched packages keep their existing last-wins behavior.
    let mut deferred_owners = std::collections::BTreeMap::<&str, Vec<usize>>::new();
    let mut asset_conflicts = AssetConflicts::default();
    let mut ops: Vec<Op> = vec![];

    let mut kept_rows = 0;
    for (mod_index, m) in paks.iter().enumerate() {
        let mod_registry = mod_inputs::ModRegistry::load(m, &asset_registry);
        let mut inspection_failures = Vec::new();
        for normalized in m.files.keys() {
            if blueprint_guard::rejected_sidecar(normalized.as_str(), &rejected_blueprints) {
                continue;
            }
            if added_paths.contains_key(&normalized.as_str().to_ascii_lowercase()) {
                continue;
            }
            let Some(package) = m.packages.get(normalized) else {
                continue; // Not a .uasset/.umap with its .uexp.
            };
            let (asset_name, asset_class) = match package {
                Ok(package) => match &package.row {
                    Ok(row) => row,
                    Err(e) => {
                        return Err(IntegrationError::CtxtGenericError {
                            source: e.clone().into(),
                            mod_info: m.info.clone().into(),
                        });
                    }
                },
                Err(err) => {
                    warn!("failed to parse asset {normalized}: {err}");
                    inspection_failures.push(format!("{normalized}: {err}"));
                    continue;
                }
            };
            let asset_path = normalized.with_extension("");
            if !supported_registry_asset_path(asset_path.as_str()) {
                return Err(IntegrationError::ModfileInvalidAssetPath {
                    mod_info: m.info.clone().into(),
                    asset_path: normalized.to_string(),
                    mount_point: m.mount_point.clone(),
                });
            }
            if mod_registry
                .as_ref()
                .is_some_and(|r| r.copy_rows(&mut asset_registry, asset_path.as_str()))
            {
                kept_rows += 1;
                continue;
            }
            mod_inputs::populate_row(
                &mut asset_registry,
                asset_path.as_str(),
                asset_name,
                asset_class,
            )
            .map_err(|e| IntegrationError::CtxtGenericError {
                source: e.into(),
                mod_info: m.info.clone().into(),
            })?;
        }

        if !inspection_failures.is_empty() {
            inspection_failures.sort_unstable();
            let count = inspection_failures.len();
            inspection_failures.truncate(5);
            let mut details = inspection_failures.join("; ");
            if count > inspection_failures.len() {
                details.push_str(&format!(
                    "; {} more (see mint.log)",
                    count - inspection_failures.len()
                ));
            }
            report
                .mod_inspection_warnings
                .push(IntegrationError::ModfileAssetInspection {
                    mod_info: m.info.clone().into(),
                    count,
                    details,
                });
        }

        for (normalized, pak_path) in &m.files {
            if blueprint_guard::rejected_sidecar(normalized.as_str(), &rejected_blueprints) {
                ownership.rejected(normalized.as_str(), mod_index);
                continue;
            }
            let lowercase = normalized.as_str().to_ascii_lowercase();
            if let Some(&winner) = added_paths.get(&lowercase) {
                asset_conflicts.record(
                    winner,
                    mod_index,
                    normalized.as_str(),
                    ConflictRule::FirstWins,
                );
                ownership.overwritten(normalized.as_str(), mod_index);
                continue;
            }

            if let Some(filename) = normalized.file_name() {
                if filename == "AssetRegistry.bin" {
                    continue;
                }
                if normalized.extension() == Some("ushaderbytecode") {
                    continue;
                }
                let lower = filename.to_lowercase();
                if lower == "initspacerig.uasset" {
                    init_spacerig_assets.insert(format_soft_class(normalized));
                }
                if lower == "initcave.uasset" {
                    init_cave_assets.insert(format_soft_class(normalized));
                }
            }

            let path = normalized.as_str();
            let target = if let Some(key) = deferred_key(path.strip_suffix(".uasset")) {
                deferred_owners.entry(path).or_default().push(mod_index);
                Target::DeferredUasset(key)
            } else if let Some(key) = deferred_key(path.strip_suffix(".uexp")) {
                deferred_owners.entry(path).or_default().push(mod_index);
                Target::DeferredUexp(key)
            } else {
                added_paths.insert(lowercase, mod_index);
                Target::Write
            };
            if !matches!(&target, Target::Write) {
                ownership.deferred(path, mod_index);
            }
            ops.push(Op {
                mod_index,
                pak_path,
                normalized: path,
                target,
            });
        }
    }

    // Report the final selected source for each deferred file, not intermediate owners.
    for (path, owners) in deferred_owners {
        if let Some((&winner, earlier)) = owners.split_last() {
            for &superseded in earlier {
                asset_conflicts.record(winner, superseded, path, ConflictRule::LastWins);
            }
        }
    }
    for (&(winner, loser), group) in asset_conflicts.groups() {
        info!(
            winner = %paks[winner].info.name,
            winner_order = winner + 1,
            skipped = %paks[loser].info.name,
            skipped_order = loser + 1,
            conflicts = group.len(),
            "Asset conflicts resolved between mods"
        );
        tracing::debug!(
            winner = %paks[winner].info.name,
            winner_order = winner + 1,
            skipped = %paks[loser].info.name,
            skipped_order = loser + 1,
            assets = ?group,
            "Asset conflict details (package paths, files and precedence rules)"
        );
    }
    report.asset_conflicts = Some(asset_conflicts.count());
    report.asset_conflict_groups = asset_conflicts.report_groups(
        |index| paks[index].info.name.to_string(),
        |a, b| is_pak_fix_pair(paks[a].info, paks[b].info),
    );

    info!(
        "asset registry: {kept_rows} mod package(s) keep the rows, tags included, of their mod's AssetRegistry.bin"
    );

    if reuse_pak {
        // Verify all original source handles before publishing diagnostic results.
        for (pak, (_, path)) in paks.iter().zip(&mods) {
            pak.verify_source(path)?;
        }
        apply_components(&mut report)?;
        conflict_report::publish(conflict_request, &path_mod_pak, key, &report);
        return finish_install(
            &installation,
            #[cfg(feature = "hook")]
            bundled_crash_reporter,
            &mods,
            &mintfixed_crash_vanilla_pak,
            &path_mod_pak,
            (&native_files, native_data_dir.as_deref(), &ue4ss_plan),
            InstallAttribution {
                prepared: None,
                ownership: None,
                verified: match ownership_reuse {
                    crate::crash_context::OwnershipReuse::Verified(proof) => Some(proof),
                    _ => None,
                },
            },
            report,
        );
    }

    let mut output = crate::installation::output::InstallOutput::new(&path_mod_pak)?;
    let mut writer = BufWriter::new(output.file());
    let mut bundle = ModBundleWriter::new(&mut writer, &fsd_pak.files())?;

    // Read (decompress) and hash the winners in parallel a chunk at a time, one chunk ahead
    // of this thread, which appends them in order.
    // At most 3 chunks of 128 entries are in memory at once, so 384 huge textures could sit there together.
    let entry_builder = bundle.entry_builder();
    std::thread::scope(|scope| -> Result<(), IntegrationError> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (ops, paks, entry_builder) = (&ops, &paks, &entry_builder);
        scope.spawn(move || {
            for chunk in ops.chunks(128) {
                let built = chunk
                    .par_iter()
                    .map(|op| -> Result<_, IntegrationError> {
                        let data = paks[op.mod_index].read(op.pak_path)?;
                        Ok(match op.target {
                            Target::Write => (Some(entry_builder.build_entry(false, data)?), None),
                            _ => (None, Some(data)),
                        })
                    })
                    .collect::<Vec<_>>();
                if tx.send((chunk, built)).is_err() {
                    break; // The writer stopped on an error.
                }
            }
        });
        for (chunk, built) in rx {
            for (op, built) in chunk.iter().zip(built) {
                match (&op.target, built?) {
                    (Target::Write, (Some(entry), _)) => {
                        bundle.write_entry(entry, op.normalized)?;
                        ownership
                            .selected(bundle.normalize_path(op.normalized).as_str(), op.mod_index);
                    }
                    (Target::DeferredUasset(key), (_, data)) => {
                        deferred_assets.get_mut(key).unwrap().uasset = data
                    }
                    (Target::DeferredUexp(key), (_, data)) => {
                        deferred_assets.get_mut(key).unwrap().uexp = data
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    })?;
    // Every archive used by the cache must still be the same source after the
    // last archive read. Do not publish a mixed-version output or cache it.
    for (pak, (_, path)) in paks.iter().zip(&mods) {
        pak.verify_source(path)?;
    }
    let verified_sources = if let Some(cache) = &cache {
        cache.finish(&paks);
        Some(
            paks.into_iter()
                .map(mod_inputs::ModPak::into_fingerprint)
                .collect::<Vec<_>>(),
        )
    } else {
        drop(paks);
        None
    };

    {
        let mut pcb_asset = deferred_assets[&pcb_path].parse()?;
        hook_pcb(&mut pcb_asset);
        bundle.write_asset(pcb_asset, pcb_path)?;
        for suffix in [".uasset", ".uexp"] {
            ownership.generated(
                bundle
                    .normalize_path(&format!("{pcb_path}{suffix}"))
                    .as_str(),
                true,
            );
        }
    }

    let mut patch_deferred = |path_str: &str,
                              f: fn(&mut _) -> Result<(), IntegrationError>|
     -> Result<(), IntegrationError> {
        let mut asset = deferred_assets[path_str].parse()?;
        f(&mut asset)?;
        bundle.write_asset(asset, path_str)?;
        for suffix in [".uasset", ".uexp"] {
            ownership.generated(
                bundle
                    .normalize_path(&format!("{path_str}{suffix}"))
                    .as_str(),
                true,
            );
        }
        Ok(())
    };

    // apply patches to base assets
    for patch_path in patch_paths {
        patch_deferred(patch_path, patch)?;
    }
    patch_deferred(escape_menu_path, patch_modding_tab)?;
    patch_deferred(modding_tab_path, patch_modding_tab_item)?;
    patch_deferred(server_list_entry_path, patch_server_list_entry)?;

    let mut int_files = HashMap::new();
    collect_dir_files(&INTEGRATION_DIR, &mut int_files);

    // MI_SpawnMods ships cooked; its spawn loop is patched to query the init list once.
    let spawn_mods = RawAsset {
        uasset: int_files
            .remove(format!("{SPAWN_MODS_PATH}.uasset").as_str())
            .map(<[u8]>::to_vec),
        uexp: int_files
            .remove(format!("{SPAWN_MODS_PATH}.uexp").as_str())
            .map(<[u8]>::to_vec),
    };
    let mut spawn_mods_asset = spawn_mods.parse()?;
    patch_spawn_mods(&mut spawn_mods_asset)?;
    // An untagged lobby (only Verified mods, no bitfix) must survive MI_SpawnMods' [MODDED] check.
    let untagged = postcard::from_bytes::<mint_lib::mod_info::Meta>(&meta)
        .is_ok_and(|meta| !meta.needs_modded_tag());
    if untagged {
        keep_untagged_session(&mut spawn_mods_asset)?;
    }
    bundle.write_asset(spawn_mods_asset, SPAWN_MODS_PATH)?;
    for suffix in [".uasset", ".uexp"] {
        ownership.generated(
            bundle
                .normalize_path(&format!("{SPAWN_MODS_PATH}{suffix}"))
                .as_str(),
            false,
        );
    }

    for (path, data) in &int_files {
        bundle.write_file(data, path)?;
        ownership.generated(bundle.normalize_path(path).as_str(), false);
    }

    bundle.write_file(&meta, "meta")?;
    if let Some(key) = key {
        bundle.write_file(&key, unchanged::KEY_PATH)?;
    }

    let mut buf = vec![];
    asset_registry
        .write(&mut buf)
        .map_err(|e| IntegrationError::GenericError { msg: e.to_string() })?;
    bundle.write_file(&buf, ar_path)?;

    bundle.finish()?;
    // BufWriter's destructor ignores flush failures, so flush explicitly before
    // publishing the completed archive. Any earlier error drops the temp file.
    writer.flush()?;
    drop(writer);
    if let Some(sources) = &verified_sources {
        for (source, (_, path)) in sources.iter().zip(&mods) {
            if let Some(source) = source {
                source.verify(path)?;
            }
        }
    }
    apply_components(&mut report)?;
    output.commit()?;
    conflict_report::publish(conflict_request, &path_mod_pak, key, &report);
    info!(
        elapsed_ms = assembly_started.elapsed().as_millis() as u64,
        "Integration assembly timing (includes cache persistence)"
    );
    if !rejected_blueprints.is_empty() {
        warn!(
            "Blueprint dependency guard: excluded {} conflicting vanilla package(s) from mods_P.pak",
            rejected_blueprints.len()
        );
    }

    finish_install(
        &installation,
        #[cfg(feature = "hook")]
        bundled_crash_reporter,
        &mods,
        &mintfixed_crash_vanilla_pak,
        &path_mod_pak,
        (&native_files, native_data_dir.as_deref(), &ue4ss_plan),
        InstallAttribution {
            prepared: Some(&crash_indexes),
            ownership: Some(&ownership),
            verified: None,
        },
        report,
    )
}

struct InstallAttribution<'a> {
    prepared: Option<&'a [crate::crash_context::PreparedModIndex]>,
    ownership: Option<&'a crate::crash_context::PackageOwnership>,
    verified: Option<crate::crash_context::VerifiedOwnership>,
}

/// The steps after mods_P.pak is in place, whether it was just written or kept unchanged.
#[allow(clippy::too_many_arguments)]
fn finish_install(
    installation: &DRGInstallation,
    #[cfg(feature = "hook")] bundled_crash_reporter: bool,
    mods: &[(ModInfo, PathBuf)],
    mintfixed_crash_vanilla_pak: &Path,
    path_mod_pak: &Path,
    (native_files, native_data_dir, ue4ss_plan): (
        &[crate::native_mods::NativeFile],
        Option<&Path>,
        &crate::native_mods::ue4ss::Plan,
    ),
    attribution: InstallAttribution<'_>,
    mut report: crate::installation::report::InstallReport,
) -> Result<crate::installation::report::InstallReport, IntegrationError> {
    let InstallAttribution {
        prepared,
        ownership,
        verified,
    } = attribution;
    #[cfg(feature = "hook")]
    match crate::crash_reporter::install(
        &installation.binaries_directory(),
        &installation.installation_type,
        bundled_crash_reporter,
    ) {
        Ok(()) => report.crash_reporter_installed = bundled_crash_reporter,
        Err(err) => {
            // Keep the PAK usable, but do not certify a partial installation.
            report
                .diagnostics_errors
                .push(format!("BP-Crash-Reporter: {err:#}"));
            warn!(
                "BP-Crash-Reporter installation failed (mods installed, enhanced logging unavailable): {err:#}"
            );
        }
    }

    // Log only after the complete output pak has been written successfully.
    // This counts the final, deduplicated list, not just downloaded files.
    for (index, (mod_info, _)) in mods.iter().enumerate() {
        info!(
            "installed mod {}/{}: {} ({})",
            index + 1,
            mods.len(),
            mod_info.name,
            mod_info.resolution.get_resolvable_url_or_name()
        );
    }

    info!("Installation output: {}", path_mod_pak.display());
    info!("{}", report.details());
    if let Err(error) = crate::crash_context::write_installed_context(
        mintfixed_crash_vanilla_pak,
        path_mod_pak,
        mods,
        native_files,
        prepared,
    ) {
        tracing::warn!("Mintfixed crash context export skipped: {error}");
        #[cfg(feature = "hook")]
        if bundled_crash_reporter {
            report
                .diagnostics_errors
                .push(format!("Crash context: {error}"));
        }
    }
    if !verified
        .as_ref()
        .is_some_and(|proof| proof.still_current(mintfixed_crash_vanilla_pak, path_mod_pak))
        && let Err(error) = crate::crash_context::publish_package_ownership(
            mintfixed_crash_vanilla_pak,
            path_mod_pak,
            mods,
            ownership,
        )
    {
        tracing::warn!("Mintfixed package ownership export skipped: {error}");
        #[cfg(feature = "hook")]
        if bundled_crash_reporter {
            report
                .diagnostics_errors
                .push(format!("Package ownership: {error}"));
        }
    }
    // Last: the pak (whose meta lists these DLLs) and the crash context are in place. Only now
    // may the hook run them.
    crate::native_mods::publish_with(installation, native_data_dir, native_files, ue4ss_plan)?;
    Ok(report)
}

/// A PAK fix winning over the mod it patches: their asset overlap is intended.
/// The reverse, the mod winning, means the fix does nothing and stays a real conflict.
fn is_pak_fix_pair(winner: &crate::providers::ModInfo, loser: &crate::providers::ModInfo) -> bool {
    mint_lib::mod_replacements::pak_fix_rules()
        .iter()
        .any(|rule| rule.is_fix(&winner.spec) && rule.targets_mod(&loser.spec, Some(&loser.name)))
}
