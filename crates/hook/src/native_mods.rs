#![allow(clippy::missing_transmute_annotations)]

//! The native (DLL) mod loader. Integration copies each DLL the user trusted into
//! `Binaries/Win64/mint_native/` and lists it, with its SHA-256, in `mint_installed.txt`. The
//! `WinMain` detour calls `load_all` before the engine starts; each mod gets the `MintApi` table
//! (`native/mint_native_mod.h`, which must stay in step with the struct below).
//!
//! Every native mod is arbitrary code with the player's full rights. This loader only makes sure a
//! DLL is the one the player trusted and implements the API; it cannot make it safe. The manifest
//! is parsed by `mint_lib::native_manifest`, the integrator's own rule: a manifest that does not
//! parse whole loads nothing.
use std::{
    ffi::{CStr, CString, c_char},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use anyhow::{Context, Result, bail};
use mint_lib::native_manifest::{self as manifest, DIR, MANIFEST, PREFIX, STATUS};
use sha2::{Digest, Sha256};
use tracing::{debug, error, info, warn};
use windows::{
    Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    },
    core::{HSTRING, PCSTR},
};

pub const API_VERSION: u32 = 1;

/// Mirrors `MintApi` in `native/mint_native_mod.h`. Append only, forever: a built mod reads
/// fields by offset. Only what the loader alone can provide belongs here; engine access lives in
/// each mod's own statically linked framework (docs/native_mods.md, "Why the table is small").
#[repr(C)]
pub struct MintApi {
    size: u32,
    log: unsafe extern "C" fn(*const MintMod, i32, *const c_char),
    mod_name: unsafe extern "C" fn(*const MintMod) -> *const c_char,
    data_dir: unsafe extern "C" fn(*const MintMod) -> *const c_char,
}

static API: MintApi = MintApi {
    size: size_of::<MintApi>() as u32,
    log: api_log,
    mod_name: api_mod_name,
    data_dir: api_data_dir,
};

/// The `MintMod*` handed to a mod. Leaked: it lives until the process exits.
pub struct MintMod {
    name: String,
    name_c: CString,
    data_dir: PathBuf,
    data_dir_c: OnceLock<CString>,
}

type ModRef = &'static MintMod;

static LOADED: Mutex<Vec<(ModRef, Option<unsafe extern "C" fn()>)>> = Mutex::new(Vec::new());

fn manifest_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(DIR))
}

/// Load every DLL in the manifest and record each outcome in `mint_load_status.txt` for MINT's
/// Native Mods page. Runs in the `WinMain` detour: on the main thread, outside the loader lock,
/// before the engine starts. A DLL that fails a check is logged and skipped, but each DLL's own
/// `DllMain` runs as soon as it is mapped, before its API version can be asked: a native mod can
/// still crash or hang the game's start.
pub fn load_all() {
    let Some(dir) = manifest_dir() else { return };
    let rows = load_dir(&dir);
    if dir.is_dir() {
        let text: String = rows
            .iter()
            .map(|(name, sha, outcome)| format!("{name}\t{sha}\t{outcome}\n"))
            .collect();
        if let Err(e) = std::fs::write(dir.join(STATUS), text) {
            warn!("native mods: cannot write {STATUS}: {e}");
        }
    }
}

/// `(installed name, sha256, outcome)` per DLL; one `*` row when the manifest itself is refused.
fn load_dir(dir: &Path) -> Vec<(String, String, String)> {
    let refuse = |why: String| {
        error!("native mods: NONE loaded: {why}");
        crate::startup_checkpoint(&format!("Native mods: none loaded: {why}"));
        vec![("*".to_string(), String::new(), format!("not loaded: {why}"))]
    };
    let text = match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => return refuse(format!("cannot read {MANIFEST}: {e}")),
    };
    let entries = match manifest::parse(&text) {
        Ok(entries) => entries,
        Err(e) => return refuse(format!("{MANIFEST} is invalid ({e}); run Install in MINT")),
    };
    if entries.is_empty() {
        return Vec::new();
    }
    warn!("################################################################################");
    warn!(
        "## NATIVE MODS: {} DLL(s) the player chose to trust are about to run.",
        entries.len()
    );
    warn!("## Native mods are arbitrary code with the player's full rights. MINT does not");
    warn!("## sandbox or review them. A crash after this point may be caused by one of them.");
    warn!("################################################################################");
    crate::startup_checkpoint(&format!("Native mods: loading {} DLL(s)", entries.len()));

    entries
        .into_iter()
        .map(|e| {
            let file = &e.name;
            crate::startup_checkpoint(&format!(
                "Native mod {file} (sha256 {}): load BEGIN",
                e.sha256
            ));
            let outcome = match load_one(dir, file, &e.sha256) {
                Ok(()) => "loaded".to_string(),
                Err(err) => {
                    error!("native mod {file}: NOT loaded: {err:#}");
                    format!("not loaded: {err:#}")
                }
            };
            crate::startup_checkpoint(&format!("Native mod {file}: {outcome}"));
            (e.name, e.sha256, outcome)
        })
        .collect()
}

fn load_one(dir: &Path, file: &str, sha: &str) -> Result<()> {
    // `file` passed `manifest::parse`: one safe `mintmod_*.dll` name inside `dir`.
    let path = dir.join(file);
    // Hold the file open, denying writers, from the hash check until Windows has mapped it, so the
    // image that runs is the one that was hashed.
    let mut held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .open(&path)
        .with_context(|| format!("open {file}"))?;
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes)
        .with_context(|| format!("read {file}"))?;
    let actual = hex(&Sha256::digest(&bytes));
    if !actual.eq_ignore_ascii_case(sha) {
        bail!(
            "file changed since it was trusted (sha256 {actual}, trusted {sha}); review it in MINT again"
        );
    }
    // Refuse anything that does not implement the load API before Windows maps it (and so before
    // its DllMain runs).
    let exports = pe_export_names(&bytes).context("not a valid x64 DLL")?;
    for required in ["mint_mod_api_version", "mint_mod_load"] {
        if !exports.iter().any(|e| e == required) {
            bail!("does not export {required}: not a MINT native mod");
        }
    }
    drop(bytes);

    warn!(
        "native mod {file}: loading untrusted-by-MINT native code (sha256 {actual}) AT THE PLAYER'S OWN RISK"
    );
    // Its imports resolve from System32 and the game's own folder only: never from mint_native/,
    // the working directory or PATH, none of which MINT hashed.
    let module = unsafe {
        LoadLibraryExW(
            &HSTRING::from(path.as_os_str()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        )
    }
    .with_context(|| format!("LoadLibrary {file}"))?;
    drop(held);
    let proc = |name: &CStr| unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) };
    let version: unsafe extern "C" fn() -> u32 = unsafe {
        std::mem::transmute(proc(c"mint_mod_api_version").context("no mint_mod_api_version")?)
    };
    let load: unsafe extern "C" fn(*const MintApi, *const MintMod) -> i32 =
        unsafe { std::mem::transmute(proc(c"mint_mod_load").context("no mint_mod_load")?) };
    let unload: Option<unsafe extern "C" fn()> =
        proc(c"mint_mod_unload").map(|f| unsafe { std::mem::transmute(f) });

    let wanted = unsafe { version() };
    if wanted != API_VERSION {
        // ponytail: the DLL stays mapped (its DllMain already ran); unloading it could pull code
        // out from under anything it started.
        bail!("built for MINT native API v{wanted}, this MINT provides v{API_VERSION}");
    }

    let stem = &file[..file.len() - 4];
    let name = stem[PREFIX.len()..].to_string();
    let mint_mod: ModRef = Box::leak(Box::new(MintMod {
        name_c: CString::new(name.clone()).unwrap_or_default(),
        data_dir: dir.join(&name),
        data_dir_c: OnceLock::new(),
        name,
    }));
    let status = unsafe { load(&API, mint_mod) };
    if status != 0 {
        bail!("mint_mod_load returned {status}");
    }
    LOADED.lock().unwrap().push((mint_mod, unload));
    info!("native mod {file}: loaded (API v{API_VERSION})");
    Ok(())
}

/// At game exit (`WinMain` returned): each mod's optional `mint_mod_unload`.
pub fn unload_all() {
    let loaded = std::mem::take(&mut *LOADED.lock().unwrap());
    for (m, unload) in loaded.into_iter().rev() {
        if let Some(unload) = unload {
            info!("native mod {}: unload", m.name);
            unsafe { unload() };
        }
    }
}

unsafe extern "C" fn api_log(m: *const MintMod, level: i32, msg: *const c_char) {
    let name = unsafe { m.as_ref() }.map_or("?", |m| m.name.as_str());
    let msg = if msg.is_null() {
        Default::default()
    } else {
        unsafe { CStr::from_ptr(msg) }.to_string_lossy()
    };
    match level {
        1 => error!("[native:{name}] {msg}"),
        2 => warn!("[native:{name}] {msg}"),
        4 => debug!("[native:{name}] {msg}"),
        _ => info!("[native:{name}] {msg}"),
    }
}

unsafe extern "C" fn api_mod_name(m: *const MintMod) -> *const c_char {
    unsafe { m.as_ref() }.map_or(c"".as_ptr(), |m| m.name_c.as_ptr())
}

unsafe extern "C" fn api_data_dir(m: *const MintMod) -> *const c_char {
    let Some(m) = (unsafe { m.as_ref() }) else {
        return c"".as_ptr();
    };
    m.data_dir_c
        .get_or_init(|| {
            if let Err(e) = std::fs::create_dir_all(&m.data_dir) {
                warn!(
                    "native mod {}: cannot create {}: {e}",
                    m.name,
                    m.data_dir.display()
                );
            }
            CString::new(m.data_dir.to_string_lossy().into_owned()).unwrap_or_default()
        })
        .as_ptr()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Names a PE32+ image exports, read from the file without loading it.
fn pe_export_names(bytes: &[u8]) -> Result<Vec<String>> {
    use object::read::pe::PeFile64;
    let pe = PeFile64::parse(bytes)?;
    Ok(pe
        .export_table()?
        .map(|table| {
            table
                .exports()
                .into_iter()
                .flatten()
                .filter_map(|e| e.name.map(|n| String::from_utf8_lossy(n).into_owned()))
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_lib::native_manifest::Entry;

    /// Build `tests/fixtures/native_mod.rs` as `mintmod_<name>.dll` in `dir`.
    fn fixture(dir: &Path, name: &str, cfg: Option<&str>) -> PathBuf {
        let out = dir.join(format!("{PREFIX}{name}.dll"));
        let mut rustc =
            std::process::Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()));
        rustc
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--crate-type", "cdylib", "--edition", "2021", "-o"])
            .arg(&out)
            .arg("tests/fixtures/native_mod.rs");
        if let Some(cfg) = cfg {
            rustc.args(["--cfg", cfg]);
        }
        assert!(rustc.status().unwrap().success(), "rustc {name}");
        out
    }

    fn sha(path: &Path) -> String {
        hex(&Sha256::digest(std::fs::read(path).unwrap()))
    }

    #[test]
    fn loader_runs_only_valid_unchanged_dlls_and_reports_each_outcome() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let mut entries = Vec::new();
        for (name, cfg) in [
            ("valid", None),
            ("no_load", Some("no_load")),
            ("bad_version", Some("bad_version")),
            ("fail_init", Some("fail_init")),
        ] {
            let path = fixture(&dir, name, cfg);
            entries.push(Entry {
                sha256: sha(&path),
                name: format!("{PREFIX}{name}.dll"),
                source: format!("C:/mods/{name}.dll"),
            });
        }
        // Trusted as other bytes: the file on disk changed since.
        std::fs::copy(
            dir.join("mintmod_valid.dll"),
            dir.join("mintmod_changed.dll"),
        )
        .unwrap();
        entries.push(Entry {
            sha256: "0".repeat(64),
            name: "mintmod_changed.dll".into(),
            source: "C:/mods/changed.dll".into(),
        });
        std::fs::write(dir.join(MANIFEST), manifest::render(&entries)).unwrap();

        let rows = load_dir(&dir);
        let outcome = |name: &str| {
            rows.iter()
                .find(|(n, ..)| *n == format!("{PREFIX}{name}.dll"))
                .map(|(.., o)| o.clone())
                .unwrap()
        };
        assert_eq!(outcome("valid"), "loaded");
        assert!(outcome("no_load").contains("does not export mint_mod_load"));
        assert!(outcome("bad_version").contains("built for MINT native API v99"));
        assert!(outcome("fail_init").contains("mint_mod_load returned 7"));
        assert!(outcome("changed").contains("file changed since it was trusted"));
        let tmp_path = tmp.path().display().to_string();
        assert!(
            rows.iter().all(|(.., o)| !o.contains(&tmp_path)),
            "{rows:?}"
        );

        // A manifest that does not validate loads nothing at all.
        let mut text = manifest::render(&entries);
        text.push_str("garbage\n");
        std::fs::write(dir.join(MANIFEST), text).unwrap();
        let rows = load_dir(&dir);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].2.starts_with("not loaded:"), "{rows:?}");
        std::fs::write(dir.join(MANIFEST), "garbage").unwrap();
        assert_eq!(load_dir(&dir).len(), 1);
    }
}
