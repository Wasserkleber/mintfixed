# Folders

Mods are organised in folders, which can contain other folders. They replace groups.

- Every profile has its own folders. Changing, renaming or removing one never affects another
  profile. To use a folder elsewhere, right-click it and choose **Copy to profile**: the copy
  includes the folders inside it and is independent from then on.
- Right-click a folder to rename, duplicate, move or remove it, or to create a folder inside it.
- A mod is installed only if it, its folder and every folder around that are switched on.
- Inside a folder, subfolders come first, then the folder's own mods. Mods of equal priority
  install in the order shown.
- Removing a folder removes everything inside it, mods and folders, from the profile. After the
  next installation it can be brought back from the installation history, with everything that
  was inside.

## Conversion of existing data

Mod data 0.5.0 gave every profile its own folders. Before that they were called groups and were
shared between profiles. On the first start every profile gets its own copy of each folder it
uses, with the same mods, order, colors and that profile's switches, so it installs exactly what
it did before. A folder used twice in one profile becomes two, the second named "name (2)".
Folders that no profile uses are left out; they are only in the backup.

Before the file is converted it is copied, unchanged, next to itself:

- `mintfixed-mod_data.json.pre-0.5.0.bak`
- `mod_data.json.pre-0.5.0.bak`, when the data comes from a shared `mod_data.json` on first start

Existing backups are never overwritten (another one gets a number), and if the backup can't be
written nothing is converted and the app does not start.

The installation history starts again: entries from before can't be reverted. The old file is kept
as `installation_history.old-<time>.json` for reference; the app doesn't read it.

Older builds refuse a 0.5.0 file rather than misreading it. To go back to one, close the app and
replace `mintfixed-mod_data.json` with the backup. To bring old profiles back into the current
build, use **Import profiles from backup…** in the settings.

## On disk

Each profile has `folders`, by name, and an ordered list `mods` with one row per folder or loose
mod. A folder row may have a `parent`: the `id` of the folder row it is inside. A missing parent
or a loop is read as the top level and repaired.

IDs of folders and their mods are unique within a profile, not in the whole file.
