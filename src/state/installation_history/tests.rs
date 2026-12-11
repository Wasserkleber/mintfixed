use super::*;

fn record(dir: &Path, selection: Option<(&str, Vec<SelectedMod>)>) -> Result<(), String> {
    record_with_context(dir, selection, None)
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
        [Change::ProfileSwitched, Change::Removed("a.pak".into())]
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
fn schema_two_preserves_events_and_establishes_new_baseline() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(FILE_NAME), br#"{"schema":2,"baseline":[{"key":"old","version":"old","label":"a"}],"entries":[{"unix_seconds":1,"mintfixed_version":"old","changes":[{"Removed":"b"}]}]}"#).unwrap();
    let history = read_history(dir.path()).unwrap();
    assert!(history.baseline.is_none());
    assert_eq!(history.entries[0].changes, [Change::Removed("b".into())]);
    save(dir.path(), &["a"]);
    assert_eq!(load(dir.path()).unwrap().len(), 1);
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
fn legacy_snapshots_are_converted_without_fabricating_a_baseline() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(FILE_NAME), br#"[{"unix_seconds":1,"mintfixed_version":"old","mods":["a","b"]},{"unix_seconds":2,"mintfixed_version":"old","mods":["a","c"]}]"#).unwrap();
    assert_eq!(
        load(dir.path()).unwrap()[0].changes,
        [Change::Removed("b".into()), Change::Added("c".into())]
    );
    save(dir.path(), &["a", "c"]);
    assert_eq!(load(dir.path()).unwrap().len(), 1);
    assert!(read_history(dir.path()).unwrap().baseline.is_some());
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
fn history_profile_names_are_captured_at_verified_installations() {
    let dir = tempfile::tempdir().unwrap();
    let install = |id: &str, name: Option<&str>| {
        let mut context = Context::new(Some(id), Vec::new(), false);
        if let Some(name) = name {
            context = context.with_profile_name(name);
        }
        record_with_context(dir.path(), Some(("test", Vec::new())), Some(context)).unwrap();
    };
    // Existing unnamed baseline: never guess the historical source name.
    install("old", None);
    install("new", Some("Modded"));
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].profile_transition, None);
    assert!(matches!(
        entries[0].changes.as_slice(),
        [Change::ProfileSwitched]
    ));

    install("old", Some("Default"));
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[1].profile_transition.as_ref(),
        Some(&("Modded".to_owned(), "Default".to_owned()))
    );

    // Renaming the current profile updates the baseline, not the historical record.
    install("old", Some("Renamed"));
    assert_eq!(load(dir.path()).unwrap().len(), 2);
    install("new", Some("Modded"));
    let entries = load(dir.path()).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[1].profile_transition.as_ref(),
        Some(&("Modded".to_owned(), "Default".to_owned()))
    );
    assert_eq!(
        entries[2].profile_transition.as_ref(),
        Some(&("Renamed".to_owned(), "Modded".to_owned()))
    );
}

#[test]
fn history_profile_names_are_optional_and_do_not_infer_unverified_switches() {
    let old = Context::new(Some("a"), Vec::new(), false).with_profile_name("A");
    let renamed = Context::new(Some("a"), Vec::new(), false).with_profile_name("Renamed");
    let unknown = Context::new(None, Vec::new(), false).with_profile_name("Unknown");
    assert_eq!(old.profile_transition(&renamed), None);
    assert_eq!(old.profile_transition(&unknown), None);
    assert_eq!(unknown.profile_name, None);
    let entry: Entry = serde_json::from_value(serde_json::json!({
        "unix_seconds": 1,
        "mintfixed_version": "test",
        "changes": ["ProfileSwitched"]
    }))
    .unwrap();
    assert_eq!(entry.profile_transition, None);
    assert!(
        serde_json::to_value(entry)
            .unwrap()
            .get("profile_transition")
            .is_none()
    );
}
