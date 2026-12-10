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
 * game's main thread before the engine starts. Touch UObjects only on the game thread: in a tick
 * callback, a task queued with run_on_game_thread, or a hooked UFunction.
 *
 * Loading: MINT hashes the DLL and checks its exports before Windows maps it, but DllMain runs as
 * soon as Windows maps it, before MINT can ask mint_mod_api_version; a mod refused for its version
 * stays mapped. Its imports resolve from System32 and the game's own folder only, so link the CRT
 * statically (/MT) and ship one self-contained DLL.
 *
 * ABI: strings are UTF-8 and NUL-terminated; int32_t booleans are 0/1. Paths MINT returns are UTF-8:
 * convert them (MultiByteToWideChar(CP_UTF8, ...)) and use wide APIs such as _wfopen or CreateFileW,
 * because narrow fopen/CreateFileA read the ANSI code page. Callback pointers must not be NULL: a
 * function given one returns 0. The MintApi table is append-only: a mod built against a newer header
 * checks MINT_API_HAS before calling a function that an older MINT may lack.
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

typedef void (*MintTickFn)(void* user, float delta_seconds);
typedef void (*MintTaskFn)(void* user);
/* UE's native exec thunk: (UObject* context, FFrame* stack, RESULT_DECL). */
typedef void (*MintExecFn)(void* context, void* stack, void* result);

typedef struct MintApi {
    uint32_t size;    /* sizeof(MintApi) as the running MINT built it */
    uint32_t version; /* MINT_NATIVE_API_VERSION of the running MINT */

    /* Log into mint_hook.log (next to the game exe), tagged with the mod's name. Any thread. */
    void (*log)(MintMod* mod, int32_t level, const char* message);
    /* The mod's name: its DLL's file name without .dll (MINT installs it as mintmod_<name>.dll). */
    const char* (*mod_name)(MintMod* mod);
    /* This mod's own folder for config and data (Binaries/Win64/mint_native/<name>/), created on
     * first call and kept across reinstalls. */
    const char* (*data_dir)(MintMod* mod);

    /* Call fn(user, delta) on the game thread after every engine tick. Returns 1 on success, 0 if
     * this game build's engine tick could not be hooked (then no callback will ever run). */
    int32_t (*add_tick)(MintMod* mod, MintTickFn fn, void* user);
    /* Call fn(user) once on the game thread at the next tick. Any thread. Returns 1 on success, 0 on
     * the same failure as add_tick. */
    int32_t (*run_on_game_thread)(MintMod* mod, MintTaskFn fn, void* user);

    /* Replace the exec thunk of a native UFunction, e.g. "/Script/FSD.PlayerCharacter:Server_X".
     * *original receives the previous thunk (the game's, or MINT's own hook of it) before the
     * detour goes live. Applies now if the function is already loaded, otherwise when the engine
     * binds it. Call it from mint_mod_load or on the game thread. Returns 0 if the path names a
     * loaded object that is not a native UFunction (Blueprint functions are refused); 1 when
     * applied or registered. A Blueprint function that loads later is refused with a log line. */
    int32_t (*hook_ufunction)(MintMod* mod, const char* path, MintExecFn detour, MintExecFn* original);
    /* Inside a detour that replaces the function: read the next parameter into `out`, which must
     * not be NULL and must be sized and aligned for the parameter. Returns the address of the
     * parameter's storage, or NULL (always NULL for a literal or expression argument from a
     * Blueprint). Out/ref parameters may or may not be copied into `out`: read and write them
     * through the returned address. */
    void* (*frame_step)(void* stack, void* out);
    /* After reading every parameter: finish the call (UE's P_FINISH). */
    void (*frame_finish)(void* stack);

    /* Find a loaded object by full path: "/Script/FSD.PlayerCharacter", "/Game/A/B.B_C",
     * "Pkg.Outer:Sub". NULL if it is not loaded. Game thread. */
    void* (*find_object)(const char* path);
    /* The object's UClass. */
    void* (*object_class)(void* object);
    /* Write the object's full path into buf (always NUL-terminated; cut on a UTF-8 character
     * boundary when it does not fit). Returns the full length in bytes, or -1 (buf = "") for NULL. */
    int32_t (*object_path)(void* object, char* buf, uint32_t buf_len);
    /* Byte offset of a property of a UStruct/UClass (inherited ones included), or -1. */
    int32_t (*find_property)(void* ustruct, const char* name);
} MintApi;

/* Exports a mod implements. */
MINT_EXPORT uint32_t mint_mod_api_version(void);                      /* return MINT_NATIVE_API_VERSION */
MINT_EXPORT int32_t mint_mod_load(const MintApi* api, MintMod* mod);  /* 0 = success */
MINT_EXPORT void mint_mod_unload(void);                               /* optional; at game exit */

#ifdef __cplusplus
}
#endif

#endif /* MINT_NATIVE_MOD_H */
