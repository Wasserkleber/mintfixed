//! Profile JSON validation and import into persistent state.
use crate::state::{ModData_v0_1_0 as Data, ModGroup, ModOrGroup, ModProfile_v0_1_0 as Profile};
use std::collections::BTreeMap;

const PROFILE_FORMAT: &str = "mintfixed-profile-mod-list";
const PROFILE_VERSION: u32 = 1;
pub(crate) const MAX_PROFILE_JSON_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct ProfileExport {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) profile_name: String,
    pub(crate) mods: Vec<ModOrGroup>,
    pub(crate) groups: BTreeMap<String, ModGroup>,
}

/// Files exported before 0.5.0 keep a profile's own switches beside the folder's mods. Write
/// them into the mods, and split a folder used twice, as the profile itself was converted.
pub(crate) fn read_profile_json(bytes: &[u8]) -> Result<ProfileExport, serde_json::Error> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
    crate::state::own_exported_folders(&mut value);
    serde_json::from_value(value)
}

/// The ZIP wrapper has additional restrictions, but uses the same JSON schema.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileValidation {
    Json,
    Portable,
}

/// Shared validation for standalone profile JSON and ZIP-embedded profile JSON.
pub(crate) fn validate_profile(
    doc: &ProfileExport,
    target: ProfileValidation,
) -> Result<(), String> {
    let portable = target == ProfileValidation::Portable;
    if doc.format != PROFILE_FORMAT || doc.version != PROFILE_VERSION {
        return Err(if portable {
            "Unsupported profile definition format/version"
        } else {
            "Unsupported profile JSON format/version"
        }
        .into());
    }
    if doc.profile_name.trim().is_empty() {
        return Err(if portable {
            "Invalid profile name in portable ZIP"
        } else {
            "The exported profile has no name"
        }
        .into());
    }
    if portable && doc.profile_name.len() > 512 {
        return Err("Invalid profile name in portable ZIP".into());
    }
    if portable && (doc.mods.len() > 100_000 || doc.groups.len() > 10_000) {
        return Err("Profile definition has too many entries".into());
    }
    for (name, group) in &doc.groups {
        if name.trim().is_empty() || group.mods.iter().any(|m| m.spec.url.trim().is_empty()) {
            if portable {
                return Err(format!("Invalid folder definition: {name}"));
            }
            if name.trim().is_empty() {
                return Err("An exported folder has no name".into());
            }
            return Err(format!("Folder \"{name}\" contains an empty mod URL"));
        }
    }
    for entry in &doc.mods {
        match entry {
            ModOrGroup::Individual(mc) if mc.spec.url.trim().is_empty() => {
                return Err("Profile contains an empty mod URL".into());
            }
            ModOrGroup::Group { group_name, .. } if !doc.groups.contains_key(group_name) => {
                return Err(if portable {
                    format!("Profile refers to missing folder: {group_name}")
                } else {
                    format!("Profile refers to missing folder \"{group_name}\"")
                });
            }
            _ => {}
        }
    }
    Ok(())
}

/// Canonical snapshot: exports retain disabled entries.
pub(crate) fn snapshot_profile(data: &Data, profile_name: &str) -> Result<ProfileExport, String> {
    let profile = data
        .profiles
        .get(profile_name)
        .ok_or("The active profile no longer exists")?;
    if let Some(name) = profile.mods.iter().find_map(|entry| match entry {
        ModOrGroup::Group { group_name, .. } if !profile.groups.contains_key(group_name) => {
            Some(group_name)
        }
        _ => None,
    }) {
        return Err(format!("Profile refers to a missing folder: {name}"));
    }
    let export = ProfileExport {
        format: PROFILE_FORMAT.into(),
        version: PROFILE_VERSION,
        profile_name: profile_name.to_owned(),
        mods: profile.mods.clone(),
        groups: profile.groups.clone(),
    };
    validate_profile(&export, ProfileValidation::Json)?;
    Ok(export)
}

pub(crate) fn serialize_profile(data: &Data, profile_name: &str) -> Result<String, String> {
    let export = snapshot_profile(data, profile_name)?;
    serde_json::to_string_pretty(&export)
        .map_err(|error| format!("Could not serialize profile JSON: {error}"))
}

pub(crate) fn parse_profile(text: &str) -> Result<ProfileExport, String> {
    if text.len() > MAX_PROFILE_JSON_BYTES {
        return Err("Profile JSON must not exceed 8 MiB".into());
    }
    let export: ProfileExport =
        read_profile_json(text.as_bytes()).map_err(|e| format!("Invalid profile JSON: {e}"))?;
    validate_profile(&export, ProfileValidation::Json)?;
    Ok(export)
}

/// Prepare all data before modifying the saved state. Existing profiles and
/// their folders are never overwritten. New IDs avoid cross-profile collisions.
pub(crate) fn import_profile(
    data: &mut Data,
    text: &str,
    requested_name: &str,
) -> Result<String, String> {
    let export = parse_profile(text)?;
    let requested_name = requested_name.trim();
    let base_name = if requested_name.is_empty() {
        export.profile_name.trim()
    } else {
        requested_name
    };
    // Match Folder Settings: require the user to resolve a profile-name conflict.
    // Existing profiles must never be overwritten or silently renamed.
    if data.profiles.contains_key(base_name) {
        return Err("A profile with that name already exists.".into());
    }
    let profile_name = base_name.to_owned();

    // Only the folders the profile uses, with fresh identities throughout.
    let mut profile = Profile {
        id: crate::state::new_id(),
        mods: export.mods,
        groups: export.groups,
    };
    profile.tidy();
    let profile = profile.duplicate();
    data.profiles.insert(profile_name.clone(), profile);
    data.active_profile = profile_name.clone();
    Ok(profile_name)
}

#[cfg(test)]
mod tests;
