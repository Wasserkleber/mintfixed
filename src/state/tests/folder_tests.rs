use super::*;
use crate::state::{ModConfig, ModData_v0_1_0 as Data};
use serde_json::json;

fn folder(id: &str, parent: Option<&str>, enabled: bool) -> ModOrGroup {
    ModOrGroup::Group {
        id: id.into(),
        group_name: id.to_uppercase(),
        enabled,
        parent: parent.map(str::to_owned),
    }
}

fn loose(id: &str) -> ModOrGroup {
    ModOrGroup::Individual(ModConfig {
        id: id.into(),
        spec: crate::providers::ModSpecification::new(id.to_owned()),
        description: None,
        required: false,
        enabled: true,
        priority: 0,
        ignored_dependencies: Vec::new(),
    })
}

fn ids(rows: &[ModOrGroup]) -> Vec<&str> {
    rows.iter().map(ModOrGroup::id).collect()
}

fn parents(rows: &[ModOrGroup]) -> Vec<Option<&str>> {
    rows.iter().map(parent_of).collect()
}

fn at(rows: &[ModOrGroup], id: &str) -> usize {
    rows.iter().position(|row| row.id() == id).unwrap()
}

#[test]
fn a_folder_is_only_on_together_with_every_folder_around_it() {
    let mut rows = vec![
        folder("c", Some("b"), true),
        folder("b", Some("a"), true),
        folder("a", None, false),
        loose("m"),
    ];
    assert_eq!(active_rows(&rows), [false, false, false, true]);
    set_active(&mut rows, 0, true);
    assert_eq!(active_rows(&rows), [true; 4]);
    // Turning one off leaves the switches of the folders around it alone.
    set_active(&mut rows, 1, false);
    assert_eq!(active_rows(&rows), [false, false, true, true]);
}

#[test]
fn tidy_leaves_flat_lists_alone_and_repairs_broken_nesting() {
    let mut flat = vec![loose("x"), folder("a", None, true), loose("y")];
    tidy(&mut flat);
    assert_eq!(ids(&flat), ["x", "a", "y"]);

    let mut rows = vec![
        folder("a", None, true),
        loose("m"),
        folder("b", Some("a"), true),
        folder("lost", Some("gone"), true),
        folder("in-mod", Some("m"), true),
        folder("loop1", Some("loop2"), true),
        folder("loop2", Some("loop1"), true),
        folder("self", Some("self"), true),
    ];
    // Reading a broken list must not hang either.
    active_rows(&rows);
    tidy(&mut rows);
    assert_eq!(rows.len(), 8);
    assert_eq!(&ids(&rows)[..5], ["b", "a", "m", "lost", "in-mod"]);
    for id in ["lost", "in-mod", "self"] {
        assert_eq!(parents(&rows)[at(&rows, id)], None);
    }
    let looped = ["loop1", "loop2"].map(|id| parents(&rows)[at(&rows, id)]);
    assert_eq!(looped.iter().filter(|parent| parent.is_none()).count(), 1);
    let once = ids(&rows).join(",");
    tidy(&mut rows);
    assert_eq!(ids(&rows).join(","), once);
}

#[test]
fn moving_a_folder_takes_its_contents_and_rejects_loops() {
    let mut rows = vec![
        folder("child", Some("a"), true),
        folder("a", None, true),
        loose("m"),
        folder("b", None, true),
    ];
    assert!(move_folder(&mut rows, 1, Some(1), 4).is_err());
    assert!(move_folder(&mut rows, 1, Some(0), 4).is_err());
    assert!(move_folder(&mut rows, 2, Some(3), 4).is_err());
    assert_eq!(ids(&rows), ["child", "a", "m", "b"]);
    move_folder(&mut rows, 1, Some(3), 4).unwrap();
    assert_eq!(ids(&rows), ["m", "child", "a", "b"]);
    assert!(is_inside(&rows, 1, 3));
    // Above the first row, back at the top level.
    let index = at(&rows, "a");
    move_folder(&mut rows, index, None, 0).unwrap();
    assert_eq!(ids(&rows), ["child", "a", "m", "b"]);
    assert_eq!(parents(&rows), [Some("a"), None, None, None]);
}

#[test]
fn moving_never_switches_mods_on() {
    let rows = vec![
        folder("child", Some("off"), true),
        folder("off", None, false),
    ];
    let mut moved = rows;
    move_folder(&mut moved, 0, None, 0).unwrap();
    assert_eq!(active_rows(&moved), [false, false]);
}

#[test]
fn removing_a_folder_removes_everything_inside_and_nothing_else() {
    let mut data = nested();
    let profile = data.get_active_profile_mut();
    assert_eq!(profile.folder_contents(1), (2, 1));
    assert_eq!(profile.folder_contents(0), (1, 0));
    // Only the inner folder.
    let mut inner_only = profile.clone();
    inner_only.remove_row(0);
    assert_eq!(inner_only.mods.len(), 2);
    assert!(inner_only.groups.contains_key("Outer") && !inner_only.groups.contains_key("Inner"));
    profile.remove_row(1);
    assert!(profile.groups.is_empty());
    assert_eq!(installed(&data, "P"), ["loose"]);

    let mut deep = vec![
        folder("c", Some("b"), true),
        folder("b", Some("a"), true),
        folder("a", None, true),
        folder("other", None, true),
        loose("m"),
    ];
    let (removed, contents) = remove_row(&mut deep, 2);
    assert_eq!(removed.id(), "a");
    assert_eq!(ids(&contents), ["c", "b"]);
    assert_eq!(ids(&deep), ["other", "m"]);
}

fn nested() -> Data {
    let member = |url: &str| json!({"spec": {"url": url}, "required": false, "enabled": true});
    crate::state::from_shared(json!({
        "active_profile": "P",
        "profiles": {"P": {"mods": [
            {"id": "inner", "group_name": "Inner", "enabled": true, "parent": "outer"},
            {"id": "outer", "group_name": "Outer", "enabled": true},
            {"spec": {"url": "loose"}, "required": false}
        ]}},
        "folders": {
            "Inner": {"mods": [member("inner-mod")]},
            "Outer": {"mods": [member("outer-mod")]}
        }
    }))
}

fn installed(data: &Data, profile: &str) -> Vec<String> {
    data.ordered_install_specs(profile)
        .into_iter()
        .map(|spec| spec.url)
        .collect()
}

#[test]
fn installation_follows_nesting_and_list_order() {
    let mut data = nested();
    assert_eq!(installed(&data, "P"), ["inner-mod", "outer-mod", "loose"]);
    let rows = &mut data.profiles.get_mut("P").unwrap().mods;
    set_active(rows, 1, false);
    assert_eq!(installed(&data, "P"), ["loose"]);
    // Enabling a dependency has to open the whole way up.
    let spec = crate::providers::ModSpecification::new("inner-mod".to_owned());
    assert!(data.enable_dependency("P", &spec));
    assert!(installed(&data, "P").contains(&"inner-mod".to_owned()));
}

#[test]
fn copied_exported_and_imported_profiles_keep_their_folders() {
    let mut data = nested();
    let copy = data.profiles["P"].duplicate();
    assert!(is_inside(&copy.mods, 0, 1));
    assert_ne!(copy.mods[1].id(), "outer");
    data.profiles.insert("Copy".into(), copy);
    // Another profile's layout is its own.
    let rows = &mut data.profiles.get_mut("Copy").unwrap().mods;
    move_folder(rows, 0, None, 3).unwrap();
    let copied = &mut data.profiles.get_mut("Copy").unwrap().groups;
    copied.get_mut("Inner").unwrap().mods.clear();
    assert!(is_inside(&data.profiles["P"].mods, 0, 1));
    assert_eq!(installed(&data, "P"), ["inner-mod", "outer-mod", "loose"]);

    use crate::packages::profile_document as document;
    let text = serde_json::to_string(&document::snapshot_profile(&data, "P").unwrap()).unwrap();
    let name = document::import_profile(&mut data, &text, "Imported").unwrap();
    let rows = &data.profiles[&name].mods;
    assert!(is_inside(rows, 0, 1));
    assert_ne!(rows[1].id(), "outer");
    assert_eq!(installed(&data, &name), ["inner-mod", "outer-mod", "loose"]);
}

#[test]
fn saved_data_keeps_folders_inside_their_profile() {
    let value = serde_json::to_value(nested()).unwrap();
    assert!(value.get("groups").is_none() && value.get("folders").is_none());
    let profile = &value["profiles"]["P"];
    assert_eq!(profile["folders"].as_object().unwrap().len(), 2);
    assert_eq!(profile["mods"][0]["parent"], "outer");
    assert!(profile["mods"][1].get("parent").is_none());
}
