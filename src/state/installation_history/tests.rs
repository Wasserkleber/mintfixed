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
    // Swapping two mods is one move, not two.
    assert_eq!(
        changes
            .iter()
            .filter(|c| matches!(c, Change::Reordered { .. }))
            .count(),
        1
    );
}

#[test]
fn one_mod_moving_to_the_end_is_one_reorder() {
    let mods: Vec<_> = (0..80)
        .map(|i| SelectedMod::new(&format!("mod{i}.pak"), None, Some([i as u8; 32])))
        .collect();
    let mut after = mods.clone();
    let moved = after.remove(14);
    after.push(moved);
    let reorders: Vec<_> = differences(&mods, &after)
        .into_iter()
        .filter(|c| matches!(c, Change::Reordered { .. }))
        .collect();
    assert_eq!(
        reorders,
        [Change::Reordered {
            name: "mod14.pak".into(),
            from: 15,
            to: 80
        }]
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
fn unverified_installations_never_record_unscoped_events() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a"]);
    record_with_context(dir.path(), Some(("test", selection(&["b"]))), None).unwrap();
    record_with_context(dir.path(), Some(("test", selection(&["c"]))), None).unwrap();
    save(dir.path(), &["d"]);
    assert!(load(dir.path()).unwrap().is_empty());
}

#[test]
fn unsupported_history_schema_is_rejected_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let mut history = History::default();
    history.schema += 1;
    let bytes = serde_json::to_vec(&history).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert!(load(dir.path()).is_err());
    assert!(record(dir.path(), Some(("test", vec![]))).is_err());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn history_entry_without_profile_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &["a"]);
    save(dir.path(), &["b"]);
    let path = dir.path().join(FILE_NAME);
    let mut history = read_history(dir.path()).unwrap();
    history.entries[0].profile_id = None;
    let bytes = serde_json::to_vec(&history).unwrap();
    fs::write(&path, &bytes).unwrap();
    // The invalid file is kept aside, and recording works again.
    record(dir.path(), Some(("test", vec![]))).unwrap();
    assert_eq!(moved_aside(dir.path()), [bytes]);
    assert!(load(dir.path()).is_ok());
}

fn moved_aside(dir: &Path) -> Vec<Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("installation_history.corrupt-"))
        })
        .map(|path| fs::read(path).unwrap())
        .collect()
}

#[test]
fn corruption_is_never_silently_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    fs::write(&path, b"invalid json").unwrap();
    record(dir.path(), Some(("test", vec![]))).unwrap();
    assert_eq!(moved_aside(dir.path()), [b"invalid json".to_vec()]);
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
