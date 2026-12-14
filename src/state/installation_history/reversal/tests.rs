use super::*;
use crate::providers::ModSpecification;
use crate::state::ModConfig;

// Preserve existing test call sites; the production path constructs the sourced diff only once.
fn build_changes(
    before: &[SelectedMod],
    after: &[SelectedMod],
    old: Option<&Context>,
    new: Option<&Context>,
) -> Vec<Change> {
    build_delta(before, after, old, new).0
}

fn enrich(
    changes: &mut Vec<Change>,
    before: &[SelectedMod],
    after: &[SelectedMod],
    old: Option<&Context>,
    new: Option<&Context>,
) {
    *changes = build_changes(before, after, old, new);
}

fn mod_config(id: &str, spec: &str, enabled: bool) -> ModConfig {
    ModConfig {
        id: id.into(),
        spec: ModSpecification::new(spec.into()),
        description: None,
        required: false,
        member_id: None,
        enabled,
        priority: 0,
    }
}

fn fixture() -> (ModData_v0_1_0, Scope) {
    let mut data = ModData_v0_1_0::default();
    let profile = data.profiles.get_mut("default").unwrap();
    profile.mods = vec![
        ModOrGroup::Individual(mod_config("a", "a.pak", true)),
        ModOrGroup::Individual(mod_config("b", "b.pak", true)),
    ];
    let scope = Scope::Profile(profile.id.clone());
    (data, scope)
}

#[test]
fn revert_one_toggle_preserves_other_edits_and_rejects_repeat() {
    let (mut data, scope) = fixture();
    let edit = Edit::Field {
        target: Target {
            scope: scope.clone(),
            id: "a".into(),
            group_id: None,
        },
        field: "enabled".into(),
        before: Value::from(false),
        after: Value::from(true),
        spec_key: Some(config_key("a.pak")),
        expected_version: None,
    };
    let mut rows = current_rows(&data, &scope).unwrap();
    rows[1]["priority"] = Value::from(12);
    set_rows(&mut data, &scope, rows).unwrap();
    apply_edit(&mut data, &edit).unwrap();
    let rows = current_rows(&data, &scope).unwrap();
    assert_eq!(field(&rows[0], "enabled"), Value::from(false));
    assert_eq!(field(&rows[1], "priority"), Value::from(12));
    assert!(apply_edit(&mut data, &edit).is_err());
}

#[test]
fn restore_removed_entry_and_reject_duplicate() {
    let (mut data, scope) = fixture();
    let mut rows = current_rows(&data, &scope).unwrap();
    let removed = rows.remove(0);
    set_rows(&mut data, &scope, rows).unwrap();
    let edit = Edit::Restore {
        target: Target {
            scope: scope.clone(),
            id: "a".into(),
            group_id: None,
        },
        value: removed,
        position: Position {
            previous: None,
            next: Some("b".into()),
        },
    };
    apply_edit(&mut data, &edit).unwrap();
    assert_eq!(row_id(&current_rows(&data, &scope).unwrap()[0]), Some("a"));
    assert!(apply_edit(&mut data, &edit).is_err());
}

#[test]
fn undo_add_refuses_later_edit() {
    let (mut data, scope) = fixture();
    let mut rows = current_rows(&data, &scope).unwrap();
    let edit = Edit::Delete {
        target: Target {
            scope: scope.clone(),
            id: "a".into(),
            group_id: None,
        },
        expected: rows[0].clone(),
    };
    rows[0]["priority"] = Value::from(1);
    set_rows(&mut data, &scope, rows).unwrap();
    assert!(apply_edit(&mut data, &edit).is_err());
}

#[test]
fn lua_is_global_and_url_credentials_are_not_retained() {
    let (mut data, _) = fixture();
    data.bitfix_scripts
        .push(mod_config("lua", "fix.lua", false));
    let edit = Edit::Field {
        target: Target {
            scope: Scope::Lua,
            id: "lua".into(),
            group_id: None,
        },
        field: "enabled".into(),
        before: Value::from(true),
        after: Value::from(false),
        spec_key: Some(config_key("fix.lua")),
        expected_version: None,
    };
    apply_edit(&mut data, &edit).unwrap();
    assert!(data.bitfix_scripts[0].enabled);
    assert!(!safe_spec("https://user:pass@example.com/fix.lua"));
    assert!(!safe_spec("https://example.com/fix.lua?token=secret"));
    assert!(modio_pin("https://mod.io/g/drg/m/a#12/34"));
}

#[test]
fn generated_change_reverts_only_the_requested_toggle() {
    let (mut data, scope) = fixture();
    let before = current_rows(&data, &scope)
        .unwrap()
        .into_iter()
        .map(|value| row(value, false).unwrap())
        .collect::<Vec<_>>();
    let mut rows = current_rows(&data, &scope).unwrap();
    rows[0]["enabled"] = Value::from(false);
    rows[1]["priority"] = Value::from(5);
    set_rows(&mut data, &scope, rows).unwrap();
    let after = current_rows(&data, &scope)
        .unwrap()
        .into_iter()
        .map(|value| row(value, false).unwrap())
        .collect::<Vec<_>>();
    let mut actions = Vec::new();
    list_changes(scope.clone(), &before, &after, &[], &[], &mut actions);
    assert_eq!(actions.len(), 2);
    let action = &actions
        .iter()
        .find(|action| action.kind == Kind::Disabled)
        .unwrap()
        .action;
    let bytes = serde_json::to_vec(action).unwrap();
    let restored: RevertAction = serde_json::from_slice(&bytes).unwrap();
    apply_edit(&mut data, &restored.edit).unwrap();
    let rows = current_rows(&data, &scope).unwrap();
    assert_eq!(field(&rows[0], "enabled"), Value::from(true));
    assert_eq!(field(&rows[1], "priority"), Value::from(5));
}

#[test]
fn known_modio_update_can_be_pinned_to_the_old_file() {
    let (data, scope) = fixture();
    let mut values = current_rows(&data, &scope).unwrap();
    let spec = "https://mod.io/g/drg/m/a#12";
    values[0]["spec"]["url"] = Value::from(spec);
    let rows = values
        .into_iter()
        .map(|value| row(value, false).unwrap())
        .collect::<Vec<_>>();
    let before = [SelectedMod::new(
        spec,
        Some("https://mod.io/g/drg/m/a#12/1"),
        None,
    )];
    let after = [SelectedMod::new(
        spec,
        Some("https://mod.io/g/drg/m/a#12/2"),
        None,
    )];
    let mut actions = Vec::new();
    list_changes(scope, &rows, &rows, &before, &after, &mut actions);
    assert_eq!(actions.len(), 1);
    let Edit::Field {
        before,
        expected_version,
        ..
    } = &actions[0].action.edit
    else {
        panic!("expected a pin change")
    };
    assert_eq!(before["url"], Value::from("https://mod.io/g/drg/m/a#12/1"));
    assert_eq!(expected_version.as_deref(), Some(after[0].version.as_str()));
}

#[test]
fn reverted_status_round_trips_and_marks_only_the_selected_occurrence() {
    let (data, scope) = fixture();
    let edit = Edit::Field {
        target: Target {
            scope,
            id: "a".into(),
            group_id: None,
        },
        field: "enabled".into(),
        before: Value::from(false),
        after: Value::from(true),
        spec_key: Some(config_key("a.pak")),
        expected_version: None,
    };
    let action = RevertAction {
        summary: "Enabled: a.pak".into(),
        edit,
        reverted_at: None,
        affected_mods: None,
        affected_keys: Vec::new(),
        group_digest: None,
        cache_guard: None,
    };
    let mut history = History::default();
    for unix_seconds in [10, 20] {
        history.entries.push(Entry {
            unix_seconds,
            mintfixed_version: "test".into(),
            changes: vec![Change::Reversible(Box::new(action.clone()))],
            profile_id: None,
            global: false,
            protected: false,
            snapshot: None,
            snapshot_note: None,
            profile_transition: None,
            changed_keys: Vec::new(),
        });
    }
    // Old JSON has no status field, and remains readable.
    let old = serde_json::to_string(&history).unwrap();
    assert!(!old.contains("reverted_at"));
    assert!(mark_reverted(&mut history, (0, 0, 20), &action, 30).is_err());
    mark_reverted(&mut history, (1, 0, 20), &action, 30).unwrap();
    assert!(mark_reverted(&mut history, (1, 0, 20), &action, 31).is_err());
    let dir = tempfile::tempdir().unwrap();
    crate::state::config::write_atomic(&dir.path().join(FILE_NAME), &history).unwrap();
    let entries = load(dir.path()).unwrap();
    for (index, expected) in [(0, None), (1, Some(30))] {
        let Change::Reversible(action) = &entries[index].changes[0] else {
            panic!("expected action")
        };
        assert_eq!(action.reverted_at, expected);
    }
    assert!(data.profiles["default"].mods.len() == 2);
}

#[test]
fn group_toggle_coalesces_only_its_own_selection_changes() {
    let snapshot = |enabled| {
        let mut attachment = row(
            serde_json::json!({
                "id": "attachment", "group_name": "Test", "enabled": enabled
            }),
            false,
        )
        .unwrap();
        attachment.group_id = Some("group-id".into());
        Snapshot {
            profile: "profile".into(),
            rows: vec![attachment],
            lua: vec![],
            group_catalog: None,
            files: None,
            members: ["a.pak", "b.pak"]
                .iter()
                .map(|spec| Member {
                    attachment: "attachment".into(),
                    group: "group-id".into(),
                    id: (*spec).into(),
                    spec_key: config_key(spec),
                    label: (*spec).into(),
                    group_label: "Test".into(),
                    enabled: true,
                    group_enabled: enabled,
                })
                .collect(),
        }
    };
    let selected = vec![
        SelectedMod::new("a.pak", None, None),
        SelectedMod::new("b.pak", None, None),
    ];
    let context = |enabled| {
        let mut context = Context::new(
            Some("profile"),
            vec![
                ConfiguredMod::new("a.pak", false),
                ConfiguredMod::new("b.pak", false),
            ],
            false,
        );
        context.reversal = Some(snapshot(enabled));
        context
    };
    for enabled in [false, true] {
        let (before, after) = if enabled {
            (&[][..], selected.as_slice())
        } else {
            (selected.as_slice(), &[][..])
        };
        let old = context(!enabled);
        let new = context(enabled);
        let mut changes = contextual_differences(before, after, Some(&old), Some(&new));
        assert_eq!(changes.len(), 2);
        enrich(&mut changes, before, after, Some(&old), Some(&new));
        assert_eq!(changes.len(), 1);
        let Change::Reversible(action) = &changes[0] else {
            panic!("expected group toggle")
        };
        assert_eq!(
            action.summary,
            if enabled {
                "Enabled: Group: Test"
            } else {
                "Disabled: Group: Test"
            }
        );
        assert_eq!(
            action.affected_mods.as_deref(),
            Some(&["a.pak".to_owned(), "b.pak".to_owned()][..])
        );
        let encoded = serde_json::to_value(action).unwrap();
        let restored: RevertAction = serde_json::from_value(encoded.clone()).unwrap();
        assert_eq!(&restored, action.as_ref());
        let mut legacy = encoded;
        legacy.as_object_mut().unwrap().remove("affected_mods");
        let legacy: RevertAction = serde_json::from_value(legacy).unwrap();
        assert!(legacy.affected_mods.is_none());
        assert_eq!(changed_selection_keys(before, after).len(), 2);
    }
    // A simultaneous independent member change must not be hidden.
    let old = context(true);
    let mut new = context(false);
    new.reversal.as_mut().unwrap().members[0].enabled = false;
    let mut changes = contextual_differences(&selected, &[], Some(&old), Some(&new));
    enrich(&mut changes, &selected, &[], Some(&old), Some(&new));
    assert!(changes.contains(&Change::Disabled("a.pak".into())));
    assert!(!changes.contains(&Change::Disabled("b.pak".into())));
    assert!(changes.iter().any(|change| matches!(change, Change::Reversible(action)
        if action.summary == "Disabled: Group: Test"
            && action.affected_mods.as_deref() == Some(&["a.pak".to_owned(), "b.pak".to_owned()][..]))));
    let old = context(true);
    let new = context(false);
    // A retained unrelated source with the same basename is unchanged.
    let unrelated = SelectedMod::new("other/a.pak", None, None);
    let mut all = selected.clone();
    all.push(unrelated.clone());
    let mut changes = contextual_differences(
        &all,
        std::slice::from_ref(&unrelated),
        Some(&old),
        Some(&new),
    );
    enrich(
        &mut changes,
        &all,
        std::slice::from_ref(&unrelated),
        Some(&old),
        Some(&new),
    );
    assert!(
        matches!(changes.as_slice(), [Change::Reversible(action)] if action.summary == "Disabled: Group: Test")
    );
    // A simultaneous removal of that unrelated source remains visible.
    let mut changes = contextual_differences(&all, &[], Some(&old), Some(&new));
    enrich(&mut changes, &all, &[], Some(&old), Some(&new));
    assert!(changes.contains(&Change::Removed("a.pak".into())));
}

#[test]
fn group_details_exclude_members_that_were_already_disabled() {
    let snapshot = |enabled| {
        let mut attachment = row(
            serde_json::json!({
                "id": "attachment", "group_name": "Test", "enabled": enabled
            }),
            false,
        )
        .unwrap();
        attachment.group_id = Some("group-id".into());
        Snapshot {
            profile: "profile".into(),
            rows: vec![attachment],
            lua: vec![],
            group_catalog: None,
            files: None,
            members: [("a.pak", true), ("b.pak", false)]
                .into_iter()
                .map(|(spec, member_enabled)| Member {
                    attachment: "attachment".into(),
                    group: "group-id".into(),
                    id: spec.into(),
                    spec_key: config_key(spec),
                    label: spec.into(),
                    group_label: "Test".into(),
                    enabled: member_enabled,
                    group_enabled: enabled,
                })
                .collect(),
        }
    };
    let context = |enabled| {
        let mut context = Context::new(
            Some("profile"),
            vec![
                ConfiguredMod::new("a.pak", false),
                ConfiguredMod::new("b.pak", false),
            ],
            false,
        );
        context.reversal = Some(snapshot(enabled));
        context
    };
    let before = [SelectedMod::new("a.pak", None, None)];
    let old = context(true);
    let new = context(false);
    let mut changes = contextual_differences(&before, &[], Some(&old), Some(&new));
    enrich(&mut changes, &before, &[], Some(&old), Some(&new));
    let [Change::Reversible(action)] = changes.as_slice() else {
        panic!("expected one group change")
    };
    assert_eq!(
        action.affected_mods.as_deref(),
        Some(&["a.pak".to_owned()][..])
    );
    // The recency index still includes the affected mod even though its separate row is gone.
    let recent = recent_from_entries(&[Entry {
        unix_seconds: 1,
        mintfixed_version: "test".into(),
        changes,
        profile_id: None,
        global: false,
        protected: false,
        snapshot: None,
        snapshot_note: None,
        profile_transition: None,
        changed_keys: changed_selection_keys(&before, &[]),
    }]);
    assert_eq!(recent.rank("a", "a.pak"), Some(0));
    assert_eq!(recent.rank("b", "b.pak"), None);
}

#[test]
fn group_attachment_reversal_checks_group_and_preserves_member_overrides() {
    let (mut data, scope) = fixture();
    let group = data.groups.get_mut("default").unwrap();
    let mut member = mod_config("member-row", "member.pak", true);
    member.member_id = Some("member-override".into());
    group.mods = vec![member];
    let digest = group_mods_digest(group).unwrap();
    let target = Target {
        scope: scope.clone(),
        id: "attachment".into(),
        group_id: Some(group.id.clone()),
    };
    let value = serde_json::json!({"id":"attachment", "group_name":"default", "enabled":true, "member_overrides":{"member-override":false}});
    let edit = Edit::Restore {
        target: target.clone(),
        value: value.clone(),
        position: Position {
            previous: Some("b".into()),
            next: None,
        },
    };
    validate_group_digest(&data, &target, &digest).unwrap();
    apply_edit(&mut data, &edit).unwrap();
    assert_eq!(current_rows(&data, &scope).unwrap()[2], value);
    assert!(apply_edit(&mut data, &edit).is_err());
    let remove = Edit::Delete {
        target: target.clone(),
        expected: value,
    };
    apply_edit(&mut data, &remove).unwrap();
    assert_eq!(current_rows(&data, &scope).unwrap().len(), 2);
    data.groups.get_mut("default").unwrap().mods[0].enabled = false;
    assert!(validate_group_digest(&data, &target, &digest).is_err());
}

#[test]
fn group_lifecycle_records_attach_detach_delete_and_membership() {
    let catalog = |names: &[&str]| SharedGroup {
        id: "group-id".into(),
        name: "Test".into(),
        mods_digest: [1; 32],
        definition: None,
        members: names
            .iter()
            .map(|name| SharedMember {
                id: (*name).into(),
                key: config_key(name),
                label: (*name).into(),
            })
            .collect(),
    };
    let ctx = |attached: bool, group: Option<SharedGroup>| {
        let mut context = Context::new(
            Some("profile"),
            if attached {
                group
                    .iter()
                    .flat_map(|g| &g.members)
                    .map(|m| ConfiguredMod::new(&m.label, false))
                    .collect()
            } else {
                vec![]
            },
            false,
        );
        let mut rows = Vec::new();
        let mut members = Vec::new();
        if attached && let Some(group) = &group {
            let mut attachment = row(
                serde_json::json!({"id":"attachment", "group_name":"Test", "enabled":true}),
                false,
            )
            .unwrap();
            attachment.group_id = Some(group.id.clone());
            rows.push(attachment);
            members.extend(group.members.iter().map(|m| Member {
                attachment: "attachment".into(),
                group: group.id.clone(),
                id: m.id.clone(),
                spec_key: m.key.clone(),
                label: m.label.clone(),
                group_label: "Test".into(),
                enabled: m.label != "disabled.pak",
                group_enabled: true,
            }));
        }
        context.reversal = Some(Snapshot {
            profile: "profile".into(),
            rows,
            lua: vec![],
            members,
            group_catalog: Some(group.into_iter().collect()),
            files: None,
        });
        context
    };
    let full = catalog(&["a.pak", "disabled.pak"]);
    let detached = ctx(false, Some(full.clone()));
    let attached = ctx(true, Some(full.clone()));
    let selected = vec![SelectedMod::new("a.pak", None, None)];
    let diff = |a: &Context, b: &Context, before: &[SelectedMod], after: &[SelectedMod]| {
        let mut changes = contextual_differences(before, after, Some(a), Some(b));
        enrich(&mut changes, before, after, Some(a), Some(b));
        changes
    };
    for (a, b, before, after, summary) in [
        (
            &detached,
            &attached,
            &[][..],
            selected.as_slice(),
            "Added: Group: Test",
        ),
        (
            &attached,
            &detached,
            selected.as_slice(),
            &[][..],
            "Removed: Group: Test",
        ),
    ] {
        let changes = diff(a, b, before, after);
        let [Change::Reversible(action)] = changes.as_slice() else {
            panic!("expected a single attachment event: {changes:?}")
        };
        assert_eq!(action.summary, summary);
        assert_eq!(
            action.affected_mods.as_deref(),
            Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
        );
    }
    let mut old_copy = detached.clone();
    let mut new_copy = attached.clone();
    for context in [&mut old_copy, &mut new_copy] {
        context
            .configured
            .push(ConfiguredMod::new("disabled.pak", false));
        context.reversal.as_mut().unwrap().rows.push(
            row(
                serde_json::to_value(mod_config("existing-disabled", "disabled.pak", false))
                    .unwrap(),
                false,
            )
            .unwrap(),
        );
    }
    let changes = diff(&old_copy, &new_copy, &[], &selected);
    let [Change::Reversible(action)] = changes.as_slice() else {
        panic!("expected one group addition even with a pre-existing disabled copy: {changes:?}");
    };
    assert_eq!(action.summary, "Added: Group: Test");
    assert_eq!(
        action.affected_mods.as_deref(),
        Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
    );
    // Reproduce two attached groups with the same disabled local PAK
    // basename, possibly stored in different directories. The existing
    // group also contains an already-installed duplicate of a.pak.
    for duplicate_spec in ["disabled.pak", "other/disabled.pak"] {
        let mut before_group = detached.clone();
        let mut after_group = attached.clone();
        for context in [&mut before_group, &mut after_group] {
            let snapshot = context.reversal.as_mut().unwrap();
            let mut existing = row(serde_json::json!({"id":"existing-attachment", "group_name":"Existing", "enabled":true}), false).unwrap();
            existing.group_id = Some("existing-group".into());
            snapshot.rows.push(existing);
            let other = SharedGroup {
                id: "existing-group".into(),
                name: "Existing".into(),
                mods_digest: [2; 32],
                definition: None,
                members: ["a.pak", duplicate_spec]
                    .iter()
                    .map(|spec| SharedMember {
                        id: (*spec).into(),
                        key: config_key(spec),
                        label: mod_label(spec),
                    })
                    .collect(),
            };
            for member in &other.members {
                snapshot.members.push(Member {
                    attachment: "existing-attachment".into(),
                    group: other.id.clone(),
                    id: member.id.clone(),
                    spec_key: member.key.clone(),
                    label: member.label.clone(),
                    group_label: other.name.clone(),
                    enabled: member.id == "a.pak",
                    group_enabled: true,
                });
                context
                    .configured
                    .push(ConfiguredMod::new(&member.id, false));
            }
            snapshot.group_catalog.as_mut().unwrap().push(other);
        }
        // Selection count is unchanged: the existing group's a.pak is
        // already installed, and the same resolved file is deduplicated.
        for (a, b, summary) in [
            (&before_group, &after_group, "Added: Group: Test"),
            (&after_group, &before_group, "Removed: Group: Test"),
        ] {
            let changes = diff(a, b, &selected, &selected);
            let directory = tempfile::tempdir().unwrap();
            record_with_context(
                directory.path(),
                Some(("test", selected.clone())),
                Some(a.clone()),
            )
            .unwrap();
            record_with_context(
                directory.path(),
                Some(("test", selected.clone())),
                Some(b.clone()),
            )
            .unwrap();
            let entries = load(directory.path()).unwrap();
            assert_eq!(entries.len(), 2);
            assert!(entries[0].has_snapshot());
            assert_eq!(entries[1].changes, changes);
            let [Change::Reversible(action)] = changes.as_slice() else {
                panic!("expected one group action with {duplicate_spec}: {changes:?}");
            };
            assert_eq!(action.summary, summary);
            assert_eq!(
                action.affected_mods.as_deref(),
                Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
            );
        }
    }
    let mut independent = attached.clone();
    independent
        .configured
        .push(ConfiguredMod::new("other/disabled.pak", false));
    // Independent same-name source added outside the group, no reversal
    // snapshot for it (e.g. unavailable restoration data).
    let changes = diff(&detached, &independent, &[], &selected);
    assert_eq!(
        changes
            .iter()
            .filter(|change| matches!(change, Change::AddedToList(name) if name == "disabled.pak"))
            .count(),
        1
    );
    let deleted = ctx(false, None);
    let changes = diff(&attached, &deleted, &selected, &[]);
    let [
        Change::GroupReport {
            summary,
            affected_mods,
            ..
        },
    ] = changes.as_slice()
    else {
        panic!("expected deletion report: {changes:?}")
    };
    assert_eq!(summary, "Deleted: Group: Test");
    assert_eq!(affected_mods.len(), 2);
    let updated = ctx(true, Some(catalog(&["b.pak", "disabled.pak"])));
    let changes = diff(
        &attached,
        &updated,
        &selected,
        &[SelectedMod::new("b.pak", None, None)],
    );
    let [
        Change::GroupReport {
            summary,
            affected_mods,
            affected_keys,
        },
    ] = changes.as_slice()
    else {
        panic!("expected membership report: {changes:?}")
    };
    assert_eq!(summary, "Updated: Group: Test");
    assert_eq!(
        affected_mods,
        &["Removed: a.pak".to_owned(), "Added: b.pak".to_owned()]
    );
    assert_eq!(affected_keys.len(), 2);
    let entry = Entry {
        unix_seconds: 1,
        mintfixed_version: "test".into(),
        changes,
        profile_id: None,
        global: false,
        protected: false,
        snapshot: None,
        snapshot_note: None,
        profile_transition: None,
        changed_keys: vec![],
    };
    let recent = recent_from_entries(&[entry]);
    assert_eq!(recent.rank("b", "b.pak"), Some(0));

    // Shared changes are recorded even when the group is not attached.
    let inactive_update = ctx(false, Some(catalog(&["b.pak", "disabled.pak"])));
    let changes = diff(&detached, &inactive_update, &[], &[]);
    assert!(
        matches!(changes.as_slice(), [Change::GroupReport { summary, .. }] if summary == "Updated: Group: Test")
    );
    // Old baselines lack the catalog: no invented deletion of an unattached group.
    let mut legacy = detached.clone();
    legacy.reversal.as_mut().unwrap().group_catalog = None;
    assert!(diff(&legacy, &deleted, &[], &[]).is_empty());
    // An independently added standalone copy must not be hidden by the group.
    let mut simultaneous = attached.clone();
    simultaneous
        .configured
        .push(ConfiguredMod::new("a.pak", false));
    simultaneous.reversal.as_mut().unwrap().rows.push(
        row(
            serde_json::to_value(mod_config("standalone", "a.pak", true)).unwrap(),
            false,
        )
        .unwrap(),
    );
    let changes = diff(
        &detached,
        &simultaneous,
        &[],
        &[selected[0].clone(), selected[0].clone()],
    );
    assert!(
        changes
            .iter()
            .any(|ch| matches!(ch, Change::AddedToList(name) if name == "a.pak"))
    );
    assert!(changes.iter().any(|ch| matches!(ch, Change::Reversible(action)
        if action.summary == "Added: Group: Test"
            && action.affected_mods.as_deref() == Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..]))));
    // Different local source identities can have the same displayed filename.
    // The group still lists the configured member, but the unverified
    // individual row must remain. Disabled members are listed as configuration changes.
    let different_source = [SelectedMod::new("other/a.pak", None, None)];
    for (a, b, before, after, summary) in [
        (
            &detached,
            &attached,
            &[][..],
            different_source.as_slice(),
            "Added: Group: Test",
        ),
        (
            &attached,
            &detached,
            different_source.as_slice(),
            &[][..],
            "Removed: Group: Test",
        ),
    ] {
        let changes = diff(a, b, before, after);
        let action = changes
            .iter()
            .find_map(|ch| match ch {
                Change::Reversible(action) if action.summary == summary => Some(action),
                _ => None,
            })
            .expect("group attachment action");
        assert_eq!(
            action.affected_mods.as_deref(),
            Some(&["a.pak".to_owned(), "disabled.pak (disabled)".to_owned()][..])
        );
        assert!(changes.iter().any(|ch| matches!(ch,
            Change::Added(name) | Change::Removed(name)
            | Change::AddedToList(name) | Change::RemovedFromList(name) if name == "a.pak")));
        let entry = Entry {
            unix_seconds: 1,
            mintfixed_version: "test".into(),
            changes,
            profile_id: None,
            global: false,
            protected: false,
            snapshot: None,
            snapshot_note: None,
            profile_transition: None,
            changed_keys: vec![],
        };
        let recent = recent_from_entries(&[entry]);
        assert_eq!(recent.rank("unknown", "a.pak"), Some(0));
        assert_eq!(recent.rank("unknown", "disabled.pak"), Some(0));
    }
}

#[test]
fn group_attribution_tracks_actual_changed_source_occurrences() {
    let old = Context::new(
        Some("profile"),
        vec![ConfiguredMod::new("other/logger.pak", false)],
        false,
    );
    let new = Context::new(
        Some("profile"),
        vec![
            ConfiguredMod::new("other/logger.pak", false),
            ConfiguredMod::new("group/logger.pak", false),
        ],
        false,
    );
    let evidence = sourced_differences(&[], &[], Some(&old), Some(&new));
    assert_eq!(
        evidence,
        vec![(
            Change::AddedToList("logger.pak".into()),
            Some((false, config_key("group/logger.pak")))
        )]
    );
    let mut changes = evidence;
    let key = config_key("group/logger.pak");
    suppress_group_diagnostics(&mut changes, |_, source| source == key.as_str());
    assert!(changes.is_empty());
}

#[test]
fn recent_history_uses_exact_keys_and_stable_ids() {
    let a = SelectedMod::new("one/a.pak", None, None);
    let b = SelectedMod::new("two/a.pak", None, None);
    let c = SelectedMod::new("c.pak", None, None);
    let keys = changed_selection_keys(&[a.clone(), b.clone()], std::slice::from_ref(&b));
    assert_eq!(keys, vec![a.config_key.clone()]);
    let entries = vec![
        Entry {
            unix_seconds: 10,
            mintfixed_version: "test".into(),
            changes: vec![],
            profile_id: None,
            global: false,
            protected: false,
            snapshot: None,
            snapshot_note: None,
            profile_transition: None,
            changed_keys: keys,
        },
        Entry {
            unix_seconds: 10,
            mintfixed_version: "test".into(),
            changes: vec![],
            profile_id: None,
            global: false,
            protected: false,
            snapshot: None,
            snapshot_note: None,
            profile_transition: None,
            changed_keys: vec![c.config_key],
        },
    ];
    let recent = recent_from_entries(&entries);
    assert_eq!(recent.rank("unknown", "one/a.pak"), Some(0));
    assert_eq!(recent.rank("unknown", "two/a.pak"), None);
    assert_eq!(recent.rank("unknown", "c.pak"), Some(1));
}

#[test]
fn reverse_single_move() {
    let (mut data, scope) = fixture();
    let mut rows = current_rows(&data, &scope).unwrap();
    rows.swap(0, 1);
    set_rows(&mut data, &scope, rows).unwrap();
    let edit = Edit::Move {
        target: Target {
            scope: scope.clone(),
            id: "a".into(),
            group_id: None,
        },
        before: Position {
            previous: None,
            next: Some("b".into()),
        },
        after: Position {
            previous: Some("b".into()),
            next: None,
        },
    };
    apply_edit(&mut data, &edit).unwrap();
    assert_eq!(row_id(&current_rows(&data, &scope).unwrap()[0]), Some("a"));
}

#[test]
fn individual_candidate_never_consumes_same_basename_from_another_source() {
    let old = Context::new(Some("profile"), vec![], false);
    let mut new = Context::new(
        Some("profile"),
        vec![
            ConfiguredMod::new("group/logger.pak", false),
            ConfiguredMod::new("other/logger.pak", false),
        ],
        false,
    );
    let empty = Snapshot {
        profile: "profile".into(),
        rows: vec![],
        lua: vec![],
        members: vec![],
        group_catalog: None,
        files: None,
    };
    let mut old = old;
    old.reversal = Some(empty.clone());
    let mut snapshot = empty;
    snapshot.rows.push(
        row(
            serde_json::to_value(mod_config("individual", "other/logger.pak", false)).unwrap(),
            false,
        )
        .unwrap(),
    );
    new.reversal = Some(snapshot);
    let changes = build_changes(&[], &[], Some(&old), Some(&new));
    assert_eq!(
        changes
            .iter()
            .filter(|c| matches!(c, Change::AddedToList(name) if name == "logger.pak"))
            .count(),
        1
    );
    assert_eq!(
        changes
            .iter()
            .filter(
                |c| matches!(c, Change::Reversible(action) if action.summary == "Added: logger.pak")
            )
            .count(),
        1
    );
}

// The group owns the installed selection; the standalone row is another
// configuration occurrence, potentially disabled or deduplicated.
fn shared_source_context(individual: &str, group: &str, enabled: bool) -> Context {
    let mut context = Context::new(
        Some("profile"),
        vec![
            ConfiguredMod::new(individual, false),
            ConfiguredMod::new(group, false),
        ],
        false,
    );
    let individual = row(
        serde_json::to_value(mod_config("individual", individual, enabled)).unwrap(),
        false,
    )
    .unwrap();
    let mut attachment = row(
        serde_json::json!({"id":"attachment", "group_name":"Shared", "enabled":true}),
        false,
    )
    .unwrap();
    attachment.group_id = Some("shared-group".into());
    context.reversal = Some(Snapshot {
        profile: "profile".into(),
        rows: vec![individual, attachment],
        lua: vec![],
        members: vec![Member {
            attachment: "attachment".into(),
            group: "shared-group".into(),
            id: "member".into(),
            spec_key: config_key(group),
            label: mod_label(group),
            group_label: "Shared".into(),
            enabled: true,
            group_enabled: true,
        }],
        group_catalog: None,
        files: None,
    });
    context
}

#[test]
fn disabled_source_edit_does_not_hide_installed_content_update() {
    let old = shared_source_context("old.pak", "shared.pak", false);
    let new = shared_source_context("shared.pak", "shared.pak", false);
    let before = [SelectedMod::new("shared.pak", None, Some([1; 32]))];
    let after = [SelectedMod::new("shared.pak", None, Some([2; 32]))];
    let changes = build_changes(&before, &after, Some(&old), Some(&new));
    assert!(changes.iter().any(|change| matches!(change,
        Change::Updated { before, after } if before == "shared.pak" && after == "shared.pak")));
    assert!(changes.iter().any(|change| matches!(change,
        Change::Reversible(action) if action.summary.starts_with("Source/version:"))));
}

#[test]
fn shared_modio_update_is_not_pinned_to_arbitrary_standalone_occurrence() {
    let spec = "https://mod.io/g/drg/m/shared#12";
    let before = [SelectedMod::new(
        spec,
        Some("https://mod.io/g/drg/m/shared#12/1"),
        None,
    )];
    let after = [SelectedMod::new(
        spec,
        Some("https://mod.io/g/drg/m/shared#12/2"),
        None,
    )];
    for enabled in [false, true] {
        let context = shared_source_context(spec, spec, enabled);
        let changes = build_changes(&before, &after, Some(&context), Some(&context));
        assert!(
            matches!(changes.as_slice(), [Change::Updated { .. }]),
            "{changes:?}"
        );
    }
}

#[test]
fn recorded_file_restore_isolated_to_the_selected_profile() {
    let (mut data, _) = fixture();
    let spec = "https://mod.io/g/drg/m/example#12";
    let pin = "https://mod.io/g/drg/m/example#12/1";
    data.groups.get_mut("default").unwrap().mods = vec![mod_config("member", spec, true)];
    let attachment = ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    };
    data.profiles.get_mut("default").unwrap().mods = vec![attachment.clone()];
    data.profiles.insert("other".into(), Default::default());
    data.profiles.get_mut("other").unwrap().mods = vec![attachment];
    let snapshot = Snapshot::capture_data(&data)
        .unwrap()
        .configuration_backup()
        .unwrap()
        .with_files(vec![
            SelectedMod::new(spec, Some(pin), None).with_blob_hash(Some("a".repeat(64))),
        ]);
    let original = serde_json::to_value(&data).unwrap();
    assert!(
        snapshot
            .restore_recorded_files_with(&mut data, |_, _| false)
            .is_err()
    );
    assert_eq!(serde_json::to_value(&data).unwrap(), original);
    snapshot
        .restore_recorded_files_with(&mut data, |spec, hash| {
            spec.url == pin && hash == "a".repeat(64)
        })
        .unwrap();
    let ModOrGroup::Group { group_name, .. } = &data.profiles["default"].mods[0] else {
        panic!("expected restored group");
    };
    assert_ne!(group_name, "default");
    assert_eq!(data.groups[group_name].mods[0].spec.url, pin);
    assert_eq!(data.groups["default"].mods[0].spec.url, spec);
    assert_eq!(
        serde_json::to_value(&data.profiles["other"]).unwrap(),
        original["profiles"]["other"]
    );
}

#[test]
fn recorded_file_restore_rejects_modified_local_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.pak");
    fs::write(&path, b"old contents").unwrap();
    let spec = path.to_str().unwrap();
    let (mut data, _) = fixture();
    data.profiles.get_mut("default").unwrap().mods =
        vec![ModOrGroup::Individual(mod_config("row", spec, true))];
    let snapshot = Snapshot::capture_data(&data)
        .unwrap()
        .configuration_backup()
        .unwrap()
        .with_files(vec![SelectedMod::new(
            spec,
            None,
            Some(Sha256::digest(b"old contents").into()),
        )]);
    snapshot
        .restore_recorded_files_with(&mut data, |_, _| false)
        .unwrap();
    fs::write(&path, b"changed").unwrap();
    assert!(
        snapshot
            .restore_recorded_files_with(&mut data, |_, _| false)
            .is_err()
    );
}

#[test]
fn deleted_or_changed_group_restores_as_independent_copy() {
    let (mut data, _) = fixture();
    let spec = "https://mod.io/g/drg/m/example#12";
    data.groups.get_mut("default").unwrap().mods = vec![mod_config("member", spec, true)];
    let attachment = ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    };
    data.profiles.get_mut("default").unwrap().mods = vec![attachment];
    let snapshot = Snapshot::capture_data(&data)
        .unwrap()
        .configuration_backup()
        .unwrap();
    let mut changed = data.clone();
    changed.groups.get_mut("default").unwrap().mods.clear();
    snapshot.restore_configuration(&mut changed).unwrap();
    let ModOrGroup::Group { group_name, .. } = &changed.profiles["default"].mods[0] else {
        panic!("expected restored group");
    };
    assert_ne!(group_name, "default");
    assert_eq!(changed.groups[group_name].mods[0].spec.url, spec);
    assert!(changed.groups["default"].mods.is_empty());

    data.groups.remove("default");
    snapshot.restore_configuration(&mut data).unwrap();
    let ModOrGroup::Group { group_name, .. } = &data.profiles["default"].mods[0] else {
        panic!("expected restored group");
    };
    assert_eq!(data.groups[group_name].mods[0].spec.url, spec);
}

#[test]
fn group_version_revert_pins_slug_and_preserves_original_group() {
    let (mut data, _) = fixture();
    let spec = "https://mod.io/g/drg/m/example";
    let pin = "https://mod.io/g/drg/m/example#12/1";
    let group = data.groups.get_mut("default").unwrap();
    group.mods = vec![mod_config("member", spec, true)];
    let group_id = group.id.clone();
    let profile = data.profiles.get_mut("default").unwrap();
    profile.mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let edit = Edit::GroupVersion {
        profile: profile.id.clone(),
        attachment: "attachment".into(),
        group: group_id,
        member: "member".into(),
        before: pin.into(),
        after: spec.into(),
    };
    apply_edit(&mut data, &edit).unwrap();
    let ModOrGroup::Group { group_name, .. } = &data.profiles["default"].mods[0] else {
        panic!("expected independent group");
    };
    assert_ne!(group_name, "default");
    assert_eq!(data.groups[group_name].mods[0].spec.url, pin);
    assert_eq!(data.groups["default"].mods[0].spec.url, spec);
    assert!(apply_edit(&mut data, &edit).is_err());
}

#[test]
fn restoration_preview_distinguishes_membership_edits_and_reordering() {
    let (mut data, _) = fixture();
    let snapshot = Snapshot::capture_data(&data).unwrap();
    let profile = data.profiles.get_mut("default").unwrap();
    profile.mods.remove(0);
    if let ModOrGroup::Individual(mc) = &mut profile.mods[0] {
        mc.enabled = false;
    }
    profile
        .mods
        .push(ModOrGroup::Individual(mod_config("c", "c.pak", true)));
    let preview = snapshot.preview(&data).unwrap();
    assert_eq!(preview.added, ["a.pak"]);
    assert_eq!(preview.removed, ["c.pak"]);
    assert_eq!(preview.changed, ["b.pak"]);
    assert!(!preview.reordered);
}
