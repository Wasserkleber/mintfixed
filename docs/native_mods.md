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

MINT does not inject arbitrary DLLs. A native mod is a DLL that **exports a defined, versioned entry
point**. The hook (`x3daudio1_7.dll`, which MINT already installs) loads it at one defined point in
the game's start, checks the API version, and hands it a small table: logging, its name and a data
folder. A DLL that does not
export the entry points is never loaded: that is checked from the file's bytes, before Windows maps
it.

Nothing can stop what a loaded DLL does. Windows runs its `DllMain` the moment it is mapped, before
MINT can ask its API version, and that `DllMain` can start threads or do anything else; a mod
refused for its version has already run that much and stays mapped. MINT loads mods outside the
loader lock (from the game's `WinMain`, not from the hook's own `DllMain`) so that a well-behaved
mod's `DllMain` does nothing and the defined entry point is where it starts work.

## Lifecycle

1. **Adding.** A profile entry whose local path ends in `.dll` is a native mod. It starts
   **untrusted**: the mod list marks it in red, and integration skips it.
2. **Opt-in, per mod.** The user opens the review dialog (it opens on its own when a DLL is added,
   or from the red badge), reads the warning, ticks the acknowledgement and clicks *Trust*. MINT
   records the file's path **and SHA-256**. If the file changes, its hash no longer matches and the
   mod is untrusted again until reviewed again.
3. **Before every install** with a trusted native mod enabled, MINT shows a second warning listing
   each DLL and asks to continue.
4. **Integration** copies each trusted, enabled DLL into `FSD/Binaries/Win64/mint_native/` as
   `mintmod_<name>.dll` (so it can never take the name of a system or engine DLL) and writes
   `mint_installed.txt`: one `sha256<TAB>installed name<TAB>source path` line per DLL, in load
   order. The DLLs are copied after `mods_P.pak` is written, so a failed pak build leaves the old
   DLL set with the old meta. Untrusted DLLs are skipped with a warning in the install report. A DLL
   that is no longer enabled is removed; files MINT did not place are never touched (a manifest name
   that is not a plain file name is ignored). Uninstall removes MINT's copies. Native mods are listed
   in the server-list mod string (as Sandbox), so the lobby is tagged `[MODDED]` and other players
   can see them. The installed DLL set and the trust records are part of the install fingerprint, so
   a change to either marks the install out of date.
5. **Revoking.** *Don't trust it*, *Revoke all* and turning the expert switch off remove the
   affected DLLs from the game folder at once, and the install shows as out of date. A running
   game keeps running a DLL it has already loaded (its copy is renamed `.revoked` and deleted at the
   next install) until DRG is restarted.
6. **Game start.** In the `WinMain` detour, before the engine starts, the hook reads the manifest
   and for each line:
   - logs a warning that it is about to run native code;
   - opens the file denying writers and keeps it open until it is mapped, so the bytes hashed are
     the bytes loaded;
   - re-hashes the file and refuses it if the hash differs from the one trusted at integration;
   - parses the PE export table **from the file bytes** and refuses it unless it exports
     `mint_mod_api_version` and `mint_mod_load`;
   - `LoadLibraryExW`s it with its imports resolved from System32 and the game's folder only (not
     `mint_native/`, the working directory or `PATH`, which nobody hashed): link the CRT statically
     (`/MT`) and ship one DLL. `DllMain` runs here;
   - calls `mint_mod_api_version()` and, for a different major version, stops: `mint_mod_load` is
     not called, but the DLL stays mapped;
   - calls `mint_mod_load(api, mod)`. A non-zero return is logged and the mod is not unloaded at
   exit; the DLL stays mapped.
7. **Exit.** When `WinMain` returns, the hook calls each loaded mod's optional `mint_mod_unload()`.

### The expert switch

Settings → *Native mods* has a switch hidden behind three escalating warnings. It turns off the
pre-install warning and keeps a mod trusted when its hash changes (trust is then by path only).
The per-mod first opt-in, the red badge and the log warnings stay. It is off by default and meant
for people who rebuild their own DLL many times a day.

## ABI

Plain C, `extern "C"`, x64, `__cdecl` (the only x64 convention). Strings are UTF-8 and
NUL-terminated; open a path MINT returns with a wide API (`MultiByteToWideChar(CP_UTF8, …)`, then
`_wfopen`/`CreateFileW`), because narrow `fopen` reads the ANSI code page. Booleans are `int32_t`
(0/1). The table is **versioned and append-only, forever**:

- `MINT_NATIVE_API_VERSION` is the major version. A breaking change bumps it; the hook does not call
  `mint_mod_load` of a mod built for another major (its `DllMain` has run by then).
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

| Function | Notes |
|---|---|
| `log(mod, level, msg)` | into `mint_hook.log`, tagged with the mod's name; any thread |
| `mod_name(mod)` | the DLL's own name, without the `mintmod_` prefix and `.dll` |
| `data_dir(mod)` | per-mod config/data folder `mint_native/<name>/`, created on first call, kept across reinstalls |

That is the whole table. A mod that wants ticks, hooks or object lookup brings them itself.

## Why the table is small

Only what the loader alone can provide is in it: who the mod is, where its files go, and a shared
log. Everything that touches the engine belongs in the mod's own framework, linked statically into
its DLL:

- **Each mod carries its own copy.** A framework that changes (a new game build moves an offset, a
  helper gets a better signature) changes only the mods rebuilt against it. A mod already built keeps
  working with the copy it shipped, and MINT never has to keep an engine-facing API stable.
- **The loader stays out of the fragile part.** Engine resolvers break with game updates; a loader
  that depends on them would fail every native mod at once. This loader has none.
- **The table is append-only forever.** Built mods read it by offset, so a field is never removed or
  reordered, and a new one is only added when nothing but the loader can provide it. Each addition
  is checked with `MINT_API_HAS`.
- **Mods that hook the same function chain.** Several mods, each with its own framework, may detour
  the same engine function or swap the same UFunction's exec thunk. Each must call the previous
  detour or thunk it replaced (what it found there, which may be another mod's or MINT's own hook),
  never overwrite it and never restore an older one on its own.

## Not in v1

- Loading mods from mod.io or HTTP. v1 takes local files only, so the trusted hash is of a file the
  user holds.

## Source map

| Part | Where |
|---|---|
| `.dll` detection, trust check, sync into the game | `src/native_mods.rs` |
| Trust records, expert switch | `src/state/config.rs` (`native_mods_trusted`, `native_mods_expert`) |
| Review dialog, pre-install warning, red badge, settings switch | `src/gui/native_mods.rs` |
| Loader and API table | `hook/src/native_mods.rs` |
| Header, example | `native/` |
