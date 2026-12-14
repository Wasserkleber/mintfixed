use super::*;

fn record(dir: &Path, selection: Option<(&str, Vec<SelectedMod>)>) -> Result<(), String> {
    record_with_context(dir, selection, Some(context("test-profile", &[], false)))
}

fn context(profile: &str, mods: &[(&str, bool)], bitfix: bool) -> Context {
    Context::new(
        Some(profile),
        mods.iter()
            .map(|(spec, lua)| ConfiguredMod::new(spec, *lua))
            .collect(),
        bitfix,
    )
}

#[test]
fn disabled_removed_and_reenabled_are_distinct() {
    let selected = selection(&["a.pak"]);
    let configured = context("p", &[("a.pak", false)], false);
    let empty = context("p", &[], false);
    assert_eq!(
        contextual_differences(&selected, &[], Some(&configured), Some(&configured)),
        [Change::Disabled("a.pak".into())]
    );
    assert_eq!(
        contextual_differences(&[], &selected, Some(&configured), Some(&configured)),
        [Change::Enabled("a.pak".into())]
    );
    assert_eq!(
        contextual_differences(&selected, &[], Some(&configured), Some(&empty)),
        [Change::RemovedFromList("a.pak".into())]
    );
    assert_eq!(
        contextual_differences(&[], &[], Some(&configured), Some(&empty)),
        [Change::RemovedFromList("a.pak".into())]
    );
    assert_eq!(
        contextual_differences(&[], &selected, Some(&empty), Some(&configured)),
        [Change::AddedToList("a.pak".into())]
    );
}

#[test]
fn profile_switch_does_not_claim_removal() {
    let before = context("old", &[("a.pak", false)], false);
    let after = context("new", &[], false);
    assert_eq!(
        contextual_differences(&selection(&["a.pak"]), &[], Some(&before), Some(&after)),
        []
    );
}

#[test]
fn lua_content_change_and_global_toggle_are_detected() {
    let spec = "https://example.com/fix.lua";
    let before = SelectedMod::new(spec, None, None).with_lua(Some([1; 32]));
    let after = SelectedMod::new(spec, None, None).with_lua(Some([2; 32]));
    let enabled = context("p", &[(spec, true)], true);
    let disabled = context("p", &[(spec, true)], false);
    assert!(matches!(
        contextual_differences(
            std::slice::from_ref(&before),
            &[after],
            Some(&enabled),
            Some(&enabled)
        )
        .as_slice(),
        [Change::Updated { .. }]
    ));
    assert_eq!(
        contextual_differences(&[before], &[], Some(&enabled), Some(&disabled)),
        [
            Change::BitfixChanged(false),
            Change::Disabled(format!("Lua: {spec}"))
        ]
    );
}

#[test]
fn obsolete_development_schemas_are_discarded_without_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    for schema in 2..=4 {
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "schema": schema,
                "entries": [{"changes": ["ProfileSwitched"]}]
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(load(dir.path()).unwrap().is_empty());
        save(dir.path(), &["a"]);
        assert!(load(dir.path()).unwrap().is_empty());
        assert_eq!(read_history(dir.path()).unwrap().profiles.len(), 1);
    }
}

fn selection(names: &[&str]) -> Vec<SelectedMod> {
    names
        .iter()
        .map(|name| SelectedMod::new(name, None, None))
        .collect()
}

fn save(dir: &Path, names: &[&str]) {
    record(dir, Some(("test", selection(names)))).unwrap();
}

#[test]
fn baseline_and_unchanged_installations_do_not_create_entries() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a", "b"]);
    let path = dir.path().join(FILE_NAME);
    let before = fs::read(&path).unwrap();
    save(dir.path(), &["a", "b"]);
    assert_eq!(fs::read(path).unwrap(), before);
    assert!(load(dir.path()).unwrap().is_empty());
}

#[test]
fn only_differences_are_recorded_and_reopened() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a", "b", "c"]);
    save(dir.path(), &["b", "c", "d"]);
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].changes,
        [Change::Removed("a".into()), Change::Added("d".into())]
    );
    save(dir.path(), &["b", "c", "d"]);
    assert_eq!(load(dir.path()).unwrap().len(), 1);
    save(dir.path(), &[]);
    assert_eq!(load(dir.path()).unwrap()[1].changes.len(), 3);
}

#[test]
fn changes_to_versions_local_contents_and_order_are_detected() {
    let a = SelectedMod::new(
        "https://mod.io/g/drg/m/a",
        Some("https://mod.io/g/drg/m/a#12/1"),
        None,
    );
    let updated_a = SelectedMod::new(
        "https://mod.io/g/drg/m/a#12/2",
        Some("https://mod.io/g/drg/m/a#12/2"),
        None,
    );
    let b = SelectedMod::new("b.pak", None, Some([1; 32]));
    let updated_b = SelectedMod::new("b.pak", None, Some([2; 32]));
    let changes = differences(&[a, b], &[updated_b, updated_a]);
    assert_eq!(
        changes
            .iter()
            .filter(|c| matches!(c, Change::Updated { .. }))
            .count(),
        2
    );
    assert_eq!(
        changes
            .iter()
            .filter(|c| matches!(c, Change::Reordered { .. }))
            .count(),
        2
    );
}

#[test]
fn duplicates_and_same_named_local_files_are_not_collapsed() {
    let a = SelectedMod::new("dir1/a.pak", None, Some([1; 32]));
    let b = SelectedMod::new("dir2/a.pak", None, Some([1; 32]));
    assert_ne!(a.key, b.key);
    assert_eq!(
        differences(&[a.clone(), b.clone(), a], &[b]),
        [
            Change::Removed("a.pak".into()),
            Change::Removed("a.pak".into())
        ]
    );
}

#[test]
fn disabling_recording_breaks_the_comparison_chain() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a"]);
    save(dir.path(), &["b"]);
    record(dir.path(), None).unwrap();
    save(dir.path(), &["c"]);
    assert_eq!(load(dir.path()).unwrap().len(), 1);
    save(dir.path(), &["d"]);
    assert_eq!(load(dir.path()).unwrap().len(), 2);
}

#[test]
fn retention_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    for n in 0..55 {
        save(dir.path(), &[&n.to_string()]);
    }
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), MAX_ENTRIES);
    assert_eq!(entries[49].changes[1], Change::Added("54".into()));
}

#[test]
fn obsolete_snapshot_arrays_are_discarded() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join(FILE_NAME),
        br#"[{"mods":["a","b"]},{"mods":["a","c"]}]"#,
    )
    .unwrap();
    assert!(load(dir.path()).unwrap().is_empty());
    save(dir.path(), &["a", "c"]);
    assert!(load(dir.path()).unwrap().is_empty());
    assert_eq!(read_history(dir.path()).unwrap().profiles.len(), 1);
}

#[test]
fn unscoped_development_entries_are_removed_but_scoped_history_survives() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a"]);
    save(dir.path(), &["b"]);
    let path = dir.path().join(FILE_NAME);
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["entries"]
        .as_array_mut()
        .unwrap()
        .insert(0, serde_json::json!({"changes": ["ProfileSwitched"]}));
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert_eq!(load(dir.path()).unwrap().len(), 1);
    save(dir.path(), &["c"]);
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|entry| entry.profile_id.is_some()));
}

#[test]
fn unverified_installations_never_record_unscoped_events() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a"]);
    record_with_context(dir.path(), Some(("test", selection(&["b"]))), None).unwrap();
    record_with_context(dir.path(), Some(("test", selection(&["c"]))), None).unwrap();
    save(dir.path(), &["d"]);
    assert!(load(dir.path()).unwrap().is_empty());
}

#[test]
fn corruption_is_not_silently_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    fs::write(&path, b"invalid json").unwrap();
    assert!(record(dir.path(), Some(("test", vec![]))).is_err());
    assert_eq!(fs::read(path).unwrap(), b"invalid json");
}

#[test]
fn labels_do_not_record_local_directories_or_url_credentials() {
    assert_eq!(mod_label(r"C:\Users\Name\Mods\Example.pak"), "Example.pak");
    assert_eq!(mod_label("/home/name/mods/Example.pak"), "Example.pak");
    assert_eq!(
        mod_label("https://user:password@example.com/mod.pak?token=secret#secret"),
        "https://example.com/mod.pak"
    );
    assert_eq!(
        mod_label("https://mod.io/g/drg/m/example#123/456"),
        "https://mod.io/g/drg/m/example#123/456"
    );
}

#[test]
fn profiles_have_independent_baselines_and_global_changes_are_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let install = |id: &str, name: &str, mods: &[&str], bitfix: bool| {
        let context = context(id, &[], bitfix).with_profile_name(name);
        record_with_context(dir.path(), Some(("test", selection(mods))), Some(context)).unwrap();
    };
    install("a", "Default", &["a"], false);
    install("b", "Modded", &["b"], false);
    install("a", "Renamed", &["a"], false);
    assert!(load(dir.path()).unwrap().is_empty());
    install("b", "Modded", &["b", "c"], true);
    install("a", "Renamed", &["a"], true);
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].profile_id, Some(profile_key("b")));
    assert_eq!(entries[0].changes, [Change::Added("c".into())]);
    assert!(entries[1].global);
    assert_eq!(entries[1].changes, [Change::BitfixChanged(true)]);
    assert_eq!(read_history(dir.path()).unwrap().profiles.len(), 2);
    assert_eq!(recent_changes(dir.path(), "a").unwrap().rank("", "c"), None);
    assert_eq!(
        recent_changes(dir.path(), "b").unwrap().rank("", "c"),
        Some(0)
    );
}

#[test]
fn disabling_history_invalidates_all_profile_baselines() {
    let dir = tempfile::tempdir().unwrap();
    for id in ["a", "b"] {
        record_with_context(
            dir.path(),
            Some(("test", selection(&["old"]))),
            Some(context(id, &[], false)),
        )
        .unwrap();
    }
    record_with_context(dir.path(), None, None).unwrap();
    for id in ["a", "b"] {
        record_with_context(
            dir.path(),
            Some(("test", selection(&["new"]))),
            Some(context(id, &[], false)),
        )
        .unwrap();
    }
    assert!(load(dir.path()).unwrap().is_empty());
}
