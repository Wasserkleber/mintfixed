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
        member_id: None,
        enabled: true,
        priority: 0,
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
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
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
fn restore_backup_itself_can_be_restored() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    set_mods(&mut state, &[NEW]);
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, 1, &entries[1], false).unwrap();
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
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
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
    assert!(restore_snapshot(&mut state, 0, &entries[0], false).is_err());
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
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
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
    assert!(restore_snapshot(&mut state, 0, &entries[0], false).is_err());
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
    assert!(restore_snapshot(&mut state, 0, &old[0], false).is_err());
    assert_eq!(profile_urls(&state), [NEW]);
}

#[test]
fn history_lock_contention_never_mutates_configuration() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(state.dirs.data_dir.join(LOCK_NAME))
        .unwrap();
    lock.try_lock().unwrap();
    assert!(restore_snapshot(&mut state, 0, &entries[0], false).is_err());
    assert_eq!(profile_urls(&state), [NEW]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 1);
}

#[test]
fn configuration_backup_cannot_claim_exact_file_restoration() {
    let (_dir, mut state) = fixture();
    set_mods(&mut state, &[OLD]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    let entries = load(&state.dirs.data_dir).unwrap();
    set_mods(&mut state, &[NEW]);
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
    let entries = load(&state.dirs.data_dir).unwrap();
    assert!(!entries[1].has_recorded_files());
    assert!(restore_snapshot(&mut state, 1, &entries[1], true).is_err());
    assert_eq!(profile_urls(&state), [OLD]);
    assert_eq!(load(&state.dirs.data_dir).unwrap().len(), 3);
}

#[test]
fn local_exact_restore_survives_restart_and_rejects_changed_bytes() {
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
    assert!(restore_snapshot(&mut state, 0, &entries[0], true).is_err());
    assert_eq!(profile_urls(&state), [NEW]);
    fs::write(&file, b"recorded bytes").unwrap();
    restore_snapshot(&mut state, 0, &entries[0], true).unwrap();
    drop(state);
    let state = state_at(dir.path());
    assert_eq!(profile_urls(&state), [url]);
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
        )
        .unwrap()
    );
    let entries = load(&state.dirs.data_dir).unwrap();
    let Change::Reversible(action) = &entries[1].changes[0] else {
        panic!("expected verified version revert");
    };
    revert_change(&mut state, (1, 0, entries[1].unix_seconds), action).unwrap();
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
    assert!(revert_change(&mut state, (0, 0, entries[0].unix_seconds), action).is_err());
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
fn exact_restore_pins_cached_file_without_installing() {
    let (dir, mut state) = fixture();
    state.store = cache_store(&dir.path().join("cache-fixture"), 2);
    set_mods(&mut state, &[SOURCE]);
    install_record(&state, vec![cached_selection(OLD, b"old version")]);
    set_mods(&mut state, &[NEW]);
    let entries = load(&state.dirs.data_dir).unwrap();
    restore_snapshot(&mut state, 0, &entries[0], true).unwrap();
    assert_eq!(profile_urls(&state), [OLD]);
    let entries = load(&state.dirs.data_dir).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[2].has_recorded_files());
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
    restore_snapshot(&mut state, 0, &entries[0], false).unwrap();
    let recent = recent_changes(&state.dirs.data_dir, &profile).unwrap();
    assert!(recent.rank("", SOURCE) > recent.rank("", "https://mod.io/g/drg/m/other#23"));
    let entries = load(&state.dirs.data_dir).unwrap();
    assert!(entries[1].changed_keys.is_empty());
    assert_eq!(entries[2].changed_keys, [config_key(SOURCE)]);
    drop(state);
    let state = state_at(dir.path());
    let recent = recent_changes(&state.dirs.data_dir, &profile).unwrap();
    assert!(recent.rank("", SOURCE) > recent.rank("", "https://mod.io/g/drg/m/other#23"));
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
fn configuration_recency_tracks_changed_shared_group_members_only() {
    let mut before = ModData_v0_1_0::default();
    let group = before.groups.get_mut("default").unwrap();
    group.mods = vec![config("first.pak"), config("second.pak")];
    before.get_active_profile_mut().mods = vec![ModOrGroup::Group {
        id: "attachment".into(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: Default::default(),
    }];
    let mut after = before.clone();
    let mut copy = after.groups["default"].clone();
    copy.id = crate::state::new_id();
    for mc in &mut copy.mods {
        mc.id = crate::state::new_id();
    }
    copy.mods[0].enabled = false;
    after.groups.insert("restored".into(), copy);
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
