/*
 * A minimal mintfixed native mod: logs through MINT, keeps a config file in its data folder,
 * runs a tick, finds a class and a property, and wraps a native UFunction.
 *
 * WARNING: native mods run with the player's full rights; see mint_native_mod.h. This example is
 * here so you can read every line of what it does before you build and trust it.
 *
 * Build (x64 Native Tools prompt): build.cmd   ->  example_mod.dll
 */
#include <stdio.h>
#include <windows.h>
#include "../mint_native_mod.h"

static const MintApi* api;
static MintMod* self;
static unsigned long long ticks, is_valid_calls;
static MintExecFn original_is_valid;

static void log_info(const char* text) { api->log(self, MINT_LOG_INFO, text); }

/* Wraps KismetSystemLibrary::IsValid, which Blueprints call constantly: count, then let the
 * previous thunk run (it reads the parameters and writes the result). */
static void detour_is_valid(void* context, void* stack, void* result) {
    is_valid_calls++;
    original_is_valid(context, stack, result);
}

static void on_tick(void* user, float delta) {
    (void)user;
    (void)delta;
    char line[256];
    if (ticks++ == 0) {
        /* The first tick is the earliest point where objects can be looked up. */
        void* cls = api->find_object("/Script/Engine.Actor");
        int32_t offset = cls ? api->find_property(cls, "RootComponent") : -1;
        snprintf(line, sizeof line, "first tick: /Script/Engine.Actor = %p, RootComponent at offset 0x%x", cls, offset);
        log_info(line);
    } else if (ticks % 600 == 0) {
        snprintf(line, sizeof line, "%llu ticks, IsValid called %llu times", ticks, is_valid_calls);
        log_info(line);
    }
}

MINT_EXPORT uint32_t mint_mod_api_version(void) { return MINT_NATIVE_API_VERSION; }

MINT_EXPORT int32_t mint_mod_load(const MintApi* a, MintMod* m) {
    api = a;
    self = m;
    log_info("hello from example_mod: loaded through MINT's native mod API");

    /* Per-mod config: create it with a default on first run. MINT's paths are UTF-8, so open it
     * through the wide API (narrow fopen would read the path in the ANSI code page). */
    wchar_t path[1024];
    int n = MultiByteToWideChar(CP_UTF8, 0, api->data_dir(self), -1, path, 1000);
    if (n > 0) {
        wcscat_s(path, 1024, L"\\config.txt");
        FILE* f = NULL;
        if (_wfopen_s(&f, path, L"r") != 0 && _wfopen_s(&f, path, L"w") == 0) fputs("greeting=hello\n", f);
        if (f) fclose(f);
    }

    if (!api->add_tick(self, on_tick, NULL)) log_info("no engine tick in this game build");
    if (!api->hook_ufunction(self, "/Script/Engine.KismetSystemLibrary:IsValid", detour_is_valid, &original_is_valid))
        log_info("could not hook IsValid");
    return 0;
}

MINT_EXPORT void mint_mod_unload(void) { log_info("example_mod: unloading at game exit"); }
