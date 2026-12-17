#![allow(clippy::missing_transmute_annotations)]

//! The native (DLL) mod loader. Integration copies each DLL the user trusted into this
//! installation's storage folder in Mintfixed's application data and lists it, with its SHA-256,
//! in `mint_installed.txt` there; the only thing in the game folder is the pointer
//! `Binaries/Win64/mint_native.txt`. The `WinMain` detour calls `load_all` before the engine
//! starts; each mod gets the `MintApi` table (`native/mint_native_mod.h`, which must stay in step
//! with the struct below). A game started straight from Steam reads the same pointer.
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

use anyhow::{Context, Result, anyhow};
use mint_lib::native_manifest::{
    self as manifest, BOOTSTRAP, DATA_DIR, GAME, INSTALL_ID, LoadState, MANIFEST, STATUS, Session,
    StatusRow,
};
use sha2::{Digest, Sha256};
use tracing::{debug, error, info, warn};
use windows::{
    Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    },
    core::{HSTRING, PCSTR},
};

mod ue4ss;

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

/// The storage folder the game folder's pointer (`mint_native.txt` beside the exe) names, once it
/// is proven to be this installation's: `Ok(None)` when there is no pointer (no native mods),
/// `Err` (load nothing) when anything about it is off. There is no fallback to any other folder.
fn resolve_storage(bin: &Path) -> std::result::Result<Option<PathBuf>, String> {
    let text = match std::fs::read_to_string(bin.join(BOOTSTRAP)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {BOOTSTRAP}: {e}")),
    };
    let pointer = manifest::parse_bootstrap(&text)
        .map_err(|e| format!("{BOOTSTRAP} is invalid ({e}); run Install in Mintfixed"))?;
    let storage = game_path(&pointer.storage)?;
    let id = std::fs::read_to_string(storage.join(INSTALL_ID)).map_err(|e| {
        format!(
            "the native mod folder Mintfixed set up cannot be read ({e}); run Install in Mintfixed"
        )
    })?;
    if id.trim_end() != pointer.install_id {
        return Err(
            "the native mod folder belongs to another installation; run Install in Mintfixed"
                .into(),
        );
    }
    // The ids only say the pointer and the folder agree with each other. That the folder serves
    // this very game is checked against the folder the game runs from: a pointer copied into
    // another installation, or a storage folder copied from one, loads nothing.
    let game = std::fs::read_to_string(storage.join(GAME)).map_err(|e| {
        format!("the native mod folder names no game folder ({e}); run Install in Mintfixed")
    })?;
    if !same_dir(&game_path(game.trim_end())?, bin) {
        return Err(
            "the native mod folder was set up for another game folder; run Install in Mintfixed"
                .into(),
        );
    }
    Ok(Some(storage))
}

/// Whether two paths are one directory, by volume serial number and file index, so letter case,
/// a link or junction, `\\?\` or Wine's drive mapping cannot make one folder look like two, or
/// two like one. Anything that cannot be opened is not the same.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (dir_id(a), dir_id(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn dir_id(path: &Path) -> Option<(u32, u32, u32)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
        },
    };
    // A directory opens only with backup semantics; no access right is needed for its identity.
    let dir = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(dir.as_raw_handle()), &mut info) }.ok()?;
    Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// The storage path as this process can open it. A Mintfixed on Linux writes the Unix path; under
/// Wine/Proton it is converted with Wine's own mapping (`wine_get_dos_file_name`), so no drive
/// letter is assumed. A Unix path with no Wine to convert it loads nothing.
fn game_path(path: &str) -> std::result::Result<PathBuf, String> {
    if !path.starts_with('/') {
        return Ok(PathBuf::from(path));
    }
    type DosName = unsafe extern "system" fn(*const c_char) -> *mut u16;
    let unix = CString::new(path).map_err(|_| "bad storage path".to_string())?;
    let convert: DosName = unsafe {
        let kernel32 = GetModuleHandleW(windows::core::w!("kernel32.dll"))
            .map_err(|e| format!("kernel32: {e}"))?;
        let f = GetProcAddress(kernel32, PCSTR(c"wine_get_dos_file_name".as_ptr().cast()))
            .ok_or("a Linux storage path, but this is not Wine")?;
        std::mem::transmute(f)
    };
    // ponytail: the converted name (Wine's process heap) is leaked; this runs once per game start.
    let wide = unsafe { convert(unix.as_ptr()) };
    if wide.is_null() {
        return Err("Wine cannot map the native mod folder's Linux path".into());
    }
    let len = (0..).take_while(|&i| unsafe { *wide.add(i) } != 0).count();
    let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(wide, len) });
    Ok(PathBuf::from(name))
}

/// Load every DLL in the manifest. Runs in the `WinMain` detour: on the main thread, outside the
/// loader lock, before the engine starts. A DLL that fails a check is logged and skipped, but each
/// DLL's own `DllMain` runs as soon as it is mapped, before its API version can be asked: a native
/// mod can still crash or hang the game's start. That is why every step is recorded in
/// `mint_load_status.txt` *before* it is taken (see `Status`).
pub fn load_all() {
    let Some(bin) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let dir = match resolve_storage(&bin) {
        Ok(Some(dir)) => dir,
        Ok(None) => return,
        Err(why) => {
            error!("native mods: NONE loaded: {why}");
            crate::startup_checkpoint(&format!("Native mods: none loaded: {why}"));
            return;
        }
    };
    let started_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut status = Status {
        path: Some(dir.join(STATUS)),
        session: Session {
            pid: std::process::id(),
            started_unix_ms,
        },
        rows: Vec::new(),
    };
    load_dir(&dir, &mut status);
    // The UE4SS background library, if the last Install staged it. After the native mods, under
    // the same pointer: with no pointer `resolve_storage` returned above and nothing loads.
    ue4ss::load(&dir, &mut status);
}

/// This game session's loader status, rewritten whole (temporary file, then rename) at every step,
/// so the file always holds this session's latest state. A DLL that crashes or hangs the game
/// leaves its row at `mapping` or `initializing`, and the rows after it at `pending`: the Native
/// Mods tab and BP-Crash-Reporter can tell where it stopped. Rows carry file names, never paths.
struct Status {
    path: Option<PathBuf>,
    session: Session,
    rows: Vec<StatusRow>,
}

impl Status {
    fn set(&mut self, index: usize, state: LoadState, detail: String) {
        let row = &mut self.rows[index];
        row.state = state;
        row.detail = detail;
        crate::startup_checkpoint(&format!("Native mod {}: {}", row.name, state.token()));
        self.flush();
    }

    fn flush(&self) {
        let Some(path) = &self.path else { return };
        let tmp = path.with_extension("txt.tmp");
        let result = std::fs::write(&tmp, manifest::render_status(self.session, &self.rows))
            .and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = result {
            warn!("native mods: cannot write {STATUS}: {e}");
        }
    }
}

fn load_dir(dir: &Path, status: &mut Status) {
    let refuse = |status: &mut Status, why: String| {
        error!("native mods: NONE loaded: {why}");
        crate::startup_checkpoint(&format!("Native mods: none loaded: {why}"));
        status.rows = vec![StatusRow {
            name: "*".into(),
            sha256: String::new(),
            state: LoadState::Refused,
            detail: why,
        }];
        status.flush();
    };
    let text = match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Replace the previous session's rows: nothing is authorized now.
            return status.flush();
        }
        Err(e) => return refuse(status, format!("cannot read {MANIFEST}: {e}")),
    };
    let entries = match manifest::parse(&text) {
        Ok(entries) => entries,
        Err(e) => {
            return refuse(
                status,
                format!("{MANIFEST} is invalid ({e}); run Install in Mintfixed"),
            );
        }
    };
    status.rows = entries
        .iter()
        .map(|e| StatusRow {
            name: e.name.clone(),
            sha256: e.sha256.clone(),
            state: LoadState::Pending,
            detail: String::new(),
        })
        .collect();
    status.flush();
    if entries.is_empty() {
        return;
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

    for (index, e) in entries.iter().enumerate() {
        let file = &e.name;
        crate::startup_checkpoint(&format!(
            "Native mod {file} (sha256 {}): load BEGIN",
            e.sha256
        ));
        let result = load_one(dir, file, &e.sha256, &mut |state| {
            status.set(index, state, String::new())
        });
        match result {
            Ok(()) => status.set(index, LoadState::Loaded, String::new()),
            Err((state, err)) => {
                error!("native mod {file}: {}: {err:#}", state.token());
                status.set(index, state, format!("{err:#}"));
            }
        }
    }
}

type LoadError = (LoadState, anyhow::Error);

/// Load one DLL, reporting `Mapping` and `Initializing` through `step` before taking them. An
/// error names the step it stopped at.
fn load_one(
    dir: &Path,
    file: &str,
    sha: &str,
    step: &mut dyn FnMut(LoadState),
) -> Result<(), LoadError> {
    let at = |state: LoadState| move |e: anyhow::Error| (state, e);
    // `file` passed `manifest::parse`: one safe `mintmod_*.dll` name inside `dir`. Checked again
    // here, before anything is opened, because its mod name becomes a folder name below.
    let name = manifest::mod_name(file)
        .filter(|_| manifest::is_safe_name(file))
        .ok_or_else(|| (LoadState::Unreadable, anyhow!("unsafe mod name {file:?}")))?
        .to_string();
    let path = dir.join(file);
    // Hold the file open, denying writers, from the hash check until Windows has mapped it, so the
    // image that runs is the one that was hashed.
    let mut held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .open(&path)
        .with_context(|| format!("open {file}"))
        .map_err(at(LoadState::Unreadable))?;
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes)
        .with_context(|| format!("read {file}"))
        .map_err(at(LoadState::Unreadable))?;
    let actual = hex(&Sha256::digest(&bytes));
    if !actual.eq_ignore_ascii_case(sha) {
        return Err((
            LoadState::HashMismatch,
            anyhow!(
                "file changed since it was trusted (sha256 {actual}, trusted {sha}); review it in Mintfixed again"
            ),
        ));
    }
    // Refuse anything that does not implement the load API before Windows maps it (and so before
    // its DllMain runs).
    let exports = pe_export_names(&bytes)
        .context("not a valid x64 DLL")
        .map_err(at(LoadState::InvalidImage))?;
    for required in ["mint_mod_api_version", "mint_mod_load"] {
        if !exports.iter().any(|e| e == required) {
            return Err((
                LoadState::InvalidImage,
                anyhow!("does not export {required}: not a Mintfixed native mod"),
            ));
        }
    }
    drop(bytes);

    warn!(
        "native mod {file}: loading untrusted-by-MINT native code (sha256 {actual}) AT THE PLAYER'S OWN RISK"
    );
    step(LoadState::Mapping);
    // Its imports resolve from System32 and the game's own folder only: never from the storage
    // folder, the working directory or PATH, none of which MINT hashed.
    let module = unsafe {
        LoadLibraryExW(
            &HSTRING::from(path.as_os_str()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        )
    }
    .with_context(|| format!("LoadLibrary {file}"))
    .map_err(at(LoadState::MapFailed))?;
    drop(held);
    // From here the DLL is mapped and its DllMain has run, whatever happens next.
    let proc = |name: &CStr| unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) };
    let version: unsafe extern "C" fn() -> u32 = unsafe {
        std::mem::transmute(
            proc(c"mint_mod_api_version")
                .context("no mint_mod_api_version")
                .map_err(at(LoadState::MapFailed))?,
        )
    };
    let load: unsafe extern "C" fn(*const MintApi, *const MintMod) -> i32 = unsafe {
        std::mem::transmute(
            proc(c"mint_mod_load")
                .context("no mint_mod_load")
                .map_err(at(LoadState::MapFailed))?,
        )
    };
    let unload: Option<unsafe extern "C" fn()> =
        proc(c"mint_mod_unload").map(|f| unsafe { std::mem::transmute(f) });

    let wanted = unsafe { version() };
    if wanted != API_VERSION {
        // ponytail: the DLL stays mapped (its DllMain already ran); unloading it could pull code
        // out from under anything it started.
        return Err((
            LoadState::VersionMismatch,
            anyhow!("built for native API v{wanted}, this Mintfixed provides v{API_VERSION}"),
        ));
    }

    let mint_mod: ModRef = Box::leak(Box::new(MintMod {
        name_c: CString::new(name.clone()).unwrap_or_default(),
        // Shared by every installation: `<data_dir>/native_mods/data/<mod>/`.
        data_dir: dir.parent().unwrap_or(dir).join(DATA_DIR).join(&name),
        data_dir_c: OnceLock::new(),
        name,
    }));
    step(LoadState::Initializing);
    let status = unsafe { load(&API, mint_mod) };
    if status != 0 {
        return Err((
            LoadState::InitFailed,
            anyhow!("mint_mod_load returned {status}"),
        ));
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
    use mint_lib::native_manifest::{Entry, PREFIX};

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
    fn the_pointer_must_name_this_installations_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("Win64");
        let storage = tmp.path().join("native_mods").join("0123456789abcdef");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&storage).unwrap();
        assert_eq!(
            resolve_storage(&bin),
            Ok(None),
            "no pointer: no native mods"
        );
        let pointer = |storage: &Path| {
            let b = manifest::Bootstrap {
                install_id: "0123456789abcdef".into(),
                storage: storage.display().to_string(),
            };
            std::fs::write(bin.join(BOOTSTRAP), manifest::render_bootstrap(&b)).unwrap();
        };
        pointer(&storage);
        assert!(
            resolve_storage(&bin).is_err(),
            "no install id in the storage"
        );
        std::fs::write(storage.join(INSTALL_ID), "fedcba9876543210\n").unwrap();
        assert!(
            resolve_storage(&bin).is_err(),
            "another installation's storage"
        );
        std::fs::write(storage.join(INSTALL_ID), "0123456789abcdef\n").unwrap();
        assert!(resolve_storage(&bin).is_err(), "no game folder recorded");
        // Ids that agree are not enough: the storage must serve the folder the game runs from.
        let other = tmp.path().join("OtherGame").join("Win64");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(storage.join(GAME), format!("{}\n", other.display())).unwrap();
        assert!(resolve_storage(&bin).is_err(), "set up for another game");
        std::fs::copy(bin.join(BOOTSTRAP), other.join(BOOTSTRAP)).unwrap();
        std::fs::write(storage.join(GAME), format!("{}\n", bin.display())).unwrap();
        assert!(
            resolve_storage(&other).is_err(),
            "a pointer copied into another game"
        );
        // Another spelling of the same folder is the same folder.
        let upper = bin.display().to_string().to_uppercase();
        std::fs::write(storage.join(GAME), format!("{upper}\n")).unwrap();
        assert_eq!(resolve_storage(&bin), Ok(Some(storage.clone())));
        pointer(&tmp.path().join("moved-away"));
        assert!(resolve_storage(&bin).is_err(), "never a fallback");
        std::fs::write(bin.join(BOOTSTRAP), "garbage").unwrap();
        assert!(resolve_storage(&bin).is_err());
        // Not Wine here: a Linux path cannot be resolved, so nothing loads.
        assert!(game_path("/home/me/.local/share/mint/native_mods/x").is_err());
    }

    #[test]
    fn loader_runs_only_valid_unchanged_dlls_and_reports_each_outcome() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("native_mods").join("0123456789abcdef");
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

        let run = || {
            let mut status = Status {
                path: Some(dir.join(STATUS)),
                session: Session {
                    pid: 7,
                    started_unix_ms: 1,
                },
                rows: Vec::new(),
            };
            load_dir(&dir, &mut status);
            let text = std::fs::read_to_string(dir.join(STATUS)).unwrap();
            let (session, rows) = manifest::parse_status(&text).unwrap();
            assert_eq!(session.pid, 7);
            assert_eq!(rows, status.rows, "the file holds the final state");
            rows
        };
        let rows = run();
        let row = |name: &str| {
            rows.iter()
                .find(|r| r.name == format!("{PREFIX}{name}.dll"))
                .unwrap()
                .clone()
        };
        assert_eq!(row("valid").state, LoadState::Loaded);
        let no_load = row("no_load");
        assert_eq!(no_load.state, LoadState::InvalidImage);
        assert!(no_load.detail.contains("does not export mint_mod_load"));
        let bad_version = row("bad_version");
        assert_eq!(bad_version.state, LoadState::VersionMismatch);
        assert!(bad_version.state.code_may_have_run());
        assert!(bad_version.detail.contains("built for native API v99"));
        let fail_init = row("fail_init");
        assert_eq!(fail_init.state, LoadState::InitFailed);
        assert!(fail_init.detail.contains("mint_mod_load returned 7"));
        let changed = row("changed");
        assert_eq!(changed.state, LoadState::HashMismatch);
        assert!(!changed.state.code_may_have_run());
        let tmp_path = tmp.path().display().to_string();
        assert!(
            rows.iter().all(|r| !r.detail.contains(&tmp_path)),
            "{rows:?}"
        );

        // A manifest that does not validate loads nothing at all.
        let mut text = manifest::render(&entries);
        text.push_str("garbage\n");
        std::fs::write(dir.join(MANIFEST), text).unwrap();
        let rows = run();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, LoadState::Refused);
        std::fs::write(dir.join(MANIFEST), "garbage").unwrap();
        assert_eq!(run().len(), 1);
        // No allowlist: the previous session's rows are replaced by none.
        std::fs::remove_file(dir.join(MANIFEST)).unwrap();
        assert!(run().is_empty());
    }
}
