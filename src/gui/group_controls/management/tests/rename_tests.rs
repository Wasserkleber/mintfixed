use super::*;

fn fixture() -> Data {
    crate::state::from_shared(serde_json::json!({
        "active_profile": "A",
        "profiles": {
            "A": {"mods": [
                {"spec": {"url": "standalone"}, "required": false, "enabled": true},
                {"group_name": "Tools", "enabled": true, "member_overrides": {"m1": false}},
                {"group_name": "Other", "enabled": true}
            ]},
            "B": {"mods": [
                {"group_name": "Tools", "enabled": false},
                {"group_name": "Tools", "enabled": true, "member_overrides": {"m1": true}}
            ]}
        },
        "groups": {
            "Tools": {"mods": [{"spec": {"url": "https://mod.io/g/drg/m/test#123/10"},
                "required": true, "enabled": true, "priority": 7, "member_id": "m1"}]},
            "Other": {"mods": []}
        }
    }))
}

#[test]
fn rename_changes_only_the_active_profile_and_keeps_contents() {
    let mut data = fixture();
    let before = serde_json::to_value(&data).unwrap();
    assert!(rename_group(&mut data, "A", "Tools", "  Utilities  ").unwrap());
    let profile = data.get_active_profile();
    assert!(!profile.groups.contains_key("Tools"));
    assert!(profile.groups.contains_key("Utilities"));
    assert!(matches!(&profile.mods[1],
        ModOrGroup::Group { group_name, .. } if group_name == "Utilities"));
    assert!(data.profiles["B"].groups.contains_key("Tools"));
    let mut restored: Data = serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
    rename_group(&mut restored, "A", "Utilities", "Tools").unwrap();
    assert_eq!(serde_json::to_value(&restored).unwrap(), before);
}

#[test]
fn duplicate_lands_right_after_the_original_with_its_contents_and_switches() {
    let mut data = fixture();
    let rows = &mut data.profiles.get_mut("A").unwrap().mods;
    // "Other" inside "Tools", and "Tools" switched off.
    crate::state::folders::move_folder(rows, 2, Some(1), 3).unwrap();
    crate::state::folders::set_active(rows, 2, false);
    let tools = rows[2].id().to_owned();
    let inner = rows[1].id().to_owned();
    let source = serde_json::to_value(&data.profiles["A"].groups["Tools"]).unwrap();
    let other_profile = serde_json::to_value(&data.profiles["B"]).unwrap();
    let names = |data: &Data| {
        let rows = &data.profiles["A"].mods;
        rows.iter()
            .enumerate()
            .filter_map(|(index, row)| match row {
                ModOrGroup::Group { group_name, .. } => Some((
                    group_name.clone(),
                    crate::state::folders::ancestors(rows, index).len(),
                )),
                ModOrGroup::Individual(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let expect = |list: &[(&str, usize)]| {
        list.iter()
            .map(|(name, depth)| ((*name).to_owned(), *depth))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        duplicate_folder(&mut data, "A", &tools).unwrap(),
        "Tools (2)"
    );
    assert_eq!(
        names(&data),
        expect(&[
            ("Other", 1),
            ("Tools", 0),
            ("Other (2)", 1),
            ("Tools (2)", 0)
        ])
    );
    let profile = &data.profiles["A"];
    let (copy, original) = (&profile.groups["Tools (2)"], &profile.groups["Tools"]);
    assert_eq!(serde_json::to_value(original).unwrap(), source);
    assert_ne!(copy.id, original.id);
    assert_ne!(copy.mods[0].id, original.mods[0].id);
    assert_eq!(copy.mods[0].enabled, original.mods[0].enabled);
    assert!(matches!(
        &profile.mods[4],
        ModOrGroup::Group { enabled: false, .. }
    ));

    // An inner folder is duplicated where it is, not at the top level.
    assert_eq!(
        duplicate_folder(&mut data, "A", &inner).unwrap(),
        "Other (3)"
    );
    assert_eq!(
        names(&data)[..3],
        expect(&[("Other", 1), ("Other (3)", 1), ("Tools", 0)])
    );
    assert_eq!(
        serde_json::to_value(&data.profiles["B"]).unwrap(),
        other_profile
    );
    assert!(duplicate_folder(&mut data, "A", "gone").is_err());
}

#[test]
fn removing_a_folder_affects_only_its_profile() {
    let mut data = fixture();
    let other = serde_json::to_value(&data.profiles["B"]).unwrap();
    data.profiles.get_mut("A").unwrap().remove_row(1);
    assert!(!data.profiles["A"].groups.contains_key("Tools"));
    assert!(data.profiles["A"].groups.contains_key("Other"));
    assert_eq!(data.profiles["A"].mods.len(), 2);
    assert_eq!(serde_json::to_value(&data.profiles["B"]).unwrap(), other);
}

#[test]
fn invalid_and_unchanged_names_leave_data_intact() {
    let mut data = fixture();
    let before = serde_json::to_value(&data).unwrap();
    assert!(rename_group(&mut data, "A", "Tools", "  ").is_err());
    assert!(rename_group(&mut data, "A", "Tools", "Other").is_err());
    assert!(rename_group(&mut data, "A", "Missing", "New").is_err());
    assert!(!rename_group(&mut data, "A", "Tools", " Tools ").unwrap());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}

#[test]
fn removing_a_folder_mod_leaves_other_profiles_alone() {
    let mut data = fixture();
    let member_id = data.profiles["A"].groups["Tools"].mods[0].id.clone();
    let other = serde_json::to_value(&data.profiles["B"]).unwrap();
    remove_group_member(&mut data, "A", "Tools", &member_id).unwrap();
    assert!(data.profiles["A"].groups["Tools"].mods.is_empty());
    assert_eq!(serde_json::to_value(&data.profiles["B"]).unwrap(), other);
}

#[test]
fn copying_a_folder_to_another_profile_brings_its_inner_folders() {
    let mut data = fixture();
    let rows = &mut data.profiles.get_mut("A").unwrap().mods;
    let position = |rows: &[ModOrGroup], name: &str| {
        rows.iter()
            .position(
                |row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == name),
            )
            .unwrap()
    };
    let (tools, other) = (position(rows, "Tools"), position(rows, "Other"));
    crate::state::folders::move_folder(rows, other, Some(tools), rows.len()).unwrap();
    let row_id = rows[position(rows, "Tools")].id().to_owned();
    let source = serde_json::to_value(&data.profiles["A"]).unwrap();

    // "Tools" and "Tools (2)" exist in B already.
    let name = copy_folder(&mut data, "A", &row_id, "B").unwrap();
    assert_eq!(name, "Tools (3)");
    assert_eq!(serde_json::to_value(&data.profiles["A"]).unwrap(), source);
    let target = &data.profiles["B"];
    let (outer, inner) = (
        position(&target.mods, "Tools (3)"),
        position(&target.mods, "Other"),
    );
    assert!(crate::state::folders::is_inside(&target.mods, inner, outer));
    let (copied, original) = (
        &target.groups["Tools (3)"].mods[0],
        &data.profiles["A"].groups["Tools"].mods[0],
    );
    assert_ne!(copied.id, original.id);
    assert_eq!(
        (&copied.spec, copied.enabled),
        (&original.spec, original.enabled)
    );

    // The copy is independent.
    data.profiles
        .get_mut("B")
        .unwrap()
        .groups
        .get_mut("Tools (3)")
        .unwrap()
        .mods
        .clear();
    assert_eq!(serde_json::to_value(&data.profiles["A"]).unwrap(), source);
    assert!(copy_folder(&mut data, "A", "gone", "B").is_err());
    assert!(copy_folder(&mut data, "A", &row_id, "gone").is_err());
}

#[test]
fn removing_missing_group_member_keeps_data_unchanged() {
    let mut data = fixture();
    let before = serde_json::to_value(&data).unwrap();
    assert!(remove_group_member(&mut data, "A", "Tools", "no-such-id").is_err());
    assert!(remove_group_member(&mut data, "A", "Missing", "no-such-id").is_err());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}
