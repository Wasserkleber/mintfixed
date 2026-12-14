# Mintfixed

**An actively maintained fork of [MINT](https://github.com/trumank/mint), the external mod manager for Deep Rock Galactic.**

## Installation

**[Mintfixed Installation Guide](https://mod.io/g/drg/r/mint-installation-usage-guide-mintfixed)**

- [Download the latest stable release](https://github.com/Wasserkleber/mintfixed/releases/latest)
- [All releases and prereleases](https://github.com/Wasserkleber/mintfixed/releases)

Mintfixed supports the Steam and Microsoft Store / Xbox app PC versions of Deep Rock Galactic on Windows, as well as native Linux x86_64 builds for Steam installations running DRG through Proton (glibc 2.35 or newer). Linux/Proton support is experimental.

## About

Mintfixed lets you download, organize, and install mods independently of Deep Rock Galactic's built-in mod integration. It extends MINT with advanced mod management, improved performance, compatibility fixes, and integrated crash diagnostics.

## Features

### Mod management

- Collapsible, reusable mod groups with custom colors and individual or group-wide toggles.
- Profile and group management, including import, export, and duplication.
- Portable ZIP bundles with support for local mod files.
- Drag-and-drop ordering, multi-selection, undo/redo, search, and sorting.
- Bulk local mod import and configurable storage locations.
- Dependency warnings, mod replacement recommendations, and improved handling of unavailable mods.

### Installation history

- Profile-specific snapshots, recorded mod version changes, and configuration restoration.
- Restoring recorded versions starts the normal installation workflow; configuration restoration and verified installations are recorded separately.
- Configurable retention and read-only DLL authorization history, which cannot grant DLL trust.
- **Upgrade note:** older unscoped installation history (schema 4 and earlier) is not migrated. Back up `installation_history.json` before upgrading to keep those records. Existing mod configurations are not removed.

### Crash diagnostics & compatibility

- Integrated [BP-Crash-Reporter](https://github.com/Elytras/BP-Crash-Reporter) with Blueprint and native crash diagnostics.
- Suspected mod attribution, crash notifications, and crash history.
- Blueprint compatibility checks and mod linting.
- Optional Elytras PAK fixes and Bitfix Lua script integration.
- Experimental Proton crash attribution.

### Native (DLL) mods — at your own risk

> **A native mod is arbitrary code that runs with your full user rights.**
> Nothing sandboxes it and nobody reviews it, not MINT and not mod.io. It can read, upload or delete
> your files, steal saved logins, install software, crash the game or corrupt your saves. Only trust a
> DLL you built yourself or would run as a program. **You use native mods at your own risk.**

- Managed on their own **Native Mods** tab, apart from PAK mods and Bitfix: adding, enabling,
  removing, trusting and revoking DLLs, their hashes and what the loader did at the last game start.
- Off by default. A local `.dll` entry is only installed after you review it and trust it, per mod;
  the trust is tied to the file's SHA-256, so a changed file must be reviewed again. Revoking
  trust stops the DLL from loading at once, even when the running game still holds its file.
- MINT lists the DLLs and asks before every install that runs native code, and the game log warns
  at load.
- A DLL is only loaded if it implements MINT's versioned load API (`native/mint_native_mod.h`): MINT
  hands it only logging, its name and a config folder; engine access is the mod's own. Windows runs
  a DLL's `DllMain` before that check can ask its version, and any native mod can crash or hang the
  game's start. Design and author guide: [docs/native_mods.md](docs/native_mods.md); example:
  [native/example](native/example).
- Mintfixed does not support piracy, unauthorized DLC unlocking or any other circumvention of game
  ownership, entitlement or platform licensing checks, through native mods or otherwise.

### Performance & usability

- Reduced idle CPU usage and faster mod integration.
- Improved mod.io downloads, caching, and error handling.
- Better support for large mod profiles and offline use.
- Custom in-game mod menu; no `-disablemodding` launch option required.
- Modernized interface, integrated help, and quick access to logs and diagnostics.

## Help & support

- **[PDRG Discord community](https://discord.gg/GMJGEpqwYE)** — get help with Mintfixed and modded DRG.
- **[Report a bug](https://github.com/Wasserkleber/mintfixed/issues/new?title=%5BBug%5D%20)** or **[request a feature](https://github.com/Wasserkleber/mintfixed/issues/new?title=%5BFeature%5D%20)** on GitHub.
- Alternatively, contact **Wasserkleber** or **math.h** directly on Discord.

When reporting a problem, include your Mintfixed version, operating system, DRG platform, steps to reproduce, and relevant logs or crash reports. These are available under **Help → Logs & diagnostics**. Remove access tokens and other private information before sharing files.

## Credits

Mintfixed builds upon the work of several open-source projects:

- **[trumank/MINT](https://github.com/trumank/mint)** — the original external mod manager for Deep Rock Galactic.
- **[trumank/bitfix](https://github.com/trumank/bitfix)** — Lua-scriptable runtime binary patcher.
- **[Elytras/BP-Crash-Reporter](https://github.com/Elytras/BP-Crash-Reporter)** — Unreal Engine 4 crash reporting with Blueprint diagnostics.

Special thanks to the original developers, contributors, testers, and modding community for making continued development possible.

## License

Existing code retains its applicable licenses, including the original [MINT MIT license](LICENSE). Under the standing prospective policy, eligible new original contributions by rights holders with a valid pre-publication authorization are designated under the [Mintfixed Lobby Transparency License 1.0](LICENSE-MINTFIXED) without individual commit notices. Upstream and third-party components retain their respective licenses. See [LICENSING.md](docs/licensing/LICENSING.md) for the cutoff and coverage rules, [MLTL-AUTHORIZATIONS.md](docs/licensing/MLTL-AUTHORIZATIONS.md) for authorization records, and [CONTRIBUTING.md](CONTRIBUTING.md) before submitting code.
