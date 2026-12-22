use super::*;
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn invalid(reason: impl Into<String>) -> StateError {
    StateError::InvalidModData {
        reason: reason.into(),
    }
}

fn check_id(value: &Value, seen: &mut HashSet<String>) -> Result<(), StateError> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("missing stable ID"))?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("malformed stable ID"));
    }
    if !seen.insert(id.to_ascii_lowercase()) {
        return Err(invalid("duplicate stable ID"));
    }
    Ok(())
}

/// Before 0.5.0: folders beside the profiles, every ID unique in the whole file.
pub(super) fn validate_shared_ids(value: &Value) -> Result<(), StateError> {
    let mut seen = HashSet::new();
    for collection in ["profiles", "folders"] {
        let entries = value
            .get(collection)
            .or_else(|| value.get("groups").filter(|_| collection == "folders"))
            .and_then(Value::as_object)
            .ok_or_else(|| invalid(format!("missing {collection}")))?;
        for entry in entries.values() {
            check_with_mods(entry, &mut seen)?;
        }
    }
    check_scripts(value, &mut seen)
}

/// Profiles, their rows and the global scripts are unique in the whole file. Folders and their
/// mods are always looked up through their profile, so they are unique within it.
pub(super) fn validate_ids(value: &Value) -> Result<(), StateError> {
    let mut seen = HashSet::new();
    let profiles = value
        .get("profiles")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("missing profiles"))?;
    for profile in profiles.values() {
        check_with_mods(profile, &mut seen)?;
        let folders = profile
            .get("folders")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("missing folders"))?;
        let mut in_profile = HashSet::new();
        for folder in folders.values() {
            check_with_mods(folder, &mut in_profile)?;
        }
    }
    check_scripts(value, &mut seen)
}

fn check_with_mods(entry: &Value, seen: &mut HashSet<String>) -> Result<(), StateError> {
    check_id(entry, seen)?;
    for row in entry
        .get("mods")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("missing ordered mod list"))?
    {
        check_id(row, seen)?;
    }
    Ok(())
}

fn check_scripts(value: &Value, seen: &mut HashSet<String>) -> Result<(), StateError> {
    if let Some(scripts) = value.get("bitfix_scripts") {
        let scripts = scripts
            .as_array()
            .ok_or_else(|| invalid("invalid global Bitfix scripts"))?;
        for script in scripts {
            check_id(script, seen)?;
        }
    }
    Ok(())
}

pub(super) fn validate_links(data: &ModData_v0_1_0) -> Result<(), StateError> {
    if !data.profiles.contains_key(&data.active_profile) {
        return Err(invalid("active profile does not exist"));
    }
    for profile in data.profiles.values() {
        let mut names = HashSet::new();
        for row in &profile.mods {
            if let ModOrGroup::Group { group_name, .. } = row {
                if !profile.groups.contains_key(group_name) {
                    return Err(invalid(format!("missing folder: {group_name}")));
                }
                if !names.insert(group_name) {
                    return Err(invalid(format!("folder used twice: {group_name}")));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/mod_data_tests.rs"]
mod mod_data_tests;

#[cfg(test)]
#[path = "tests/effective_selection_tests.rs"]
mod effective_selection_tests;

#[cfg(test)]
#[path = "tests/state_reliability_tests.rs"]
mod state_reliability_tests;
