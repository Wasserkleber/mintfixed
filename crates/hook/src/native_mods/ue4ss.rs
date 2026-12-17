//! Loads the UE4SS background library (`docs/ue4ss_library.md`), after the native mods, from the
//! same `WinMain` detour and under the same pointer.
//!
//! `mint_ue4ss.txt` in the storage folder names one generation folder and lists every file in it
//! with its SHA-256 (`mint_lib::ue4ss_manifest`, the integrator's own parser). Nothing loads
//! unless the manifest parses whole and the folder holds exactly those files with those hashes.
//! UE4SS then loads the mods under its own `Mods/` itself, from the files that were just verified.
//!
//! The integrator publishes the manifest before the pointer and removes both first on every
//! install, so a missing pointer means this module is never reached (see `load_all`).
//!
//! What this cannot do: a UE4SS mod runs inside UE4SS, not inside this loader. A mod that fails
//! to start is invisible here; only the runtime's own outcome is recorded, as the `UE4SS` row of
//! `mint_load_status.txt`. UE4SS keeps its own log (`UE4SS.log`) in the generation folder.
use std::{fs::File, io::Read, os::windows::fs::OpenOptionsExt, path::Path, sync::Mutex};

use anyhow::{Context, anyhow};
use mint_lib::native_manifest::{LoadState, StatusRow};
use mint_lib::ue4ss_manifest::{self as manifest, MANIFEST, Manifest, RUNTIME_DLL};
use sha2::{Digest, Sha256};
use tracing::{error, info, warn};
use windows::{
    Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    },
    core::HSTRING,
};

use super::Status;

/// The row's name in `mint_load_status.txt`.
const ROW: &str = "UE4SS";

/// The listed files, held open for the whole session with writers denied (`FILE_SHARE_READ`), so
/// what was hashed cannot change while UE4SS loads the mods from it. Never released.
static HELD: Mutex<Vec<File>> = Mutex::new(Vec::new());

type LoadError = (LoadState, anyhow::Error);

pub(super) fn load(dir: &Path, status: &mut Status) {
    let text = match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return, // no UE4SS this install
        Err(e) => return refuse(status, format!("cannot read {MANIFEST}: {e}")),
    };
    let m = match manifest::parse(&text) {
        Ok(m) => m,
        Err(e) => {
            return refuse(
                status,
                format!("{MANIFEST} is invalid ({e}); run Install in Mintfixed"),
            );
        }
    };
    let Some(runtime) = m.files.iter().find(|f| f.path == RUNTIME_DLL) else {
        return refuse(status, format!("{MANIFEST} lists no {RUNTIME_DLL}"));
    };
    status.rows.push(StatusRow {
        name: ROW.into(),
        sha256: runtime.sha256.clone(),
        state: LoadState::Pending,
        detail: String::new(),
    });
    let index = status.rows.len() - 1;
    status.flush();
    let mods = m
        .files
        .iter()
        .filter(|f| f.kind == manifest::Kind::Mod)
        .count();
    warn!("################################################################################");
    warn!("## UE4SS: the runtime and {mods} mod(s) the player chose to trust are about to run.");
    warn!("## UE4SS mods are arbitrary code with the player's full rights; MINT does not");
    warn!("## sandbox or review them. A crash after this point may be caused by one of them.");
    warn!("################################################################################");
    crate::startup_checkpoint(&format!("UE4SS: loading the runtime and {mods} mod(s)"));
    match load_runtime(dir, &m, &mut |state| {
        status.set(index, state, String::new())
    }) {
        Ok(()) => status.set(index, LoadState::Loaded, String::new()),
        Err((state, err)) => {
            error!("UE4SS: {}: {err:#}", state.token());
            status.set(index, state, format!("{err:#}"));
        }
    }
}

fn refuse(status: &mut Status, why: String) {
    error!("UE4SS: NOT loaded: {why}");
    crate::startup_checkpoint(&format!("UE4SS: not loaded: {why}"));
    status.rows.push(StatusRow {
        name: ROW.into(),
        sha256: String::new(),
        state: LoadState::Refused,
        detail: why,
    });
    status.flush();
}

fn load_runtime(
    dir: &Path,
    m: &Manifest,
    step: &mut dyn FnMut(LoadState),
) -> Result<(), LoadError> {
    let at = |state: LoadState| move |e: anyhow::Error| (state, e);
    // `m.root` passed `parse`: one `ue4ss-<digits>` folder name inside the storage folder.
    let root = dir.join(&m.root);

    // Hold every listed file before checking any of them: a file that cannot be written cannot
    // change between the check and UE4SS reading it.
    let mut held = Vec::with_capacity(m.files.len());
    for f in &m.files {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(root.join(&f.path))
            .with_context(|| format!("open {}", f.path))
            .map_err(at(LoadState::Unreadable))?;
        held.push(file);
    }
    manifest::verify_tree(&root, m, &|p| sha256_path(p))
        .map_err(|e| anyhow!(e))
        .map_err(at(LoadState::HashMismatch))?;

    step(LoadState::Mapping);
    // The generation folder was verified whole, so it is also where UE4SS's own imports may come
    // from, next to System32 and the game's folder; never PATH or the working directory.
    let path = root.join(RUNTIME_DLL);
    unsafe {
        LoadLibraryExW(
            &HSTRING::from(path.as_os_str()),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
                | LOAD_LIBRARY_SEARCH_SYSTEM32
                | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        )
    }
    .with_context(|| format!("LoadLibrary {RUNTIME_DLL}"))
    .map_err(at(LoadState::MapFailed))?;
    // Mapped; UE4SS initializes itself on its own thread and loads its mods from the held files.
    HELD.lock().unwrap_or_else(|e| e.into_inner()).extend(held);
    info!("UE4SS: runtime mapped from {}", m.root);
    Ok(())
}

fn sha256_path(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(super::hex(&hasher.finalize()))
}
