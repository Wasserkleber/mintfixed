use super::*;
fn item(url: &str, priority: i32, enabled: bool) -> ModConfig {
    ModConfig {
        id: new_id(),
        spec: ModSpecification::new(url.into()),
        description: None,
        required: false,
        enabled,
        priority,
        ignored_dependencies: Vec::new(),
    }
}

#[test]
fn group_overrides_priority_and_disabled_groups_match_installation() {
    let mut data = ModData_v0_1_0::default();
    let mut shared = ModGroup {
        mods: vec![item("skip.pak", 99, true), item("enable.pak", 4, false)],
        ..Default::default()
    };
    shared.mods[0].enabled = false;
    shared.mods[1].enabled = true;
    data.get_active_profile_mut()
        .groups
        .insert("shared".into(), shared);
    data.get_active_profile_mut().groups.insert(
        "disabled".into(),
        ModGroup {
            mods: vec![item("in-disabled-group.pak", 500, true)],
            ..Default::default()
        },
    );
    let profile = data.profiles.get_mut("default").unwrap();
    profile.mods = vec![
        ModOrGroup::Individual(item("first.pak", 4, true)),
        ModOrGroup::Group {
            parent: None,
            id: new_id(),
            group_name: "shared".into(),
            enabled: true,
        },
        ModOrGroup::Individual(item("last.pak", 4, true)),
        ModOrGroup::Group {
            parent: None,
            id: new_id(),
            group_name: "disabled".into(),
            enabled: false,
        },
        ModOrGroup::Individual(item("old.lua", 900, true)),
        ModOrGroup::Individual(item("off.pak", 999, false)),
    ];
    data.bitfix_scripts = vec![item("global.lua", 20, true)];
    let mut enabled = Vec::new();
    data.for_each_enabled_mod("default", |mc| enabled.push(mc.spec.url.clone()));
    assert_eq!(
        enabled,
        vec![
            "first.pak".to_string(),
            "enable.pak".to_string(),
            "last.pak".to_string(),
            "old.lua".to_string()
        ]
    );
    let entries = data.ordered_install_entries("default");
    let urls: Vec<_> = entries
        .iter()
        .map(|entry| entry.spec.url.as_str())
        .collect();
    assert_eq!(
        urls,
        vec!["global.lua", "first.pak", "enable.pak", "last.pak"]
    );
    assert_eq!(
        entries[2].location,
        r#"profile "default", folder "shared" (row 2), mod #2"#
    );
}

#[test]
fn a_copied_profile_has_its_own_folders() {
    let mut data = ModData_v0_1_0::default();
    data.default_folder().mods = vec![item("a.pak", 1, true)];
    let copy = data.get_active_profile().duplicate();
    data.profiles.insert("other".into(), copy);
    data.default_folder().mods[0].enabled = false;
    assert!(data.ordered_install_entries("default").is_empty());
    assert_eq!(data.ordered_install_specs("other")[0].url, "a.pak");
}
