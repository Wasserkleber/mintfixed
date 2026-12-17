# UE4SS as a background library

> UE4SS and every mod that runs on it are native code with your full user rights. The warning in
> [`native_mods.md`](native_mods.md) applies unchanged: nothing sandboxes, reviews or approves them.

UE4SS is installed **once**, as a *library*, into Mintfixed's own application data. The UE4SS
mods in the DLLs tab then run on it. Mintfixed loads the runtime itself, from its own folder, under
the same trust model as native mods. It never writes `dwmapi.dll` or anything else executable into
the game folder, so UE4SS needs no DLL override on Proton either.

## Pieces

| Piece | What it is |
|---|---|
| **Library** | The folder `<data_dir>/native_mods/libraries/ue4ss/`: `UE4SS.dll`, its settings and signatures. One copy, newest version only; importing replaces it. Never contains `dwmapi.dll`, sample mods or logs. |
| **UE4SS mod** | An ordinary `.dll` entry of the profile, recognised by what it exports (`start_mod` and `uninstall_mod`), read from the file's bytes. It uses the tab's existing review, trust, confirmation and revoke flow. |
| **Mode** | `auto` (default), `always` or `off`, config key `ue4ss_library_mode`. |
| **Generation** | One complete, verified folder `ue4ss-<n>` in the installation's storage folder: the runtime, `Mods/<name>/dlls/main.dll` for each mod, and a generated `Mods/mods.txt`. |
| **`mint_ue4ss.txt`** | The hook's allowlist for a generation: one SHA-256 per file. `mint_lib::ue4ss_manifest` is the single parser. |

## When the runtime is staged

- `auto`: only if at least one enabled, trusted UE4SS mod will run. With none, nothing UE4SS is
  staged or loaded, and the lobby is not tagged on its account.
- `always`: whenever the library is installed and trusted, with or without mods.
- `off`: never. UE4SS mods are skipped with a warning in the install report.

A UE4SS mod is also skipped, loudly, when the library is missing or not trusted.

## Trust

The library is trusted **as a whole**: one *tree hash*, the SHA-256 of the sorted
`sha256 <TAB> path` lines of its files. It lives in the same trust map as the DLLs, under the
reserved key `mint:ue4ss-library`, so the live-trust check at the install's commit point, revoke,
and "revoke all" cover it without a second mechanism. A replaced or edited library has another
hash and is untrusted until it is reviewed again. Importing a library authorizes nothing.

## Install order

The existing order is kept; UE4SS adds one step before the commit point:

1. The pointer `Binaries/Win64/mint_native.txt` and both allowlists are removed first.
2. Plain native DLLs are copied and verified as before.
3. The generation is staged: the library is re-hashed against the reviewed tree hash, each file is
   copied and re-hashed, each mod is read once (hashed, classified and written from the same
   bytes), `mods.txt` is generated, and the result is checked with the hook's own rule.
4. At the commit: live trust is re-checked for every DLL, every UE4SS mod and the library, then
   `mint_installed.txt` and `mint_ue4ss.txt` are written, and **last** the pointer.
5. Old generations are removed, only folders that carry Mintfixed's marker file.

An error anywhere before step 4 leaves no pointer, so nothing loads. A revoke withdraws the whole
UE4SS manifest at once when a mod or the library it lists is no longer trusted.

## Game start

After the native mods, from the same `WinMain` detour: the hook parses `mint_ue4ss.txt`, opens every
listed file denying writers, checks that the generation holds **exactly** the listed files with the
listed hashes, and only then maps `UE4SS.dll`. UE4SS loads its mods itself from those files.

Unlisted files are refused when they can carry or switch on code (`.dll`, `.lua`, `.ini`,
`enabled.txt`, `mods.txt`, anything not on the allowlist). Logs, dumps and plain data that UE4SS or
a mod writes at run time (`.log`, `.txt`, `.json`, `.dmp`, `.csv`) are allowed, so a second launch
works. The hook records one `UE4SS` row in `mint_load_status.txt`. A mod that fails inside UE4SS is
invisible to the hook; read `UE4SS.log` in the generation folder.

## In the DLLs tab

A **UE4SS library** section sits between the import panel and the DLL list:

- *Download* (*Update* once installed) fetches the player zip of a GitHub release of
  `UE4SS-RE/RE-UE4SS` and imports it; the selector beside it chooses *Experimental* (the rolling
  `experimental-latest` pre-release, the default) or *Stable* (the newest non-pre-release). See
  "Downloading" below.
- *Install UE4SS…* / *Replace…* picks a release folder you already have (the one holding
  `UE4SS.dll`, or its parent with the `ue4ss` folder), copies it into Mintfixed's data folder and
  opens the review.
- *Review* hashes the library afresh and shows its files and tree hash; *Trust UE4SS* records that
  hash, *Revoke trust* removes it and withdraws a published generation at once.
- *Remove* deletes Mintfixed's copy and revokes its trust. UE4SS mods stay in the profile.
- The mode selector: *Auto*, *Always on*, *Off*. *Off* withdraws UE4SS from the next game launch
  immediately; the others apply at the next Install. The mode is part of the install fingerprint,
  so changing it marks the install out of date.
- A status line says what is missing for UE4SS mods to run.

A UE4SS mod's row carries a `UE4SS` badge. Its hover says whether it is installed on UE4SS, the
runtime's outcome at the last game start, or why it will not run (library missing, untrusted or off).
With DLL mods switched off, UE4SS never starts, whatever its mode.

## Downloading

*Download* asks GitHub only when clicked; Mintfixed never checks in the background. It reads the
release of the chosen channel, takes the one `UE4SS*.zip` that is not a `zDEV-` developer build
(zero or several candidates are an error, not a guess) and downloads it from
`github.com/UE4SS-RE/RE-UE4SS/releases/download/` only. The size is checked against the release
metadata and capped at 128 MiB.

The zip is unpacked into a scratch folder beside the library and every entry is checked: no path
may leave the folder, no symbolic links, no names that differ only by case, at most 5000 entries
and 512 MiB of real unpacked bytes. The folder then goes through the same import as a hand-picked
one (it drops `dwmapi.dll`, `Mods/`, logs and dumps), and the scratch folder is removed.

Nothing is trusted by downloading. The review shows the tree hash of what was copied and the user
trusts exactly that. `experimental-latest` is replaced upstream, so a later download usually has a
different hash and is reviewed again; Mintfixed pins no hash because the point is to follow the
newest build. The tab shows no version: the release tag and asset name appear only in the status
line right after a download.

## Not in this change

- The install confirmation lists UE4SS mods like other DLLs and does not show the library; a UE4SS
  mod it marks *Trusted* is still skipped if the library cannot run (the install report says so).
- `crash_context.json` does not list UE4SS mods.
- **Pak mods that require UE4SS** (a flag and lint on the Mods tab). `Always on` is the interim.
- UE4SS Lua mods and folder mods (only single-DLL C++ mods are recognised), mod.io or HTTP
  sources, and crash attribution of UE4SS mods. The library's version is not
  read from `UE4SS.dll`; the tab shows its tree hash.

## To verify on a real install

UE4SS has not been run under Mintfixed. Check, in this order: that `UE4SS.dll` initializes when
mapped from the `WinMain` detour rather than at process start; that its imports resolve with the
search flags used; that it does not clash with the hook's own engine patches; that mod names with
the restricted character set (`A-Z a-z 0-9 _ - .`) work in `mods.txt`; and that the exports
`start_mod` and `uninstall_mod` are what the UE4SS version in use exports.
