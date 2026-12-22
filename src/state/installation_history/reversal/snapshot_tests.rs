use super::*;
use crate::{providers::ModSpecification, state::ModConfig};

const FLOAT: &str = "https://mod.io/g/drg/m/example#12";
const OLD: &str = "https://mod.io/g/drg/m/example#12/1";
const NEW: &str = "https://mod.io/g/drg/m/example#12/2";

fn config(id: &str, url: &str, enabled: bool) -> ModConfig {
    ModConfig {
        id: id.into(),
        spec: ModSpecification::new(url.into()),
        description: None,
        required: false,
        enabled,
        priority: 0,
        ignored_dependencies: Vec::new(),
    }
}

fn fixture() -> ModData_v0_1_0 {
    let mut data = ModData_v0_1_0::default();
    data.get_active_profile_mut().mods = vec![ModOrGroup::Individual(config("row", FLOAT, true))];
    data
}

fn snapshot(data: &ModData_v0_1_0) -> Snapshot {
    Snapshot::capture_data(data)
        .unwrap()
        .configuration_backup()
        .unwrap()
}

fn file(url: &str) -> SelectedMod {
    SelectedMod::new(FLOAT, Some(url), None).with_blob_hash(Some("a".repeat(64)))
}

#[test]
fn restore_leaves_disabled_rows_and_unrelated_bitfix_unchanged() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config(
            "disabled",
            "https://mod.io/g/drg/m/disabled#14",
            false,
        )));
    let snapshot = snapshot(&data).with_files(vec![file(OLD)]);
    let disabled = serde_json::to_value(&data.get_active_profile().mods[1]).unwrap();
    let bitfix = serde_json::to_value(&data.bitfix_scripts).unwrap();
    snapshot.restore_configuration(&mut data).unwrap();
    assert_eq!(
        serde_json::to_value(&data.get_active_profile().mods[1]).unwrap(),
        disabled
    );
    assert_eq!(serde_json::to_value(&data.bitfix_scripts).unwrap(), bitfix);
}

#[test]
fn redacted_sources_prevent_complete_snapshot() {
    for url in [
        "https://user:password@example.com/mod.pak",
        "https://example.com/mod.pak?token=secret",
        "https://example.com/mod.pak#secret",
    ] {
        let mut data = fixture();
        data.get_active_profile_mut().mods = vec![ModOrGroup::Individual(config("row", url, true))];
        let snapshot = Snapshot::capture_data(&data).unwrap();
        assert!(snapshot.configuration_backup().is_none());
        assert!(snapshot.complete_configuration_backup().is_none());
        let serialized = serde_json::to_string(&snapshot).unwrap();
        assert!(!serialized.contains("password"));
        assert!(!serialized.contains("secret"));
    }
}

#[test]
fn malformed_snapshot_rows_cannot_partially_change_profile() {
    for mutation in 0..3 {
        let mut data = fixture();
        let before = serde_json::to_value(&data).unwrap();
        let mut snapshot = snapshot(&data);
        match mutation {
            0 => snapshot.rows.push(snapshot.rows[0].clone()),
            1 => snapshot.rows[0].id = "incorrect".into(),
            _ => snapshot.rows[0].value = None,
        }
        assert!(snapshot.restore_configuration(&mut data).is_err());
        assert_eq!(serde_json::to_value(&data).unwrap(), before);
    }
}

#[test]
fn missing_group_definition_fails_without_editing() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config("member", FLOAT, true)];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let mut snapshot = snapshot(&data);
    snapshot.group_catalog.as_mut().unwrap()[0].definition = None;
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .clear();
    let before = serde_json::to_value(&data).unwrap();
    assert!(snapshot.restore_configuration(&mut data).is_err());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}

#[test]
fn reconstructed_group_preserves_member_identity() {
    let mut data = fixture();
    let mut member = config("member", FLOAT, true);
    member.enabled = false;
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![member];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let snapshot = snapshot(&data);
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .clear();
    snapshot.restore_configuration(&mut data).unwrap();
    let ModOrGroup::Group { group_name, .. } = &data.get_active_profile().mods[0] else {
        panic!("expected restored group");
    };
    let restored = &data.get_active_profile().groups[group_name].mods[0];
    assert!(!restored.enabled);
    assert_eq!(restored.id, "member");
    assert_eq!(group_name, "default");
    assert_eq!(data.get_active_profile().groups.len(), 1);
}

#[test]
fn tampered_group_definition_is_rejected() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config("member", FLOAT, true)];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let mut snapshot = snapshot(&data);
    snapshot.group_catalog.as_mut().unwrap()[0]
        .definition
        .as_mut()
        .unwrap()["mods"][0]["spec"]["url"] = Value::from(NEW);
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .clear();
    let before = serde_json::to_value(&data).unwrap();
    assert!(snapshot.restore_configuration(&mut data).is_err());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}

#[test]
fn preview_detects_order_only_changes_without_membership_changes() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config("second", NEW, false)));
    let snapshot = snapshot(&data);
    data.get_active_profile_mut().mods.reverse();
    let preview = snapshot.preview(&data).unwrap();
    assert!(!preview.changes.is_empty());
    assert!(
        preview
            .changes
            .iter()
            .all(|change| change.kind == "Reordered")
    );
}

#[test]
fn preview_reports_versions_priorities_and_switches() {
    let mut data = fixture();
    let mut member = config("member", FLOAT, true);
    member.enabled = false;
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![member];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let target = snapshot(&data);
    // Restoring an existing shared group preserves its current tint.
    let group = data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default();
    group.tint_color = Some("red".into());
    let member = &mut group.mods[0];
    member.spec = ModSpecification::new(OLD.into());
    member.priority = 5;
    member.enabled = true;
    let preview = target.preview(&data).unwrap();
    assert_eq!(
        preview.group_tints.get("default").map(String::as_str),
        Some("red")
    );
    let changes = preview.changes;
    assert_eq!(changes.len(), 3);
    assert!(
        changes
            .iter()
            .all(|change| change.group.as_deref() == Some("default"))
    );
    assert!(
        changes
            .iter()
            .any(|change| change.detail.contains("Pinned (file 1) to Latest"))
    );
    assert!(
        changes
            .iter()
            .any(|change| change.detail.contains("priority: 5 to 0"))
    );
    assert!(changes.iter().any(|change| { change.kind == "Disabled" }));
    assert_eq!(
        data.get_active_profile().groups["default"].mods[0].spec.url,
        OLD
    );
    target.restore_configuration(&mut data).unwrap();
    assert!(target.preview(&data).unwrap().changes.is_empty());
}

#[test]
fn deleted_group_name_is_only_changed_on_collision() {
    assert_eq!(available_group_name("default", |_| false), "default");
    assert_eq!(
        available_group_name("default", |name| {
            matches!(name, "default" | "default (restored)")
        }),
        "default (restored) 2"
    );
}

#[test]
fn restore_preserves_folder_version_preferences_and_switches() {
    let mut data = fixture();
    let mut member = config("member", FLOAT, true);
    member.enabled = false;
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![member];
    let group_id = data.get_active_profile().groups["default"].id.clone();
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let mut other = crate::state::ModProfile_v0_1_0::default();
    other.mods.push(ModOrGroup::Group {
        parent: None,
        id: "other-attachment".into(),
        group_name: "default".into(),
        enabled: true,
    });
    data.profiles.insert("other".into(), other);
    let other_before = serde_json::to_value(&data.profiles["other"]).unwrap();
    let target = snapshot(&data).with_files(vec![file(OLD)]);
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods[0]
        .spec = ModSpecification::new(NEW.into());
    target.restore_configuration(&mut data).unwrap();
    assert_eq!(data.get_active_profile().groups.len(), 1);
    assert_eq!(data.get_active_profile().groups["default"].id, group_id);
    assert_eq!(
        data.get_active_profile().groups["default"].mods[0].id,
        "member"
    );
    assert_eq!(
        data.get_active_profile().groups["default"].mods[0].spec.url,
        FLOAT
    );
    assert_eq!(
        serde_json::to_value(&data.profiles["other"]).unwrap(),
        other_before
    );
    assert!(!data.get_active_profile().groups["default"].mods[0].enabled);
}

#[test]
fn disabled_missing_local_sources_do_not_block_configuration_restore() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing.pak");
    let missing = missing.to_str().unwrap();
    let mut data = fixture();
    data.get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config("disabled", missing, false)));
    let target = snapshot(&data);
    data.get_active_profile_mut().mods.pop();
    target.restore_configuration(&mut data).unwrap();
    assert_eq!(data.get_active_profile().mods.len(), 2);

    let mut member = config("member", missing, true);
    member.enabled = false;
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![member];
    data.get_active_profile_mut().mods.push(ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    });
    let target = snapshot(&data);
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .clear();
    target.restore_configuration(&mut data).unwrap();
}

#[test]
fn current_configuration_includes_disabled_rows_but_ignores_recorded_files() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config("disabled", OLD, false)));
    let recorded = snapshot(&data).with_files(vec![file(OLD)]);
    assert!(recorded.matches_configuration(&Snapshot::capture_data(&data).unwrap()));
    data.get_active_profile_mut().mods.pop();
    assert!(!recorded.matches_configuration(&Snapshot::capture_data(&data).unwrap()));
}

#[test]
fn current_configuration_ignores_unattached_groups() {
    let mut data = fixture();
    let recorded = snapshot(&data);
    data.get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config("member", OLD, true)];
    assert!(recorded.matches_configuration(&Snapshot::capture_data(&data).unwrap()));
}

fn folder_row(id: &str, parent: Option<&str>) -> ModOrGroup {
    ModOrGroup::Group {
        id: id.into(),
        group_name: id.into(),
        enabled: true,
        parent: parent.map(str::to_owned),
    }
}

/// "inner" inside "outer", one remote mod each.
fn nested() -> ModData_v0_1_0 {
    let mut data = ModData_v0_1_0::default();
    for name in ["inner", "outer"] {
        let url = format!("https://mod.io/g/drg/m/{name}#{}", name.len());
        data.get_active_profile_mut().groups.insert(
            name.into(),
            crate::state::ModGroup {
                mods: vec![config(&format!("{name}-mod"), &url, true)],
                ..Default::default()
            },
        );
    }
    data.get_active_profile_mut().mods = vec![
        folder_row("inner", Some("outer")),
        folder_row("outer", None),
    ];
    data
}

#[test]
fn history_restores_and_previews_folder_nesting() {
    let original = nested();
    let recorded = snapshot(&original);
    let mut data = original.clone();
    crate::state::folders::move_folder(&mut data.get_active_profile_mut().mods, 0, None, 2)
        .unwrap();
    assert!(!recorded.matches_configuration(&snapshot(&data)));
    let preview: Vec<_> = recorded
        .preview(&data)
        .unwrap()
        .changes
        .into_iter()
        .map(|change| change.detail)
        .collect();
    let preview = preview.join("; ");
    assert!(preview.contains("from the top level to"), "{preview}");
    let changes = format!("{:?}", snapshot(&data).restoration_changes(&recorded));
    assert!(changes.contains("moved to another folder"), "{changes}");
    recorded.restore_configuration(&mut data).unwrap();
    assert_eq!(
        serde_json::to_value(&data.get_active_profile().mods).unwrap(),
        serde_json::to_value(&original.get_active_profile().mods).unwrap()
    );
}

#[test]
fn moving_a_folder_into_another_offers_no_order_only_revert() {
    let mut before = nested();
    let rows = &mut before.get_active_profile_mut().mods;
    crate::state::folders::move_folder(rows, 0, None, 2).unwrap();
    let changes = snapshot(&before).restoration_changes(&snapshot(&nested()));
    assert!(
        !changes.iter().any(
            |change| matches!(change, Change::Reversible(action) if action.summary.starts_with("Moved:"))
        ),
        "{changes:?}"
    );
}

#[test]
fn switching_off_an_outer_folder_lists_the_mods_inside_inner_folders() {
    let before = nested();
    let mut after = before.clone();
    let rows = &mut after.get_active_profile_mut().mods;
    crate::state::folders::set_active(rows, 1, false);
    let (before, after) = (
        Snapshot::capture_data(&before).unwrap(),
        Snapshot::capture_data(&after).unwrap(),
    );
    assert!(after.members.iter().all(|member| !member.group_enabled));
    let changes = before.restoration_changes(&after);
    let toggle = changes
        .iter()
        .find_map(|change| match change {
            Change::Reversible(action) => Some(action),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        toggle.affected_mods.as_ref().unwrap().len(),
        2,
        "{changes:?}"
    );
}

#[test]
fn undoing_an_added_folder_moves_its_inner_folders_up() {
    let mut data = nested();
    let scope = Scope::Profile(data.get_active_profile().id.clone());
    let expected = current_rows(&data, &scope).unwrap()[1].clone();
    let edit = Edit::Delete {
        target: Target {
            scope,
            id: "outer".into(),
            group_id: Some(data.get_active_profile().groups["outer"].id.clone()),
        },
        expected,
    };
    apply_edit(&mut data, &edit).unwrap();
    let rows = &data.get_active_profile().mods;
    assert_eq!(rows.len(), 1);
    assert!(matches!(&rows[0], ModOrGroup::Group { parent: None, .. }));
}

fn deletion(before: &ModData_v0_1_0, after: &ModData_v0_1_0) -> RevertAction {
    let changes = Snapshot::capture_data(before)
        .unwrap()
        .restoration_changes(&Snapshot::capture_data(after).unwrap());
    let mut deleted = changes.iter().filter_map(|change| match change {
        Change::Reversible(action) if action.summary.starts_with("Deleted: ") => Some(action),
        _ => None,
    });
    let action = deleted.next().unwrap_or_else(|| panic!("{changes:?}"));
    assert!(deleted.next().is_none(), "{changes:?}");
    (**action).clone()
}

#[test]
fn undoing_a_deleted_folder_brings_back_everything_inside() {
    let json = |data: &ModData_v0_1_0| serde_json::to_value(data.get_active_profile()).unwrap();
    let mut before = nested();
    let loose = |id: &str| {
        ModOrGroup::Individual(config(id, &format!("https://mod.io/g/drg/m/{id}#7"), true))
    };
    let rows = &mut before.get_active_profile_mut().mods;
    rows.insert(0, loose("above"));
    rows.push(loose("below"));
    let mut after = before.clone();
    after.get_active_profile_mut().remove_row(2);
    assert_eq!(after.get_active_profile().mods.len(), 2);
    assert!(after.get_active_profile().groups.is_empty());

    let action = deletion(&before, &after);
    assert_eq!(action.affected_mods.as_ref().unwrap().len(), 2);
    let mut restored = after.clone();
    apply_edit(&mut restored, &action.edit).unwrap();
    assert_eq!(json(&restored), json(&before));
    // Not twice.
    assert!(apply_edit(&mut restored, &action.edit).is_err());
    assert_eq!(json(&restored), json(&before));

    // With the old neighbours gone it still comes back, and a reused name is not overwritten.
    let mut changed = after.clone();
    changed.get_active_profile_mut().mods = vec![loose("other"), folder_row("new", None)];
    let ModOrGroup::Group { group_name, .. } = &changed.get_active_profile().mods[1] else {
        unreachable!()
    };
    let taken = group_name.clone();
    let group = crate::state::ModGroup::default();
    let own = group.id.clone();
    changed
        .get_active_profile_mut()
        .groups
        .insert(taken.clone(), group);
    apply_edit(&mut changed, &action.edit).unwrap();
    assert_eq!(changed.get_active_profile().mods.len(), 4);
    assert_eq!(changed.get_active_profile().groups.len(), 3);
    assert_eq!(changed.get_active_profile().groups[&taken].id, own);
}

#[test]
fn undoing_a_deleted_inner_folder_puts_it_back_inside() {
    let before = nested();
    let mut after = before.clone();
    after.get_active_profile_mut().remove_row(0);
    let action = deletion(&before, &after);
    // A mod moved out of the folder since then is not doubled.
    let mut moved = after.clone();
    apply_edit(&mut after, &action.edit).unwrap();
    assert_eq!(
        serde_json::to_value(after.get_active_profile()).unwrap(),
        serde_json::to_value(before.get_active_profile()).unwrap()
    );
    let ModOrGroup::Group { group_name, .. } = &before.get_active_profile().mods[0] else {
        unreachable!()
    };
    let mc = before.get_active_profile().groups[group_name].mods[0].clone();
    let rows = &mut moved.get_active_profile_mut().mods;
    rows.push(ModOrGroup::Individual(mc));
    apply_edit(&mut moved, &action.edit).unwrap();
    assert!(
        moved.get_active_profile().groups[group_name]
            .mods
            .is_empty()
    );
}
