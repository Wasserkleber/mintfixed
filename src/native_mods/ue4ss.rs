//! The UE4SS background library (see `docs/ue4ss_library.md`).
//!
//! UE4SS is installed once, as a *library*, into Mintfixed's own application data
//! (`<data_dir>/native_mods/libraries/ue4ss/`), and the UE4SS mods in the DLLs tab run on top of
//! it. A UE4SS mod is an ordinary `.dll` profile entry, recognised by what it exports
//! (`start_mod` and `uninstall_mod`), so the tab's review, trust, confirmation and revoke flow
//! applies to it unchanged. What differs is the install:
//!
//! - it is not copied beside the plain native mods and never enters `mint_installed.txt`, whose
//!   loader would refuse it for lacking `mint_mod_load`;
//! - an install that has at least one such mod (mode `Auto`), or always (mode `Always`), stages a
//!   whole *generation* of the runtime and the mods in the installation's storage folder and
//!   lists every file in `mint_ue4ss.txt` (`mint_lib::ue4ss_manifest`);
//! - the library is trusted as a whole: one tree hash over its files, kept in the same trust map
//!   as the DLLs under `LIBRARY_TRUST_KEY`, so a changed or replaced library is untrusted until
//!   it is reviewed again, and the live-trust check and revoke paths cover it.
//!
//! Nothing here loads anything. The hook does, and only if the game-folder pointer
//! (the install's one commit point, written after this module's manifest) authorizes it.
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use fs_err as fs;
use mint_lib::native_manifest::{DIR, is_safe_component, name_key};
use mint_lib::ue4ss_manifest::{
    self as manifest, FileEntry, GENERATION_MARKER, GENERATION_PREFIX, Kind, LIBRARY_DIR,
    LIBRARY_NAME, LIBRARY_TRUST_KEY, LibraryMode, MANIFEST, MODS_TXT, Manifest, RUNTIME_DLL,
};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use super::{NativeFile, Trusted, err, is_trusted, sha256_file, write_atomic};
use crate::installation::report::{
    SkippedMod, UE4SS_LIBRARY_MISSING_REASON, UE4SS_LIBRARY_OFF_REASON,
    UE4SS_LIBRARY_UNTRUSTED_REASON,
};
use crate::integrate::IntegrationError;

/// A library file count and size no UE4SS release comes near; a folder over either is not one.
const MAX_FILES: usize = 5_000;
const MAX_BYTES: u64 = 1 << 30;

/// The runtime an install may stage: the library folder and the tree hash the user reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    pub dir: PathBuf,
    pub tree_sha256: String,
}

/// What an install does about UE4SS: the mods that run on it (the same tuple as any native mod)
/// and the runtime to stage for them. `runtime` is `None` when no generation is wanted.
#[derive(Debug, Default)]
pub struct Plan {
    pub mods: Vec<NativeFile>,
    pub runtime: Option<Runtime>,
}

/// Mintfixed's single copy of UE4SS, shared by every installation.
pub fn library_dir(data_dir: &Path) -> PathBuf {
    std::path::absolute(data_dir)
        .unwrap_or(data_dir.to_path_buf())
        .join(DIR)
        .join(LIBRARY_DIR)
        .join(LIBRARY_NAME)
}

/// Does this DLL export what a UE4SS C++ mod exports? Read from the bytes, never loaded.
pub fn is_ue4ss_mod(bytes: &[u8]) -> bool {
    use object::read::pe::PeFile64;
    let Ok(pe) = PeFile64::parse(bytes) else {
        return false;
    };
    let Ok(Some(table)) = pe.export_table() else {
        return false;
    };
    let Ok(exports) = table.exports() else {
        return false;
    };
    manifest::MOD_EXPORTS.iter().all(|want| {
        exports
            .iter()
            .any(|e| e.name.is_some_and(|n| n == want.as_bytes()))
    })
}

fn is_ue4ss_dll(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| is_ue4ss_mod(&bytes))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Every file of a library or generation folder with its SHA-256, sorted by path. Refuses links,
/// too many files and too much data.
pub fn scan(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    let files = manifest::list_tree(dir)?;
    if files.len() > MAX_FILES {
        return Err(std::io::Error::other("too many files"));
    }
    let mut total = 0u64;
    let mut out = Vec::with_capacity(files.len());
    for rel in files {
        total += std::fs::metadata(dir.join(&rel))?.len();
        if total > MAX_BYTES {
            return Err(std::io::Error::other("too much data"));
        }
        let sha = sha256_file(&dir.join(&rel))?;
        out.push((rel, sha));
    }
    Ok(out)
}

pub fn tree_sha256(files: &[(String, String)]) -> String {
    sha256_bytes(manifest::tree_hash_input(files).as_bytes())
}

/// The library's tree hash, or `None` when `dir` holds no library (no `UE4SS.dll`).
pub fn library_tree_sha256(dir: &Path) -> std::io::Result<Option<String>> {
    match std::fs::metadata(dir.join(RUNTIME_DLL)) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    Ok(Some(tree_sha256(&scan(dir)?)))
}

/// Is the installed library the one the user reviewed? Rehashed from the files every time.
pub fn library_status(
    data_dir: &Path,
    trusted: &BTreeMap<String, String>,
) -> std::io::Result<LibraryStatus> {
    Ok(match library_tree_sha256(&library_dir(data_dir))? {
        None => LibraryStatus::Missing,
        Some(tree) if is_trusted(trusted, LIBRARY_TRUST_KEY, Some(&tree)) => {
            LibraryStatus::Trusted(tree)
        }
        Some(tree) => LibraryStatus::Untrusted(tree),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryStatus {
    Missing,
    /// Installed but never reviewed, or changed since. The hash is what a review would trust.
    Untrusted(String),
    Trusted(String),
}

/// What an import copied.
#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub tree_sha256: String,
    pub files: Vec<(String, String)>,
}

/// Where a UE4SS release keeps `UE4SS.dll`: the folder itself, or its `ue4ss` subfolder (the
/// layout beside `dwmapi.dll`).
fn library_root(src: &Path) -> Option<PathBuf> {
    [src.to_path_buf(), src.join("ue4ss"), src.join("UE4SS")]
        .into_iter()
        .find(|c| c.join(RUNTIME_DLL).is_file())
}

/// Not part of the library: its sample mods (the DLLs tab supplies the mods), the `dwmapi.dll`
/// proxy (Mintfixed loads the runtime itself and never writes a proxy into the game folder) and
/// whatever a run leaves behind.
fn excluded(rel: &str) -> bool {
    let key = name_key(rel);
    key.starts_with("MODS/")
        || key == "DWMAPI.DLL"
        || key.ends_with(".LOG")
        || key.ends_with(".DMP")
}

/// Copy a UE4SS release folder into Mintfixed's own storage, replacing any earlier library.
/// Importing authorizes nothing: the hash it returns is what the review dialog shows, and only
/// the user's trust of exactly that hash lets an install stage it. A different library has a
/// different hash, so replacing it always asks again.
pub fn import_library(src: &Path, data_dir: &Path) -> Result<Imported, String> {
    let root = library_root(src)
        .ok_or_else(|| format!("{} does not contain {RUNTIME_DLL}", src.display()))?;
    let listed = manifest::list_tree(&root).map_err(|e| format!("cannot read the folder: {e}"))?;
    let files: Vec<String> = listed.into_iter().filter(|f| !excluded(f)).collect();
    if files.len() > MAX_FILES {
        return Err("too many files for a UE4SS library".into());
    }
    if let Some(bad) = files.iter().find(|f| !manifest::is_safe_rel_path(f)) {
        return Err(format!("{bad} has a name Windows cannot keep safely"));
    }
    let dest = library_dir(data_dir);
    let parent = dest.parent().ok_or("no library folder")?;
    let staging = parent.join(format!("{LIBRARY_NAME}.new"));
    let old = parent.join(format!("{LIBRARY_NAME}.old"));
    let result = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(parent)?;
        // Mintfixed's own scratch names, inside its own folder.
        for scratch in [&staging, &old] {
            match std::fs::remove_dir_all(scratch) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        for rel in &files {
            let to = staging.join(rel);
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::copy(root.join(rel), &to)?;
        }
        match std::fs::rename(&dest, &old) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        std::fs::rename(&staging, &dest)?;
        std::fs::remove_dir_all(&old).ok();
        Ok(())
    })();
    if let Err(e) = result {
        std::fs::remove_dir_all(&staging).ok();
        // An old library moved aside is put back so a failed import never loses a working one.
        if !dest.exists() && old.exists() {
            std::fs::rename(&old, &dest).ok();
        }
        return Err(format!("cannot copy the library: {e}"));
    }
    let scanned = scan(&dest).map_err(|e| format!("cannot read the copied library: {e}"))?;
    Ok(Imported {
        tree_sha256: tree_sha256(&scanned),
        files: scanned,
    })
}

/// Split the trusted native DLLs into plain native mods and UE4SS mods, and decide the runtime.
/// A UE4SS mod that cannot run (library off, missing or not trusted) is skipped loudly, like an
/// untrusted DLL. In `Auto` the runtime is wanted only if a UE4SS mod will run; in `Always`
/// whenever a trusted library is installed.
pub fn split(
    native: Vec<Trusted>,
    data_dir: Option<&Path>,
    mode: LibraryMode,
    trusted: &BTreeMap<String, String>,
    skipped: &mut Vec<SkippedMod>,
) -> (Vec<Trusted>, Vec<Trusted>, Option<Runtime>) {
    let (ue4ss, plain): (Vec<_>, Vec<_>) = native.into_iter().partition(|t| is_ue4ss_dll(&t.path));
    let status = match (mode, data_dir) {
        (LibraryMode::Off, _) | (_, None) => None,
        (_, Some(data_dir)) => match library_status(data_dir, trusted) {
            Ok(status) => Some(status),
            Err(e) => {
                warn!("UE4SS library cannot be read: {e}");
                Some(LibraryStatus::Missing)
            }
        },
    };
    let runtime = match &status {
        Some(LibraryStatus::Trusted(tree)) => data_dir.map(|d| Runtime {
            dir: library_dir(d),
            tree_sha256: tree.clone(),
        }),
        _ => None,
    };
    let reason = match (mode, &status) {
        (LibraryMode::Off, _) => UE4SS_LIBRARY_OFF_REASON,
        (_, Some(LibraryStatus::Untrusted(_))) => UE4SS_LIBRARY_UNTRUSTED_REASON,
        _ => UE4SS_LIBRARY_MISSING_REASON,
    };
    let (ue4ss, runtime) = match runtime {
        Some(runtime) => (ue4ss, Some(runtime)),
        None => {
            for t in &ue4ss {
                warn!("UE4SS mod {} NOT installed: {reason}", t.path.display());
                skipped.push(SkippedMod {
                    name: t.info.name.clone(),
                    location: t.path.display().to_string(),
                    reason,
                });
            }
            (Vec::new(), None)
        }
    };
    let runtime = runtime.filter(|_| mode.runtime_needed(ue4ss.len()));
    (plain, ue4ss, runtime)
}

/// A mod's folder name in `Mods/`: the DLL's file name without `.dll`. Kept to characters that
/// are safe in a folder name, a `mods.txt` line and a path the loader hashes.
fn mod_folder(path: &Path) -> Result<String, IntegrationError> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ok = is_safe_component(&stem)
        && stem.len() <= 100
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !ok {
        return Err(err(format!(
            "the UE4SS mod {} needs a file name of letters, digits, '_', '-' and '.' only; rename it",
            path.display()
        )));
    }
    Ok(stem)
}

/// A generation that is staged but not yet published.
#[derive(Debug)]
pub struct Staged {
    pub manifest: Manifest,
}

impl Staged {
    /// Publish `mint_ue4ss.txt`. The install's last fallible step, just before the pointer.
    pub fn publish(&self, storage: &Path) -> std::io::Result<()> {
        write_atomic(&storage.join(MANIFEST), &manifest::render(&self.manifest))
    }

    pub fn mod_count(&self) -> usize {
        self.manifest
            .files
            .iter()
            .filter(|f| f.kind == Kind::Mod)
            .count()
    }
}

/// Stage one complete generation of the runtime and its mods in `storage`, every file verified
/// against the hash that was trusted, and return what the manifest will list. Writes no manifest
/// and no pointer. On any error the half-built generation is removed.
pub fn stage(storage: &Path, plan: &Plan) -> Result<Option<Staged>, IntegrationError> {
    let Some(runtime) = &plan.runtime else {
        return Ok(None);
    };
    fs::create_dir_all(storage)?;
    let n = next_generation(storage)?;
    let root = format!("{GENERATION_PREFIX}{n}");
    let dir = storage.join(&root);
    let built = build(&dir, &root, runtime, &plan.mods);
    if built.is_err() {
        // Only ever a folder this call just created, marker first.
        std::fs::remove_dir_all(&dir).ok();
    }
    built.map(|manifest| Some(Staged { manifest }))
}

fn next_generation(storage: &Path) -> Result<u64, IntegrationError> {
    let mut max = 0u64;
    match std::fs::read_dir(storage) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if manifest::is_generation_name(&name)
                    && let Ok(n) = name[GENERATION_PREFIX.len()..].parse::<u64>()
                {
                    max = max.max(n);
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(max + 1)
}

fn build(
    dir: &Path,
    root: &str,
    runtime: &Runtime,
    mods: &[NativeFile],
) -> Result<Manifest, IntegrationError> {
    // The library must still be what the user reviewed.
    let library =
        scan(&runtime.dir).map_err(|e| err(format!("cannot read the UE4SS library: {e}")))?;
    if tree_sha256(&library) != runtime.tree_sha256 {
        return Err(err(
            "the UE4SS library changed since you reviewed it; review it again".into(),
        ));
    }
    fs::create_dir(dir)?;
    fs::write(dir.join(GENERATION_MARKER), "")?;

    let mut files: Vec<FileEntry> = Vec::new();
    for (rel, sha) in &library {
        let to = dir.join(rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(runtime.dir.join(rel), &to)?;
        if sha256_file(&to)? != *sha {
            return Err(err(format!(
                "the copy of UE4SS library file {rel} does not match"
            )));
        }
        files.push(FileEntry {
            kind: Kind::Runtime,
            sha256: sha.clone(),
            path: rel.clone(),
            source: "-".into(),
        });
    }

    let mut names: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    for (source, path, sha) in mods {
        let name = mod_folder(path)?;
        if !seen.insert(name_key(&name)) {
            return Err(err(format!("two UE4SS mods are both named {name}")));
        }
        // One read: the bytes hashed are the bytes written and the bytes classified.
        let bytes = std::fs::read(path)
            .map_err(|e| err(format!("cannot read UE4SS mod {}: {e}", path.display())))?;
        if sha256_bytes(&bytes) != *sha {
            return Err(err(format!(
                "UE4SS mod {source} does not match the file you confirmed (it changed since); review it again"
            )));
        }
        if !is_ue4ss_mod(&bytes) {
            return Err(err(format!(
                "{source} no longer exports {}; it is not a UE4SS mod",
                manifest::MOD_EXPORTS.join(" and ")
            )));
        }
        let rel = format!("Mods/{name}/dlls/main.dll");
        let to = dir.join(&rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&to, &bytes)?;
        if sha256_file(&to)? != *sha {
            return Err(err(format!(
                "the copy of UE4SS mod {source} does not match"
            )));
        }
        files.push(FileEntry {
            kind: Kind::Mod,
            sha256: sha.clone(),
            path: rel,
            source: source.clone(),
        });
        names.push(name);
    }

    // The mod list UE4SS reads, in the DLLs tab's order. Nothing else enables a mod: an
    // `enabled.txt` would be an unlisted file and fails the loader's check.
    let text = manifest::mods_txt(&names);
    fs::create_dir_all(dir.join("Mods"))?;
    fs::write(dir.join(MODS_TXT), &text)?;
    files.push(FileEntry {
        kind: Kind::Config,
        sha256: sha256_bytes(text.as_bytes()),
        path: MODS_TXT.into(),
        source: "-".into(),
    });

    let staged = Manifest {
        root: root.into(),
        files,
    };
    // The hook's own rule, applied to what was just written.
    manifest::verify_tree(dir, &staged, &|p| sha256_file(p))
        .map_err(|e| err(format!("the staged UE4SS files do not verify: {e}")))?;
    Ok(staged)
}

/// Delete Mintfixed's copy of the library. The generation an earlier install published is a
/// separate copy; revoking the library's trust (`withdraw_untrusted`) is what stops it.
pub fn remove_library(data_dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(library_dir(data_dir)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The mode was set to Off: UE4SS must not start at the next game launch, before any Install.
/// Plain native mods keep their authorization.
pub fn withdraw_installation(
    installation: &mint_lib::DRGInstallation,
    data_dir: &Path,
) -> std::io::Result<()> {
    let storage = super::storage_dir(data_dir, installation);
    withdraw(&storage)?;
    prune_generations(&storage, None);
    Ok(())
}

/// Take authorization away: no `mint_ue4ss.txt`, so the hook loads no runtime.
pub fn withdraw(storage: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(storage.join(MANIFEST)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Remove generations other than `keep`, but only folders that carry Mintfixed's marker. A
/// folder the running game holds stays (it is unlisted, so it can no longer load) and is retried
/// by the next install. Returns how many were left behind.
pub fn prune_generations(storage: &Path, keep: Option<&str>) -> usize {
    let Ok(entries) = std::fs::read_dir(storage) else {
        return 0;
    };
    let mut left = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !manifest::is_generation_name(&name) || keep == Some(name.as_str()) {
            continue;
        }
        let path = entry.path();
        if !path.join(GENERATION_MARKER).is_file() {
            continue; // not ours
        }
        if let Err(e) = std::fs::remove_dir_all(&path) {
            warn!("UE4SS: cannot remove old generation {name} yet: {e}");
            left += 1;
        }
    }
    left
}

/// After trust is revoked: if anything the published manifest relies on is no longer trusted (a
/// mod's DLL, or the library as a whole), withdraw the whole generation at once. UE4SS then does
/// not start until the next Install. Returns whether it was withdrawn. An unreadable or invalid
/// manifest is withdrawn too.
pub fn withdraw_untrusted(
    storage: &Path,
    trusted: &BTreeMap<String, String>,
) -> std::io::Result<bool> {
    let text = match std::fs::read_to_string(storage.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            withdraw(storage)?;
            warn!("UE4SS: dropping a manifest that cannot be read: {e}");
            return Ok(true);
        }
    };
    let ok = manifest::parse(&text).is_ok_and(|m| {
        let runtime: Vec<(String, String)> = m
            .files
            .iter()
            .filter(|f| f.kind == Kind::Runtime)
            .map(|f| (f.path.clone(), f.sha256.clone()))
            .collect();
        is_trusted(trusted, LIBRARY_TRUST_KEY, Some(&tree_sha256(&runtime)))
            && m.files
                .iter()
                .filter(|f| f.kind == Kind::Mod)
                .all(|f| is_trusted(trusted, &f.source, Some(&f.sha256)))
    });
    if ok {
        return Ok(false);
    }
    withdraw(storage)?;
    prune_generations(storage, None);
    info!("UE4SS: authorization withdrawn (trust was revoked)");
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A minimal PE32+ DLL with the given export names. Hand-built so the tests need no compiler:
    /// DOS header, PE header, one `.edata` section, and an export directory.
    pub(crate) fn pe_with_exports(names: &[&str]) -> Vec<u8> {
        let align = |v: usize, a: usize| v.div_ceil(a) * a;
        let headers = 0x200usize;
        let edata_rva = 0x1000u32;
        // Export directory (40 bytes), then address table, name pointers, ordinals, strings.
        let n = names.len();
        let dir_len = 40usize;
        let eat = edata_rva as usize + dir_len;
        let names_ptr = eat + 4 * n;
        let ords = names_ptr + 4 * n;
        let strings = ords + 2 * n;
        let mut section = vec![0u8; dir_len];
        let dll_name_rva = strings;
        let mut str_blob = b"fixture.dll\0".to_vec();
        let mut name_rvas = Vec::new();
        for name in names {
            name_rvas.push(strings + str_blob.len());
            str_blob.extend_from_slice(name.as_bytes());
            str_blob.push(0);
        }
        let put32 =
            |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put32(&mut section, 12, dll_name_rva as u32);
        put32(&mut section, 16, 1); // ordinal base
        put32(&mut section, 20, n as u32);
        put32(&mut section, 24, n as u32);
        put32(&mut section, 28, eat as u32);
        put32(&mut section, 32, names_ptr as u32);
        put32(&mut section, 36, ords as u32);
        for _ in 0..n {
            section.extend_from_slice(&0x2000u32.to_le_bytes()); // function RVA (unused)
        }
        for rva in &name_rvas {
            section.extend_from_slice(&(*rva as u32).to_le_bytes());
        }
        for i in 0..n {
            section.extend_from_slice(&(i as u16).to_le_bytes());
        }
        section.extend_from_slice(&str_blob);
        let raw_len = align(section.len(), 0x200);
        let export_size = section.len() as u32;
        section.resize(raw_len, 0);

        let mut out = vec![0u8; headers];
        out[0..2].copy_from_slice(b"MZ");
        out[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        let pe = 0x80;
        out[pe..pe + 4].copy_from_slice(b"PE\0\0");
        let coff = pe + 4;
        out[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes()); // AMD64
        out[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes()); // sections
        out[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes()); // optional header size
        out[coff + 18..coff + 20].copy_from_slice(&0x2022u16.to_le_bytes()); // DLL, executable
        let opt = coff + 20;
        out[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes()); // PE32+
        out[opt + 24..opt + 32].copy_from_slice(&0x1_8000_0000u64.to_le_bytes()); // image base
        out[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // section alignment
        out[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes()); // file alignment
        out[opt + 56..opt + 60].copy_from_slice(&0x2000u32.to_le_bytes()); // size of image
        out[opt + 60..opt + 64].copy_from_slice(&(headers as u32).to_le_bytes());
        out[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // data directories
        out[opt + 112..opt + 116].copy_from_slice(&edata_rva.to_le_bytes()); // export RVA
        out[opt + 116..opt + 120].copy_from_slice(&export_size.to_le_bytes());
        let sec = opt + 240;
        out[sec..sec + 6].copy_from_slice(b".edata");
        out[sec + 8..sec + 12].copy_from_slice(&(section.len() as u32).to_le_bytes()); // virtual size
        out[sec + 12..sec + 16].copy_from_slice(&edata_rva.to_le_bytes());
        out[sec + 16..sec + 20].copy_from_slice(&(raw_len as u32).to_le_bytes());
        out[sec + 20..sec + 24].copy_from_slice(&(headers as u32).to_le_bytes());
        out[sec + 36..sec + 40].copy_from_slice(&0x4000_0040u32.to_le_bytes());
        out.extend_from_slice(&section);
        out
    }

    #[test]
    fn recognises_ue4ss_mods_by_their_exports_only() {
        assert!(is_ue4ss_mod(&pe_with_exports(&[
            "start_mod",
            "uninstall_mod"
        ])));
        assert!(is_ue4ss_mod(&pe_with_exports(&[
            "uninstall_mod",
            "x",
            "start_mod"
        ])));
        assert!(!is_ue4ss_mod(&pe_with_exports(&["start_mod"])));
        assert!(!is_ue4ss_mod(&pe_with_exports(&[
            "mint_mod_api_version",
            "mint_mod_load"
        ])));
        assert!(!is_ue4ss_mod(&pe_with_exports(&[])));
        assert!(!is_ue4ss_mod(b"not a dll"));
        assert!(!is_ue4ss_mod(b""));
    }

    struct Fixture {
        tmp: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                tmp: tempfile::tempdir().unwrap(),
            }
        }
        fn data(&self) -> PathBuf {
            self.tmp.path().join("data")
        }
        /// A UE4SS release folder in the layout that ships beside `dwmapi.dll`.
        fn release(&self) -> PathBuf {
            let r = self.tmp.path().join("release");
            write(&r.join("dwmapi.dll"), b"proxy");
            write(&r.join("ue4ss/UE4SS.dll"), b"runtime v1");
            write(&r.join("ue4ss/UE4SS-settings.ini"), b"[Overrides]\n");
            write(&r.join("ue4ss/UE4SS_Signatures/FName.lua"), b"sig");
            write(&r.join("ue4ss/Mods/Sample/dlls/main.dll"), b"sample mod");
            write(&r.join("ue4ss/Mods/mods.txt"), b"Sample : 1\n");
            write(&r.join("ue4ss/UE4SS.log"), b"log");
            r
        }
        fn mod_dll(&self, name: &str, exports: &[&str]) -> (String, PathBuf, String) {
            let path = self.tmp.path().join("profile").join(name);
            let bytes = pe_with_exports(exports);
            write(&path, &bytes);
            (path.display().to_string(), path, sha256_bytes(&bytes))
        }
    }

    const MOD: [&str; 2] = ["start_mod", "uninstall_mod"];

    #[test]
    fn import_copies_only_the_runtime_into_mintfixeds_own_folder() {
        let f = Fixture::new();
        let imported = import_library(&f.release(), &f.data()).unwrap();
        let dir = library_dir(&f.data());
        assert!(
            dir.starts_with(f.data()),
            "the library lives in Mintfixed's data folder"
        );
        let names: Vec<_> = imported.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            [
                "UE4SS-settings.ini",
                "UE4SS.dll",
                "UE4SS_Signatures/FName.lua"
            ]
        );
        // No proxy, no sample mods, no log: those are never part of the library.
        assert!(!dir.join("dwmapi.dll").exists());
        assert!(!dir.join("Mods").exists());
        assert!(!dir.join("UE4SS.log").exists());
        assert_eq!(
            library_tree_sha256(&dir).unwrap(),
            Some(imported.tree_sha256.clone())
        );
        // Also works when pointed at the inner folder directly.
        let again = import_library(&f.release().join("ue4ss"), &f.data()).unwrap();
        assert_eq!(again.tree_sha256, imported.tree_sha256);
    }

    #[test]
    fn import_refuses_a_folder_without_the_runtime_and_keeps_the_old_library() {
        let f = Fixture::new();
        let first = import_library(&f.release(), &f.data()).unwrap();
        let empty = f.tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(
            import_library(&empty, &f.data())
                .unwrap_err()
                .contains("UE4SS.dll")
        );
        assert_eq!(
            library_tree_sha256(&library_dir(&f.data())).unwrap(),
            Some(first.tree_sha256)
        );
    }

    #[test]
    fn a_new_library_is_a_new_hash_and_is_untrusted_until_reviewed() {
        let f = Fixture::new();
        let release = f.release();
        let first = import_library(&release, &f.data()).unwrap();
        let mut trusted = BTreeMap::new();
        assert_eq!(
            library_status(&f.data(), &trusted).unwrap(),
            LibraryStatus::Untrusted(first.tree_sha256.clone())
        );
        trusted.insert(LIBRARY_TRUST_KEY.to_string(), first.tree_sha256.clone());
        assert_eq!(
            library_status(&f.data(), &trusted).unwrap(),
            LibraryStatus::Trusted(first.tree_sha256.clone())
        );
        write(&release.join("ue4ss/UE4SS.dll"), b"runtime v2");
        let second = import_library(&release, &f.data()).unwrap();
        assert_ne!(first.tree_sha256, second.tree_sha256);
        assert_eq!(
            library_status(&f.data(), &trusted).unwrap(),
            LibraryStatus::Untrusted(second.tree_sha256)
        );
    }

    #[test]
    fn a_tampered_library_file_is_untrusted() {
        let f = Fixture::new();
        let imported = import_library(&f.release(), &f.data()).unwrap();
        let trusted = BTreeMap::from([(LIBRARY_TRUST_KEY.to_string(), imported.tree_sha256)]);
        write(
            &library_dir(&f.data()).join("UE4SS_Signatures/evil.lua"),
            b"x",
        );
        assert!(matches!(
            library_status(&f.data(), &trusted).unwrap(),
            LibraryStatus::Untrusted(_)
        ));
    }

    fn runtime(f: &Fixture) -> (Runtime, BTreeMap<String, String>) {
        let imported = import_library(&f.release(), &f.data()).unwrap();
        let trusted =
            BTreeMap::from([(LIBRARY_TRUST_KEY.to_string(), imported.tree_sha256.clone())]);
        (
            Runtime {
                dir: library_dir(&f.data()),
                tree_sha256: imported.tree_sha256,
            },
            trusted,
        )
    }

    fn sha_file(p: &Path) -> std::io::Result<String> {
        sha256_file(p)
    }

    #[test]
    fn stage_builds_one_verified_generation() {
        let f = Fixture::new();
        let (rt, _) = runtime(&f);
        let storage = f.tmp.path().join("storage");
        let a = f.mod_dll("Alpha.dll", &MOD);
        let b = f.mod_dll("Beta.dll", &MOD);
        let plan = Plan {
            mods: vec![a.clone(), b.clone()],
            runtime: Some(rt),
        };
        let staged = stage(&storage, &plan).unwrap().unwrap();
        assert_eq!(staged.manifest.root, "ue4ss-1");
        assert_eq!(staged.mod_count(), 2);
        let gen_dir = storage.join("ue4ss-1");
        assert_eq!(
            std::fs::read_to_string(gen_dir.join(MODS_TXT)).unwrap(),
            "Alpha : 1\nBeta : 1\n"
        );
        assert!(gen_dir.join("UE4SS.dll").is_file());
        assert!(gen_dir.join("Mods/Alpha/dlls/main.dll").is_file());
        // The same rule the hook applies.
        assert_eq!(
            manifest::verify_tree(&gen_dir, &staged.manifest, &sha_file),
            Ok(())
        );
        // The mod's trust source is recorded, so a revoke can find it.
        let alpha = staged
            .manifest
            .files
            .iter()
            .find(|e| e.path == "Mods/Alpha/dlls/main.dll")
            .unwrap();
        assert_eq!(
            (alpha.source.as_str(), alpha.sha256.as_str()),
            (a.0.as_str(), a.2.as_str())
        );

        staged.publish(&storage).unwrap();
        let text = std::fs::read_to_string(storage.join(MANIFEST)).unwrap();
        assert_eq!(manifest::parse(&text).unwrap(), staged.manifest);

        // The next install is a new generation; the old one goes, only with its marker.
        let again = stage(&storage, &plan).unwrap().unwrap();
        assert_eq!(again.manifest.root, "ue4ss-2");
        std::fs::create_dir_all(storage.join("ue4ss-9")).unwrap(); // not ours: no marker
        assert_eq!(prune_generations(&storage, Some("ue4ss-2")), 0);
        assert!(!storage.join("ue4ss-1").exists());
        assert!(storage.join("ue4ss-2").exists());
        assert!(
            storage.join("ue4ss-9").exists(),
            "a folder without the marker is never deleted"
        );
    }

    #[test]
    fn stage_refuses_files_that_are_not_what_was_trusted() {
        let f = Fixture::new();
        let (rt, _) = runtime(&f);
        let storage = f.tmp.path().join("storage");
        let ok = f.mod_dll("Good.dll", &MOD);

        // A mod changed after it was reviewed.
        let mut changed = ok.clone();
        changed.2 = "0".repeat(64);
        let plan = Plan {
            mods: vec![changed],
            runtime: Some(rt.clone()),
        };
        assert!(stage(&storage, &plan).is_err());
        assert!(
            !storage.join("ue4ss-1").exists(),
            "a failed stage leaves no generation"
        );

        // A DLL that stopped being a UE4SS mod.
        let plain = f.mod_dll("Plain.dll", &["mint_mod_api_version", "mint_mod_load"]);
        let plan = Plan {
            mods: vec![plain],
            runtime: Some(rt.clone()),
        };
        assert!(stage(&storage, &plan).is_err());

        // A library that changed since it was reviewed.
        write(&rt.dir.join("UE4SS.dll"), b"swapped");
        let plan = Plan {
            mods: vec![ok],
            runtime: Some(rt),
        };
        assert!(
            stage(&storage, &plan)
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        assert!(!storage.join("ue4ss-1").exists());
    }

    #[test]
    fn stage_refuses_duplicate_and_unsafe_mod_names() {
        let f = Fixture::new();
        let (rt, _) = runtime(&f);
        let storage = f.tmp.path().join("storage");
        let a = f.mod_dll("Same.dll", &MOD);
        let mut b = f.mod_dll("other/Same.DLL", &MOD);
        b.0 = "elsewhere".into();
        assert!(
            stage(
                &storage,
                &Plan {
                    mods: vec![a, b],
                    runtime: Some(rt.clone())
                }
            )
            .is_err()
        );
        for bad in ["has space.dll", "semi;colon.dll", "CON.dll"] {
            let m = f.mod_dll(bad, &MOD);
            assert!(
                stage(
                    &storage,
                    &Plan {
                        mods: vec![m],
                        runtime: Some(rt.clone())
                    }
                )
                .is_err(),
                "{bad}"
            );
        }
        assert!(!storage.join("ue4ss-1").exists());
    }

    #[test]
    fn no_runtime_means_nothing_is_staged() {
        let f = Fixture::new();
        let storage = f.tmp.path().join("storage");
        assert!(stage(&storage, &Plan::default()).unwrap().is_none());
        assert!(!storage.exists());
    }

    fn trusted_mod(f: &Fixture, name: &str, exports: &[&str]) -> Trusted {
        let (source, path, sha) = f.mod_dll(name, exports);
        Trusted {
            info: crate::providers::ModInfo {
                provider: "file",
                name: source.clone(),
                spec: crate::providers::ModSpecification::new(source.clone()),
                versions: vec![],
                resolution: crate::providers::ModResolution::resolvable(source.clone().into()),
                suggested_require: false,
                suggested_dependencies: vec![],
                modio_id: None,
                modio_tags: None,
            },
            path,
            sha256: sha,
        }
    }

    #[test]
    fn split_follows_the_mode_and_the_library_trust() {
        let f = Fixture::new();
        let (_, trusted) = runtime(&f);
        let data = f.data();
        let mut skipped = Vec::new();

        // Auto, trusted library, one UE4SS mod and one plain native mod.
        let natives = vec![
            trusted_mod(&f, "Ue.dll", &MOD),
            trusted_mod(&f, "Plain.dll", &["mint_mod_api_version", "mint_mod_load"]),
        ];
        let (plain, ue4ss, rt) = split(
            natives,
            Some(&data),
            LibraryMode::Auto,
            &trusted,
            &mut skipped,
        );
        assert_eq!((plain.len(), ue4ss.len()), (1, 1));
        assert!(rt.is_some());
        assert!(skipped.is_empty());

        // Auto with no UE4SS mod: UE4SS is not staged at all.
        let natives = vec![trusted_mod(
            &f,
            "Plain2.dll",
            &["mint_mod_api_version", "mint_mod_load"],
        )];
        let (_, ue4ss, rt) = split(
            natives,
            Some(&data),
            LibraryMode::Auto,
            &trusted,
            &mut skipped,
        );
        assert!(ue4ss.is_empty() && rt.is_none());

        // Always stages it with no mod.
        let (_, ue4ss, rt) = split(
            Vec::new(),
            Some(&data),
            LibraryMode::Always,
            &trusted,
            &mut skipped,
        );
        assert!(ue4ss.is_empty() && rt.is_some());

        // Off skips the UE4SS mod loudly and stages nothing.
        let natives = vec![trusted_mod(&f, "Ue2.dll", &MOD)];
        let (_, ue4ss, rt) = split(
            natives,
            Some(&data),
            LibraryMode::Off,
            &trusted,
            &mut skipped,
        );
        assert!(ue4ss.is_empty() && rt.is_none());
        assert_eq!(skipped.last().unwrap().reason, UE4SS_LIBRARY_OFF_REASON);

        // An untrusted library skips it; a missing one does too, with its own reason.
        let natives = vec![trusted_mod(&f, "Ue3.dll", &MOD)];
        let (_, ue4ss, rt) = split(
            natives,
            Some(&data),
            LibraryMode::Auto,
            &BTreeMap::new(),
            &mut skipped,
        );
        assert!(ue4ss.is_empty() && rt.is_none());
        assert_eq!(
            skipped.last().unwrap().reason,
            UE4SS_LIBRARY_UNTRUSTED_REASON
        );
        let natives = vec![trusted_mod(&f, "Ue4.dll", &MOD)];
        let nowhere = f.tmp.path().join("nowhere");
        let (_, ue4ss, rt) = split(
            natives,
            Some(&nowhere),
            LibraryMode::Auto,
            &trusted,
            &mut skipped,
        );
        assert!(ue4ss.is_empty() && rt.is_none());
        assert_eq!(skipped.last().unwrap().reason, UE4SS_LIBRARY_MISSING_REASON);
    }

    #[test]
    fn removing_the_library_deletes_only_mintfixeds_copy() {
        let f = Fixture::new();
        let release = f.release();
        import_library(&release, &f.data()).unwrap();
        remove_library(&f.data()).unwrap();
        assert!(!library_dir(&f.data()).exists());
        assert!(
            release.join("ue4ss/UE4SS.dll").is_file(),
            "the source folder is untouched"
        );
        assert_eq!(
            library_status(&f.data(), &BTreeMap::new()).unwrap(),
            LibraryStatus::Missing
        );
        remove_library(&f.data()).unwrap(); // nothing there: fine
    }

    #[test]
    fn revoking_trust_withdraws_the_whole_generation() {
        let f = Fixture::new();
        let (rt, mut trusted) = runtime(&f);
        let storage = f.tmp.path().join("storage");
        let m = f.mod_dll("Cool.dll", &MOD);
        trusted.insert(m.0.clone(), m.2.clone());
        let staged = stage(
            &storage,
            &Plan {
                mods: vec![m.clone()],
                runtime: Some(rt),
            },
        )
        .unwrap()
        .unwrap();
        staged.publish(&storage).unwrap();

        // Everything still trusted: nothing happens.
        assert!(!withdraw_untrusted(&storage, &trusted).unwrap());
        assert!(storage.join(MANIFEST).is_file());

        // The mod is revoked.
        let mut revoked = trusted.clone();
        revoked.remove(&m.0);
        assert!(withdraw_untrusted(&storage, &revoked).unwrap());
        assert!(!storage.join(MANIFEST).exists());
        assert!(!storage.join("ue4ss-1").exists());

        // The library is revoked.
        let (rt2, _) = (
            Runtime {
                dir: library_dir(&f.data()),
                tree_sha256: library_tree_sha256(&library_dir(&f.data()))
                    .unwrap()
                    .unwrap(),
            },
            (),
        );
        stage(
            &storage,
            &Plan {
                mods: vec![m.clone()],
                runtime: Some(rt2),
            },
        )
        .unwrap()
        .unwrap()
        .publish(&storage)
        .unwrap();
        let mut no_library = trusted.clone();
        no_library.remove(LIBRARY_TRUST_KEY);
        assert!(withdraw_untrusted(&storage, &no_library).unwrap());
        assert!(!storage.join(MANIFEST).exists());

        // A manifest that does not parse is withdrawn.
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::write(storage.join(MANIFEST), "garbage").unwrap();
        assert!(withdraw_untrusted(&storage, &trusted).unwrap());
        assert!(!storage.join(MANIFEST).exists());
    }
}
