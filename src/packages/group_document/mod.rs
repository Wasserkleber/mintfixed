//! JSON/TXT group documents, import preparation and export paths.
use crate::providers::ModSpecification;
use crate::state::{
    ModConfig, ModData_v0_1_0 as Data, ModGroup, ModOrGroup, attach_group as attach,
};
use std::collections::HashSet;

#[derive(Clone)]
pub(crate) struct PendingGroupImport {
    pub(crate) suggested_name: Option<String>,
    pub(crate) tree: FolderTree,
}

/// A folder with everything inside it, apart from any profile.
#[derive(Clone)]
pub(crate) struct FolderTree {
    pub(crate) group: ModGroup,
    /// The folder's switch, if the file includes one.
    pub(crate) enabled: Option<bool>,
    /// All folders inside, each one before the folder around it.
    pub(crate) inside: Vec<InnerFolder>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct InnerFolder {
    pub(crate) name: String,
    /// The folder of `inside` around this one; none directly in the exported folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    pub(crate) enabled: bool,
    pub(crate) folder: ModGroup,
}

impl From<ModGroup> for FolderTree {
    fn from(group: ModGroup) -> Self {
        Self {
            group,
            enabled: None,
            inside: Vec::new(),
        }
    }
}

impl FolderTree {
    /// Every mod, in the order the list shows and installs them.
    pub(crate) fn mods(&self) -> impl Iterator<Item = &ModConfig> {
        let inside = self.inside.iter().map(|inner| &inner.folder);
        inside.chain([&self.group]).flat_map(|group| &group.mods)
    }

    pub(crate) fn mods_mut(&mut self) -> impl Iterator<Item = &mut ModConfig> {
        let inside = self.inside.iter_mut().map(|inner| &mut inner.folder);
        inside
            .chain([&mut self.group])
            .flat_map(|group| &mut group.mods)
    }

    /// One mod path or URL per line. Text can't hold folders, so all mods share one list.
    pub(crate) fn mod_list(&self) -> Result<String, String> {
        let urls: Vec<_> = self.mods().map(|m| m.spec.url.as_str()).collect();
        if urls.iter().any(|url| url.contains(['\n', '\r'])) {
            return Err("A mod URL contains a newline and cannot be exported to TXT".into());
        }
        Ok(urls.join("\n") + "\n")
    }

    fn validate(&self) -> Result<(), String> {
        for (index, inner) in self.inside.iter().enumerate() {
            let later = &self.inside[index + 1..];
            if inner.name.trim().is_empty() || later.iter().any(|other| other.name == inner.name) {
                return Err("The folders inside have empty or duplicate names".into());
            }
            // Always in a later one, so they can't be inside each other in a circle.
            if let Some(parent) = &inner.parent
                && !later.iter().any(|other| other.name == *parent)
            {
                return Err(format!("Folder \"{}\" has no valid place", inner.name));
            }
        }
        if self.mods().any(|m| m.spec.url.trim().is_empty()) {
            return Err("The folder contains an empty mod URL".into());
        }
        Ok(())
    }
}

const GROUP_EXPORT_FORMAT: &str = "mintfixed-groups";
/// Without folders inside, a file is the same as before and older versions can read it. With
/// them it is version 2, which older versions refuse rather than leaving the folders out.
pub(super) const PLAIN_VERSION: u32 = 1;
pub(super) const NESTED_VERSION: u32 = 2;

/// JSON retains the member configs (including mod URLs, enabled switches and priorities).
/// Plain .txt exports deliberately contain only the URLs, like MINT's mod export.
#[derive(serde::Serialize, serde::Deserialize)]
struct GroupExportFile {
    format: String,
    version: u32,
    groups: std::collections::BTreeMap<String, ModGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders_inside: Vec<InnerFolder>,
}

/// A folder of the active profile with its own switch and everything inside it.
pub(crate) fn snapshot_group(data: &Data, name: &str) -> Result<FolderTree, String> {
    let profile = data
        .try_get_active_profile()
        .ok_or("The active profile no longer exists")?;
    let group = profile
        .groups
        .get(name)
        .ok_or("The selected folder no longer exists")?
        .clone();
    let mut tree = FolderTree::from(group);
    let Some(top) = profile.folder_index(name) else {
        return Ok(tree);
    };
    let row = |index: usize| match &profile.mods[index] {
        ModOrGroup::Group {
            group_name,
            enabled,
            ..
        } => Some((group_name, *enabled)),
        ModOrGroup::Individual(_) => None,
    };
    tree.enabled = row(top).map(|(_, enabled)| enabled);
    for index in crate::state::folders::descendants(&profile.mods, top) {
        let Some((name, enabled)) = row(index) else {
            continue;
        };
        tree.inside.push(InnerFolder {
            name: name.clone(),
            parent: crate::state::folders::parent_index(&profile.mods, index)
                .filter(|parent| *parent != top)
                .and_then(row)
                .map(|(name, _)| name.clone()),
            enabled,
            folder: profile
                .groups
                .get(name)
                .ok_or_else(|| format!("Profile refers to a missing folder: {name}"))?
                .clone(),
        });
    }
    Ok(tree)
}

pub(crate) fn serialize_folder(name: &str, tree: &FolderTree) -> Result<String, String> {
    serde_json::to_string_pretty(&GroupExportFile {
        format: GROUP_EXPORT_FORMAT.to_owned(),
        version: if tree.inside.is_empty() {
            PLAIN_VERSION
        } else {
            NESTED_VERSION
        },
        groups: std::collections::BTreeMap::from([(name.to_owned(), tree.group.clone())]),
        group_enabled: tree.enabled,
        folders_inside: tree.inside.clone(),
    })
    .map_err(|e| format!("Failed to serialize folder: {e}"))
}

pub(crate) fn serialize_single_group(data: &Data, name: &str) -> Result<String, String> {
    serialize_folder(name, &snapshot_group(data, name)?)
}

fn parse_groups_json(text: &str) -> Result<GroupExportFile, String> {
    let export: GroupExportFile =
        serde_json::from_str(text).map_err(|e| format!("Invalid folder export JSON: {e}"))?;
    if export.format != GROUP_EXPORT_FORMAT
        || !matches!(export.version, PLAIN_VERSION | NESTED_VERSION)
    {
        return Err("Unsupported folder export format/version".into());
    }
    if export.groups.is_empty() {
        return Err("This export contains no folders".into());
    }
    for (name, group) in &export.groups {
        if name.trim().is_empty() {
            return Err("An imported folder has an empty name".into());
        }
        if group.mods.iter().any(|m| m.spec.url.trim().is_empty()) {
            return Err(format!("Folder \"{name}\" contains an empty mod URL"));
        }
    }
    Ok(export)
}

pub(crate) fn parse_mod_list_txt(
    text: &str,
    group_name: &str,
) -> Result<std::collections::BTreeMap<String, crate::state::ModGroup>, String> {
    let group_name = group_name.trim();
    if group_name.is_empty() {
        return Err("Cannot determine a folder name from the filename".into());
    }
    let mut seen = HashSet::new();
    let mods = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| seen.insert((*line).to_owned()))
        .map(|url| ModConfig {
            id: crate::state::new_id(),
            description: None,
            spec: ModSpecification::new(url.to_owned()),
            enabled: true,
            required: false,
            priority: 0,
            ignored_dependencies: Vec::new(),
        })
        .collect::<Vec<_>>();
    if mods.is_empty() {
        return Err("The mod list is empty".into());
    }
    Ok(std::collections::BTreeMap::from([(
        group_name.to_owned(),
        crate::state::ModGroup {
            tint_color: None,
            id: crate::state::new_id(),
            mods,
            description: None,
        },
    )]))
}

/// Read exactly one group and defer insertion until the user confirms its name.
pub(crate) fn parse_single_group_json(text: &str) -> Result<PendingGroupImport, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;

    let (name, group, inside) = if value.get("groups").is_some() {
        // Existing mintfixed bundle format. Do not silently import one group
        // from a file containing several groups.
        let export = parse_groups_json(text)?;
        if export.groups.len() != 1 {
            return Err("Select a JSON file containing exactly one folder".into());
        }
        let (name, group) = export.groups.into_iter().next().unwrap();
        (Some(name), group, export.folders_inside)
    } else {
        if let Some(format) = value.get("format")
            && (format.as_str() != Some("mintfixed-group")
                || value.get("version").and_then(|v| v.as_u64()) != Some(1))
        {
            return Err("Unsupported folder export format/version".into());
        }
        // Also accept one bare ModGroup or { "name": "...", "group": {...} }.
        let content = value.get("group").unwrap_or(&value);
        if content.get("mods").is_none() {
            return Err("This JSON file does not contain a folder".into());
        }
        let group = serde_json::from_value(content.clone())
            .map_err(|e| format!("Invalid folder data: {e}"))?;
        let name = value
            .get("name")
            .or_else(|| content.get("name"))
            .and_then(|name| name.as_str())
            .map(str::to_owned);
        (name, group, Vec::new())
    };

    let tree = FolderTree {
        group,
        enabled: value
            .get("group_enabled")
            .and_then(serde_json::Value::as_bool),
        inside,
    };
    tree.validate()?;
    Ok(PendingGroupImport {
        suggested_name: name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty()),
        tree,
    })
}

pub(crate) fn read_single_group_import(
    path: &std::path::Path,
) -> Result<PendingGroupImport, String> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return super::group::inspect_bundle(path);
    }

    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Cannot read file: {e}"))?
        .len();
    if size > MAX_BYTES {
        return Err("Folder import files must not exceed 8 MiB".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read file: {e}"))?;
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("json") {
        parse_single_group_json(&text)
    } else if extension.eq_ignore_ascii_case("txt") {
        // TXT is a list of URLs/paths; the filename is not group metadata.
        let mut parsed = parse_mod_list_txt(&text, "Temporary import")?;
        Ok(PendingGroupImport {
            suggested_name: None,
            tree: parsed.remove("Temporary import").unwrap().into(),
        })
    } else {
        Err("Select a .json folder export or a .txt mod list".into())
    }
}

/// Import a folder with everything inside it at the top of the active profile, and restore the
/// switches. Files without a switch leave the folder on. Names already taken by other folders
/// get a number inside.
pub(crate) fn import_single_group(
    data: &mut Data,
    name: &str,
    pending: &PendingGroupImport,
) -> Result<(), String> {
    let tree = &pending.tree;
    tree.validate()?;
    import_groups(
        data,
        std::collections::BTreeMap::from([(name.to_owned(), tree.group.clone())]),
    )?;
    let profile = data.get_active_profile_mut();
    let Some(ModOrGroup::Group { id, enabled, .. }) = profile.mods.first_mut() else {
        return Err("The folder could not be added".into());
    };
    *enabled = tree.enabled.unwrap_or(true);
    let top = id.clone();
    let ids: std::collections::HashMap<&str, String> = tree
        .inside
        .iter()
        .map(|inner| (inner.name.as_str(), crate::state::new_id()))
        .collect();
    let mut rows = Vec::new();
    for inner in &tree.inside {
        let group_name = profile.free_folder_name(inner.name.trim());
        profile
            .groups
            .insert(group_name.clone(), inner.folder.duplicate());
        let around = inner.parent.as_deref().and_then(|name| ids.get(name));
        rows.push(ModOrGroup::Group {
            id: ids[inner.name.as_str()].clone(),
            group_name,
            enabled: inner.enabled,
            parent: Some(around.unwrap_or(&top).clone()),
        });
    }
    profile.mods.splice(0..0, rows);
    profile.tidy();
    Ok(())
}

/// Import never overwrites existing groups. All imported names are unique and
/// all imported groups go into the active profile.
pub(crate) fn import_groups(
    data: &mut Data,
    incoming: std::collections::BTreeMap<String, crate::state::ModGroup>,
) -> Result<Vec<String>, String> {
    if incoming.is_empty() {
        return Err("Nothing to import".into());
    }
    // Prepare and validate everything before mutating the saved state.
    let profile = data.get_active_profile_mut();
    let mut reserved: HashSet<String> = profile.groups.keys().cloned().collect();
    let mut prepared = Vec::new();
    for (name, mut group) in incoming {
        let base = name.trim();
        if base.is_empty() || group.mods.iter().any(|m| m.spec.url.trim().is_empty()) {
            return Err("Import contains an empty folder name or mod URL".into());
        }
        let mut candidate = base.to_owned();
        if reserved.contains(&candidate) {
            candidate = format!("{base} (imported)");
            let mut suffix = 2;
            while reserved.contains(&candidate) {
                candidate = format!("{base} (imported {suffix})");
                suffix += 1;
            }
        }
        reserved.insert(candidate.clone());
        // Imports are new objects, even when importing our own export repeatedly.
        group = group.duplicate();
        prepared.push((candidate, group));
    }
    let names = prepared
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    for (name, group) in prepared {
        attach(profile, &name, group);
    }
    Ok(names)
}

pub(crate) fn export_group_mod_list(data: &Data, name: &str) -> Result<String, String> {
    snapshot_group(data, name)?.mod_list()
}

/// Save group exports beside the running mintfixed executable, not the working directory.
/// The directory is created on the first export and existing exports are never replaced.
pub(crate) fn group_export_path(name: &str, extension: &str) -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Cannot locate the mintfixed executable: {error}"))?;
    group_export_path_beside(&exe, name, extension)
}

fn group_export_path_beside(
    exe: &std::path::Path,
    name: &str,
    extension: &str,
) -> Result<std::path::PathBuf, String> {
    let folder = super::export_paths::export_folder(exe)?;
    let stem = super::export_paths::document_stem(name, "group");
    super::export_paths::next_available_path(&folder, &stem, extension)?.ok_or_else(|| {
        format!(
            "Too many exports for folder \"{name}\" in {}",
            folder.display()
        )
    })
}

#[cfg(test)]
mod group_import_export_tests {
    use super::*;

    #[test]
    fn group_exports_create_exe_adjacent_folder_and_avoid_overwriting() {
        let temporary = std::env::temp_dir().join(format!(
            "mintfixed-group-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temporary).unwrap();
        let exe = temporary.join("mintfixed.exe");

        let first = group_export_path_beside(&exe, "Tools: Utility/Mods", "json").unwrap();
        assert_eq!(first.parent().unwrap(), temporary.join("mintfixed exports"));
        assert_eq!(first.file_name().unwrap(), "Tools_ Utility_Mods.json");
        std::fs::write(&first, "first export").unwrap();
        let second = group_export_path_beside(&exe, "Tools: Utility/Mods", "json").unwrap();
        assert_eq!(second.file_name().unwrap(), "Tools_ Utility_Mods (2).json");
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "first export");
        assert_eq!(
            group_export_path_beside(&exe, "CON", "txt")
                .unwrap()
                .file_name()
                .unwrap(),
            "_CON.txt"
        );
        std::fs::remove_dir_all(&temporary).unwrap();
    }
    #[test]
    fn txt_import_keeps_order_and_deduplicates_lines() {
        let incoming = parse_mod_list_txt(
            "C:\\mods\\a.pak\nhttps://mod.io/g/drg/m/example#123\nC:\\mods\\a.pak\n",
            "My folder",
        )
        .unwrap();
        let mods = &incoming["My folder"].mods;
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].spec.url, "C:\\mods\\a.pak");
        assert_eq!(mods[1].spec.url, "https://mod.io/g/drg/m/example#123");
        assert_eq!(mods[0].priority, 0);
        assert!(mods[0].enabled);
    }

    #[test]
    fn json_roundtrip_preserves_group_settings() {
        let group = crate::state::ModGroup {
            tint_color: None,
            id: crate::state::new_id(),
            description: None,
            mods: vec![ModConfig {
                id: crate::state::new_id(),
                description: None,
                spec: ModSpecification::new("https://mod.io/g/drg/m/example#123".into()),
                enabled: false,
                required: true,
                priority: 14,
                ignored_dependencies: Vec::new(),
            }],
        };
        let groups = std::collections::BTreeMap::from([("Example".into(), group)]);
        let bundle = GroupExportFile {
            format: GROUP_EXPORT_FORMAT.into(),
            version: PLAIN_VERSION,
            folders_inside: Vec::new(),
            groups,
            group_enabled: None,
        };
        let decoded = parse_groups_json(&serde_json::to_string(&bundle).unwrap()).unwrap();
        let member = &decoded.groups["Example"].mods[0];
        assert_eq!(member.priority, 14);
        assert!(!member.enabled);
        assert!(member.required);
    }

    #[test]
    fn import_collision_creates_unique_name_and_preserves_existing_group() {
        let mut data: Data = serde_json::from_value(serde_json::json!({
            "active_profile": "A",
            "profiles": { "A": {
                "mods": [{"group_name": "Example", "enabled": true}],
                "folders": { "Example": { "mods": [] } }
            } }
        }))
        .unwrap();
        let incoming =
            parse_mod_list_txt("https://mod.io/g/drg/m/example#123\n", "Example").unwrap();
        let names = import_groups(&mut data, incoming).unwrap();
        assert_eq!(names, vec!["Example (imported)"]);
        assert!(data.get_active_profile().groups["Example"].mods.is_empty());
        assert_eq!(
            data.get_active_profile().groups["Example (imported)"]
                .mods
                .len(),
            1
        );
        assert!(data.profiles["A"].mods.iter().any(|item|
            matches!(item, ModOrGroup::Group { group_name, .. } if group_name == "Example (imported)")));
    }

    #[test]
    fn repeated_json_import_allocates_fresh_ids_and_preserves_descriptions() {
        let mut data = Data::default();
        let mut incoming = parse_mod_list_txt("https://mod.io/g/drg/m/example", "Tools").unwrap();
        incoming.get_mut("Tools").unwrap().description = Some("Folder help".into());
        incoming.get_mut("Tools").unwrap().mods[0].description = Some("Mod help".into());
        let bundle = GroupExportFile {
            format: GROUP_EXPORT_FORMAT.into(),
            version: PLAIN_VERSION,
            folders_inside: Vec::new(),
            groups: incoming,
            group_enabled: None,
        };
        let text = serde_json::to_string(&bundle).unwrap();
        for _ in 0..2 {
            import_groups(&mut data, parse_groups_json(&text).unwrap().groups).unwrap();
        }
        let a = &data.get_active_profile().groups["Tools"];
        let b = &data.get_active_profile().groups["Tools (imported)"];
        assert_ne!(a.id, b.id);
        assert_ne!(a.mods[0].id, b.mods[0].id);
        assert_ne!(a.id, bundle.groups["Tools"].id);
        assert_ne!(a.mods[0].id, bundle.groups["Tools"].mods[0].id);
        assert_eq!(a.description.as_deref(), Some("Folder help"));
        assert_eq!(b.mods[0].description.as_deref(), Some("Mod help"));
        assert_ne!(
            data.profiles["default"].mods[0].id(),
            data.profiles["default"].mods[1].id()
        );
    }

    #[test]
    fn unsupported_bundle_version_is_rejected() {
        let invalid = r#"{"format":"mintfixed-groups","version":99,"groups":{"x":{"mods":[]}}}"#;
        assert!(parse_groups_json(invalid).is_err());
    }

    #[test]
    fn exporting_one_json_group_preserves_its_name_and_mod_settings() {
        let mut data = Data::default();
        let mut group = crate::state::ModGroup {
            description: Some("A folder description".into()),
            ..Default::default()
        };
        group.mods.push(ModConfig {
            id: crate::state::new_id(),
            description: Some("A mod description".into()),
            spec: ModSpecification::new("https://mod.io/g/drg/m/example#123".into()),
            enabled: false,
            required: false,
            priority: 12,
            ignored_dependencies: Vec::new(),
        });
        data.get_active_profile_mut()
            .groups
            .insert("Tools".to_owned(), group);
        let json = serialize_single_group(&data, "Tools").unwrap();
        let imported = parse_single_group_json(&json).unwrap();
        assert_eq!(imported.suggested_name.as_deref(), Some("Tools"));
        assert_eq!(
            imported.tree.group.description.as_deref(),
            Some("A folder description")
        );
        assert_eq!(
            imported.tree.group.mods[0].description.as_deref(),
            Some("A mod description")
        );
        assert_eq!(imported.tree.group.mods[0].priority, 12);
        assert!(!imported.tree.group.mods[0].enabled);
    }

    #[test]
    fn nameless_json_requires_a_name_and_multigroup_json_is_rejected() {
        let imported = parse_single_group_json(r#"{"group":{"mods":[]}}"#).unwrap();
        assert!(imported.suggested_name.is_none());
        let invalid = r#"{"format":"mintfixed-groups","version":1,"groups":{"A":{"mods":[]},"B":{"mods":[]}}}"#;
        assert!(parse_single_group_json(invalid).is_err());
    }
    #[test]
    fn group_json_roundtrip_retains_disabled_reference_and_effective_members() {
        let mut source = Data::default();
        let mut member = ModConfig {
            id: crate::state::new_id(),
            spec: ModSpecification::new("https://mod.io/g/drg/m/example".into()),
            description: None,
            required: false,
            enabled: true,
            priority: 5,
            ignored_dependencies: Vec::new(),
        };
        member.enabled = false;
        source.get_active_profile_mut().groups.insert(
            "Tools".into(),
            ModGroup {
                mods: vec![member],
                ..ModGroup::default()
            },
        );
        source
            .profiles
            .get_mut("default")
            .unwrap()
            .mods
            .push(ModOrGroup::Group {
                parent: None,
                id: crate::state::new_id(),
                group_name: "Tools".into(),
                enabled: false,
            });
        let json = serialize_single_group(&source, "Tools").unwrap();
        let pending = parse_single_group_json(&json).unwrap();
        assert_eq!(pending.tree.enabled, Some(false));
        assert!(!pending.tree.group.mods[0].enabled);

        let mut dest = Data::default();
        import_single_group(&mut dest, "Restored", &pending).unwrap();
        assert!(!dest.get_active_profile().groups["Restored"].mods[0].enabled);
        assert!(matches!(&dest.profiles["default"].mods[0],
            ModOrGroup::Group { enabled: false, group_name, .. } if group_name == "Restored"));
    }

    #[test]
    fn old_group_json_without_switch_remains_compatible() {
        let pending = parse_single_group_json(r#"{"group":{"mods":[]}}"#).unwrap();
        assert_eq!(pending.tree.enabled, None);
        let mut data = Data::default();
        import_single_group(&mut data, "Old", &pending).unwrap();
        assert!(matches!(
            &data.profiles["default"].mods[0],
            ModOrGroup::Group { enabled: true, .. }
        ));
    }

    /// Outer (off) holds Middle and Empty; Middle (off) holds Inner. One mod each but Empty.
    fn nested() -> Data {
        let folder = |url: &str| {
            let mut parsed = parse_mod_list_txt(url, "x").unwrap();
            let mut group = parsed.remove("x").unwrap();
            group.tint_color = Some("teal".into());
            group.mods[0].priority = 3;
            group
        };
        let row = |name: &str, enabled: bool, parent: Option<&str>| ModOrGroup::Group {
            id: name.into(),
            group_name: name.into(),
            enabled,
            parent: parent.map(str::to_owned),
        };
        let mut data = Data::default();
        let profile = data.get_active_profile_mut();
        for name in ["Inner", "Middle", "Outer", "Other"] {
            profile
                .groups
                .insert(name.into(), folder(&format!("{name}.pak")));
        }
        profile.groups.insert("Empty".into(), Default::default());
        profile.mods = vec![
            row("Inner", true, Some("Middle")),
            row("Middle", false, Some("Outer")),
            row("Empty", true, Some("Outer")),
            row("Outer", false, None),
            row("Other", true, None),
        ];
        data
    }

    /// Name, switch, name of the folder around it, mod URLs with priority, color.
    type Shape = Vec<(
        String,
        bool,
        Option<String>,
        Vec<(String, i32)>,
        Option<String>,
    )>;

    fn shape(data: &Data) -> Shape {
        let profile = data.get_active_profile();
        let name = |row: &ModOrGroup| match row {
            ModOrGroup::Group {
                group_name,
                enabled,
                ..
            } => (group_name.clone(), *enabled),
            ModOrGroup::Individual(_) => unreachable!(),
        };
        (0..profile.mods.len())
            .map(|index| {
                let (own, enabled) = name(&profile.mods[index]);
                let around = crate::state::folders::parent_index(&profile.mods, index);
                let group = &profile.groups[&own];
                let mods = group.mods.iter().map(|m| (m.spec.url.clone(), m.priority));
                (
                    own,
                    enabled,
                    around.map(|index| name(&profile.mods[index]).0),
                    mods.collect(),
                    group.tint_color.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn a_folder_is_exported_and_imported_with_everything_inside() {
        let data = nested();
        let json = serialize_single_group(&data, "Outer").unwrap();
        assert!(!json.contains("Other"));
        let pending = parse_single_group_json(&json).unwrap();
        assert_eq!(pending.tree.inside.len(), 3);

        let mut fresh = Data::default();
        import_single_group(&mut fresh, "Outer", &pending).unwrap();
        assert_eq!(shape(&fresh), shape(&data)[..4]);

        // Into the same profile: everything there stays, and taken names get a number.
        let before = shape(&data);
        let mut again = data.clone();
        import_single_group(&mut again, "Copy", &pending).unwrap();
        let after = shape(&again);
        assert_eq!(after[4..], before);
        let names: Vec<_> = after[..4]
            .iter()
            .map(|row| (row.0.as_str(), row.2.as_deref()))
            .collect();
        assert_eq!(
            names,
            [
                ("Inner (2)", Some("Middle (2)")),
                ("Middle (2)", Some("Copy")),
                ("Empty (2)", Some("Copy")),
                ("Copy", None)
            ]
        );
        let ids: HashSet<_> = again
            .get_active_profile()
            .mods
            .iter()
            .map(|r| r.id())
            .collect();
        assert_eq!(ids.len(), 9);
        again.get_active_profile_mut().tidy();
        assert_eq!(shape(&again), after);

        // Text has no folders: every mod in one list, in install order.
        assert_eq!(
            export_group_mod_list(&data, "Outer").unwrap(),
            "Inner.pak\nMiddle.pak\nOuter.pak\n"
        );
    }

    #[test]
    fn only_exports_with_folders_inside_use_the_new_version() {
        let data = nested();
        let version = |name: &str| {
            let json = serialize_single_group(&data, name).unwrap();
            let value: serde_json::Value = serde_json::from_str(&json).unwrap();
            (
                value["version"].as_u64(),
                value.get("folders_inside").is_some(),
            )
        };
        assert_eq!(version("Other"), (Some(1), false));
        assert_eq!(version("Inner"), (Some(1), false));
        assert_eq!(version("Outer"), (Some(2), true));
    }

    #[test]
    fn broken_folders_inside_are_refused() {
        let json = serialize_single_group(&nested(), "Outer").unwrap();
        let change = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
            edit(&mut value["folders_inside"]);
            parse_single_group_json(&value.to_string())
        };
        assert!(change(&|_| {}).is_ok());
        assert!(change(&|inside| inside[0]["parent"] = "Missing".into()).is_err());
        // Middle inside Inner, which is inside Middle.
        assert!(change(&|inside| inside[1]["parent"] = "Inner".into()).is_err());
        assert!(change(&|inside| inside[1]["parent"] = "Middle".into()).is_err());
        assert!(change(&|inside| inside[2]["name"] = "Middle".into()).is_err());
        assert!(change(&|inside| inside[0]["name"] = " ".into()).is_err());
    }
}
