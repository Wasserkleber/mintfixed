/*
 * mint_native_mod.h: the load API for mintfixed native (DLL) mods. Plain C, x64 Windows.
 *
 * ##########################################################################################
 * ##                                                                                      ##
 * ##   WARNING: A NATIVE MOD IS ARBITRARY CODE THAT RUNS WITH THE PLAYER'S FULL RIGHTS.   ##
 * ##                                                                                      ##
 * ##   Nothing sandboxes it. It can read, upload or delete any file the player can,       ##
 * ##   steal saved logins, install software, crash the game and corrupt saves.            ##
 * ##   mod.io's approval does not cover it, and MINT's checks only make sure the DLL      ##
 * ##   implements this API; they say nothing about whether it is safe.                    ##
 * ##                                                                                      ##
 * ##   If you publish a native mod: publish its source, so players can build it and see   ##
 * ##   what it does. If you install one: only run a DLL you would run as a program.        ##
 * ##   Players use native mods AT THEIR OWN RISK.                                         ##
 * ##                                                                                      ##
 * ##########################################################################################
 *
 * Design and guide: docs/native_mods.md in the mintfixed repository.
 *
 * A mod exports mint_mod_api_version and mint_mod_load (and optionally mint_mod_unload). MINT never
 * loads a DLL that lacks them. Do no work in DllMain: start in mint_mod_load, which runs on the
 * game's main thread before the engine starts.
 *
 * MINT gives a mod only what the loader alone can: logging, its name and a data folder. Engine
 * access (ticks, hooks, object lookup) comes from the mod's own statically linked framework, so a
 * framework change never breaks a mod already built. A mod that detours a function another mod may
 * also detour must chain to the previous detour or thunk, never overwrite it.
 *
 * Loading: MINT hashes the DLL and checks its exports before Windows maps it, but DllMain runs as
 * soon as Windows maps it, before MINT can ask mint_mod_api_version; a mod refused for its version
 * stays mapped. Its imports resolve from System32 and the game's own folder only, so link the CRT
 * statically (/MT) and ship one self-contained DLL.
 *
 * ABI: strings are UTF-8 and NUL-terminated; int32_t booleans are 0/1. Paths MINT returns are UTF-8:
 * convert them (MultiByteToWideChar(CP_UTF8, ...)) and use wide APIs such as _wfopen or CreateFileW,
 * because narrow fopen/CreateFileA read the ANSI code page. The MintApi table is append-only,
 * forever: a mod built against a newer header checks MINT_API_HAS before calling a function that an
 * older MINT may lack.
 */
#ifndef MINT_NATIVE_MOD_H
#define MINT_NATIVE_MOD_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Major version. MINT does not call mint_mod_load of a mod whose mint_mod_api_version() differs
 * (its DllMain has already run by then). */
#define MINT_NATIVE_API_VERSION 1u

#define MINT_EXPORT __declspec(dllexport)

/* Is `field` present in the running MINT's table? */
#define MINT_API_HAS(api, field) \
    ((api)->size >= offsetof(MintApi, field) + sizeof((api)->field))

/* One per loaded mod; pass it back to the functions that take it. */
typedef struct MintMod MintMod;

enum {
    MINT_LOG_ERROR = 1,
    MINT_LOG_WARN = 2,
    MINT_LOG_INFO = 3,
    MINT_LOG_DEBUG = 4,
};

typedef struct MintApi {
    uint32_t size; /* sizeof(MintApi) as the running MINT built it */

    /* Log into mint_hook.log (next to the game exe), tagged with the mod's name. Any thread. */
    void (*log)(MintMod* mod, int32_t level, const char* message);
    /* The mod's name: its DLL's file name without .dll (MINT installs it as mintmod_<name>.dll). */
    const char* (*mod_name)(MintMod* mod);
    /* This mod's own folder for config and data (<app data>/native_mods/data/<name>/, shared by
     * every installation), created on first call and kept across reinstalls. */
    const char* (*data_dir)(MintMod* mod);
} MintApi;

/* Exports a mod implements. */
MINT_EXPORT uint32_t mint_mod_api_version(void);                      /* return MINT_NATIVE_API_VERSION */
MINT_EXPORT int32_t mint_mod_load(const MintApi* api, MintMod* mod);  /* 0 = success; else logged, no unload */
MINT_EXPORT void mint_mod_unload(void);                               /* optional; at game exit */

#ifdef __cplusplus
}
#endif

#endif /* MINT_NATIVE_MOD_H */
