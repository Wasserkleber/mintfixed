#![allow(clippy::missing_transmute_annotations)]

//! The native (DLL) mod loader. Integration copies each DLL the user trusted into
//! `Binaries/Win64/mint_native/` and lists it, with its SHA-256, in `mint_installed.txt`. The
//! `WinMain` detour calls `load_all` before the engine starts; each mod gets the `MintApi` table
//! (`native/mint_native_mod.h`, which must stay in step with the struct below).
//!
//! Every native mod is arbitrary code with the player's full rights. This loader only makes sure a
//! DLL is the one the player trusted and implements the API; it cannot make it safe.
use std::{
    ffi::{CStr, CString, c_char, c_void},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use tracing::{debug, error, info, warn};
use windows::{
    Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    },
    core::{HSTRING, PCSTR},
};

use crate::{globals, ue};

pub const API_VERSION: u32 = 1;
const DIR: &str = "mint_native";
const MANIFEST: &str = "mint_installed.txt";
/// Integration installs each DLL as `mintmod_<name>.dll` so it can never take the name of a
/// system or engine module. Must match `PREFIX` in the integrator's `src/native_mods.rs`.
const PREFIX: &str = "mintmod_";

type TickFn = unsafe extern "C" fn(*mut c_void, f32);
type TaskFn = unsafe extern "C" fn(*mut c_void);
type ExecFn = unsafe extern "system" fn(*mut ue::UObject, *mut ue::kismet::FFrame, *mut c_void);

/// Mirrors `MintApi` in `native/mint_native_mod.h`. Append only.
#[repr(C)]
pub struct MintApi {
    size: u32,
    version: u32,
    log: unsafe extern "C" fn(*const MintMod, i32, *const c_char),
    mod_name: unsafe extern "C" fn(*const MintMod) -> *const c_char,
    data_dir: unsafe extern "C" fn(*const MintMod) -> *const c_char,
    add_tick: unsafe extern "C" fn(*const MintMod, Option<TickFn>, *mut c_void) -> i32,
    run_on_game_thread: unsafe extern "C" fn(*const MintMod, Option<TaskFn>, *mut c_void) -> i32,
    hook_ufunction: unsafe extern "C" fn(
        *const MintMod,
        *const c_char,
        Option<ExecFn>,
        *mut Option<ExecFn>,
    ) -> i32,
    frame_step: unsafe extern "C" fn(*mut ue::kismet::FFrame, *mut c_void) -> *const c_void,
    frame_finish: unsafe extern "C" fn(*mut ue::kismet::FFrame),
    find_object: unsafe extern "C" fn(*const c_char) -> *mut ue::UObject,
    object_class: unsafe extern "C" fn(*const ue::UObject) -> *const ue::UClass,
    object_path: unsafe extern "C" fn(*const ue::UObject, *mut c_char, u32) -> i32,
    find_property: unsafe extern "C" fn(*const ue::UStruct, *const c_char) -> i32,
}

static API: MintApi = MintApi {
    size: size_of::<MintApi>() as u32,
    version: API_VERSION,
    log: api_log,
    mod_name: api_mod_name,
    data_dir: api_data_dir,
    add_tick: api_add_tick,
    run_on_game_thread: api_run_on_game_thread,
    hook_ufunction: api_hook_ufunction,
    frame_step: api_frame_step,
    frame_finish: api_frame_finish,
    find_object: api_find_object,
    object_class: api_object_class,
    object_path: api_object_path,
    find_property: api_find_property,
};

/// The `MintMod*` handed to a mod. Leaked: it lives until the process exits.
pub struct MintMod {
    name: String,
    name_c: CString,
    data_dir: PathBuf,
    data_dir_c: OnceLock<CString>,
    /// Its load failed: whatever it registered is dropped and further registrations refused.
    failed: AtomicBool,
}

type ModRef = &'static MintMod;

struct UfnHook {
    owner: ModRef,
    path: String,
    detour: ExecFn,
    original: usize, // *mut Option<ExecFn>, may be 0
}

static LOADED: Mutex<Vec<(ModRef, Option<unsafe extern "C" fn()>)>> = Mutex::new(Vec::new());
static TICKS: Mutex<Vec<(ModRef, TickFn, usize)>> = Mutex::new(Vec::new());
static TASKS: Mutex<Vec<(ModRef, TaskFn, usize)>> = Mutex::new(Vec::new());
static UFN_HOOKS: Mutex<Vec<UfnHook>> = Mutex::new(Vec::new());
/// Set at the first engine tick: from then on objects can be looked up.
static ENGINE_RUNNING: AtomicBool = AtomicBool::new(false);
/// Set once a UFunction has been bound: from then on a hook must be applied at registration,
/// because the function it names may already be bound and will not bind again.
static BIND_SEEN: AtomicBool = AtomicBool::new(false);
/// The UGameEngine::Tick detour is installed, so tick callbacks and tasks will run.
static TICK_LIVE: AtomicBool = AtomicBool::new(false);

retour::static_detour! {
    static GameEngineTick: unsafe extern "system" fn(*mut c_void, f32, bool);
}

fn manifest_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(DIR))
}

/// Load every DLL in the manifest. Runs in the `WinMain` detour: on the main thread, outside the
/// loader lock, before the engine starts. A failing mod is logged and skipped; it never stops the
/// game from starting.
pub fn load_all() {
    let Some(dir) = manifest_dir() else { return };
    let manifest = match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            error!(
                "native mods: cannot read {}: {e}",
                dir.join(MANIFEST).display()
            );
            return;
        }
    };
    // `sha256 \t installed name \t source path`; the source is only for the integrator.
    let entries: Vec<_> = manifest
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            Some((fields.next()?, fields.next()?))
        })
        .collect();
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

    if let Ok(native) = &globals().resolution.native {
        let tick = native.engine_tick.0;
        let hooked = unsafe {
            GameEngineTick
                .initialize(std::mem::transmute(tick), tick_detour)
                .and_then(|d| d.enable())
        };
        match hooked {
            Ok(()) => TICK_LIVE.store(true, Ordering::SeqCst),
            Err(e) => error!(
                "native mods: cannot hook UGameEngine::Tick ({e}); add_tick and run_on_game_thread will refuse"
            ),
        }
    } else {
        error!(
            "native mods: engine tick / object lookup not found in this game build; tick, tasks and find_object are unavailable"
        );
    }

    for (sha, file) in entries {
        crate::startup_checkpoint(&format!("Native mod {file}: load BEGIN"));
        match load_one(&dir, file, sha) {
            Ok(()) => crate::startup_checkpoint(&format!("Native mod {file}: loaded")),
            Err(e) => {
                error!("native mod {file}: NOT loaded: {e:#}");
                crate::startup_checkpoint(&format!("Native mod {file}: NOT loaded: {e:#}"));
            }
        }
    }
}

/// One plain `*.dll` file name, so `dir.join(name)` stays inside `dir` (no separators, no
/// drive prefix such as `C:evil.dll`, no `..`).
fn is_safe_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(n)) if n == name)
        && parts.next().is_none()
        && !name.contains(':')
        && name.to_ascii_lowercase().ends_with(".dll")
}

fn load_one(dir: &Path, file: &str, sha: &str) -> Result<()> {
    if !is_safe_name(file) {
        bail!("bad manifest entry");
    }
    let path = dir.join(file);
    // Hold the file open, denying writers, from the hash check until Windows has mapped it, so the
    // image that runs is the one that was hashed.
    let mut held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes)
        .with_context(|| format!("read {}", path.display()))?;
    let actual = hex(&Sha256::digest(&bytes));
    if !actual.eq_ignore_ascii_case(sha) {
        bail!(
            "file changed since it was trusted (sha256 {actual}, trusted {sha}); review it in MINT again"
        );
    }
    // Refuse anything that does not implement the load API before Windows runs a byte of it.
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
    .with_context(|| format!("LoadLibrary {}", path.display()))?;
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
    let name = stem.strip_prefix(PREFIX).unwrap_or(stem).to_string();
    let mint_mod: ModRef = Box::leak(Box::new(MintMod {
        name_c: CString::new(name.clone()).unwrap_or_default(),
        data_dir: dir.join(&name),
        data_dir_c: OnceLock::new(),
        name,
        failed: AtomicBool::new(false),
    }));
    let status = unsafe { load(&API, mint_mod) };
    if status != 0 {
        mint_mod.failed.store(true, Ordering::SeqCst);
        drop_registrations(mint_mod);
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

fn drop_registrations(m: ModRef) {
    let same = |o: &ModRef| std::ptr::eq(*o, m);
    TICKS.lock().unwrap().retain(|(o, ..)| !same(o));
    TASKS.lock().unwrap().retain(|(o, ..)| !same(o));
    UFN_HOOKS.lock().unwrap().retain(|h| !same(&h.owner));
}

fn tick_detour(engine: *mut c_void, delta: f32, idle: bool) {
    unsafe { GameEngineTick.call(engine, delta, idle) };
    ENGINE_RUNNING.store(true, Ordering::Release);
    // Copy out first: a callback may queue more work, which takes the same lock.
    let tasks = std::mem::take(&mut *TASKS.lock().unwrap());
    for (_, f, user) in tasks {
        unsafe { f(user as *mut c_void) };
    }
    let ticks = TICKS.lock().unwrap().clone();
    for (_, f, user) in ticks {
        unsafe { f(user as *mut c_void, delta) };
    }
}

/// Called from the UFunction-bind detour for every function the engine binds, after MINT's own
/// hook (if any) is in place, so a mod hooking the same function chains to it.
pub fn on_bind(function: &mut ue::UFunction, path: &str) {
    BIND_SEEN.store(true, Ordering::Release);
    let hooks = UFN_HOOKS.lock().unwrap();
    for hook in hooks.iter().filter(|h| h.path == path) {
        apply(function, hook);
    }
}

/// Points `function` at the hook's detour. False (and logged) for a Blueprint function.
fn apply(function: &mut ue::UFunction, hook: &UfnHook) -> bool {
    if !function
        .function_flags
        .contains(ue::EFunctionFlags::FUNC_Native)
    {
        error!(
            "native mod {}: {} is a Blueprint function; only native UFunctions can be hooked",
            hook.owner.name, hook.path
        );
        return false;
    }
    // A function bound twice must not end up calling itself as its own original.
    if function.func as usize == hook.detour as usize {
        return true;
    }
    if hook.original != 0 {
        unsafe { *(hook.original as *mut Option<ExecFn>) = Some(function.func) };
    }
    function.func = hook.detour;
    info!("native mod {}: hooked {}", hook.owner.name, hook.path);
    true
}

/// Is `obj` a UFunction (or a subclass such as UDelegateFunction)?
fn is_function(obj: &ue::UObject) -> bool {
    let mut class = obj.uobject_base_utility.uobject_base.class_private as *const ue::UStruct;
    while let Some(c) = unsafe { class.as_ref() } {
        let path = c
            .ufield
            .uobject
            .uobject_base_utility
            .uobject_base
            .get_path_name(None);
        if path == "/Script/CoreUObject.Function" {
            return true;
        }
        class = c.super_struct;
    }
    false
}

unsafe fn cstr<'a>(s: *const c_char) -> Option<&'a str> {
    if s.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(s) }.to_str().ok()
}

fn usable(m: *const MintMod) -> Option<ModRef> {
    let m = unsafe { m.as_ref()? };
    (!m.failed.load(Ordering::SeqCst)).then_some(m)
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

unsafe extern "C" fn api_add_tick(m: *const MintMod, f: Option<TickFn>, user: *mut c_void) -> i32 {
    let (Some(m), Some(f)) = (usable(m), f) else {
        return 0;
    };
    if !TICK_LIVE.load(Ordering::SeqCst) {
        return 0;
    }
    TICKS.lock().unwrap().push((m, f, user as usize));
    1
}

unsafe extern "C" fn api_run_on_game_thread(
    m: *const MintMod,
    f: Option<TaskFn>,
    user: *mut c_void,
) -> i32 {
    let (Some(m), Some(f)) = (usable(m), f) else {
        return 0;
    };
    if !TICK_LIVE.load(Ordering::SeqCst) {
        return 0;
    }
    TASKS.lock().unwrap().push((m, f, user as usize));
    1
}

unsafe extern "C" fn api_hook_ufunction(
    m: *const MintMod,
    path: *const c_char,
    detour: Option<ExecFn>,
    original: *mut Option<ExecFn>,
) -> i32 {
    let (Some(m), Some(path), Some(detour)) = (usable(m), unsafe { cstr(path) }, detour) else {
        return 0;
    };
    let hook = UfnHook {
        owner: m,
        path: path.to_string(),
        detour,
        original: original as usize,
    };
    // Binding has begun, so the function may already be bound: apply now. Otherwise (or if it
    // is not loaded yet) the bind detour applies it when it binds.
    if ENGINE_RUNNING.load(Ordering::Acquire) || BIND_SEEN.load(Ordering::Acquire) {
        let obj = find(path);
        if let Some(o) = unsafe { obj.as_ref() } {
            if !is_function(o) {
                error!("native mod {}: {path} is not a UFunction", m.name);
                return 0;
            }
            if !apply(unsafe { &mut *(obj as *mut ue::UFunction) }, &hook) {
                return 0;
            }
        }
    }
    UFN_HOOKS.lock().unwrap().push(hook);
    1
}

unsafe extern "C" fn api_frame_step(
    stack: *mut ue::kismet::FFrame,
    out: *mut c_void,
) -> *const c_void {
    let Some(stack) = (unsafe { stack.as_mut() }) else {
        return std::ptr::null();
    };
    stack.most_recent_property_address = std::ptr::null();
    unsafe {
        if stack.code.is_null() {
            // Called through ProcessEvent: parameters sit in Locals, walked by property chain.
            let cur = stack.property_chain_for_compiled_in;
            if cur.is_null() {
                return std::ptr::null();
            }
            stack.property_chain_for_compiled_in = (*cur).next;
            // StepExplicitProperty copies into `out` without checking it, except for out/ref
            // parameters, which it only locates. With no `out`, locate a by-value one here.
            let flags = *((cur as *const u8).add(FPROPERTY_FLAGS) as *const u64);
            if out.is_null() && flags & CPF_OUT_PARM == 0 {
                let offset = *((cur as *const u8).add(FPROPERTY_OFFSET) as *const i32);
                stack.most_recent_property_address =
                    stack.locals.cast::<u8>().add(offset as usize).cast();
                return stack.most_recent_property_address;
            }
            (globals().fframe_step_explicit_property())(stack, out, cur as *const ue::FProperty);
        } else if out.is_null() {
            // Bytecode: literal and expression arguments write through the result pointer without
            // checking it. The header forbids a NULL `out`; a scratch slot keeps the VM in step
            // instead of crashing. ponytail: 4 KiB covers any parameter type DRG passes by value.
            error!(
                "native mod: frame_step called with NULL out from Blueprint; pass storage for the parameter"
            );
            let mut scratch = [0u128; 256];
            (globals().fframe_step())(stack, stack.object, scratch.as_mut_ptr().cast());
        } else {
            (globals().fframe_step())(stack, stack.object, out);
        }
    }
    stack.most_recent_property_address
}

unsafe extern "C" fn api_frame_finish(stack: *mut ue::kismet::FFrame) {
    if let Some(stack) = unsafe { stack.as_mut() }
        && !stack.code.is_null()
    {
        stack.code = unsafe { stack.code.add(1) };
    }
}

unsafe extern "C" fn api_find_object(path: *const c_char) -> *mut ue::UObject {
    match unsafe { cstr(path) } {
        Some(path) if ENGINE_RUNNING.load(Ordering::Acquire) => find(path),
        _ => std::ptr::null_mut(),
    }
}

type StaticFindObjectFast = unsafe extern "system" fn(
    *const ue::UClass,
    *const ue::UObject,
    ue::FName,
    bool,
    bool,
    u32,
    u32,
) -> *mut ue::UObject;

/// "/Script/FSD.PlayerCharacter" → package "/Script/FSD", then each `.`/`:` segment inside it.
fn find(path: &str) -> *mut ue::UObject {
    let Ok(native) = &globals().resolution.native else {
        return std::ptr::null_mut();
    };
    let sfof: StaticFindObjectFast = unsafe { std::mem::transmute(native.find_object.0) };
    let (package, rest) = path.split_once('.').unwrap_or((path, ""));
    let mut outer: *mut ue::UObject = std::ptr::null_mut();
    for segment in std::iter::once(package).chain(rest.split(['.', ':']).filter(|s| !s.is_empty()))
    {
        let name = ue::FName::find(&ue::FString::from(segment));
        if name == ue::FName::default() {
            return std::ptr::null_mut(); // Never interned, so nothing has this name.
        }
        outer = unsafe { sfof(std::ptr::null(), outer, name, false, false, 0, 0) };
        if outer.is_null() {
            return outer;
        }
    }
    outer
}

unsafe extern "C" fn api_object_class(obj: *const ue::UObject) -> *const ue::UClass {
    unsafe { obj.as_ref() }.map_or(std::ptr::null(), |o| {
        o.uobject_base_utility.uobject_base.class_private
    })
}

unsafe extern "C" fn api_object_path(obj: *const ue::UObject, buf: *mut c_char, len: u32) -> i32 {
    let Some(obj) = (unsafe { obj.as_ref() }) else {
        if !buf.is_null() && len > 0 {
            unsafe { *buf = 0 };
        }
        return -1;
    };
    let path = obj.uobject_base_utility.uobject_base.get_path_name(None);
    if !buf.is_null() && len > 0 {
        // Cut on a character boundary so the buffer stays valid UTF-8.
        let mut n = path.len().min(len as usize - 1);
        while !path.is_char_boundary(n) {
            n -= 1;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(path.as_ptr(), buf.cast(), n);
            *buf.add(n) = 0;
        }
    }
    path.len() as i32
}

/// FProperty::Offset_Internal in UE4.27 (after FField's 0x38 bytes, ArrayDim, ElementSize,
/// PropertyFlags, RepIndex, BlueprintReplicationCondition).
const FPROPERTY_OFFSET: usize = 0x4C;
/// FProperty::PropertyFlags (u64) and its CPF_OutParm bit.
const FPROPERTY_FLAGS: usize = 0x40;
const CPF_OUT_PARM: u64 = 0x100;

unsafe extern "C" fn api_find_property(st: *const ue::UStruct, name: *const c_char) -> i32 {
    let Some(name) = (unsafe { cstr(name) }) else {
        return -1;
    };
    let mut st = st;
    while let Some(s) = unsafe { st.as_ref() } {
        let mut field = s.child_properties;
        while let Some(f) = unsafe { field.as_ref() } {
            if f.name_private.to_string().eq_ignore_ascii_case(name) {
                return unsafe { *((field as *const u8).add(FPROPERTY_OFFSET) as *const i32) };
            }
            field = f.next;
        }
        st = s.super_struct;
    }
    -1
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
