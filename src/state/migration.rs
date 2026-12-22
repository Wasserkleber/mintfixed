//! Version dispatch happens before deserialization: unknown versions must never
//! fall through an untagged legacy parser and then be overwritten on startup.
use super::validation::{invalid, validate_ids, validate_links, validate_shared_ids};
use super::*;
use serde_json::Value;
use std::{io::Write, path::Path};

const VERSION: &str = "0.5.0";
/// Stable IDs, but groups (0.3.0) or folders (0.4.0) shared between profiles.
const SHARED_VERSIONS: [&str; 2] = ["0.3.0", "0.4.0"];

pub(super) fn decode(bytes: &[u8]) -> Result<(VersionAnnotatedModData, bool), StateError> {
    let mut value: Value =
        serde_json::from_slice(bytes).context(ModDataDeserializationFailedSnafu)?;
    let version = value.get("version").cloned();
    let version = version.as_ref();
    let current = version.and_then(Value::as_str) == Some(VERSION);
    let mut data: ModData_v0_1_0 = match version {
        None | Some(Value::String(_))
            if version.is_none() || version.and_then(Value::as_str) == Some("0.0.0") =>
        {
            let legacy: ModData_v0_0_0 =
                serde_json::from_value(value).context(ModDataDeserializationFailedSnafu)?;
            legacy.into()
        }
        Some(Value::String(v)) if v == "0.1.0" || v == "0.2.0" => {
            split_shared_folders(&mut value)?;
            serde_json::from_value(value).context(ModDataDeserializationFailedSnafu)?
        }
        Some(Value::String(v)) if SHARED_VERSIONS.contains(&v.as_str()) => {
            validate_shared_ids(&value)?;
            split_shared_folders(&mut value)?;
            serde_json::from_value(value).context(ModDataDeserializationFailedSnafu)?
        }
        Some(Value::String(v)) if v == VERSION => {
            // Serde defaults are for migration only, never repair malformed current data silently.
            validate_ids(&value)?;
            serde_json::from_value(value).context(ModDataDeserializationFailedSnafu)?
        }
        _ => {
            return Err(StateError::UnsupportedModDataVersion {
                version: version.map(ToString::to_string).unwrap_or_default(),
            });
        }
    };
    validate_links(&data)?;
    // Repair nesting a hand edit may have broken.
    for profile in data.profiles.values_mut() {
        profile.tidy();
    }
    validate_ids(&serde_json::to_value(&data).context(CfgSerializationFailedSnafu)?)?;
    Ok((VersionAnnotatedModData::V0_5_0(data), !current))
}

/// The folders one profile uses, copied out of `shared` with the profile's switches applied.
fn own_folders(
    profile: &mut Value,
    shared: &serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>, StateError> {
    let mut own = serde_json::Map::new();
    let rows = profile.get_mut("mods").and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten().filter_map(Value::as_object_mut) {
        let Some(name) = row.get("group_name").and_then(Value::as_str) else {
            continue;
        };
        let name = name.to_owned();
        let mut folder = shared
            .get(&name)
            .ok_or_else(|| invalid(format!("missing shared folder: {name}")))?
            .clone();
        let overrides = row.remove("member_overrides");
        let attached_before = own.contains_key(&name);
        let mods = folder.get_mut("mods").and_then(Value::as_array_mut);
        for member in mods.into_iter().flatten().filter_map(Value::as_object_mut) {
            let switch = member
                .get("member_id")
                .and_then(Value::as_str)
                .and_then(|id| overrides.as_ref()?.get(id)?.as_bool());
            if let Some(enabled) = switch {
                member.insert("enabled".into(), enabled.into());
            }
            if attached_before {
                member.remove("id");
            }
        }
        let mut own_name = name.clone();
        if attached_before {
            // The same folder twice in one profile becomes two folders.
            if let Some(folder) = folder.as_object_mut() {
                folder.remove("id");
            }
            own_name = (2..)
                .map(|n| format!("{name} ({n})"))
                .find(|name| !own.contains_key(name) && !shared.contains_key(name))
                .expect("unbounded names");
            row.insert("group_name".into(), own_name.clone().into());
        }
        own.insert(own_name, folder);
    }
    Ok(own)
}

/// The same for a profile file exported before 0.5.0, whose folders are already its own.
/// Anything malformed is left for the import's own validation to report.
pub(crate) fn own_exported_folders(profile: &mut Value) {
    if let Some(shared) = profile.get("groups").and_then(Value::as_object).cloned()
        && let Ok(own) = own_folders(profile, &shared)
        && let Some(profile) = profile.as_object_mut()
    {
        let mut folders = shared;
        folders.extend(own);
        profile.insert("groups".into(), Value::Object(folders));
    }
}

/// Until 0.5.0 a folder was shared by every profile that attached it, and a profile could only
/// override which of its mods are on. Give each profile its own copy with those switches applied,
/// so every profile keeps installing exactly the same mods. Folders no profile uses are dropped;
/// they stay in the migration backup.
///
/// Copies keep their IDs, which only have to be unique within a profile, so each profile's
/// recorded history still finds its folders.
fn split_shared_folders(value: &mut Value) -> Result<(), StateError> {
    let shared = value
        .as_object_mut()
        .and_then(|root| root.remove("folders").or_else(|| root.remove("groups")));
    let shared = match shared {
        Some(Value::Object(shared)) => shared,
        None => return Err(invalid("missing folders")),
        Some(_) => return Err(invalid("invalid folders")),
    };
    let mut unused: std::collections::BTreeSet<_> = shared.keys().cloned().collect();
    let profiles = value.get_mut("profiles").and_then(Value::as_object_mut);
    for profile in profiles.into_iter().flat_map(|all| all.values_mut()) {
        let own = own_folders(profile, &shared)?;
        for row in profile
            .get("mods")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(name) = row.get("group_name").and_then(Value::as_str) {
                unused.remove(name);
            }
        }
        if let Some(profile) = profile.as_object_mut() {
            profile.insert("folders".into(), Value::Object(own));
        }
    }
    if !unused.is_empty() {
        tracing::info!(folders = ?unused, "Folders used by no profile were left out; they remain in the backup");
    }
    Ok(())
}

/// Test data written the old way, with folders beside the profiles.
#[cfg(test)]
pub(crate) fn from_shared(mut value: Value) -> ModData_v0_1_0 {
    split_shared_folders(&mut value).unwrap();
    serde_json::from_value(value).unwrap()
}

/// Preserve the original migration backup and every distinct legacy revision.
/// Reuse byte-identical backups on retries; never overwrite an existing backup.
pub(super) fn backup(source: &Path, bytes: &[u8]) -> Result<(), StateError> {
    let name = source
        .file_name()
        .ok_or_else(|| invalid("missing source filename"))?;
    for revision in 0..=9999 {
        let mut backup_name = name.to_os_string();
        if revision == 0 {
            backup_name.push(".pre-0.5.0.bak");
        } else {
            backup_name.push(format!(".pre-0.5.0.{revision}.bak"));
        }
        let path = source.with_file_name(backup_name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                file.sync_all()?;
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::read(&path)? == bytes {
                    return Ok(());
                }
                // Preserve an earlier revision; try another exclusive name.
            }
            Err(error) => return Err(error.into()),
        }
    }
    Err(invalid("too many distinct migration backups"))
}

#[cfg(test)]
pub(super) fn load(path: &Path, legacy_path: &Path) -> Result<VersionAnnotatedModData, StateError> {
    let (source, bytes) = match fs::read(path) {
        Ok(bytes) => (path, bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => match fs::read(legacy_path) {
            Ok(bytes) => (legacy_path, bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(VersionAnnotatedModData::default());
            }
            Err(error) => return Err(error.into()),
        },
        Err(error) => return Err(error.into()),
    };
    let (data, migrated) = decode(&bytes)?;
    if migrated || source != path {
        backup(source, &bytes)?;
        config::write_atomic(path, &data)?;
        // Keep profiles.json intact. Once mod_data.json exists it takes precedence.
    }
    Ok(data)
}

/// Native reads must never turn a disappearing file into default state.
pub(super) fn load_existing(path: &Path) -> Result<VersionAnnotatedModData, StateError> {
    let bytes = fs::read(path)?;
    let (data, migrated) = decode(&bytes)?;
    if migrated {
        backup(path, &bytes)?;
        config::write_atomic(path, &data)?;
    }
    Ok(data)
}

impl From<ModProfile_v0_0_0> for ModProfile_v0_1_0 {
    fn from(_legacy: ModProfile_v0_0_0) -> Self {
        // The migration requires `ModData` to handle instead.
        unimplemented!("migration requires handling from `ModData`")
    }
}

impl From<ModData_v0_0_0> for ModData_v0_1_0 {
    fn from(legacy: ModData_v0_0_0) -> Self {
        let mut new_profiles = Vec::new();
        for (name, profile) in legacy.profiles {
            let new_profile = ModProfile_v0_1_0 {
                id: crate::state::new_id(),
                mods: profile
                    .mods
                    .into_iter()
                    .map(ModOrGroup::Individual)
                    .collect(),
                groups: BTreeMap::new(),
            };
            new_profiles.push((name, new_profile));
        }

        Self {
            active_profile: legacy.active_profile,
            profiles: new_profiles.into_iter().collect(),
            bitfix_scripts: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn old(version: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"version": version, "active_profile":"A",
            "profiles": {
                "A": {"mods":[
                    {"group_name":"Tools","enabled":true,"member_overrides":{"old-member":false}},
                    {"group_name":"Tools","enabled":false},
                    {"spec":{"url":"same"},"required":false,"priority":9},
                    {"spec":{"url":"same"},"required":false,"enabled":false}
                ]},
                "B": {"mods":[{"group_name":"Tools","enabled":true}]}
            }, "groups":{"Tools":{"description":"Tools help","mods":[
                {"spec":{"url":"shared"},"description":"Member help","member_id":"old-member","required":true,"enabled":true,"priority":7},
                {"spec":{"url":"shared"},"required":false,"enabled":false}
            ]}}
        })).unwrap()
    }

    fn strip_ids(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("id");
                map.remove("member_id");
                for child in map.values_mut() {
                    strip_ids(child);
                }
            }
            Value::Array(items) => {
                for child in items {
                    strip_ids(child);
                }
            }
            _ => {}
        }
    }

    /// What the shared-folder rules install, worked out from the raw file.
    fn installed_before(file: &Value, profile: &str) -> Vec<(String, i64)> {
        let on = |value: &Value| value["enabled"].as_bool().unwrap_or(true);
        let folders = file.get("folders").unwrap_or(&file["groups"]);
        let rows = file["profiles"][profile]["mods"].as_array().unwrap();
        let mut installed = Vec::new();
        for row in rows {
            let Some(name) = row["group_name"].as_str() else {
                if on(row) {
                    installed.push(row.clone());
                }
                continue;
            };
            let mut around = Some(row);
            let mut open = true;
            while let Some(folder) = around {
                open &= on(folder);
                around = rows
                    .iter()
                    .find(|other| !folder["parent"].is_null() && other["id"] == folder["parent"]);
            }
            for member in folders[name]["mods"].as_array().unwrap() {
                let switch = member["member_id"]
                    .as_str()
                    .and_then(|id| row["member_overrides"][id].as_bool());
                if open && switch.unwrap_or_else(|| on(member)) {
                    installed.push(member.clone());
                }
            }
        }
        let mut installed: Vec<_> = installed
            .iter()
            .map(|mc| {
                let url = mc["spec"]["url"].as_str().unwrap().to_owned();
                (url, mc["priority"].as_i64().unwrap_or(0))
            })
            .collect();
        installed.sort_by_key(|(_, priority)| std::cmp::Reverse(*priority));
        installed
    }

    fn assert_same_installation(before: &Value, after: &ModData_v0_1_0) {
        for profile in after.profiles.keys() {
            let expected: Vec<_> = installed_before(before, profile)
                .into_iter()
                .map(|(url, _)| url)
                .collect();
            let actual: Vec<_> = after
                .ordered_install_specs(profile)
                .into_iter()
                .map(|spec| spec.url)
                .collect();
            assert_eq!(actual, expected, "profile {profile}");
        }
    }

    #[test]
    fn migrate_preserves_order_duplicates_switches_and_reloads_identically() {
        for version in ["0.1.0", "0.2.0"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mod_data.json");
            let bytes = old(version);
            fs::write(&path, &bytes).unwrap();
            let data = load(&path, &dir.path().join("profiles.json")).unwrap();
            assert_eq!(
                fs::read(dir.path().join("mod_data.json.pre-0.5.0.bak")).unwrap(),
                bytes
            );
            assert_same_installation(&serde_json::from_slice(&bytes).unwrap(), &data);
            // Attached twice in profile A, so it became two folders there.
            assert_eq!(data.profiles["A"].groups.len(), 2);
            let folder = &data.profiles["A"].groups["Tools"];
            assert_eq!(folder.description.as_deref(), Some("Tools help"));
            assert_eq!(
                (folder.mods[0].priority, folder.mods[0].required),
                (7, true)
            );
            assert!(!folder.mods[0].enabled);
            assert!(data.profiles["B"].groups["Tools"].mods[0].enabled);
            let saved = fs::read(&path).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&saved).unwrap()["version"],
                VERSION
            );
            let again = load(&path, &dir.path().join("profiles.json")).unwrap();
            assert_eq!(
                serde_json::to_value(&again).unwrap(),
                serde_json::to_value(&data).unwrap()
            );
            assert_eq!(fs::read(&path).unwrap(), saved);
            let mut enabled = Vec::new();
            data.for_each_enabled_mod("A", |m| enabled.push(m.spec.url.clone()));
            assert_eq!(enabled, ["same"]);
        }
    }

    #[test]
    fn legacy_profiles_are_backed_up_and_retained() {
        for tagged in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mod_data.json");
            let legacy = dir.path().join("profiles.json");
            let mut value = json!({"active_profile":"p", "profiles":{"p":{"mods":[
                {"spec":{"url":"a"}, "required":false, "enabled":false, "priority":4}
            ]}}});
            if tagged {
                value["version"] = json!("0.0.0");
            }
            let bytes = serde_json::to_vec(&value).unwrap();
            fs::write(&legacy, &bytes).unwrap();
            let data = load(&path, &legacy).unwrap();
            assert_eq!(data.profiles["p"].mods.len(), 1);
            assert_eq!(fs::read(&legacy).unwrap(), bytes);
            assert_eq!(
                fs::read(dir.path().join("profiles.json.pre-0.5.0.bak")).unwrap(),
                bytes
            );
            assert!(path.exists());
        }
    }

    #[test]
    fn unsupported_or_malformed_data_is_never_rewritten() {
        let (current, _) = decode(&old("0.1.0")).unwrap();
        let good = serde_json::to_value(current).unwrap();
        let mut missing = good.clone();
        missing["profiles"]["A"]
            .as_object_mut()
            .unwrap()
            .remove("id");
        let mut duplicate = good.clone();
        duplicate["profiles"]["B"]["id"] = duplicate["profiles"]["A"]["id"].clone();
        let mut bad_id = good.clone();
        bad_id["profiles"]["A"]["folders"]["Tools"]["id"] = json!("broken");
        let mut dangling = good.clone();
        dangling["profiles"]["A"]["folders"] = json!({});
        let mut invalid_version = good;
        invalid_version["version"] = json!(null);
        for bytes in [
            old("99.0.0"),
            b"{broken".to_vec(),
            serde_json::to_vec(&missing).unwrap(),
            serde_json::to_vec(&duplicate).unwrap(),
            serde_json::to_vec(&bad_id).unwrap(),
            serde_json::to_vec(&dangling).unwrap(),
            serde_json::to_vec(&invalid_version).unwrap(),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mod_data.json");
            fs::write(&path, &bytes).unwrap();
            assert!(load(&path, &dir.path().join("profiles.json")).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(!dir.path().join("mod_data.json.pre-0.5.0.bak").exists());
        }
    }

    #[test]
    fn interrupted_migration_reuses_matching_backup_and_preserves_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod_data.json");
        let legacy_path = dir.path().join("profiles.json");
        let bytes = old("0.1.0");
        fs::write(&path, &bytes).unwrap();
        let backup_path = dir.path().join("mod_data.json.pre-0.5.0.bak");
        let second_backup = dir.path().join("mod_data.json.pre-0.5.0.1.bak");
        fs::write(&backup_path, b"an earlier original").unwrap();

        load(&path, &legacy_path).unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), b"an earlier original");
        assert_eq!(fs::read(&second_backup).unwrap(), bytes);

        // An interrupted retry must reuse the matching backup.
        fs::write(&path, &bytes).unwrap();
        load(&path, &legacy_path).unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), b"an earlier original");
        assert_eq!(fs::read(&second_backup).unwrap(), bytes);
        assert!(!dir.path().join("mod_data.json.pre-0.5.0.2.bak").exists());
    }

    #[test]
    fn version_switch_1_3_beta_1_3_beta_keeps_distinct_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod_data.json");
        let legacy_path = dir.path().join("profiles.json");
        let first_legacy = old("0.1.0");
        fs::write(&path, &first_legacy).unwrap();

        // First beta launch migrates the original 1.3 configuration.
        load(&path, &legacy_path).unwrap();
        let initial_backup = dir.path().join("mod_data.json.pre-0.5.0.bak");
        assert_eq!(fs::read(&initial_backup).unwrap(), first_legacy);

        // Simulate 1.3 rewriting the legacy file with a modified mod switch.
        let mut revised: Value = serde_json::from_slice(&first_legacy).unwrap();
        revised["profiles"]["A"]["mods"][2]["enabled"] = json!(false);
        let second_legacy = serde_json::to_vec(&revised).unwrap();
        assert_ne!(first_legacy, second_legacy);
        fs::write(&path, &second_legacy).unwrap();

        // Beta must migrate again without replacing the first backup.
        let migrated = load(&path, &legacy_path).unwrap();
        let second_backup = dir.path().join("mod_data.json.pre-0.5.0.1.bak");
        assert_eq!(fs::read(&initial_backup).unwrap(), first_legacy);
        assert_eq!(fs::read(&second_backup).unwrap(), second_legacy);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap()["version"],
            VERSION
        );
        let mut enabled = Vec::new();
        migrated.for_each_enabled_mod("A", |m| enabled.push(m.spec.url.clone()));
        assert!(enabled.is_empty());

        // A normal beta restart must not create another migration backup.
        let reloaded = load(&path, &legacy_path).unwrap();
        assert_eq!(
            serde_json::to_value(&reloaded).unwrap(),
            serde_json::to_value(&migrated).unwrap()
        );
        assert!(!dir.path().join("mod_data.json.pre-0.5.0.2.bak").exists());

        // Yet another distinct 1.3 revision gets its own numbered backup.
        let mut revised_again: Value = serde_json::from_slice(&second_legacy).unwrap();
        revised_again["profiles"]["A"]["mods"][2]["enabled"] = json!(true);
        revised_again["profiles"]["A"]["mods"][2]["priority"] = json!(5);
        let third_legacy = serde_json::to_vec(&revised_again).unwrap();
        fs::write(&path, &third_legacy).unwrap();
        load(&path, &legacy_path).unwrap();
        assert_eq!(fs::read(&initial_backup).unwrap(), first_legacy);
        assert_eq!(fs::read(&second_backup).unwrap(), second_legacy);
        assert_eq!(
            fs::read(dir.path().join("mod_data.json.pre-0.5.0.2.bak")).unwrap(),
            third_legacy
        );
    }

    #[test]
    fn copy_profile_uses_fresh_occurrence_ids_and_retains_shared_switches() {
        let (data, _) = decode(&old("0.1.0")).unwrap();
        let original = &data.profiles["A"];
        let copy = original.duplicate();
        assert_ne!(copy.id, original.id);
        for (a, b) in original.mods.iter().zip(&copy.mods) {
            assert_ne!(a.id(), b.id());
        }
        let mut expected = serde_json::to_value(original).unwrap();
        let mut actual = serde_json::to_value(&copy).unwrap();
        strip_ids(&mut expected);
        strip_ids(&mut actual);
        assert_eq!(actual, expected);
        assert_ne!(copy.groups["Tools"].id, original.groups["Tools"].id);
    }
    #[test]
    fn failed_backup_or_commit_leaves_original_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("profiles.json");
        let bytes = old("0.1.0");
        fs::write(&legacy, &bytes).unwrap();
        let backup_path = dir.path().join("profiles.json.pre-0.5.0.bak");
        fs::create_dir(&backup_path).unwrap();
        let path = dir.path().join("mod_data.json");
        assert!(load(&path, &legacy).is_err());
        assert!(!path.exists());
        assert_eq!(fs::read(&legacy).unwrap(), bytes);
        fs::remove_dir(&backup_path).unwrap();
        let bad_target = dir.path().join("missing-directory/mod_data.json");
        assert!(load(&bad_target, &legacy).is_err());
        assert!(!bad_target.exists());
        assert_eq!(fs::read(&legacy).unwrap(), bytes);
        assert_eq!(fs::read(&backup_path).unwrap(), bytes);
    }
    #[test]
    fn first_run_preset_has_valid_persistent_ids_and_is_not_reapplied() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = crate::Dirs::from_path(dir.path()).unwrap();
        let state = State::init(dirs).unwrap();
        let original = serde_json::to_value(state.mod_data.deref()).unwrap();
        assert_eq!(original["version"], VERSION);
        validate_ids(&original).unwrap();
        drop(state);
        let reloaded = State::init(crate::Dirs::from_path(dir.path()).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(reloaded.mod_data.deref()).unwrap(),
            original
        );
        assert!(
            !dir.path()
                .join("config/mod_data.json.pre-0.5.0.bak")
                .exists()
        );
    }

    /// Two profiles sharing folders with different switches and one nested folder, as 0.4.0
    /// wrote it, or the flat groups of 0.3.0.
    fn shared_file(version: &str) -> Vec<u8> {
        let id = |n: u32| format!("{n:032x}");
        let mut file = json!({
            "version": version, "active_profile": "A",
            "profiles": {
                "A": {"id": id(1), "mods": [
                    {"id": id(2), "group_name": "Tools", "enabled": true, "parent": id(4),
                        "member_overrides": {"m": false}},
                    {"id": id(4), "group_name": "Outer", "enabled": true},
                    {"id": id(3), "spec": {"url": "loose"}, "required": false, "enabled": true}
                ]},
                "B": {"id": id(10), "mods": [
                    {"id": id(11), "group_name": "Tools", "enabled": true, "parent": id(12),
                        "member_overrides": {"n": true}},
                    {"id": id(12), "group_name": "Outer", "enabled": false},
                    {"id": id(13), "group_name": "Own", "enabled": true}
                ]},
                "C": {"id": id(14), "mods": [
                    {"id": id(15), "group_name": "Tools", "enabled": true,
                        "member_overrides": {"n": true}}
                ]}
            },
            "folders": {
                "Tools": {"id": id(5), "tint_color": "red", "mods": [
                    {"id": id(6), "spec": {"url": "a"}, "required": false, "enabled": true, "member_id": "m"},
                    {"id": id(7), "spec": {"url": "b"}, "required": false, "enabled": true, "priority": 3},
                    {"id": id(16), "spec": {"url": "n"}, "required": false, "enabled": false, "member_id": "n"}
                ]},
                "Outer": {"id": id(8), "mods": [
                    {"id": id(9), "spec": {"url": "c"}, "required": false, "enabled": true}
                ]},
                "Own": {"id": id(17), "mods": [
                    {"id": id(18), "spec": {"url": "d"}, "required": false, "enabled": true}
                ]},
                "Unused": {"id": id(19), "mods": []}
            },
            "bitfix_scripts": []
        });
        if version == "0.3.0" {
            let folders = file.as_object_mut().unwrap().remove("folders").unwrap();
            file["groups"] = folders;
            for profile in file["profiles"].as_object_mut().unwrap().values_mut() {
                for row in profile["mods"].as_array_mut().unwrap() {
                    row.as_object_mut().unwrap().remove("parent");
                }
            }
        }
        serde_json::to_vec_pretty(&file).unwrap()
    }

    fn groups_file() -> Vec<u8> {
        shared_file("0.3.0")
    }

    #[test]
    fn every_profile_gets_its_own_folders_and_installs_the_same_mods() {
        for version in SHARED_VERSIONS {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("mintfixed-mod_data.json");
            let bytes = shared_file(version);
            fs::write(&path, &bytes).unwrap();
            let data = load_existing(&path).unwrap();
            let backup = dir.path().join("mintfixed-mod_data.json.pre-0.5.0.bak");
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert_same_installation(&serde_json::from_slice(&bytes).unwrap(), &data);
            let names = |profile: &str| {
                let groups = &data.profiles[profile].groups;
                groups.keys().cloned().collect::<Vec<_>>()
            };
            assert_eq!(names("A"), ["Outer", "Tools"]);
            assert_eq!(names("B"), ["Outer", "Own", "Tools"]);
            assert_eq!(names("C"), ["Tools"]);
            let tools = &data.profiles["A"].groups["Tools"];
            assert_eq!(tools.tint_color.as_deref(), Some("red"));
            // Kept, so the recorded history of each profile still finds its folders.
            assert_eq!(tools.id, data.profiles["B"].groups["Tools"].id);
            let nested = version == "0.4.0";
            let rows = &data.profiles["A"].mods;
            assert_eq!(folders::is_inside(rows, 0, 1), nested);

            // Later starts neither convert nor back up again.
            let saved = fs::read(&path).unwrap();
            load_existing(&path).unwrap();
            assert_eq!(fs::read(&path).unwrap(), saved);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
            // The backup itself can still be loaded.
            assert!(decode(&fs::read(&backup).unwrap()).unwrap().1);
        }
    }

    #[test]
    fn groups_are_not_converted_when_the_backup_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mintfixed-mod_data.json");
        let bytes = groups_file();
        fs::write(&path, &bytes).unwrap();
        fs::create_dir(dir.path().join("mintfixed-mod_data.json.pre-0.5.0.bak")).unwrap();
        assert!(load_existing(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn first_start_from_a_shared_file_keeps_a_backup_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = crate::Dirs::from_path(dir.path()).unwrap();
        let shared = dirs.config_dir.join("mod_data.json");
        let bytes = groups_file();
        fs::write(&shared, &bytes).unwrap();
        let config_dir = dirs.config_dir.clone();
        let state = State::init(dirs).unwrap();
        assert_eq!(state.mod_data.get_active_profile().groups.len(), 2);
        assert_ne!(fs::read(&shared).unwrap(), bytes);
        assert_eq!(
            fs::read(config_dir.join("mod_data.json.pre-0.5.0.bak")).unwrap(),
            bytes
        );
    }
}
