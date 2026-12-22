# Portable folder packages (ZIP)

Folders were called groups before mod data 0.5.0, and the export files still use that word.
An export includes every folder inside the chosen one, with their mods, order, colors and
switches. A file with folders inside has format version 2, which older versions of the app refuse;
a folder without any is still written as version 1.

In **Folder Settings → Export folders**, choose **JSON** (keeps all folder and mod settings)
or **TXT** (one mod URL/path per line, defaults on reimport; the mods of folders inside are listed
too, but not the folders). Enable **Include local PAK/ZIP
files** to produce a single portable `.zip` in `mintfixed exports` beside the executable.
Without the checkbox, the existing standalone JSON and TXT exports remain unchanged.

Packages contain `manifest.json`, `group.json` or `group.txt`, plus a `mods/` folder
with local `.pak` and `.zip` files. Remote mod.io URLs remain URLs. Each included mod
is assigned a unique filename and a SHA-256 checksum in the manifest. A package export
fails (without leaving a partial ZIP) if a referenced local mod cannot be read.

In **Folder Settings → Import folders**, choose the ZIP. The folder is previewed and can
be renamed, as with JSON/TXT import. If **Settings → local mods folder** is configured,
mintfixed automatically uses it without showing a folder picker. If the setting
is empty or invalid, clicking Import folder shows a concise error requesting a
valid local mods folder in Settings. New mods go directly into the configured mods folder. Files with identical
contents are reused; filename conflicts get a numbered suffix such as
`CustomMod (2).pak`. Existing files are never overwritten. The importer verifies
all SHA-256 checksums, then imports the folder and updates its paths. If the
configured folder is missing or inaccessible, import displays an error and keeps
the folder pending; change Settings to correct the folder and retry. Existing folders
and existing mod files are never overwritten; cancellation does not import anything.

Only this package format is accepted. Extraction rejects traversal paths, symlinks,
duplicate/unlisted entries and files exceeding the limits (1000 files / 8 GiB total).
ZIP-packed `.pak`/`.zip` payloads use stored mode, so archives cannot force decompression
of massive mod contents. Arbitrary ZIP files containing mod binaries are not accepted as
folder packages. Imported archives are not automatically installed or executed.

The configured Settings local-mod-folder search/relink system remains available for
older JSON/TXT imports with absolute paths that do not exist on the new computer.

**Testing:** `cargo test group_package_tests` and `cargo check --all-targets`.
Try one JSON+PAKs and one TXT+PAKs round-trip; verify that JSON preserves priorities,
enabled states and descriptions, TXT restores default values, and mod.io URLs are
not copied into the ZIP. Test two local PAKs with identical basenames, a missing
PAK, an invalid ZIP, an edited ZIP entry, Cancel and repeated imports.

## Import error when local files are missing

When importing a folder from JSON, TXT, or a portable ZIP, press **Import folder**
as usual. If there are missing **external** PAK/ZIP paths, or bundled local files
need extraction, and Settings → Local mods folder is not configured to an
existing directory, import is rejected with a simple error: "Cannot import
this folder: configure a valid local mods folder in Settings first."

No warning is added to the preview, and the Import folder button stays enabled.
The selected folder and its settings are not modified by the rejected import.
After configuring a valid folder, try Import folder again; unresolved files
continue through the normal search and relocation warnings. Local files
*bundled inside a portable ZIP* require a destination even though they
do not count as missing external paths. Remote-only ZIPs need no extraction.
