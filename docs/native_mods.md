# Native (DLL) mods

> ## ⚠ A NATIVE MOD IS ARBITRARY CODE WITH YOUR FULL USER RIGHTS ⚠
>
> A `.dll` mod is not a pak. Nothing sandboxes it, nothing reviews it, and mod.io's approval does not
> cover it. Once DRG loads it, it can read, change, upload or delete anything your Windows account can:
> your files, your browser's saved logins, your Steam session. It can install other software. It can
> crash the game or corrupt saves. **Only enable a DLL you built yourself or got from someone you
> trust as much as any program you run.** MINT's checks only make sure a DLL implements the
> load API below; they say nothing about whether it is safe. You use native mods at your own risk.

This document is the design of mintfixed's native mod support and the guide for writing one. The
C header is [`native/mint_native_mod.h`](../native/mint_native_mod.h); a minimal mod is
[`native/example/`](../native/example/).

## What MINT does and does not do

MINT does not inject arbitrary DLLs or let them start threads from `DllMain`. A native mod is a DLL
that **exports a defined, versioned entry point**. The hook (`x3daudio1_7.dll`, which MINT already
installs) loads it at one defined point in the game's start, checks the API version, and hands it a
table of services. A DLL that does not export the entry points is never loaded.

Windows still runs a DLL's `DllMain` when it is loaded; no loader can prevent that. A native mod's
`DllMain` should do nothing, and MINT loads mods outside the loader lock (from the game's `WinMain`,
not from the hook's own `DllMain`) so that the defined entry point is the place to start work.

## Lifecycle

1. **Adding.** A profile entry whose local path ends in `.dll` is a native mod. It starts
   **untrusted**: the mod list marks it in red, and integration skips it.
2. **Opt-in, per mod.** The user opens the review dialog (it opens on its own when a DLL is added,
   or from the red badge), reads the warning, ticks the acknowledgement and clicks *Trust*. MINT
   records the file's path **and SHA-256**. If the file changes, its hash no longer matches and the
   mod is untrusted again until reviewed again.
3. **Before every install** with a trusted native mod enabled, MINT shows a second warning listing
   each DLL and asks to continue.
4. **Integration** copies each trusted, enabled DLL into `FSD/Binaries/Win64/mint_native/` and
   writes `mint_installed.txt`: one `sha256<TAB>file name` line per DLL, in load order. Untrusted
   DLLs are skipped with a warning in the install report. A DLL that is no longer enabled is
   removed; files MINT did not place are never touched. Uninstall removes MINT's copies. Native mods
   are listed in the server-list mod string (as Sandbox), so the lobby is tagged `[MODDED]` and other
   players can see them.
5. **Game start.** In the `WinMain` detour, before the engine starts, the hook reads the manifest
   and for each line:
   - logs a warning that it is about to run native code;
   - re-hashes the file and refuses it if the hash differs from the one trusted at integration;
   - parses the PE export table **from the file bytes** and refuses it unless it exports
     `mint_mod_api_version` and `mint_mod_load`;
   - `LoadLibraryExW`s it, calls `mint_mod_api_version()` and refuses a different major version;
   - calls `mint_mod_load(api, mod)`. A non-zero return marks it failed and drops what it registered.
6. **Running.** Services in the table below. Tick callbacks and queued tasks run on the game thread
   after each `UGameEngine::Tick`.
7. **Exit.** When `WinMain` returns, the hook calls each loaded mod's optional `mint_mod_unload()`.

### The expert switch

Settings → *Native mods* has a switch hidden behind three escalating warnings. It turns off the
pre-install warning and keeps a mod trusted when its hash changes (trust is then by path only).
The per-mod first opt-in, the red badge and the log warnings stay. It is off by default and meant
for people who rebuild their own DLL many times a day.

## ABI

Plain C, `extern "C"`, x64, `__cdecl` (the only x64 convention). Strings are UTF-8 and
NUL-terminated. Booleans are `int32_t` (0/1). The table is **versioned and append-only**:

- `MINT_NATIVE_API_VERSION` is the major version. A breaking change bumps it; the hook refuses a mod
  built for another major.
- `MintApi.size` is `sizeof(MintApi)` as the hook built it. New functions are only ever appended, so
  a mod built against a newer header checks `MINT_API_HAS(api, field)` before calling one the
  running MINT may not have.

Exports a mod provides:

| Export | Required | |
|---|---|---|
| `uint32_t mint_mod_api_version(void)` | yes | return `MINT_NATIVE_API_VERSION` |
| `int32_t mint_mod_load(const MintApi*, MintMod*)` | yes | 0 = success. Keep both pointers; they live until exit. |
| `void mint_mod_unload(void)` | no | called at game exit |

## Services (API v1)

Chosen from what drg-cpp-mods (ue-mods) offers that fits a mod loader and that the hook can do
without a game SDK: it already resolves the engine's FName, path-name, FFrame and UFunction-bind
functions with patternsleuth, so these cost two more resolvers (`UGameEngine::Tick`,
`StaticFindObjectFast`).

| Function | ue-mods equivalent | Notes |
|---|---|---|
| `log(mod, level, msg)` | `Log::info/warn/…` | into `mint_hook.log`, tagged with the mod's name |
| `mod_name(mod)`, `data_dir(mod)` | `AppPaths::SettingsDir` | per-mod config/data folder `mint_native/<dll stem>/`, created on first call, kept across reinstalls |
| `add_tick(mod, fn, user)` | `EnqueueEveryNTicks(1, …)` | game thread, after each engine tick |
| `run_on_game_thread(mod, fn, user)` | `EnqueueOnce` | any thread; runs once on the next tick |
| `hook_ufunction(mod, path, detour, &original)` | `GameHooks`/`EasyHook` on a UFunction | swaps a **native** UFunction's exec thunk; applies now if it is already bound, else when it binds |
| `frame_step(stack, out)`, `frame_finish(stack)` | `P_GET_*` / `P_FINISH` | read a hooked function's parameters |
| `find_object(path)` | `StaticFindObject` / `AssetLookup` | full path, `/Script/FSD.PlayerCharacter`, `/Game/X/Y.Y_C`, `Pkg.Outer:Sub` |
| `object_class(obj)`, `object_path(obj, buf, len)` | `GetDisplayName`, `ClassPrivate` | |
| `find_property(ustruct, name)` | `GetPropertyPtr` | byte offset of a property (inherited ones included) or -1; read/write is `(char*)obj + offset` |

Everything that touches UObjects is **game thread only** (inside a tick, a task or a hooked
function). `find_object` returns NULL before the engine has loaded the object; the first tick is the
earliest safe point.

### Hooking a UFunction

The detour has UE's native thunk signature `void(UObject* context, FFrame* stack, void* result)`.
Two patterns:

- **Wrap**: do something, call `original(context, stack, result)`, do something after. Do not read
  parameters: the original reads them.
- **Replace**: read every parameter with `frame_step` (in declaration order, return value excluded),
  write the return value through `result`, then `frame_finish(stack)`. Do not call `original`.

Only functions that are native after binding (`FUNC_Native`) can be hooked: C++ functions of the
game and engine. Blueprint functions are refused with a log line, because the Kismet VM calls them
without going through the exec thunk.

## Not in v1 (proposed next)

- Console commands (`IConsoleManager::RegisterConsoleCommand`; needs its vtable layout).
- ProcessEvent hook (see every call, not only natives), and calling a UFunction by name.
- Iterating GUObjectArray (`GObjectsOf<T>`) and checked casts / `IsA`.
- Reading/writing properties by path (`ObjView::ReadPath`) rather than by offset.
- Loading mods from mod.io or HTTP. v1 takes local files only, so the trusted hash is of a file the
  user holds.

## Source map

| Part | Where |
|---|---|
| `.dll` detection, trust check, sync into the game | `src/native_mods.rs` |
| Trust records, expert switch | `src/state/config.rs` (`native_mods_trusted`, `native_mods_expert`) |
| Review dialog, pre-install warning, red badge, settings switch | `src/gui/native_mods.rs` |
| Loader and services | `hook/src/native_mods.rs` |
| Header, example | `native/` |
