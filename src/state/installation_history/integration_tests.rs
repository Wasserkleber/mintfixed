//! Disk-backed history workflows. No game installation, network, or mod.io
//! credentials are needed; the cached file bytes and metadata are synthetic.
use super::*;
use crate::{
    Dirs,
    providers::{ModSpecification, ModStore},
    state::{ModConfig, ModData_v0_1_0, ModOrGroup, State},
};
use serde_json::json;

const SOURCE: &str = "https://mod.io/g/drg/m/history-test#12";
const OLD: &str = "https://mod.io/g/drg/m/history-test#12/1";
const NEW: &str = "https://mod.io/g/drg/m/history-test#12/2";

fn spec(url: &str) -> ModSpecification {
    ModSpecification::new(url.into())
}

fn config(url: &str) -> ModConfig {
    ModConfig {
        id: crate::state::new_id(),
        spec: spec(url),
        description: None,
        required: false,
        enabled: true,
        priority: 0,
        ignored_dependencies: Vec::new(),
    }
}

fn state_at(root: &Path) -> State {
    State::init(Dirs::from_path(root).unwrap()).unwrap()
}

fn fixture() -> (tempfile::TempDir, State) {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_at(dir.path());
    **state.mod_data = ModData_v0_1_0::default();
    state.mod_data.save().unwrap();
    (dir, state)
}

fn set_mods(state: &mut State, urls: &[&str]) {
    state.mod_data.get_active_profile_mut().mods = urls
        .iter()
        .map(|url| ModOrGroup::Individual(config(url)))
        .collect();
    state.mod_data.save().unwrap();
}

fn profile_urls(state: &State) -> Vec<String> {
    state
        .mod_data
        .get_active_profile()
        .mods
        .iter()
        .map(|row| match row {
            ModOrGroup::Individual(mc) => mc.spec.url.clone(),
            _ => panic!("expected standalone mod"),
        })
        .collect()
}

fn install_record(state: &State, files: Vec<SelectedMod>) {
    let profile = state.mod_data.get_active_profile();
    let context = Context::new(Some(&profile.id), Vec::new(), false)
        .with_profile_name(&state.mod_data.active_profile)
        .with_reversal(state);
    record_with_context_policy(
        &state.dirs.data_dir,
        Some(("test", files)),
        Some(context),
        state.config.installation_history_retention,
        Some(&state.mod_data),
    )
    .unwrap();
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn cache_store(dir: &Path, latest: u32) -> std::sync::Arc<ModStore> {
    fs::create_dir_all(dir.join("blobs")).unwrap();
    let old = hash(b"old version");
    let new = hash(b"new version");
    fs::write(dir.join("blobs").join(&old), b"old version").unwrap();
    fs::write(dir.join("blobs").join(&new), b"new version").unwrap();
    let metadata = json!({
        "version": "0.0.0",
        "cache": {
            "modio": {
                "type": "ModioCache",
                "mod_id_map": {"history-test": 12},
                "mods": {"12": {
                    "name_id": "history-test",
                    "name": "History test",
                    "latest_modfile": latest,
                    "modfiles": [{"id": latest, "date_added": 0, "version": null, "changelog": null}],
                    "tags": []
                }},
                "dependencies": {"12": []},
                "modfile_blobs": {"1": old, "2": new},
                "last_update_time": null
            }
        }
    });
    fs::write(
        dir.join("cache.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
    ModStore::new(dir, &HashMap::new()).unwrap().into()
}

fn cached_selection(url: &str, bytes: &[u8]) -> SelectedMod {
    SelectedMod::new(SOURCE, Some(url), None).with_blob_hash(Some(hash(bytes)))
}

#[test]
fn installed_snapshot_round_trip_restores_configuration_after_restart() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 1);
    let original = profile_urls(&state);
    set_mods(&mut state, &[NEW]);
    drop(state);

    let mut state = state_at(dir.path());
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, &entries[0]).unwrap();
    assert_eq!(profile_urls(&state), original);
    drop(state);

    let state = state_at(dir.path());
    assert_eq!(profile_urls(&state), original);
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[1].snapshot_note.as_deref(),
        Some("Backup before restore")
    );
    assert_eq!(
        entries[2].snapshot_note.as_deref(),
        Some("Restored configuration")
    );
}

#[test]
fn identical_snapshot_restore_leaves_history_unchanged_but_allows_installation() {
    let (dir, mut state) = fixture();
    // The cache still resolves to the recorded file, so nothing is locked.
    state.store = cache_store(&dir.path().join("cache-fixture"), 1);
    set_mods(&mut state, &[SOURCE]);
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config(SOURCE)];
    state.mod_data.default_folder();
    state.mod_data.save().unwrap();
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let path = state.dirs.data_dir.join(FILE_NAME);
    let history = fs::read(&path).unwrap();
    let configuration = serde_json::to_value(&**state.mod_data).unwrap();
    for _ in 0..2 {
        restore_snapshot(&mut state, &entries[0]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), history);
        assert_eq!(
            serde_json::to_value(&**state.mod_data).unwrap(),
            configuration
        );
    }
    install_record(&state, vec![cached_selection(NEW, b"new version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[1].has_recorded_files());
}

#[test]
fn event_undo_is_atomic_and_preserves_unrelated_changes() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE, "https://mod.io/g/drg/m/other#23"]);
    install_record(&state, vec![]);
    for row in &mut state.mod_data.get_active_profile_mut().mods {
        if let ModOrGroup::Individual(mc) = row {
            mc.enabled = false;
        }
    }
    state.mod_data.save().unwrap();
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let index = entries.len() - 1;
    let event = &entries[index];
    assert_eq!(
        event
            .changes
            .iter()
            .filter(|change| matches!(change, Change::Reversible(_)))
            .count(),
        2
    );
    // A stale first action must roll back even if a later action could be undone.
    if let ModOrGroup::Individual(mc) = &mut state.mod_data.get_active_profile_mut().mods[0] {
        mc.enabled = true;
    }
    state.mod_data.save().unwrap();
    let configuration = serde_json::to_value(&**state.mod_data).unwrap();
    let history = fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap();
    assert!(revert_event(&mut state, event).is_err());
    assert_eq!(
        serde_json::to_value(&**state.mod_data).unwrap(),
        configuration
    );
    assert_eq!(
        fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap(),
        history
    );
    if let ModOrGroup::Individual(mc) = &mut state.mod_data.get_active_profile_mut().mods[0] {
        mc.enabled = false;
    }
    state
        .mod_data
        .get_active_profile_mut()
        .mods
        .push(ModOrGroup::Individual(config(
            "https://mod.io/g/drg/m/unrelated#24",
        )));
    state.mod_data.save().unwrap();
    revert_event(&mut state, event).unwrap();
    assert_eq!(state.mod_data.get_active_profile().mods.len(), 3);
    assert!(
        state
            .mod_data
            .get_active_profile()
            .mods
            .iter()
            .all(|row| matches!(row, ModOrGroup::Individual(mc) if mc.enabled))
    );
    assert!(revert_event(&mut state, event).is_err());
}

#[test]
fn restore_backup_itself_can_be_restored() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    set_mods(&mut state, &[NEW]);
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, &entries[0]).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, &entries[1]).unwrap();
    assert_eq!(profile_urls(&state), [NEW]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 5);
}

#[test]
fn restoration_backup_is_retained_until_a_later_history_write() {
    let (_dir, mut state) = fixture();
    state
        .config
        .installation_history_retention
        .records_per_scope = 1;
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0].snapshot_note.as_deref(),
        Some("Backup before restore")
    );
    set_mods(&mut state, &[NEW]);
    install_record(&state, vec![cached_selection(NEW, b"new version")]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 1);
}

#[test]
fn snapshot_cannot_restore_into_different_profile_even_with_same_mods() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    state
        .mod_data
        .profiles
        .insert("other".into(), Default::default());
    state.mod_data.active_profile = "other".into();
    set_mods(&mut state, &[SOURCE]);
    let before = serde_json::to_value(&**state.mod_data).unwrap();
    let history = fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap();
    assert!(restore_snapshot(&mut state, &entries[0]).is_err());
    assert_eq!(serde_json::to_value(&**state.mod_data).unwrap(), before);
    assert_eq!(
        fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap(),
        history
    );
}

#[test]
fn renamed_profile_keeps_snapshot_identity() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let profile = state.mod_data.profiles.remove("default").unwrap();
    state.mod_data.profiles.insert("renamed".into(), profile);
    state.mod_data.active_profile = "renamed".into();
    set_mods(&mut state, &[NEW]);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    assert_eq!(state.mod_data.active_profile, "renamed");
    assert_eq!(profile_urls(&state), [OLD]);
}

#[test]
fn deleted_and_recreated_profile_does_not_inherit_snapshot() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    state
        .mod_data
        .profiles
        .insert("default".into(), Default::default());
    set_mods(&mut state, &[NEW]);
    assert!(restore_snapshot(&mut state, &entries[0]).is_err());
    assert_eq!(profile_urls(&state), [NEW]);
}

#[test]
fn stale_snapshot_index_cannot_restore_a_different_record() {
    let (_dir, mut state) = fixture();
    state
        .config
        .installation_history_retention
        .records_per_scope = 1;
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    let old = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    install_record(&state, vec![]);
    assert!(restore_snapshot(&mut state, &old[0]).is_err());
    assert_eq!(profile_urls(&state), [NEW]);
}

#[test]
fn history_restore_does_not_create_lock_file() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    assert_eq!(profile_urls(&state), [OLD]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 3);
    assert!(
        !state
            .dirs
            .data_dir
            .join("installation_history.lock")
            .exists()
    );
}

#[test]
fn concurrent_history_writers_preserve_both_profiles() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        let path = dir.path();
        for profile in ["first", "second"] {
            scope.spawn(move || {
                record_with_context_policy(
                    path,
                    Some(("test", vec![])),
                    Some(Context::new(Some(profile), vec![], false)),
                    HistoryRetention::default(),
                    None,
                )
                .unwrap();
            });
        }
    });
    let history = read_history(dir.path()).unwrap();
    assert!(history.profiles.contains_key(&profile_key("first")));
    assert!(history.profiles.contains_key(&profile_key("second")));
    assert!(!dir.path().join("installation_history.lock").exists());
}

#[test]
fn restored_configuration_does_not_claim_verified_files() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    assert!(!entries[1].has_recorded_files());
    assert!(!entries[2].has_recorded_files());
    restore_snapshot(&mut state, &entries[1]).unwrap();
    assert_eq!(profile_urls(&state), [NEW]);
}

#[test]
fn local_restore_notifies_changed_bytes_and_preserves_source() {
    let (dir, mut state) = fixture();
    let file = dir.path().join("mod.pak");
    fs::write(&file, b"recorded bytes").unwrap();
    let url = file.to_str().unwrap();
    set_mods(&mut state, &[url]);
    install_record(
        &state,
        vec![SelectedMod::new(
            url,
            None,
            Some(Sha256::digest(b"recorded bytes").into()),
        )],
    );
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    fs::write(&file, b"changed bytes").unwrap();
    let notice = entries[0]
        .snapshot_version_notice(&state.store, &mut (**state.mod_data).clone())
        .unwrap();
    assert_eq!(notice.changed, ["mod.pak: local file changed"]);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    drop(state);
    let state = state_at(dir.path());
    assert_eq!(profile_urls(&state), [url]);
}

#[test]
fn going_back_locks_updated_mods_to_the_recorded_version() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    // The mod updates afterwards; the profile still follows "latest".
    state.store = cache_store(&dir.path().join("new-cache"), 2);
    let notice = entries[0]
        .snapshot_version_notice(&state.store, &mut (**state.mod_data).clone())
        .unwrap();
    assert!(notice.changed.is_empty());
    let preview = entries[0].restore_preview(&state).unwrap();
    assert!(preview.changes.iter().any(|change| {
        change.kind == "Updated"
            && change
                .detail
                .ends_with("(version: Latest to Pinned (file 1))")
    }));
    restore_snapshot(&mut state, &entries[0]).unwrap();
    drop(state);
    let state = state_at(dir.path());
    assert_eq!(profile_urls(&state), [OLD]);
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(
        entries.last().unwrap().snapshot_note.as_deref(),
        Some("Restored configuration (recorded versions)")
    );
}

#[test]
fn going_back_leaves_pinned_and_unchanged_mods_alone() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    // No update since: nothing to lock.
    let preview = entries[0].restore_preview(&state).unwrap();
    assert!(preview.changes.is_empty());
}

#[test]
fn going_back_keeps_a_pin_that_was_already_saved() {
    let (dir, mut state) = fixture();
    // The mod was already pinned to file 1 at this point.
    set_mods(&mut state, &[OLD]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("new-cache"), 2);
    let preview = entries[0].restore_preview(&state).unwrap();
    assert!(
        !preview
            .changes
            .iter()
            .any(|change| change.detail.contains("Latest to Pinned"))
    );
    restore_snapshot(&mut state, &entries[0]).unwrap();
    assert_eq!(profile_urls(&state), [OLD]);
}

fn group_membership_fixture() -> (tempfile::TempDir, State, Vec<String>) {
    let (dir, mut state) = fixture();
    state.store = cache_store(&dir.path().join("cache"), 1);
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config(SOURCE)];
    state.mod_data.default_folder();
    state.mod_data.save().unwrap();
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let before = state.mod_data.get_active_profile().groups["default"]
        .mods
        .iter()
        .map(|mc| mc.spec.url.clone())
        .collect();
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .push(config("extra.pak"));
    state.mod_data.save().unwrap();
    install_record(
        &state,
        vec![
            cached_selection(OLD, b"old version"),
            SelectedMod::new("extra.pak", None, Some(Sha256::digest(b"extra").into())),
        ],
    );
    (dir, state, before)
}

fn group_urls(state: &State) -> Vec<String> {
    state.mod_data.get_active_profile().groups["default"]
        .mods
        .iter()
        .map(|mc| mc.spec.url.clone())
        .collect()
}

fn group_member_revert(
    state: &State,
) -> (u64, usize, crate::state::installation_history::RevertAction) {
    let entries = load(&state.dirs.data_dir).unwrap();
    let entry = entries.last().unwrap();
    let (index, action) = entry
        .changes
        .iter()
        .enumerate()
        .find_map(|(index, change)| match change {
            Change::Reversible(action) if action.summary.starts_with("Updated: Folder: ") => {
                Some((index, (**action).clone()))
            }
            _ => None,
        })
        .expect("group membership change is revertible");
    (entry.id, index, action)
}

#[test]
fn group_membership_change_can_be_reverted() {
    let (_dir, mut state, before) = group_membership_fixture();
    let (id, index, action) = group_member_revert(&state);
    assert_eq!(
        action.affected_mods.as_deref(),
        Some(&["Added: extra.pak".to_owned()][..])
    );
    revert_change(&mut state, (id, index, None), &action).unwrap();
    assert_eq!(group_urls(&state), before);
}

#[test]
fn a_folder_change_is_never_reverted_in_another_profile() {
    let (_dir, mut state, _) = group_membership_fixture();
    let (id, index, action) = group_member_revert(&state);
    // As the conversion from shared folders leaves it: the same folder IDs in both profiles.
    let mut copy = state.mod_data.get_active_profile().clone();
    copy.id = crate::state::new_id();
    state.mod_data.profiles.insert("copy".into(), copy);
    state.mod_data.active_profile = "copy".into();
    let before = serde_json::to_value(&*state.mod_data).unwrap();
    assert!(revert_change(&mut state, (id, index, None), &action).is_err());
    assert_eq!(serde_json::to_value(&*state.mod_data).unwrap(), before);
}

#[test]
fn group_membership_revert_refuses_after_another_group_change() {
    let (_dir, mut state, _) = group_membership_fixture();
    let (id, index, action) = group_member_revert(&state);
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .push(config("later.pak"));
    state.mod_data.save().unwrap();
    let urls = group_urls(&state);
    assert!(revert_change(&mut state, (id, index, None), &action).is_err());
    assert_eq!(group_urls(&state), urls);
}

/// Group "default" starts as [SOURCE, b.pak, d.pak]; the recorded edit
/// removes b.pak and adds c.pak.
fn group_member_fixture() -> (tempfile::TempDir, State) {
    let (dir, mut state) = fixture();
    state.store = cache_store(&dir.path().join("cache"), 1);
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config(SOURCE), config("b.pak"), config("d.pak")];
    state.mod_data.default_folder();
    state.mod_data.save().unwrap();
    let local =
        |name: &str| SelectedMod::new(name, None, Some(Sha256::digest(name.as_bytes()).into()));
    install_record(
        &state,
        vec![
            cached_selection(OLD, b"old version"),
            local("b.pak"),
            local("d.pak"),
        ],
    );
    let group = state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default();
    group.mods.retain(|mc| mc.spec.url != "b.pak");
    group.mods.push(config("c.pak"));
    state.mod_data.save().unwrap();
    install_record(
        &state,
        vec![
            cached_selection(OLD, b"old version"),
            local("d.pak"),
            local("c.pak"),
        ],
    );
    (dir, state)
}

fn group_action_by_id(
    state: &State,
    id: u64,
    index: usize,
) -> crate::state::installation_history::RevertAction {
    let entries = load(&state.dirs.data_dir).unwrap();
    match &entries.iter().find(|entry| entry.id == id).unwrap().changes[index] {
        Change::Reversible(action) => (**action).clone(),
        _ => panic!("expected a revertible group edit"),
    }
}

fn member_index(action: &crate::state::installation_history::RevertAction, prefix: &str) -> usize {
    action
        .affected_mods
        .as_ref()
        .unwrap()
        .iter()
        .position(|entry| entry.starts_with(prefix))
        .unwrap()
}

#[test]
fn one_group_member_can_be_reverted_on_its_own() {
    let (_dir, mut state) = group_member_fixture();
    let (id, index, action) = group_member_revert(&state);
    assert_eq!(action.member_actions.len(), 2);
    // Put b.pak back at its old place; c.pak stays.
    let removed = member_index(&action, "Removed: b.pak");
    revert_change(
        &mut state,
        (id, index, Some(removed)),
        &action.member_actions[removed],
    )
    .unwrap();
    assert_eq!(group_urls(&state), [SOURCE, "b.pak", "d.pak", "c.pak"]);
    let partly = group_action_by_id(&state, id, index);
    assert!(partly.reverted_at.is_none());
    assert!(partly.member_actions[removed].reverted_at.is_some());
    // The whole-edit revert is no longer offered once members were reverted.
    assert!(revert_change(&mut state, (id, index, None), &partly).is_err());
    // Reverting the last member completes the edit.
    let added = member_index(&partly, "Added: c.pak");
    revert_change(
        &mut state,
        (id, index, Some(added)),
        &partly.member_actions[added],
    )
    .unwrap();
    assert_eq!(group_urls(&state), [SOURCE, "b.pak", "d.pak"]);
    let done = group_action_by_id(&state, id, index);
    assert!(done.reverted_at.is_some());
}

#[test]
fn revert_all_reverts_the_remaining_members_of_a_partly_reverted_edit() {
    let (_dir, mut state) = group_member_fixture();
    let (id, index, action) = group_member_revert(&state);
    let added = member_index(&action, "Added: c.pak");
    revert_change(
        &mut state,
        (id, index, Some(added)),
        &action.member_actions[added],
    )
    .unwrap();
    assert_eq!(group_urls(&state), [SOURCE, "d.pak"]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let entry = entries.iter().find(|entry| entry.id == id).unwrap();
    revert_event(&mut state, entry).unwrap();
    assert_eq!(group_urls(&state), [SOURCE, "b.pak", "d.pak"]);
}

#[test]
fn a_member_revert_refuses_when_that_member_changed_again() {
    let (_dir, mut state) = group_member_fixture();
    let (id, index, action) = group_member_revert(&state);
    // c.pak was already taken out by hand.
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .retain(|mc| mc.spec.url != "c.pak");
    state.mod_data.save().unwrap();
    let added = member_index(&action, "Added: c.pak");
    assert!(
        revert_change(
            &mut state,
            (id, index, Some(added)),
            &action.member_actions[added]
        )
        .is_err()
    );
}

#[test]
fn cache_update_revert_install_and_reopen_uses_exact_old_version() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let capture = CacheVersionCapture::capture(&state);
    state.store = cache_store(&dir.path().join("new-cache"), 2);
    assert!(
        record_cache_update(
            &state.dirs.data_dir,
            capture,
            &state.store,
            HistoryRetention::default(),
            &state.mod_data,
        )
        .unwrap()
    );
    let entries = load(&state.dirs.data_dir).unwrap();
    let Change::Reversible(action) = &entries[1].changes[0] else {
        panic!("expected verified version revert");
    };
    revert_change(&mut state, (entries[1].id, 0, None), action).unwrap();
    assert_eq!(profile_urls(&state), [OLD]);
    let history = load(&state.dirs.data_dir).unwrap();
    assert_eq!(
        history.last().unwrap().snapshot_note.as_deref(),
        Some("Reverted configuration change")
    );
    let profile = &state.mod_data.get_active_profile().id;
    let recent = recent_changes(&state.dirs.data_dir, profile).unwrap();
    assert_eq!(recent.rank("", OLD), Some(history.len() - 1));
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    drop(state);
    let state = state_at(dir.path());
    assert_eq!(profile_urls(&state), [OLD]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let Change::Reversible(action) = &entries[1].changes[0] else {
        panic!("expected persisted version revert");
    };
    assert!(action.reverted_at.is_some());
}

#[test]
fn cache_update_retains_both_versions_during_archive() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    let capture = CacheVersionCapture::capture(&state);
    state.store = cache_store(&dir.path().join("new-cache"), 2);
    record_cache_update(
        &state.dirs.data_dir,
        capture,
        &state.store,
        HistoryRetention::default(),
        &state.mod_data,
    )
    .unwrap();
    let pins = historical_specs(&state.dirs.data_dir).unwrap();
    assert!(pins.contains(&spec(OLD)));
    assert!(pins.contains(&spec(NEW)));
    state.store.archive_unreferenced(&pins).unwrap();
    assert!(
        state
            .store
            .verify_cached_modio_blob(&spec(OLD), Some(&hash(b"old version")))
    );
    assert!(
        state
            .store
            .verify_cached_modio_blob(&spec(NEW), Some(&hash(b"new version")))
    );
}

#[test]
fn corrupt_cached_version_cannot_mutate_profile_or_mark_reverted() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    let capture = CacheVersionCapture::capture(&state);
    let cache_dir = dir.path().join("new-cache");
    state.store = cache_store(&cache_dir, 2);
    record_cache_update(
        &state.dirs.data_dir,
        capture,
        &state.store,
        HistoryRetention::default(),
        &state.mod_data,
    )
    .unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    let Change::Reversible(action) = &entries[0].changes[0] else {
        panic!("expected version revert");
    };
    fs::write(
        cache_dir.join("blobs").join(hash(b"old version")),
        b"corrupt",
    )
    .unwrap();
    let history = fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap();
    assert!(revert_change(&mut state, (entries[0].id, 0, None), action).is_err());
    assert_eq!(profile_urls(&state), [SOURCE]);
    assert_eq!(
        fs::read(state.dirs.data_dir.join(FILE_NAME)).unwrap(),
        history
    );
}

#[test]
fn cache_update_install_creates_snapshot_without_duplicate_version_change() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    state.store = cache_store(&dir.path().join("old-cache"), 1);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let capture = CacheVersionCapture::capture(&state);
    state.store = cache_store(&dir.path().join("new-cache"), 2);
    record_cache_update(
        &state.dirs.data_dir,
        capture,
        &state.store,
        HistoryRetention::default(),
        &state.mod_data,
    )
    .unwrap();
    install_record(&state, vec![cached_selection(NEW, b"new version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[2].has_recorded_files());
    assert!(entries[2].changes.is_empty());
    assert_eq!(
        entries[2].snapshot_note.as_deref(),
        Some("Installed cached updates")
    );
}

#[test]
fn snapshot_restore_locks_mod_to_recorded_version_after_update() {
    let (dir, mut state) = fixture();
    state.store = cache_store(&dir.path().join("cache-fixture"), 2);
    set_mods(&mut state, &[SOURCE]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    set_mods(&mut state, &[NEW]);
    install_record(&state, vec![cached_selection(NEW, b"new version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let notice = entries[0]
        .snapshot_version_notice(&state.store, &mut (**state.mod_data).clone())
        .unwrap();
    // The update is locked back instead of only being reported.
    assert!(notice.changed.is_empty());
    assert_eq!(notice.unknown, 0);
    let preview = entries[0].restore_preview(&state).unwrap();
    // This fixture replaces the row, so the preview adds the pinned mod.
    assert!(
        preview
            .changes
            .iter()
            .any(|change| change.kind == "Added" && change.detail == OLD)
    );
    let profile = profile_key(&state.mod_data.get_active_profile().id);
    restore_snapshot(&mut state, &entries[0]).unwrap();
    assert_eq!(profile_urls(&state), [OLD]);
    let history = read_history(&state.dirs.data_dir).unwrap();
    assert!(!history.entries.last().unwrap().has_recorded_files());
    // The last verified installation is unchanged until the next install.
    assert_eq!(history.profiles[&profile].mods[0].label, NEW);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    assert_eq!(profile_urls(&state), [OLD]);
}

#[test]
fn restored_configuration_updates_recency_without_promoting_unchanged_mods() {
    let (dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE, "https://mod.io/g/drg/m/other#23"]);
    install_record(&state, vec![]);
    let profile = state.mod_data.get_active_profile().id.clone();
    if let ModOrGroup::Individual(mc) = &mut state.mod_data.get_active_profile_mut().mods[0] {
        mc.enabled = false;
    }
    state.mod_data.save().unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, &entries[0]).unwrap();
    let recent = recent_changes(&state.dirs.data_dir, &profile).unwrap();
    assert!(recent.rank("", SOURCE) > recent.rank("", "https://mod.io/g/drg/m/other#23"));
    let entries = load(&state.dirs.data_dir).unwrap();
    assert!(entries[1].changed_keys.is_empty());
    assert!(entries[2].changed_keys.contains(&config_key(SOURCE)));
    assert_eq!(entries[2].changed_keys.len(), 2);
    assert!(entries[2].changes.iter().any(|change| {
        matches!(change, Change::Reversible(action) if action.summary.starts_with("Enabled:"))
    }));
    drop(state);
    let state = state_at(dir.path());
    let recent = recent_changes(&state.dirs.data_dir, &profile).unwrap();
    assert!(recent.rank("", SOURCE) > recent.rank("", "https://mod.io/g/drg/m/other#23"));
}

#[test]
fn restore_records_empty_group_attachment_even_without_mod_keys() {
    let (_dir, mut state) = fixture();
    state
        .mod_data
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods
        .clear();
    state.mod_data.default_folder();
    install_record(&state, vec![]);
    state.mod_data.get_active_profile_mut().mods.clear();
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, &entries[0]).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    assert!(entries.last().unwrap().changes.iter().any(|change| {
        matches!(change, Change::Reversible(action) if action.summary.starts_with("Added: Folder:"))
    }));
}

#[test]
fn configuration_recency_ignores_inserted_row_index_shifts() {
    let mut before = ModData_v0_1_0::default();
    before.get_active_profile_mut().mods = vec![
        ModOrGroup::Individual(config("first.pak")),
        ModOrGroup::Individual(config("second.pak")),
    ];
    let mut after = before.clone();
    after
        .get_active_profile_mut()
        .mods
        .insert(0, ModOrGroup::Individual(config("added.pak")));
    assert_eq!(
        recency::configuration_changed_keys(&before, &after),
        [config_key("added.pak")]
    );
    assert!(recency::configuration_changed_keys(&before, &before).is_empty());
}

#[test]
fn configuration_recency_tracks_changed_folder_members_only() {
    let mut before = ModData_v0_1_0::default();
    let group = before
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default();
    group.mods = vec![config("first.pak"), config("second.pak")];
    before.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        parent: None,
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
    }];
    let mut after = before.clone();
    let mut copy = after.get_active_profile().groups["default"].clone();
    copy.id = crate::state::new_id();
    for mc in &mut copy.mods {
        mc.id = crate::state::new_id();
    }
    copy.mods[0].enabled = false;
    after
        .get_active_profile_mut()
        .groups
        .insert("restored".into(), copy);
    if let ModOrGroup::Group { group_name, .. } = &mut after.get_active_profile_mut().mods[0] {
        *group_name = "restored".into();
    }
    assert_eq!(
        recency::configuration_changed_keys(&before, &after),
        [config_key("first.pak")]
    );
}

#[test]
fn configuration_recency_detects_one_changed_duplicate_source() {
    let mut before = ModData_v0_1_0::default();
    before.get_active_profile_mut().mods = vec![
        ModOrGroup::Individual(config("duplicate.pak")),
        ModOrGroup::Individual(config("duplicate.pak")),
        ModOrGroup::Individual(config("other.pak")),
    ];
    let mut after = before.clone();
    if let ModOrGroup::Individual(mc) = &mut after.get_active_profile_mut().mods[1] {
        mc.priority = 5;
    }
    assert_eq!(
        recency::configuration_changed_keys(&before, &after),
        [config_key("duplicate.pak")]
    );
}

#[test]
fn obsolete_profile_baselines_are_pruned_on_unchanged_install() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[SOURCE]);
    install_record(&state, vec![]);
    let active = state.mod_data.active_profile.clone();
    let original = state.mod_data.profiles[&active].id.clone();
    state
        .mod_data
        .profiles
        .insert("temporary".into(), Default::default());
    state.mod_data.active_profile = "temporary".into();
    let removed = state.mod_data.profiles["temporary"].id.clone();
    set_mods(&mut state, &[NEW]);
    install_record(&state, vec![]);
    assert_eq!(
        read_history(&state.dirs.data_dir).unwrap().profiles.len(),
        2
    );
    state.mod_data.active_profile = active;
    state.mod_data.profiles.remove("temporary");
    install_record(&state, vec![]);
    let history = read_history(&state.dirs.data_dir).unwrap();
    assert!(history.profiles.contains_key(&profile_key(&original)));
    assert!(!history.profiles.contains_key(&profile_key(&removed)));
    assert_eq!(history.profiles.len(), 1);
}

#[test]
fn precise_recency_does_not_promote_unchanged_duplicate_rows() {
    let mut before = ModData_v0_1_0::default();
    before.get_active_profile_mut().mods = vec![
        ModOrGroup::Individual(config("duplicate.pak")),
        ModOrGroup::Individual(config("duplicate.pak")),
    ];
    let mut after = before.clone();
    let ModOrGroup::Individual(first) = &after.get_active_profile().mods[0] else {
        panic!("expected first mod");
    };
    let unchanged = first.id.clone();
    let ModOrGroup::Individual(second) = &mut after.get_active_profile_mut().mods[1] else {
        panic!("expected second mod");
    };
    let changed = second.id.clone();
    second.priority = 5;
    let (mut keys, markers) = recency::configuration_change_details(&before, &after);
    let report = recency::configuration_report(&before, &after, &keys, "Restore");
    keys.extend(markers);
    let entry = Entry {
        id: 0,
        unix_seconds: 1,
        mintfixed_version: "test".into(),
        changes: vec![report],
        profile_id: None,
        global: false,
        snapshot: None,
        snapshot_note: None,
        changed_keys: keys,
    };
    let recent = recency::recent_from_entries(&[entry]);
    assert_eq!(recent.rank(&changed, "duplicate.pak"), Some(0));
    assert_eq!(recent.rank(&unchanged, "duplicate.pak"), None);
}

#[test]
fn precise_recency_distinguishes_folder_rows() {
    let mut before = ModData_v0_1_0::default();
    before
        .get_active_profile_mut()
        .groups
        .entry("default".into())
        .or_default()
        .mods = vec![config("member.pak")];
    let member = before.get_active_profile().groups["default"].mods[0]
        .id
        .clone();
    before.get_active_profile_mut().mods = ["first", "second"]
        .into_iter()
        .map(|id| ModOrGroup::Group {
            parent: None,
            id: id.into(),
            group_name: "default".into(),
            enabled: true,
        })
        .collect();
    let mut after = before.clone();
    let ModOrGroup::Group { enabled, .. } = &mut after.get_active_profile_mut().mods[1] else {
        panic!("expected attachment");
    };
    *enabled = false;
    let (mut keys, markers) = recency::configuration_change_details(&before, &after);
    let report = recency::configuration_report(&before, &after, &keys, "Restore");
    keys.extend(markers);
    let entry = Entry {
        id: 0,
        unix_seconds: 1,
        mintfixed_version: "test".into(),
        changes: vec![report],
        profile_id: None,
        global: false,
        snapshot: None,
        snapshot_note: None,
        changed_keys: keys,
    };
    let recent = recency::recent_from_entries(&[entry]);
    assert_eq!(
        recent.rank(&format!("group:second:{member}"), "member.pak"),
        Some(0)
    );
    assert_eq!(
        recent.rank(&format!("group:first:{member}"), "member.pak"),
        None
    );
}

#[test]
fn restoring_a_folder_leaves_other_profiles_alone() {
    let (dir, mut state) = fixture();
    // The cache still resolves to the recorded file, so nothing is locked.
    state.store = cache_store(&dir.path().join("cache-fixture"), 1);
    state.mod_data.default_folder().mods = vec![config(SOURCE)];
    let other = state.mod_data.get_active_profile().duplicate();
    let other_id = profile_key(&other.id);
    state.mod_data.profiles.insert("other".into(), other);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    let active_id = profile_key(&state.mod_data.get_active_profile().id);
    let index = entries
        .iter()
        .position(|entry| entry.profile_id.as_deref() == Some(active_id.as_str()))
        .unwrap();
    for name in ["default", "other"] {
        let profile = state.mod_data.profiles.get_mut(name).unwrap();
        profile.groups.get_mut("default").unwrap().mods[0].spec = spec(NEW);
    }
    restore_snapshot(&mut state, &entries[index]).unwrap();
    let url = |name: &str| {
        let profile = &state.mod_data.profiles[name];
        profile.groups["default"].mods[0].spec.url.clone()
    };
    assert_eq!(
        (url("default").as_str(), url("other").as_str()),
        (SOURCE, NEW)
    );
    let history = read_history(&state.dirs.data_dir).unwrap();
    assert!(
        history
            .entries
            .iter()
            .all(|entry| entry.profile_id.as_deref() != Some(other_id.as_str()))
    );
}

#[test]
fn a_deleted_folder_can_be_reverted_alone_or_with_the_whole_event() {
    for whole_event in [false, true] {
        let (_dir, mut state, _) = group_membership_fixture();
        let original = serde_json::to_value(state.mod_data.get_active_profile()).unwrap();
        // One mod is dragged out, then the folder is deleted.
        let profile = state.mod_data.get_active_profile_mut();
        let index = profile
            .mods
            .iter()
            .position(|row| matches!(row, ModOrGroup::Group { .. }))
            .unwrap();
        let moved = profile.groups["default"].mods[1].clone();
        profile.remove_row(index);
        profile.mods.push(ModOrGroup::Individual(moved.clone()));
        state.mod_data.save().unwrap();
        install_record(
            &state,
            vec![SelectedMod::new(
                "extra.pak",
                None,
                Some(Sha256::digest(b"extra").into()),
            )],
        );
        let entry = load(&state.dirs.data_dir).unwrap().pop().unwrap();
        let (change, action) = entry
            .changes
            .iter()
            .enumerate()
            .find_map(|(index, change)| match change {
                Change::Reversible(action) if action.summary == "Deleted: Folder: default" => {
                    Some((index, (**action).clone()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{:?}", entry.changes));
        if whole_event {
            revert_event(&mut state, &entry).unwrap();
            assert_eq!(
                serde_json::to_value(state.mod_data.get_active_profile()).unwrap(),
                original
            );
        } else {
            revert_change(&mut state, (entry.id, change, None), &action).unwrap();
            let profile = state.mod_data.get_active_profile();
            assert_eq!(profile.groups["default"].mods.len(), 1);
            let mut loose = profile.mods.iter().filter(|row| row.id() == moved.id);
            assert!(loose.next().is_some());
        }
    }
}
