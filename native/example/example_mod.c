/*
 * A minimal mintfixed native mod: logs through MINT and keeps a config file in its data folder.
 * That is all MINT's table offers; engine access belongs in the mod's own framework (see
 * "Why the table is small" in docs/native_mods.md).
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

MINT_EXPORT uint32_t mint_mod_api_version(void) { return MINT_NATIVE_API_VERSION; }

MINT_EXPORT int32_t mint_mod_load(const MintApi* a, MintMod* m) {
    api = a;
    self = m;
    api->log(self, MINT_LOG_INFO, "hello from example_mod: loaded through MINT's native mod API");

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
    char line[1200];
    snprintf(line, sizeof line, "%s keeps its config in %s", api->mod_name(self), api->data_dir(self));
    api->log(self, MINT_LOG_INFO, line);
    return 0;
}

MINT_EXPORT void mint_mod_unload(void) { api->log(self, MINT_LOG_INFO, "example_mod: unloading at game exit"); }
