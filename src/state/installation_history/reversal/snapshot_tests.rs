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
        member_id: None,
        enabled,
        priority: 0,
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
fn exact_restore_rejects_unpinned_missing_and_ambiguous_files_atomically() {
    let variants = [
        Vec::new(),
        vec![file(FLOAT)],
        vec![SelectedMod::new(FLOAT, Some(OLD), None)],
        vec![file(OLD), file(NEW)],
        vec![file(OLD), SelectedMod::new("other.pak", None, None)],
    ];
    for files in variants {
        let mut data = fixture();
        let before = serde_json::to_value(&data).unwrap();
        let snapshot = snapshot(&data).with_files(files);
        assert!(
            snapshot
                .restore_recorded_files_with(&mut data, |_, _| true)
                .is_err()
        );
        assert_eq!(serde_json::to_value(&data).unwrap(), before);
    }
}

#[test]
fn exact_restore_leaves_disabled_rows_and_unrelated_bitfix_unchanged() {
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
    snapshot
        .restore_recorded_files_with(&mut data, |_, _| true)
        .unwrap();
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
fn exact_restore_checks_duplicate_file_only_once() {
    let mut data = fixture();
    data.get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config("second", FLOAT, true)));
    let snapshot = snapshot(&data).with_files(vec![file(OLD), file(OLD)]);
    let checks = std::cell::Cell::new(0);
    snapshot
        .restore_recorded_files_with(&mut data, |spec, hash| {
            checks.set(checks.get() + 1);
            spec.url == OLD && hash == "a".repeat(64)
        })
        .unwrap();
    assert_eq!(checks.get(), 1);
}

#[test]
fn missing_group_definition_fails_without_editing() {
    let mut data = fixture();
    data.groups.get_mut("default").unwrap().mods = vec![config("member", FLOAT, true)];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let mut snapshot = snapshot(&data);
    snapshot.group_catalog.as_mut().unwrap()[0].definition = None;
    data.groups.get_mut("default").unwrap().mods.clear();
    let before = serde_json::to_value(&data).unwrap();
    assert!(snapshot.restore_configuration(&mut data).is_err());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}

#[test]
fn reconstructed_group_preserves_member_override_identity() {
    let mut data = fixture();
    let mut member = config("member", FLOAT, true);
    let mut overrides = crate::state::MemberOverrides::default();
    overrides.set(&mut member, false);
    let member_id = member.member_id.clone();
    data.groups.get_mut("default").unwrap().mods = vec![member];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: overrides,
    }];
    let snapshot = snapshot(&data);
    data.groups.get_mut("default").unwrap().mods.clear();
    snapshot.restore_configuration(&mut data).unwrap();
    let ModOrGroup::Group {
        group_name,
        member_overrides,
        ..
    } = &data.get_active_profile().mods[0]
    else {
        panic!("expected restored group");
    };
    let restored = &data.groups[group_name].mods[0];
    assert_eq!(restored.member_id, member_id);
    assert!(!member_overrides.enabled(restored));
    assert_eq!(restored.id, "member");
    assert_eq!(group_name, "default");
    assert_eq!(data.groups.len(), 1);
}

#[test]
fn tampered_group_definition_is_rejected() {
    let mut data = fixture();
    data.groups.get_mut("default").unwrap().mods = vec![config("member", FLOAT, true)];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let mut snapshot = snapshot(&data);
    snapshot.group_catalog.as_mut().unwrap()[0]
        .definition
        .as_mut()
        .unwrap()["mods"][0]["spec"]["url"] = Value::from(NEW);
    data.groups.get_mut("default").unwrap().mods.clear();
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
    assert!(preview.reordered);
    assert!(preview.added.is_empty());
    assert!(preview.removed.is_empty());
    assert!(preview.changed.is_empty());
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
fn exact_restore_updates_shared_group_without_copying_or_changing_overrides() {
    let mut data = fixture();
    let mut member = config("member", FLOAT, true);
    let mut overrides = crate::state::MemberOverrides::default();
    overrides.set(&mut member, false);
    data.groups.get_mut("default").unwrap().mods = vec![member];
    let group_id = data.groups["default"].id.clone();
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let mut other = crate::state::ModProfile_v0_1_0::default();
    other.mods.push(ModOrGroup::Group {
        id: "other-attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: overrides,
    });
    data.profiles.insert("other".into(), other);
    let other_before = serde_json::to_value(&data.profiles["other"]).unwrap();
    let target = snapshot(&data).with_files(vec![file(OLD)]);
    target
        .restore_recorded_files_with(&mut data, |_, _| true)
        .unwrap();
    assert_eq!(data.groups.len(), 1);
    assert_eq!(data.groups["default"].id, group_id);
    assert_eq!(data.groups["default"].mods[0].id, "member");
    assert_eq!(data.groups["default"].mods[0].spec.url, OLD);
    assert_eq!(
        serde_json::to_value(&data.profiles["other"]).unwrap(),
        other_before
    );
    let ModOrGroup::Group {
        member_overrides, ..
    } = &data.profiles["other"].mods[0]
    else {
        panic!("expected shared group attachment");
    };
    assert!(!member_overrides.enabled(&data.groups["default"].mods[0]));
}

#[test]
fn restoring_group_preserves_override_identity_created_after_snapshot() {
    let mut data = fixture();
    data.groups.get_mut("default").unwrap().mods = vec![config("member", FLOAT, true)];
    data.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let target = snapshot(&data);
    let member = &mut data.groups.get_mut("default").unwrap().mods[0];
    let mut overrides = crate::state::MemberOverrides::default();
    overrides.set(member, false);
    member.spec = ModSpecification::new(NEW.into());
    let mut other = crate::state::ModProfile_v0_1_0::default();
    other.mods.push(ModOrGroup::Group {
        id: "other-attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: overrides,
    });
    data.profiles.insert("other".into(), other);
    target.restore_configuration(&mut data).unwrap();
    assert_eq!(data.groups.len(), 1);
    assert_eq!(data.groups["default"].mods[0].spec.url, FLOAT);
    let ModOrGroup::Group {
        member_overrides, ..
    } = &data.profiles["other"].mods[0]
    else {
        panic!("expected shared group attachment");
    };
    assert!(!member_overrides.enabled(&data.groups["default"].mods[0]));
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
    let mut overrides = crate::state::MemberOverrides::default();
    overrides.set(&mut member, false);
    data.groups.get_mut("default").unwrap().mods = vec![member];
    data.get_active_profile_mut().mods.push(ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: overrides,
    });
    let target = snapshot(&data);
    data.groups.get_mut("default").unwrap().mods.clear();
    target.restore_configuration(&mut data).unwrap();
}

#[test]
fn recorded_selection_preview_checks_local_file_digest() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("local.pak");
    std::fs::write(&path, b"original").unwrap();
    let source = path.to_str().unwrap();
    let mut data = fixture();
    data.get_active_profile_mut().mods =
        vec![ModOrGroup::Individual(config("local", source, true))];
    let target = snapshot(&data).with_files(vec![SelectedMod::new(
        source,
        None,
        Some(Sha256::digest(b"original").into()),
    )]);
    target
        .validate_recorded_selection(&mut data.clone())
        .unwrap();
    std::fs::write(&path, b"changed").unwrap();
    assert!(
        target
            .validate_recorded_selection(&mut data.clone())
            .is_err()
    );
    std::fs::remove_file(&path).unwrap();
    assert!(target.validate_recorded_selection(&mut data).is_err());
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
    data.groups.get_mut("default").unwrap().mods = vec![config("member", OLD, true)];
    assert!(recorded.matches_configuration(&Snapshot::capture_data(&data).unwrap()));
}
