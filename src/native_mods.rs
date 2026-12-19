//! Native (DLL) mods: a profile entry whose local path ends in `.dll`. See `docs/native_mods.md`.
//!
//! A native mod is arbitrary code with the user's full rights. MINT only installs one the user
//! explicitly trusted, recorded as path + SHA-256 in the config, so a changed file is untrusted
//! again. Integration copies each trusted DLL into the installation's storage folder in
//! Mintfixed's application data, `<data_dir>/native_mods/<installation id>/`, as
//! `mintmod_<name>.dll` (so it never stands in for a system or engine DLL of the same name).
//!
//! The game folder holds only a pointer, `Binaries/Win64/mint_native.txt` (installation id and
//! storage path), and that pointer is what authorizes native loading at all: an install or
//! uninstall removes it before anything else changes, an install writes it as its very last step,
//! and moving or resetting the application data location withdraws every pointer first
//! (`withdraw_all`). The hook loads nothing without a pointer whose storage carries the same id.
//!
//! Two lists live beside the copies, kept apart on purpose:
//! - `mint_installed.txt`, the hook's execution allowlist (format in `mint_lib::native_manifest`).
//!   It is removed before an install touches anything and published atomically at its end, so an
//!   interrupted or failed install leaves nothing loadable. A revoke rewrites it first.
//! - `mint_owned.txt`, the files Mintfixed created and must clean up, and the only thing that
//!   gives it the right to delete one. A file it did not create is never adopted, whatever its
//!   name or contents. A copy that cannot be deleted yet (the game holds it) stays owned, or is
//!   renamed `.revoked` and owned under that name, but is no longer allowed to run.
//!
//! Installed names are compared by `mint_lib::native_manifest::name_key` everywhere: the folder
//! is Windows', so two spellings that differ only in case are one file.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fs_err as fs;
use mint_lib::DRGInstallation;
use mint_lib::native_manifest::{
    self as manifest, BOOTSTRAP, Bootstrap, DIR, Entry, GAME, INSTALL_ID, LEGACY_DIR, MANIFEST,
    PREFIX, STATUS, is_safe_name, name_key,
};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::installation::report::{
    NATIVE_NONLOCAL_REASON, NATIVE_UNREADABLE_REASON, NATIVE_UNTRUSTED_REASON, SkippedMod,
};
use crate::integrate::IntegrationError;
use crate::providers::{ModInfo, ModSpecification};

pub mod ue4ss;
pub mod ue4ss_download;

const OWNED: &str = "mint_owned.txt";
/// A copy that could not be deleted (the game had it loaded) is renamed to this, plus a digit when
/// that name is taken, and removed by the next install. The hook only loads allowlisted names,
/// never these.
const REVOKED: &str = ".revoked";

pub fn is_native(info: &ModInfo) -> bool {
    is_native_spec(&info.spec)
}

/// A URL loses its query and fragment; a local path is taken whole ('#' is legal in it).
pub fn is_native_spec(spec: &ModSpecification) -> bool {
    let url = if spec.url.contains("://") {
        spec.url.split(['?', '#']).next().unwrap_or(&spec.url)
    } else {
        &spec.url
    };
    url.to_ascii_lowercase().ends_with(".dll")
}

/// Streamed: a DLL is never held in memory whole just to be hashed.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

/// Is the DLL at `path`, whose contents hash to `sha`, trusted? Only that exact file is.
pub fn is_trusted(trusted: &BTreeMap<String, String>, path: &str, sha: Option<&str>) -> bool {
    trusted
        .get(path)
        .is_some_and(|t| sha.is_some_and(|s| s.eq_ignore_ascii_case(t)))
}

/// The trust the GUI holds right now. An install checks against it right before it publishes,
/// under this lock, and the GUI holds the lock while it changes trust and prunes: no install can
/// publish a DLL between its revoke and the prune. `None` outside the GUI (the CLI), where the
/// install's own copy of the config is the only trust there is.
static LIVE_TRUST: Mutex<Option<BTreeMap<String, String>>> = Mutex::new(None);

pub fn with_live_trust<R>(f: impl FnOnce(&mut Option<BTreeMap<String, String>>) -> R) -> R {
    f(&mut LIVE_TRUST.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A native mod ready to install.
pub struct Trusted {
    pub info: ModInfo,
    pub path: PathBuf,
    pub sha256: String,
}

/// What `publish` installs: the profile's path (the trust key), the file to copy, its hash.
pub type NativeFile = (String, PathBuf, String);

/// Keep the native mods the user trusted, each hashed afresh here (never a cached hash); every
/// other one goes into `skipped`, loudly. With `approved` (the set the user confirmed in the GUI),
/// the kept set must be exactly that set, path and hash, or the install stops before it changes
/// anything: a DLL that changed, appeared or became trusted since needs a new confirmation.
pub fn filter_trusted(
    trusted: &BTreeMap<String, String>,
    approved: Option<&BTreeMap<String, String>>,
    native: Vec<(ModInfo, PathBuf)>,
    skipped: &mut Vec<SkippedMod>,
) -> Result<Vec<Trusted>, IntegrationError> {
    let mut out = Vec::new();
    for (info, path) in native {
        let mut skip = |reason| {
            warn!("native mod {} NOT installed: {reason}", path.display());
            skipped.push(SkippedMod {
                name: info.name.clone(),
                location: path.display().to_string(),
                reason,
            });
        };
        if info.provider != "file" {
            skip(NATIVE_NONLOCAL_REASON);
            continue;
        }
        let Ok(sha) = sha256_file(&path) else {
            skip(NATIVE_UNREADABLE_REASON);
            continue;
        };
        if !is_trusted(trusted, &info.spec.url, Some(&sha)) {
            skip(NATIVE_UNTRUSTED_REASON);
            continue;
        }
        out.push(Trusted {
            info,
            path,
            sha256: sha,
        });
    }
    if let Some(approved) = approved {
        let got: BTreeMap<&str, &str> = out
            .iter()
            .map(|t| (t.info.spec.url.as_str(), t.sha256.as_str()))
            .collect();
        let want: BTreeMap<&str, &str> = approved
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        if got != want {
            return Err(err(
                "the native DLLs to install are not the ones you confirmed (one changed, appeared or \
                 lost its trust since); nothing was changed. Run Install again to confirm the current set"
                    .into(),
            ));
        }
    }
    for t in &out {
        warn!(
            "native mod {} (sha256 {}) will be installed: it runs as native code with your full rights, at your own risk",
            t.path.display(),
            t.sha256
        );
    }
    Ok(out)
}

fn err(msg: String) -> IntegrationError {
    IntegrationError::GenericError { msg }
}

/// One id per DRG installation (its root folder), so several installations can share one
/// application data folder without sharing authorization or ownership.
pub fn installation_id(installation: &DRGInstallation) -> String {
    let root = std::path::absolute(&installation.root).unwrap_or(installation.root.clone());
    hex::encode(Sha256::digest(root.to_string_lossy().as_bytes()))[..16].to_owned()
}

/// The installation's storage folder in `data_dir`, as an absolute path.
pub fn storage_dir(data_dir: &Path, installation: &DRGInstallation) -> PathBuf {
    std::path::absolute(data_dir)
        .unwrap_or(data_dir.to_path_buf())
        .join(DIR)
        .join(installation_id(installation))
}

fn bootstrap_path(installation: &DRGInstallation) -> PathBuf {
    installation.binaries_directory().join(BOOTSTRAP)
}

fn read_bootstrap(bin: &Path) -> Option<Result<Bootstrap, String>> {
    match std::fs::read_to_string(bin.join(BOOTSTRAP)) {
        Ok(text) => Some(manifest::parse_bootstrap(&text)),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => Some(Err(e.to_string())),
    }
}

/// Whether the game's pointer authorizes exactly this storage folder.
fn points_to(installation: &DRGInstallation, storage: &Path) -> bool {
    let Some(Ok(b)) = read_bootstrap(&installation.binaries_directory()) else {
        return false;
    };
    b.install_id == installation_id(installation) && same_dir(Path::new(&b.storage), storage)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The installation's storage, or an install error: the caller has no application data folder.
fn storage_or_err(
    data_dir: Option<&Path>,
    installation: &DRGInstallation,
) -> Result<PathBuf, IntegrationError> {
    data_dir
        .map(|d| storage_dir(d, installation))
        .ok_or_else(|| err("native mods need Mintfixed's application data folder".into()))
}

/// Replace `path` whole: readers see the old file or the new one, never a part.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The allowlist, whole or an error. Absent means empty.
fn read_allowlist(dir: &Path) -> Result<Vec<Entry>, String> {
    match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => manifest::parse(&text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Mintfixed's cleanup authority: every file it created in the storage folder and has not removed yet,
/// keyed by `name_key` (one key, one physical file). A `.revoked` name is a copy renamed aside and
/// stays here until it is really gone. Nothing else in the folder is ever deleted.
type Owned = BTreeMap<String, String>;

/// The original name of a copy renamed aside (`<name>.revoked` or `<name>.revoked<digit>`).
fn revoked_base(name: &str) -> Option<&str> {
    let (base, n) = name.rsplit_once(REVOKED)?;
    (n.len() <= 1 && n.bytes().all(|b| b.is_ascii_digit())).then_some(base)
}

fn is_owned_name(name: &str) -> bool {
    is_safe_name(revoked_base(name).unwrap_or(name))
}

/// The ownership list, or an error when it exists but cannot be read: an unreadable list must not
/// be replaced by an empty one (that would drop records) nor be guessed from file names.
fn read_owned(dir: &Path) -> std::io::Result<Owned> {
    let text = match std::fs::read_to_string(dir.join(OWNED)) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Owned::new()),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .filter(|l| is_owned_name(l))
        .map(|n| (name_key(n), n.to_owned()))
        .collect())
}

fn write_owned(dir: &Path, owned: &Owned) -> std::io::Result<()> {
    if owned.is_empty() {
        return remove_if_present(&dir.join(OWNED));
    }
    let text: String = owned.values().map(|n| format!("{n}\n")).collect();
    write_atomic(&dir.join(OWNED), &text)
}

/// Remove an owned file. A copy the running game holds is renamed aside instead, under a name
/// that no file holds yet (never over one, ours or not), and the owned record follows it; the
/// new name is recorded before the rename, as a copy's name is before its file is created. A
/// record is dropped only once its file is gone. Returns whether a file is left.
fn remove_owned(dir: &Path, owned: &mut Owned, key: &str) -> bool {
    let Some(name) = owned.get(key).cloned() else {
        return false;
    };
    let path = dir.join(&name);
    let e = match std::fs::remove_file(&path) {
        Err(e) if e.kind() != ErrorKind::NotFound => e,
        _ => {
            owned.remove(key);
            return false;
        }
    };
    if revoked_base(&name).is_some() {
        warn!("native mods: cannot remove {name} yet: {e}");
        return true;
    }
    // ponytail: ten aside names per copy; each is retried by every install, so they never pile up.
    for n in ["", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
        let aside = format!("{name}{REVOKED}{n}");
        let aside_key = name_key(&aside);
        if owned.contains_key(&aside_key) {
            continue;
        }
        owned.insert(aside_key.clone(), aside.clone());
        if let Err(e2) = write_owned(dir, owned) {
            owned.remove(&aside_key);
            warn!("native mods: cannot remove {name} yet: {e}; cannot record a new name: {e2}");
            return true;
        }
        match rename_new(&path, &dir.join(&aside)) {
            Ok(()) => {
                owned.remove(key);
                return true;
            }
            Err(e2) => {
                owned.remove(&aside_key);
                if e2.kind() != ErrorKind::AlreadyExists {
                    warn!("native mods: cannot remove or rename {name} yet: {e}; {e2}");
                    return true;
                }
            }
        }
    }
    warn!("native mods: cannot remove {name} yet, and every name to set it aside is taken: {e}");
    true
}

/// Rename `from` to `to` only if nothing is at `to`: unlike `std::fs::rename`, never replaces a
/// file. An existing target fails with `ErrorKind::AlreadyExists`.
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::HSTRING;
    // No MOVEFILE_REPLACE_EXISTING. The HRESULT carries the Win32 code in its low 16 bits.
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

#[cfg(target_os = "linux")]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // renameat2(RENAME_NOREPLACE); a filesystem without it fails, and the copy stays as it is.
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn rename_new(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// Copy `from` to the owned name `target`, streamed. `overwrite` only for a name Mintfixed
/// already owned before this install; anything else is created new, so a file that appeared
/// since the collision check is never written over or adopted.
fn copy_to(from: &Path, target: &Path, overwrite: bool) -> std::io::Result<()> {
    let mut src = std::fs::File::open(from)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut dst = options.open(target)?;
    std::io::copy(&mut src, &mut dst)?;
    dst.sync_all()
}

/// First step of every install and of uninstall, before anything else changes: remove the game's
/// pointer, so no native DLL may run until `publish` has checked a new set and written a new one.
/// Works without knowing any application data folder. Ownership is not touched.
pub fn disable(installation: &DRGInstallation) -> Result<(), IntegrationError> {
    let bin = installation.binaries_directory();
    remove_if_present(&bin.join(BOOTSTRAP))?;
    // An earlier development build's allowlist in the game folder; that hook read it there.
    remove_if_present(&bin.join(LEGACY_DIR).join(MANIFEST))?;
    Ok(())
}

/// Before Mintfixed's application data moves or is reset (`appdata_location`): take away every
/// pointer to a storage folder in `data_dir`, so no game can load DLLs from a folder that is about
/// to move or be left behind. A pointer is removed whenever it names one of these installations,
/// even one that now points into another application data folder: failing closed costs one
/// Install. An error means some pointer may remain, and the move must not start.
pub fn withdraw_all(data_dir: &Path) -> std::io::Result<()> {
    let root = data_dir.join(DIR);
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let storage = entry?.path();
        let id = storage
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !manifest::is_install_id(&id) {
            continue; // the shared `data/` folder
        }
        if let Ok(bin) = std::fs::read_to_string(storage.join(GAME)) {
            let bin = PathBuf::from(bin.trim_end());
            if let Some(Ok(b)) = read_bootstrap(&bin)
                && b.install_id == id
            {
                remove_if_present(&bin.join(BOOTSTRAP))?;
                info!("native mods: authorization withdrawn before the data folder moves");
            }
        }
        remove_if_present(&storage.join(MANIFEST))?;
        ue4ss::withdraw(&storage)?;
    }
    Ok(())
}

/// Remove what an earlier development build left in `Binaries/Win64/mint_native/`: only files its
/// own ownership list names, then the lists. Best effort: nothing there is ever loaded again.
fn clean_legacy(installation: &DRGInstallation) {
    let dir = installation.binaries_directory().join(LEGACY_DIR);
    let Ok(text) = std::fs::read_to_string(dir.join(OWNED)) else {
        return;
    };
    let mut left = 0;
    for name in text.lines().filter(|l| is_owned_name(l)) {
        for n in [name.to_owned(), format!("{name}{REVOKED}")] {
            if let Err(e) = std::fs::remove_file(dir.join(&n))
                && e.kind() != ErrorKind::NotFound
            {
                left += 1;
            }
        }
    }
    if left == 0 {
        for list in [MANIFEST, OWNED, STATUS] {
            std::fs::remove_file(dir.join(list)).ok();
        }
        std::fs::remove_dir(&dir).ok();
    }
}

/// Last step of an install, once mods_P.pak and its lobby meta (which list these DLLs) are in
/// place: make the storage folder hold exactly `mods`, each copy verified against the hash the user
/// confirmed, then publish the allowlist. Only files Mintfixed created are removed; a file of the
/// same name it did not create is refused, whatever its contents. Each mod's data folder is kept.
pub fn publish(
    installation: &DRGInstallation,
    data_dir: Option<&Path>,
    mods: &[NativeFile],
) -> Result<(), IntegrationError> {
    publish_with(installation, data_dir, mods, &ue4ss::Plan::default())
}

/// `publish`, and the UE4SS generation for the mods that run on the UE4SS library
/// (`ue4ss::split` decides which those are). Its manifest is written before the pointer, so the
/// one commit point covers both.
pub fn publish_with(
    installation: &DRGInstallation,
    data_dir: Option<&Path>,
    mods: &[NativeFile],
    ue4ss: &ue4ss::Plan,
) -> Result<(), IntegrationError> {
    publish_checked_with(installation, data_dir, mods, ue4ss, &LIVE_TRUST)
}

/// Every fallible step (validation, ownership records, copies and their verification, cleanup
/// bookkeeping, the allowlist) comes before the game's pointer is written, which is the one
/// commit point: an error from here always leaves native loading off.
#[cfg(test)]
fn publish_checked(
    installation: &DRGInstallation,
    data_dir: Option<&Path>,
    mods: &[NativeFile],
    live: &Mutex<Option<BTreeMap<String, String>>>,
) -> Result<(), IntegrationError> {
    publish_checked_with(installation, data_dir, mods, &ue4ss::Plan::default(), live)
}

fn publish_checked_with(
    installation: &DRGInstallation,
    data_dir: Option<&Path>,
    mods: &[NativeFile],
    ue4ss_plan: &ue4ss::Plan,
    live: &Mutex<Option<BTreeMap<String, String>>>,
) -> Result<(), IntegrationError> {
    // Normally gone already (`disable`); a caller that skipped it still never leaves the old
    // pointer live while files change.
    disable(installation)?;
    clean_legacy(installation);
    let wants_ue4ss = ue4ss_plan.runtime.is_some();
    let dir = match data_dir {
        Some(data_dir) => storage_dir(data_dir, installation),
        None if mods.is_empty() && !wants_ue4ss => return Ok(()),
        None => return Err(storage_or_err(None, installation).unwrap_err()),
    };
    // The pointer must hold a plain absolute path, or the hook refuses it.
    if (!mods.is_empty() || wants_ue4ss) && !manifest::is_absolute_path(&dir.to_string_lossy()) {
        return Err(err(format!(
            "the native mod folder {} is not a plain absolute path",
            dir.display()
        )));
    }
    remove_if_present(&dir.join(MANIFEST))?;
    // Both allowlists go first; the UE4SS one is only written again once its generation verified.
    ue4ss::withdraw(&dir)?;
    let mut owned = read_owned(&dir)?;
    let owned_before = owned.clone();
    // What is on disk, by identity: on a case-sensitive Linux disk two spellings can both exist.
    let mut on_disk: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            on_disk.entry(name_key(&name)).or_default().push(name);
        }
    }

    let mut new: Vec<Entry> = Vec::new();
    for (source, path, sha) in mods {
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| err(format!("bad native mod path {}", path.display())))?;
        let name = format!("{PREFIX}{stem}");
        if !is_safe_name(&name) {
            return Err(err(format!("bad native mod file name {stem}")));
        }
        let key = name_key(&name);
        if new.iter().any(|n| name_key(&n.name) == key) {
            return Err(err(format!("two native mods are both named {stem}")));
        }
        if let Some(foreign) = on_disk
            .get(&key)
            .into_iter()
            .flatten()
            .find(|n| owned.get(&key) != Some(*n))
        {
            return Err(err(format!(
                "{foreign} already exists in the native mod folder and was not created by Mintfixed; remove or rename it"
            )));
        }
        new.push(Entry {
            sha256: sha.clone(),
            name,
            source: source.clone(),
        });
    }

    if !new.is_empty() || wants_ue4ss {
        fs::create_dir_all(&dir)?;
        let id = installation_id(installation);
        write_atomic(&dir.join(INSTALL_ID), &format!("{id}\n"))?;
        let bin = std::path::absolute(installation.binaries_directory())?;
        write_atomic(&dir.join(GAME), &format!("{}\n", bin.display()))?;
    }
    for ((source, path, _), entry) in mods.iter().zip(&new) {
        let key = name_key(&entry.name);
        // An owned copy under another spelling of this name is the same file on NTFS but two on
        // a case-sensitive Linux disk: remove it so exactly one copy, spelled as listed, remains.
        if owned.get(&key).is_some_and(|n| *n != entry.name) {
            remove_owned(&dir, &mut owned, &key);
            if owned.contains_key(&key) {
                write_owned(&dir, &owned)?;
                return Err(err(format!(
                    "cannot replace the old copy of {}; close DRG and run Install again",
                    entry.name
                )));
            }
        }
        let target = dir.join(&entry.name);
        let reuse = owned.contains_key(&key)
            && sha256_file(&target).ok().as_deref() == Some(entry.sha256.as_str());
        if !reuse {
            // Recorded before the first byte is written, so an interrupted copy is cleaned up.
            let overwrite = owned_before.contains_key(&key) && owned.contains_key(&key);
            owned.insert(key.clone(), entry.name.clone());
            write_owned(&dir, &owned)?;
            if let Err(e) = copy_to(path, &target, overwrite) {
                if e.kind() == ErrorKind::AlreadyExists {
                    // Not ours after all: it appeared after the check. Give up the record.
                    owned.remove(&key);
                    write_owned(&dir, &owned)?;
                    return Err(err(format!(
                        "{} appeared in the native mod folder during installation and was not created by Mintfixed",
                        entry.name
                    )));
                }
                return Err(e.into());
            }
        }
        if sha256_file(&target)? != entry.sha256 {
            remove_owned(&dir, &mut owned, &key);
            write_owned(&dir, &owned)?;
            return Err(err(format!(
                "the copy of {source} does not match the file you confirmed (it changed since); review it again"
            )));
        }
    }

    let keep: BTreeSet<String> = new.iter().map(|e| name_key(&e.name)).collect();
    for key in owned.keys().cloned().collect::<Vec<_>>() {
        if !keep.contains(&key) {
            remove_owned(&dir, &mut owned, &key);
        }
    }
    write_owned(&dir, &owned)?;

    // The UE4SS generation: a whole, verified folder beside the copies. Nothing authorizes it
    // yet; its manifest is written below, right before the pointer.
    let staged = ue4ss::stage(&dir, ue4ss_plan)?;

    // The commit point. Trust may have been revoked while this install ran on its copy of the
    // config; the GUI holds this lock while it changes trust and prunes.
    if !new.is_empty() || staged.is_some() {
        let live = live.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(live) = live.as_ref() {
            if let Some(e) = new
                .iter()
                .find(|e| !is_trusted(live, &e.source, Some(&e.sha256)))
            {
                return Err(err(format!(
                    "trust for {} changed during installation; no native mod will load. Run Install again",
                    e.source
                )));
            }
            if let Some(staged) = &staged {
                let runtime_tree = ue4ss_plan.runtime.as_ref().map(|r| r.tree_sha256.as_str());
                if !is_trusted(
                    live,
                    mint_lib::ue4ss_manifest::LIBRARY_TRUST_KEY,
                    runtime_tree,
                ) {
                    return Err(err(
                        "trust for the UE4SS library changed during installation; UE4SS will not load. Run Install again"
                            .into(),
                    ));
                }
                if let Some(e) = staged.manifest.files.iter().find(|f| {
                    f.kind == mint_lib::ue4ss_manifest::Kind::Mod
                        && !is_trusted(live, &f.source, Some(&f.sha256))
                }) {
                    return Err(err(format!(
                        "trust for {} changed during installation; it will not load. Run Install again",
                        e.source
                    )));
                }
            }
        }
        if !new.is_empty() {
            write_atomic(&dir.join(MANIFEST), &manifest::render(&new))?;
        }
        if let Some(staged) = &staged {
            staged.publish(&dir)?;
        }
        let pointer = Bootstrap {
            install_id: installation_id(installation),
            storage: dir.to_string_lossy().into_owned(),
        };
        // The commit: from here the hook may load these DLLs.
        write_atomic(
            &bootstrap_path(installation),
            &manifest::render_bootstrap(&pointer),
        )?;
    }

    // Nothing fallible after the commit. Generations other than the published one are removed
    // best-effort (a folder the game still holds stays, unlisted and so unable to load).
    let left_behind =
        ue4ss::prune_generations(&dir, staged.as_ref().map(|s| s.manifest.root.as_str()));
    if new.is_empty() && owned.is_empty() && staged.is_none() && left_behind == 0 {
        for file in [INSTALL_ID, GAME, STATUS] {
            std::fs::remove_file(dir.join(file)).ok();
        }
        std::fs::remove_dir(&dir).ok();
    }
    if !new.is_empty() {
        info!("native mods: {} DLL(s) installed", new.len());
    }
    if let Some(staged) = &staged {
        info!(
            "UE4SS: {} published with {} mod(s)",
            staged.manifest.root,
            staged.mod_count()
        );
    }
    Ok(())
}

/// The UE4SS generation the hook is allowed to load now, if the game's pointer authorizes this
/// storage folder and its manifest validates. For display only.
pub fn published_ue4ss(
    installation: &DRGInstallation,
    data_dir: &Path,
) -> Option<mint_lib::ue4ss_manifest::Manifest> {
    let dir = storage_dir(data_dir, installation);
    if !points_to(installation, &dir) {
        return None;
    }
    let text = std::fs::read_to_string(dir.join(mint_lib::ue4ss_manifest::MANIFEST)).ok()?;
    mint_lib::ue4ss_manifest::parse(&text).ok()
}

/// The DLLs the hook is allowed to load now. Empty when there are none or the list is invalid
/// (the hook then loads none either).
pub fn installed(installation: &DRGInstallation, data_dir: &Path) -> Vec<Entry> {
    let dir = storage_dir(data_dir, installation);
    if !points_to(installation, &dir) {
        return Vec::new();
    }
    read_allowlist(&dir).unwrap_or_default()
}

/// Read authorization for history without treating malformed or foreign
/// manifests as a verified empty selection. This never grants authorization.
pub(crate) fn authorized_for_history(
    installation: &DRGInstallation,
    data_dir: &Path,
) -> Result<Vec<Entry>, String> {
    let dir = storage_dir(data_dir, installation);
    match read_bootstrap(&installation.binaries_directory()) {
        None => Ok(Vec::new()),
        Some(Ok(_)) if points_to(installation, &dir) => read_allowlist(&dir),
        Some(Ok(_)) => Err("DLL authorization belongs to another installation data folder".into()),
        Some(Err(error)) => Err(error),
    }
}

/// Whether the game points at a storage folder other than this application data folder's (an
/// install made with another `--appdata`, say): its authorization is not this Mintfixed's.
pub fn points_elsewhere(installation: &DRGInstallation, data_dir: &Path) -> bool {
    read_bootstrap(&installation.binaries_directory()).is_some()
        && !points_to(installation, &storage_dir(data_dir, installation))
}

/// Size and modification time of every file the DLLs page reads, plus the storage folder
/// itself (its time changes when a copy is added or removed). When this is unchanged, nothing
/// that [`installed`], [`load_status`], [`published_ue4ss`], [`points_elsewhere`] or
/// [`copy_present`] report can have changed, so the page reads the files only when it differs.
pub fn page_stamp(
    installation: &DRGInstallation,
    data_dir: &Path,
) -> Vec<Option<(u64, std::time::SystemTime)>> {
    let dir = storage_dir(data_dir, installation);
    [
        bootstrap_path(installation),
        dir.join(MANIFEST),
        dir.join(STATUS),
        dir.join(mint_lib::ue4ss_manifest::MANIFEST),
        dir,
    ]
    .iter()
    .map(|path| {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
    .collect()
}

/// Whether the installed copy for `entry` is on disk (it can vanish, or be held aside).
pub fn copy_present(installation: &DRGInstallation, data_dir: &Path, entry: &Entry) -> bool {
    storage_dir(data_dir, installation)
        .join(&entry.name)
        .is_file()
}

/// What an install leaves behind, pointer first, for the install tracker.
pub fn installed_files(bin: &Path) -> Vec<PathBuf> {
    let mut out = vec![bin.join(BOOTSTRAP)];
    if let Some(Ok(b)) = read_bootstrap(bin) {
        let dir = PathBuf::from(b.storage);
        out.push(dir.join(MANIFEST));
        out.extend(
            read_allowlist(&dir)
                .unwrap_or_default()
                .into_iter()
                .map(|e| dir.join(e.name)),
        );
    }
    out
}

pub use mint_lib::native_manifest::{Session, StatusRow};

/// What the hook recorded for the latest game session, step by step. `None` without a status
/// file in the current format.
pub fn load_status(
    installation: &DRGInstallation,
    data_dir: &Path,
) -> Option<(Session, Vec<StatusRow>)> {
    let path = storage_dir(data_dir, installation).join(STATUS);
    manifest::parse_status(&std::fs::read_to_string(path).ok()?)
}

/// The status row that describes `entry` as installed now: same file (by name identity) AND the
/// same bytes. A row for an earlier build of the same name says nothing about this one.
pub fn status_for<'a>(rows: &'a [StatusRow], entry: &Entry) -> Option<&'a StatusRow> {
    rows.iter().find(|r| {
        name_key(&r.name) == name_key(&entry.name) && r.sha256.eq_ignore_ascii_case(&entry.sha256)
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// DLLs taken off the allowlist.
    pub dropped: usize,
    /// Of those, copies still on disk because the game holds them. They will not load again
    /// and the next install removes them.
    pub locked: usize,
}

/// Right after trust is revoked: take every installed DLL that is no longer trusted off the
/// allowlist at once, then delete its copy if Mintfixed owns it. An allowlist that cannot be read
/// or validated is dropped whole. An error means the allowlist could not be rewritten: the revoke
/// has NOT taken effect on disk. Anything after that (a locked copy, an unreadable ownership
/// list) only delays cleanup; it never keeps a DLL authorized.
pub fn prune(
    installation: &DRGInstallation,
    data_dir: &Path,
    trusted: &BTreeMap<String, String>,
) -> Result<Pruned, IntegrationError> {
    let dir = storage_dir(data_dir, installation);
    // A pointer into another application data folder was authorized under trust this Mintfixed
    // cannot see: a trust change here withdraws it rather than leave it running.
    if points_elsewhere(installation, data_dir) {
        remove_if_present(&bootstrap_path(installation))?;
        warn!("native mods: authorization from another application data folder withdrawn");
    }
    // The UE4SS generation is withdrawn whole when a mod or the library it lists lost trust.
    ue4ss::withdraw_untrusted(&dir, trusted)?;
    let (keep, drop): (Vec<_>, Option<Vec<String>>) = match read_allowlist(&dir) {
        Ok(entries) => {
            let (keep, drop): (Vec<_>, Vec<_>) = entries
                .into_iter()
                .partition(|e| is_trusted(trusted, &e.source, Some(&e.sha256)));
            if drop.is_empty() {
                return Ok(Pruned::default());
            }
            (
                keep,
                Some(drop.into_iter().map(|e| name_key(&e.name)).collect()),
            )
        }
        Err(e) => {
            warn!("native mods: dropping an allowlist that does not validate: {e}");
            (Vec::new(), None)
        }
    };
    // Authorization first: once this lands, nothing dropped can run, whatever happens next.
    if keep.is_empty() {
        remove_if_present(&dir.join(MANIFEST))?;
        if points_to(installation, &dir) {
            remove_if_present(&bootstrap_path(installation))?;
        }
    } else {
        write_atomic(&dir.join(MANIFEST), &manifest::render(&keep))?;
    }
    let mut owned = match read_owned(&dir) {
        Ok(owned) => owned,
        Err(e) => {
            warn!("native mods: cannot read {OWNED}, copies stay until the next install: {e}");
            let dropped = drop.map_or(0, |d| d.len());
            return Ok(Pruned {
                dropped,
                locked: dropped,
            });
        }
    };
    let keep: BTreeSet<String> = keep.iter().map(|e| name_key(&e.name)).collect();
    // An allowlist that did not validate names nothing reliably: every owned copy not kept goes.
    let drop = drop.unwrap_or_else(|| {
        owned
            .iter()
            .filter(|(k, n)| !keep.contains(*k) && revoked_base(n).is_none())
            .map(|(k, _)| k.clone())
            .collect()
    });
    let mut pruned = Pruned::default();
    for key in drop {
        pruned.dropped += 1;
        if remove_owned(&dir, &mut owned, &key) {
            pruned.locked += 1;
        }
    }
    if let Err(e) = write_owned(&dir, &owned) {
        warn!("native mods: cannot update {OWNED}: {e}");
    }
    info!(
        "native mods: {} untrusted DLL(s) taken off the allowlist",
        pruned.dropped
    );
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_lib::DRGInstallationType;

    struct Game {
        tmp: tempfile::TempDir,
        installation: DRGInstallation,
        /// Mintfixed's application data folder.
        data: PathBuf,
        /// The installation's storage folder in it.
        dir: PathBuf,
    }

    fn installation_at(root: PathBuf) -> DRGInstallation {
        let installation = DRGInstallation {
            root,
            installation_type: DRGInstallationType::Steam,
        };
        fs::create_dir_all(installation.binaries_directory()).unwrap();
        installation
    }

    fn game() -> Game {
        let tmp = tempfile::tempdir().unwrap();
        let installation = installation_at(tmp.path().join("FSD"));
        let data = tmp.path().join("appdata");
        let dir = storage_dir(&data, &installation);
        Game {
            tmp,
            installation,
            data,
            dir,
        }
    }

    impl Game {
        fn file(&self, name: &str, bytes: &[u8]) -> NativeFile {
            let path = self.tmp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            let sha = sha256_file(&path).unwrap();
            (path.display().to_string(), path, sha)
        }
        fn allowed(&self) -> Vec<String> {
            read_allowlist(&self.dir)
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect()
        }
        fn publish(&self, mods: &[NativeFile]) -> Result<(), IntegrationError> {
            publish_checked(
                &self.installation,
                Some(&self.data),
                mods,
                &Mutex::new(None),
            )
        }
        /// The game's pointer authorizes this storage folder: the hook would load from it.
        fn authorized(&self) -> bool {
            points_to(&self.installation, &self.dir)
        }
    }

    fn trust(mods: &[&NativeFile]) -> BTreeMap<String, String> {
        mods.iter()
            .map(|(s, _, h)| (s.clone(), h.clone()))
            .collect()
    }

    #[test]
    fn trust_is_by_path_and_exact_hash() {
        let trusted = BTreeMap::from([("C:/m/a.dll".to_string(), "abc".to_string())]);
        assert!(is_trusted(&trusted, "C:/m/a.dll", Some("ABC")));
        assert!(!is_trusted(&trusted, "C:/m/a.dll", Some("def")));
        assert!(!is_trusted(&trusted, "C:/m/a.dll", None));
        assert!(!is_trusted(&trusted, "C:/m/b.dll", Some("abc")));
        let native = |s: &str| is_native_spec(&ModSpecification::new(s.into()));
        assert!(native("C:/m/A.DLL"));
        assert!(native(r"D:\dev\C#\mod\x64\Release\mod.dll"));
        assert!(native("https://example.com/mod.dll?x=1#y"));
        assert!(!native("C:/m/a.dll.zip"));
    }

    #[test]
    fn the_game_pointer_is_the_commit_and_names_this_storage() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        assert!(g.authorized());
        let text = fs::read_to_string(g.installation.binaries_directory().join(BOOTSTRAP)).unwrap();
        let b = manifest::parse_bootstrap(&text).unwrap();
        assert_eq!(b.install_id, installation_id(&g.installation));
        assert_eq!(
            fs::read_to_string(g.dir.join(INSTALL_ID)).unwrap().trim(),
            b.install_id
        );
        // Nothing of it is in the game folder but the pointer.
        assert!(
            !g.installation
                .binaries_directory()
                .join("mintmod_a.dll")
                .exists()
        );
        assert_eq!(
            installed_files(&g.installation.binaries_directory()).len(),
            3
        );

        // `disable` needs no application data folder, and takes authorization away at once.
        disable(&g.installation).unwrap();
        assert!(!g.authorized());
        assert!(installed(&g.installation, &g.data).is_empty());

        // Removing every mod leaves nothing of this installation in the data folder.
        g.publish(&[]).unwrap();
        assert!(!g.dir.exists());
        // Without a data folder only an empty set can be published.
        assert!(publish_checked(&g.installation, None, &[], &Mutex::new(None)).is_ok());
        assert!(publish_checked(&g.installation, None, &[a], &Mutex::new(None)).is_err());
    }

    #[test]
    fn installations_sharing_a_data_folder_stay_apart() {
        let g = game();
        let other = installation_at(g.tmp.path().join("FSD2"));
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        publish_checked(&other, Some(&g.data), &[], &Mutex::new(None)).unwrap();
        assert_ne!(storage_dir(&g.data, &other), g.dir);
        assert!(
            g.authorized(),
            "the other installation's install leaves this one alone"
        );
        assert!(!points_to(&other, &storage_dir(&g.data, &other)));
    }

    #[test]
    fn a_data_folder_move_withdraws_every_pointer_first() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // A pointer for an id this data folder does not hold is not touched.
        let stranger = installation_at(g.tmp.path().join("FSD3"));
        let pointer = Bootstrap {
            install_id: installation_id(&stranger),
            storage: "/elsewhere".into(),
        };
        let stranger_pointer = stranger.binaries_directory().join(BOOTSTRAP);
        fs::write(&stranger_pointer, manifest::render_bootstrap(&pointer)).unwrap();

        withdraw_all(&g.data).unwrap();
        assert!(!g.installation.binaries_directory().join(BOOTSTRAP).exists());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(
            g.dir.join("mintmod_a.dll").exists(),
            "copies move with the data"
        );
        assert!(stranger_pointer.exists());
        // No data folder yet: nothing to withdraw.
        withdraw_all(&g.tmp.path().join("none")).unwrap();
    }

    #[test]
    fn a_revoke_withdraws_a_pointer_into_another_data_folder() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        let other_data = g.tmp.path().join("other-appdata");
        assert!(points_elsewhere(&g.installation, &other_data));
        prune(&g.installation, &other_data, &BTreeMap::new()).unwrap();
        assert!(!g.authorized());
    }

    #[test]
    fn an_earlier_builds_game_folder_storage_is_cleaned_up() {
        let g = game();
        let legacy = g.installation.binaries_directory().join(LEGACY_DIR);
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("mintmod_old.dll"), "old").unwrap();
        fs::write(legacy.join("mintmod_old.dll.revoked"), "old").unwrap();
        fs::write(legacy.join("mintmod_foreign.dll"), "not ours").unwrap();
        fs::write(legacy.join(OWNED), "mintmod_old.dll\n").unwrap();
        fs::write(legacy.join(MANIFEST), "anything").unwrap();
        disable(&g.installation).unwrap();
        assert!(!legacy.join(MANIFEST).exists(), "never loadable again");
        g.publish(&[]).unwrap();
        assert!(!legacy.join("mintmod_old.dll").exists());
        assert!(!legacy.join("mintmod_old.dll.revoked").exists());
        assert!(!legacy.join(OWNED).exists());
        assert!(
            legacy.join("mintmod_foreign.dll").exists(),
            "not on its list"
        );
    }

    #[test]
    fn only_the_confirmed_set_is_installed() {
        let g = game();
        let info = |(source, path, _): &NativeFile| {
            let spec = ModSpecification::new(source.clone());
            let info = ModInfo {
                provider: "file",
                name: source.clone(),
                spec: spec.clone(),
                versions: vec![],
                resolution: crate::providers::ModResolution::resolvable(source.clone().into()),
                suggested_require: false,
                suggested_dependencies: vec![],
                modio_id: None,
                modio_tags: None,
            };
            (info, path.clone())
        };
        let (a, b) = (g.file("a.dll", b"MZ a"), g.file("b.dll", b"MZ b"));
        let trusted = trust(&[&a, &b]);
        let run = |approved: Option<&BTreeMap<String, String>>| {
            filter_trusted(
                &trusted,
                approved,
                vec![info(&a), info(&b)],
                &mut Vec::new(),
            )
            .map(|v| v.len())
        };
        assert_eq!(run(None).unwrap(), 2, "the CLI: trust alone");
        assert_eq!(run(Some(&trusted)).unwrap(), 2);
        // A trusted DLL the user did not confirm, or a confirmed one that changed since: refused.
        assert!(run(Some(&trust(&[&a]))).is_err());
        assert!(run(Some(&BTreeMap::new())).is_err());
        fs::write(&b.1, b"MZ b, changed after the confirmation").unwrap();
        assert!(run(Some(&trusted)).is_err());
    }

    #[test]
    fn history_authorization_does_not_confuse_foreign_or_invalid_pointers_with_empty() {
        let g = game();
        assert!(
            authorized_for_history(&g.installation, &g.data)
                .unwrap()
                .is_empty()
        );
        let file = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&file)).unwrap();
        let entries = authorized_for_history(&g.installation, &g.data).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sha256, file.2);
        assert!(authorized_for_history(&g.installation, &g.data.join("foreign")).is_err());
        fs::write(bootstrap_path(&g.installation), b"invalid pointer").unwrap();
        assert!(authorized_for_history(&g.installation, &g.data).is_err());
        disable(&g.installation).unwrap();
        assert!(
            authorized_for_history(&g.installation, &g.data)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn publish_installs_and_removes_only_its_own_files() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        assert_eq!(fs::read(g.dir.join("mintmod_a.dll")).unwrap(), b"MZ a");
        assert_eq!(
            read_allowlist(&g.dir).unwrap(),
            vec![Entry {
                sha256: a.2.clone(),
                name: "mintmod_a.dll".into(),
                source: a.0.clone(),
            }]
        );

        // A foreign file of another mod's installed name is refused, and kept: even with the
        // very same bytes (contents never make a file Mintfixed's), and in any letter case.
        let b = g.file("b.dll", b"MZ b");
        for (name, bytes) in [
            ("mintmod_b.dll", &b"hand placed"[..]),
            ("MINTMOD_B.DLL", b"MZ b"),
        ] {
            fs::write(g.dir.join(name), bytes).unwrap();
            assert!(g.publish(std::slice::from_ref(&b)).is_err(), "{name}");
            assert_eq!(fs::read(g.dir.join(name)).unwrap(), bytes);
            assert!(!g.dir.join(MANIFEST).exists());
            assert!(!g.authorized());
            assert!(!read_owned(&g.dir).unwrap().contains_key(&name_key(name)));
            fs::remove_file(g.dir.join(name)).unwrap();
        }
        fs::write(g.dir.join("mintmod_b.dll"), b"hand placed").unwrap();

        // Removing every mod deletes MINT's copies and lists, keeps the foreign file and data.
        fs::create_dir_all(g.dir.join("a")).unwrap();
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());
        assert!(!g.dir.join(OWNED).exists());
        assert!(g.dir.join("mintmod_b.dll").exists());
        assert!(g.dir.join("a").exists());
    }

    #[test]
    fn a_copy_that_does_not_match_the_trusted_hash_is_never_published() {
        let g = game();
        let mut a = g.file("a.dll", b"MZ a");
        a.2 = sha256_file(&g.file("other.dll", b"MZ reviewed").1).unwrap();
        assert!(g.publish(&[a]).is_err());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());
        assert!(!g.dir.join("mintmod_a.dll").exists());
    }

    #[test]
    fn a_failed_or_interrupted_install_leaves_nothing_loadable() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();

        // Partial: the second copy fails after the first succeeded.
        let b = g.file("b.dll", b"MZ b");
        let mut gone = g.file("gone.dll", b"MZ gone");
        fs::remove_file(&gone.1).unwrap();
        gone.0 = "gone".into();
        assert!(g.publish(&[b.clone(), gone]).is_err());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());
        assert!(
            g.dir.join("mintmod_b.dll").exists(),
            "copied before the failure"
        );

        // Interrupted: disabled at the start, the process died before publish.
        g.publish(std::slice::from_ref(&a)).unwrap();
        disable(&g.installation).unwrap();
        assert!(
            !g.authorized(),
            "the pointer is gone; the allowlist alone loads nothing"
        );
        // The next install still knows every copy MINT placed and removes the stale ones.
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert!(!g.dir.join("mintmod_b.dll").exists());
    }

    #[test]
    fn a_revoke_during_install_stops_the_publish() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        let live = Mutex::new(Some(BTreeMap::new())); // revoked after the install started
        assert!(
            publish_checked(
                &g.installation,
                Some(&g.data),
                std::slice::from_ref(&a),
                &live
            )
            .is_err()
        );
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());
        *live.lock().unwrap() = Some(trust(&[&a]));
        publish_checked(
            &g.installation,
            Some(&g.data),
            std::slice::from_ref(&a),
            &live,
        )
        .unwrap();
        assert_eq!(g.allowed(), ["mintmod_a.dll"]);
    }

    #[test]
    fn prune_drops_what_is_no_longer_trusted() {
        let g = game();
        let (a, b) = (g.file("a.dll", b"MZ a"), g.file("b.dll", b"MZ b"));
        g.publish(&[a.clone(), b.clone()]).unwrap();
        let mut trusted = trust(&[&a, &b]);
        assert_eq!(
            prune(&g.installation, &g.data, &trusted).unwrap(),
            Pruned::default()
        );
        trusted.remove(&a.0);
        let one = Pruned {
            dropped: 1,
            locked: 0,
        };
        assert_eq!(prune(&g.installation, &g.data, &trusted).unwrap(), one);
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert_eq!(g.allowed(), ["mintmod_b.dll"]);
        let entries = authorized_for_history(&g.installation, &g.data).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, b.0);
        // A hash that no longer matches is dropped too.
        trusted.insert(b.0.clone(), "changed".into());
        assert_eq!(prune(&g.installation, &g.data, &trusted).unwrap(), one);
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());

        // A `.revoked` file is deleted only when an ownership record says Mintfixed made it.
        fs::create_dir_all(&g.dir).unwrap();
        fs::write(g.dir.join("mintmod_x.dll.revoked"), "x").unwrap();
        g.publish(&[]).unwrap();
        assert!(g.dir.join("mintmod_x.dll.revoked").exists());
    }

    #[test]
    fn a_revoked_dll_that_cannot_be_removed_still_never_loads() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // Make the copy undeletable on every OS: a non-empty directory in its place, and a
        // non-empty directory at every name it could be renamed to.
        let copy = g.dir.join("mintmod_a.dll");
        fs::remove_file(&copy).unwrap();
        fs::create_dir_all(copy.join("held")).unwrap();
        for n in ["", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            fs::create_dir_all(g.dir.join(format!("mintmod_a.dll.revoked{n}/held"))).unwrap();
        }
        let pruned = prune(&g.installation, &g.data, &BTreeMap::new()).unwrap();
        assert_eq!(
            pruned,
            Pruned {
                dropped: 1,
                locked: 1
            }
        );
        assert!(!g.dir.join(MANIFEST).exists(), "off the allowlist anyway");
        assert!(
            read_owned(&g.dir)
                .unwrap()
                .contains_key(&name_key("mintmod_a.dll")),
            "still Mintfixed's to clean up"
        );
    }

    #[test]
    fn setting_a_copy_aside_never_replaces_a_file() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // Undeletable but renameable (an empty directory), with a foreign file at the first
        // aside name: the copy goes to the next free name, the foreign file is untouched.
        let copy = g.dir.join("mintmod_a.dll");
        fs::remove_file(&copy).unwrap();
        fs::create_dir(&copy).unwrap();
        let foreign = g.dir.join("mintmod_a.dll.revoked");
        fs::write(&foreign, b"not ours").unwrap();
        let pruned = prune(&g.installation, &g.data, &BTreeMap::new()).unwrap();
        assert_eq!(pruned.locked, 1);
        assert_eq!(fs::read(&foreign).unwrap(), b"not ours");
        assert!(g.dir.join("mintmod_a.dll.revoked1").is_dir() && !copy.exists());
        let owned = read_owned(&g.dir).unwrap();
        assert_eq!(
            owned.values().collect::<Vec<_>>(),
            ["mintmod_a.dll.revoked1"]
        );
        // Released: the next install removes ours and still leaves the foreign file alone.
        fs::remove_dir(g.dir.join("mintmod_a.dll.revoked1")).unwrap();
        fs::write(g.dir.join("mintmod_a.dll.revoked1"), b"MZ a").unwrap();
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_a.dll.revoked1").exists());
        assert_eq!(fs::read(&foreign).unwrap(), b"not ours");
    }

    #[test]
    fn a_copy_renamed_aside_stays_owned_until_it_is_gone() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // Deleting fails but renaming works, as for a DLL the running game has mapped: an empty
        // directory in the copy's place behaves so on every OS.
        let copy = g.dir.join("mintmod_a.dll");
        fs::remove_file(&copy).unwrap();
        fs::create_dir(&copy).unwrap();
        let pruned = prune(&g.installation, &g.data, &BTreeMap::new()).unwrap();
        assert_eq!(pruned.locked, 1);
        let aside = g.dir.join("mintmod_a.dll.revoked");
        assert!(aside.is_dir() && !copy.exists());
        let owned = read_owned(&g.dir).unwrap();
        assert_eq!(
            owned.values().collect::<Vec<_>>(),
            ["mintmod_a.dll.revoked"]
        );
        // Still held: kept, still owned. Released: removed, record dropped.
        g.publish(&[]).unwrap();
        assert!(aside.exists());
        fs::remove_dir(&aside).unwrap();
        fs::write(&aside, b"MZ a").unwrap();
        g.publish(&[]).unwrap();
        assert!(!aside.exists());
        assert!(!g.dir.join(OWNED).exists());
    }

    #[test]
    fn a_case_only_rename_leaves_one_copy() {
        let g = game();
        let upper = g.file("A.dll", b"MZ a");
        g.publish(std::slice::from_ref(&upper)).unwrap();
        fs::remove_file(&upper.1).unwrap();
        let lower = g.file("a.dll", b"MZ a2");
        g.publish(std::slice::from_ref(&lower)).unwrap();
        let names: Vec<String> = fs::read_dir(&g.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".dll"))
            .collect();
        assert_eq!(names, ["mintmod_a.dll"]);
        assert_eq!(fs::read(g.dir.join("mintmod_a.dll")).unwrap(), b"MZ a2");
        assert_eq!(g.allowed(), ["mintmod_a.dll"]);
        assert_eq!(read_owned(&g.dir).unwrap().len(), 1);
        // Two mods whose names differ only in case are one file: refused.
        let other = g.file("sub/A.dll", b"MZ other");
        assert!(g.publish(&[lower, other]).is_err());
    }

    #[test]
    fn an_allowlist_that_does_not_validate_is_dropped_whole() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // An old manifest without a header or trust source, and a line naming a path outside.
        let outside = g.tmp.path().join("victim.dll");
        fs::write(&outside, b"keep").unwrap();
        fs::write(
            g.dir.join(MANIFEST),
            format!(
                "{}\tmintmod_a.dll\n{}\t{}\tx\n",
                a.2,
                a.2,
                outside.display()
            ),
        )
        .unwrap();
        assert!(installed(&g.installation, &g.data).is_empty());
        let pruned = prune(&g.installation, &g.data, &trust(&[&a])).unwrap();
        assert_eq!(pruned.dropped, 1);
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.authorized());
        assert!(!g.dir.join("mintmod_a.dll").exists(), "owned, so removed");
        assert!(outside.exists());
    }

    // ---- UE4SS background library ----

    use super::ue4ss::{self, Plan, Runtime};
    use mint_lib::ue4ss_manifest::{self as ue4ss_manifest, LIBRARY_TRUST_KEY};

    const UE4SS_MOD: [&str; 2] = ["start_mod", "uninstall_mod"];

    impl Game {
        /// Import a UE4SS library into this game's application data and return what an install
        /// would stage, as the integrator builds it after the user trusted it.
        fn library(&self) -> Runtime {
            let release = self.tmp.path().join("release");
            fs::create_dir_all(release.join("ue4ss")).unwrap();
            fs::write(release.join("ue4ss/UE4SS.dll"), b"runtime").unwrap();
            fs::write(release.join("ue4ss/UE4SS-settings.ini"), b"[Overrides]\n").unwrap();
            let imported = ue4ss::import_library(&release, &self.data).unwrap();
            Runtime {
                dir: ue4ss::library_dir(&self.data),
                tree_sha256: imported.tree_sha256,
            }
        }
        fn ue4ss_mod(&self, name: &str) -> NativeFile {
            let bytes = ue4ss::tests::pe_with_exports(&UE4SS_MOD);
            self.file(name, &bytes)
        }
        fn publish_ue4ss(
            &self,
            mods: &[NativeFile],
            plan: &Plan,
            live: &Mutex<Option<BTreeMap<String, String>>>,
        ) -> Result<(), IntegrationError> {
            publish_checked_with(&self.installation, Some(&self.data), mods, plan, live)
        }
        fn ue4ss_manifest(&self) -> Option<ue4ss_manifest::Manifest> {
            let text = std::fs::read_to_string(self.dir.join(ue4ss_manifest::MANIFEST)).ok()?;
            Some(ue4ss_manifest::parse(&text).unwrap())
        }
    }

    #[test]
    fn a_ue4ss_install_authorizes_only_a_verified_generation_and_uninstall_removes_it() {
        let g = game();
        let rt = g.library();
        let ue = g.ue4ss_mod("Cool.dll");
        let plan = Plan {
            mods: vec![ue.clone()],
            runtime: Some(rt),
        };
        g.publish_ue4ss(&[], &plan, &Mutex::new(None)).unwrap();

        assert!(
            g.authorized(),
            "the pointer is the commit and is written last"
        );
        let m = g.ue4ss_manifest().unwrap();
        assert_eq!(m.root, "ue4ss-1");
        let root = g.dir.join(&m.root);
        ue4ss_manifest::verify_tree(&root, &m, &|p| sha256_file(p)).unwrap();
        // A UE4SS mod is never in the plain native allowlist: that loader would refuse it.
        assert!(g.allowed().is_empty());
        assert!(!g.dir.join(MANIFEST).exists());
        // The library stays where Mintfixed keeps it, outside the storage folder.
        assert!(ue4ss::library_dir(&g.data).join("UE4SS.dll").is_file());

        // The next install is a new generation and the old one goes.
        g.publish_ue4ss(&[], &plan, &Mutex::new(None)).unwrap();
        assert_eq!(g.ue4ss_manifest().unwrap().root, "ue4ss-2");
        assert!(!g.dir.join("ue4ss-1").exists());

        // Nothing wanted any more (the mode, or no UE4SS mod left): all of it is withdrawn.
        g.publish(&[]).unwrap();
        assert!(!g.authorized());
        assert!(g.ue4ss_manifest().is_none());
        assert!(!g.dir.exists(), "an empty storage folder is removed");
        assert!(
            ue4ss::library_dir(&g.data).join("UE4SS.dll").is_file(),
            "the library is kept"
        );
    }

    #[test]
    fn plain_native_mods_and_ue4ss_mods_install_side_by_side() {
        let g = game();
        let plain = g.file("plain.dll", b"MZ plain");
        let plan = Plan {
            mods: vec![g.ue4ss_mod("Cool.dll")],
            runtime: Some(g.library()),
        };
        g.publish_ue4ss(std::slice::from_ref(&plain), &plan, &Mutex::new(None))
            .unwrap();
        assert!(g.authorized());
        assert_eq!(g.allowed(), ["mintmod_plain.dll"]);
        assert_eq!(g.ue4ss_manifest().unwrap().root, "ue4ss-1");
        // Dropping the UE4SS mod keeps the plain one.
        g.publish_ue4ss(
            std::slice::from_ref(&plain),
            &Plan::default(),
            &Mutex::new(None),
        )
        .unwrap();
        assert!(g.authorized());
        assert_eq!(g.allowed(), ["mintmod_plain.dll"]);
        assert!(g.ue4ss_manifest().is_none());
        assert!(!g.dir.join("ue4ss-1").exists());
    }

    #[test]
    fn a_failed_ue4ss_install_leaves_nothing_loadable() {
        let g = game();
        let mut rt = g.library();
        let plan = |rt: Runtime| Plan {
            mods: vec![g.ue4ss_mod("Cool.dll")],
            runtime: Some(rt),
        };

        // A library that is not the one that was reviewed.
        rt.tree_sha256 = "0".repeat(64);
        assert!(g.publish_ue4ss(&[], &plan(rt), &Mutex::new(None)).is_err());
        assert!(!g.authorized());
        assert!(g.ue4ss_manifest().is_none());
        assert!(!g.dir.join("ue4ss-1").exists());

        // A previously good install is withdrawn first and stays withdrawn.
        let good = plan(g.library());
        g.publish_ue4ss(&[], &good, &Mutex::new(None)).unwrap();
        assert!(g.authorized());
        let mut bad = plan(g.library());
        bad.mods[0].2 = "f".repeat(64); // the mod changed after it was confirmed
        assert!(g.publish_ue4ss(&[], &bad, &Mutex::new(None)).is_err());
        assert!(!g.authorized());
        assert!(g.ue4ss_manifest().is_none());
    }

    #[test]
    fn a_revoke_during_a_ue4ss_install_stops_the_publish() {
        let g = game();
        let rt = g.library();
        let ue = g.ue4ss_mod("Cool.dll");
        let plan = Plan {
            mods: vec![ue.clone()],
            runtime: Some(rt.clone()),
        };
        let trusted = |library: bool, the_mod: bool| {
            let mut t = BTreeMap::new();
            if library {
                t.insert(LIBRARY_TRUST_KEY.to_string(), rt.tree_sha256.clone());
            }
            if the_mod {
                t.insert(ue.0.clone(), ue.2.clone());
            }
            Mutex::new(Some(t))
        };
        for (library, the_mod) in [(false, true), (true, false), (false, false)] {
            assert!(
                g.publish_ue4ss(&[], &plan, &trusted(library, the_mod))
                    .is_err()
            );
            assert!(!g.authorized(), "library {library}, mod {the_mod}");
            assert!(g.ue4ss_manifest().is_none());
        }
        g.publish_ue4ss(&[], &plan, &trusted(true, true)).unwrap();
        assert!(g.authorized());
    }

    #[test]
    fn prune_withdraws_the_ue4ss_generation_when_trust_is_revoked() {
        let g = game();
        let rt = g.library();
        let ue = g.ue4ss_mod("Cool.dll");
        let plan = Plan {
            mods: vec![ue.clone()],
            runtime: Some(rt.clone()),
        };
        g.publish_ue4ss(&[], &plan, &Mutex::new(None)).unwrap();
        let mut trusted = BTreeMap::new();
        trusted.insert(LIBRARY_TRUST_KEY.to_string(), rt.tree_sha256.clone());
        trusted.insert(ue.0.clone(), ue.2.clone());

        // Still trusted: untouched.
        prune(&g.installation, &g.data, &trusted).unwrap();
        assert!(g.ue4ss_manifest().is_some());
        assert!(g.authorized());

        // The mod is revoked: UE4SS no longer starts, with the library untouched.
        trusted.remove(&ue.0);
        prune(&g.installation, &g.data, &trusted).unwrap();
        assert!(g.ue4ss_manifest().is_none());
        assert!(!g.dir.join("ue4ss-1").exists());
        assert!(ue4ss::library_dir(&g.data).join("UE4SS.dll").is_file());
    }

    #[test]
    fn the_tab_sees_the_published_generation_and_mode_off_withdraws_it() {
        let g = game();
        assert!(published_ue4ss(&g.installation, &g.data).is_none());
        let ue = g.ue4ss_mod("Cool.dll");
        let plan = Plan {
            mods: vec![ue.clone()],
            runtime: Some(g.library()),
        };
        g.publish_ue4ss(&[], &plan, &Mutex::new(None)).unwrap();
        let m = published_ue4ss(&g.installation, &g.data).unwrap();
        assert!(m.files.iter().any(|f| f.source == ue.0));
        ue4ss::withdraw_installation(&g.installation, &g.data).unwrap();
        assert!(published_ue4ss(&g.installation, &g.data).is_none());
        assert!(!g.dir.join("ue4ss-1").exists());
        assert!(g.authorized(), "plain native authorization is left alone");
    }

    #[test]
    fn moving_the_data_folder_withdraws_the_ue4ss_manifest_too() {
        let g = game();
        let plan = Plan {
            mods: vec![g.ue4ss_mod("Cool.dll")],
            runtime: Some(g.library()),
        };
        g.publish_ue4ss(&[], &plan, &Mutex::new(None)).unwrap();
        withdraw_all(&g.data).unwrap();
        assert!(!g.authorized());
        assert!(g.ue4ss_manifest().is_none());
    }
}
