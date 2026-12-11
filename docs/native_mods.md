# Native (DLL) mods

> ## A NATIVE MOD IS ARBITRARY CODE WITH YOUR FULL USER RIGHTS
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
MINT can ask its API version: the version check keeps MINT from calling an entry point built for
another API, not from running the DLL's code. That `DllMain` can start threads or do anything else;
a mod refused for its version has already run that much and stays mapped. MINT loads mods outside
the loader lock (from the game's `WinMain`, not from the hook's own `DllMain`) so that a
well-behaved mod's `DllMain` does nothing and the defined entry point is where it starts work.

A native mod can also crash or hang the game's start, in `DllMain` or in `mint_mod_load`. MINT
logs each step to `mint_hook.log` before it runs it, so the last line names the DLL, but it cannot
keep a native mod from stopping DRG from starting. Disable the DLL on the Native Mods tab and
install again.

## Lifecycle

1. **Adding.** Native mods live on the **Native Mods** tab, next to Help: *Add .dll files…* adds
   local DLLs to the active profile. They are profile entries like any mod (a profile imported with
   DLLs in it shows them there too), but the Mods list does not show them and does not accept
   them, and PAK mods and Bitfix scripts never appear on this tab. A new DLL starts **untrusted**.
2. **Opt-in, per file.** The review dialog opens on its own for every newly added untrusted DLL,
   one after another, or from *Review…* on the tab. The user reads the warning, ticks the
   acknowledgement and clicks *Trust this DLL*. MINT records the file's path **and SHA-256**. If
   the file changes, its hash no longer matches and the DLL is untrusted until reviewed again.
   There is no switch that trusts by path alone or skips any warning.
3. **Before every install** that would run a trusted DLL, MINT lists each DLL with its hash and
   asks to continue.
4. **Integration** is ordered so that no DLL can run with a pak or lobby meta that does not list
   it:
   - First, before the pak or anything else changes, it removes `mint_native/mint_installed.txt`,
     the hook's execution allowlist. From here until the end, no native mod loads.
   - Untrusted DLLs are skipped with a warning in the install report. Trusted ones are listed in
     the pak's meta (as Sandbox), so the lobby is tagged `[MODDED]` and other players see them.
   - Last, once `mods_P.pak` (written or kept unchanged) and the crash context are in place, it
     copies each trusted, enabled DLL into `FSD/Binaries/Win64/mint_native/` as
     `mintmod_<name>.dll` (so it can never take the name of a system or engine DLL), re-hashes
     each copy and refuses any that differs from the hash the user trusted, checks the trust again
     against what the app holds now (a revoke during the install fails it), and only then writes
     the allowlist, atomically (temporary file, then rename).

   A failed, cancelled or interrupted install therefore leaves native loading off rather than an
   old DLL set beside new metadata. The copies MINT placed are tracked in a separate list,
   `mint_owned.txt`, written before the first copy, so the next install removes stale ones even
   after an interruption; files MINT did not place are never touched. Uninstall removes MINT's
   copies and both lists. The trust records and the installed DLL set are part of the install
   fingerprint, so a change to either marks the install out of date.
5. **Revoking.** *Don't trust it* and *Revoke all trust* rewrite the allowlist first, so the DLL
   cannot load at the next game start even if its file cannot be deleted (a running game holds
   it). Then the copy is deleted, or renamed `.revoked` and deleted at the next install; it stays
   in the ownership list until it is gone. If the allowlist cannot be rewritten, or the trust
   cannot be saved, MINT says so instead of reporting a successful revoke. A running game keeps
   running a DLL it has already loaded until DRG exits. Trust cannot change while an install or
   cache update runs.
6. **Game start.** In the `WinMain` detour, before the engine starts, the hook reads the
   allowlist with the integrator's own parser (`mint_lib::native_manifest`). The file must start
   with its header, and every line must have a 64-digit lowercase SHA-256, a safe installed name
   and the trusted source path; a name is safe only as one `mintmod_*.dll` file name without
   separators, `:`, characters Windows refuses, a trailing dot or space, or a reserved device name
   (CON, NUL, COM1…). **If any line fails, or the file cannot be read, no native mod loads.** Then
   for each line it:
   - logs a warning that it is about to run native code;
   - opens the file denying writers and keeps it open until it is mapped, so the bytes hashed are
     the bytes loaded;
   - re-hashes the file and refuses it if the hash differs from the one in the allowlist;
   - parses the PE export table **from the file bytes** and refuses it unless it exports
     `mint_mod_api_version` and `mint_mod_load`;
   - `LoadLibraryExW`s it with its imports resolved from System32 and the game's folder only (not
     `mint_native/`, the working directory or `PATH`, which nobody hashed): link the CRT statically
     (`/MT`) and ship one DLL. `DllMain` runs here;
   - calls `mint_mod_api_version()` and, for a different major version, stops: `mint_mod_load` is
     not called, but the DLL stays mapped;
   - calls `mint_mod_load(api, mod)`. A non-zero return is logged and the mod is not unloaded at
     exit; the DLL stays mapped.

   Each outcome goes to `mint_hook.log` and to `mint_native/mint_load_status.txt`
   (`name<TAB>sha256<TAB>outcome`), which the Native Mods tab and Diagnostics show.
7. **Exit.** When `WinMain` returns, the hook calls each loaded mod's optional `mint_mod_unload()`.

## Diagnostics

- The Native Mods tab shows each DLL's trust state, hash, whether it is installed, and what the
  loader did with it at the last game start.
- Diagnostics → Files → *Game & integration* lists `mint_installed.txt` and
  `mint_load_status.txt`.
- `crash_context.json`, read by BP-Crash-Reporter, lists the installed DLLs by file name and
  SHA-256 (`native_mods`), never by the user's path. Package ownership cannot attribute a crash
  in native code, so this list is how a report shows native mods were present. The loader's
  outcomes are not in the crash context (they are only known once the game runs); they are in
  `mint_hook.log` and `mint_load_status.txt`.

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
| Manifest format and the file name rule (shared by integrator and hook) | `crates/mint_lib/src/native_manifest.rs` |
| `.dll` detection, trust check, disable/publish/prune, ownership list | `src/native_mods.rs` |
| Install order (disable first, publish last) | `src/integrate/orchestration.rs` |
| Trust records | `src/state/config.rs` (`native_mods_trusted`) |
| Native Mods tab, review dialog, install confirmation | `src/gui/native_mods.rs` |
| DLL names and hashes in the crash context | `src/crash_context/mod.rs` (`native_mods`) |
| Loader, API table, load status | `crates/hook/src/native_mods.rs` |
| Loader tests (fixture DLLs built with `rustc`) | `crates/hook/tests/fixtures/native_mod.rs` |
| Header, example | `native/` |
