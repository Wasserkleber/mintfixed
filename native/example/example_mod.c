/*
 * A minimal mintfixed native mod: logs through MINT, keeps a config file in its data folder,
 * runs a tick, finds a class and a property, and wraps a native UFunction.
 *
 * WARNING: native mods run with the player's full rights; see mint_native_mod.h. This example is
 * here so you can read every line of what it does before you build and trust it.
 *
 * Build (x64 Native Tools prompt): build.cmd   ->  example_mod.dll
 */
#define _CRT_SECURE_NO_WARNINGS
#include <stdio.h>
#include "../mint_native_mod.h"

static const MintApi* api;
static MintMod* self;
static unsigned long long ticks, location_calls;
static MintExecFn original_get_location;

static void log_info(const char* text) { api->log(self, MINT_LOG_INFO, text); }

/* Wraps AActor::K2_GetActorLocation: count, then let the game's code run (it reads the params). */
static void detour_get_location(void* context, void* stack, void* result) {
    location_calls++;
    original_get_location(context, stack, result);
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
    } else if (ticks % 1800 == 0) {
        snprintf(line, sizeof line, "%llu ticks, K2_GetActorLocation called %llu times", ticks, location_calls);
        log_info(line);
    }
}

MINT_EXPORT uint32_t mint_mod_api_version(void) { return MINT_NATIVE_API_VERSION; }

MINT_EXPORT int32_t mint_mod_load(const MintApi* a, MintMod* m) {
    api = a;
    self = m;
    log_info("hello from example_mod: loaded through MINT's native mod API");

    /* Per-mod config: create it with a default on first run. */
    char path[1024];
    snprintf(path, sizeof path, "%s/config.txt", api->data_dir(self));
    FILE* f = fopen(path, "r");
    if (!f && (f = fopen(path, "w"))) fputs("greeting=hello\n", f);
    if (f) fclose(f);

    api->add_tick(self, on_tick, NULL);
    api->hook_ufunction(self, "/Script/Engine.Actor:K2_GetActorLocation", detour_get_location, &original_get_location);
    return 0;
}

MINT_EXPORT void mint_mod_unload(void) { log_info("example_mod: unloading at game exit"); }
