use super::*;

fn write_report(dir: &Path, name: &str, reason: &str) {
    fs::write(
        dir.join(name),
        format!("=== BPCrashHandler report ===\nreason  : {reason}\n\n--- native context ---\n"),
    )
    .unwrap();
}

#[test]
fn crash_history_excludes_self_tests_and_sorts_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    write_report(
        tmp.path(),
        "bpcrash_20261107_090400_1_01_t1.txt",
        "load-time self test (armed)",
    );
    write_report(
        tmp.path(),
        "bpcrash_20261107_090509_1_03_t1.txt",
        "first-chance exception #1",
    );
    write_report(
        tmp.path(),
        "bpcrash_20261107_115333_2_03_t2.txt",
        "UE fatal crash",
    );
    fs::write(tmp.path().join("bpcrash_status.txt"), "loaded").unwrap();
    let scan = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert_eq!(scan.cache.len(), 3);
    let reports = scan.reports;
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].timestamp, "2026-11-07 11:53:33");
    assert!(reports[1].name.contains("090509"));
}

#[test]
fn diagnostics_latest_reports_are_separate_and_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let crash = "bpcrash_20261107_090509_1_03_t1.txt";
    let old_crash = "bpcrash_20261107_090400_1_03_t1.txt";
    let self_test = "bpcrash_20261107_120000_2_01_t2.txt";
    write_report(dir, crash, "UE fatal crash");
    write_report(dir, old_crash, "first-chance exception #1");
    for (name, reason) in [
        (self_test, "load-time self test (armed)"),
        ("bpcrash_20261107_110000_2_01_t2.txt", "load-time self-test"),
        ("bpcrash_20261107_100000_2_01_t2.txt", "load-time self test"),
        ("bpcrash_20261107_130000_2_01_t2.txt", "diagnostic snapshot"),
    ] {
        write_report(dir, name, reason);
        age_report(&dir.join(name));
    }
    fs::write(dir.join("bpcrash_status.txt"), "loaded").unwrap();
    fs::write(
        dir.join("bpcrash_20261107_140000_2_01_t2.txt"),
        "=== BPCrashHandler report ===\n",
    )
    .unwrap();
    // A recently appended older report must not become the latest crash.
    age_report(&dir.join(crash));
    let count = fs::read_dir(dir).unwrap().count();
    let latest = latest_reports(dir).unwrap();
    assert_eq!(latest.crash, Some(dir.join(crash)));
    assert_eq!(latest.self_test, Some(dir.join(self_test)));
    assert_eq!(fs::read_dir(dir).unwrap().count(), count);

    fs::remove_file(dir.join(crash)).unwrap();
    assert_eq!(
        latest_reports(dir).unwrap().crash,
        Some(dir.join(old_crash))
    );
    fs::remove_file(dir.join(old_crash)).unwrap();
    assert!(latest_reports(dir).unwrap().crash.is_none());
}

#[test]
fn diagnostics_latest_reports_handles_missing_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let latest = latest_reports(&tmp.path().join("missing")).unwrap();
    assert!(latest.crash.is_none());
    assert!(latest.self_test.is_none());
}

#[test]
fn refresh_reuses_classifications_and_handles_changed_and_deleted_files() {
    let tmp = tempfile::tempdir().unwrap();
    let old = "bpcrash_20261107_090400_1_01_t1.txt";
    let changed = "bpcrash_20261107_090509_1_03_t1.txt";
    let unchanged = "bpcrash_20261107_115333_2_03_t2.txt";
    write_report(tmp.path(), old, "UE fatal crash");
    write_report(tmp.path(), changed, "load-time self test");
    write_report(tmp.path(), unchanged, "load-time self test");
    let mut first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert_eq!(first.reports.len(), 1);
    assert_eq!(first.cache.len(), 3);

    // Substitute a known classification to prove that unchanged files
    // use their cached value rather than opening and parsing the header.
    first
        .cache
        .get_mut(&tmp.path().join(unchanged))
        .unwrap()
        .kind = ReportKind::Crash;
    fs::remove_file(tmp.path().join(old)).unwrap();
    write_report(tmp.path(), changed, "UE fatal crash");
    let next = scan_reports(tmp.path(), &first.cache).unwrap();
    assert_eq!(next.reports.len(), 2);
    assert_eq!(next.reports[0].name, unchanged);
    assert_eq!(next.reports[1].name, changed);
    assert!(!next.cache.contains_key(&tmp.path().join(old)));
}

#[test]
fn incomplete_reports_are_retried() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "bpcrash_20261107_090400_1_01_t1.txt";
    fs::write(tmp.path().join(name), "=== BPCrashHandler report ===\n").unwrap();
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert!(first.cache.is_empty());
    assert!(first.reports.is_empty());
    write_report(tmp.path(), name, "UE fatal crash");
    let next = scan_reports(tmp.path(), &first.cache).unwrap();
    assert_eq!(next.reports.len(), 1);
    assert_eq!(next.cache.len(), 1);
}

fn age_report(path: &Path) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
}

#[test]
fn retention_keeps_fifty_crashes_and_two_self_tests_separately() {
    let tmp = tempfile::tempdir().unwrap();
    // All self-tests are newer than the crashes, simulating many clean
    // game starts. They must not evict any of the newest fifty crashes.
    for n in 0..55 {
        for (minute, reason) in [("00", "UE fatal crash"), ("01", "load-time self test")] {
            let name = format!("bpcrash_20261107_09{minute}{n:02}_1_01_t1.txt");
            write_report(tmp.path(), &name, reason);
            age_report(&tmp.path().join(name));
        }
    }
    let unrelated = tmp.path().join("bpcrash_status.txt");
    let wrong_header = tmp.path().join("bpcrash_20261101_090000_1_01_t1.txt");
    let incomplete = tmp.path().join("bpcrash_20261102_090000_1_01_t1.txt");
    let subdir = tmp.path().join("bpcrash_20261103_090000_1_01_t1.txt");
    let unknown_name = "bpcrash_20261104_090000_1_01_t1.txt";
    let unknown = tmp.path().join(unknown_name);
    fs::write(&unrelated, "status").unwrap();
    fs::write(&wrong_header, "not a crash report").unwrap();
    fs::write(&incomplete, "=== BPCrashHandler report ===\n").unwrap();
    fs::create_dir(&subdir).unwrap();
    write_report(tmp.path(), unknown_name, "diagnostic snapshot");
    age_report(&unknown);

    let scan = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert!(scan.cleanup_warning.is_none());
    assert_eq!(scan.cache.len(), 52);
    assert_eq!(scan.reports.len(), 50);
    for n in 0..55 {
        let crash = format!("bpcrash_20261107_0900{n:02}_1_01_t1.txt");
        let self_test = format!("bpcrash_20261107_0901{n:02}_1_01_t1.txt");
        assert_eq!(tmp.path().join(crash).exists(), n >= 5);
        assert_eq!(tmp.path().join(self_test).exists(), n >= 53);
    }
    assert!(unrelated.exists() && wrong_header.exists() && incomplete.exists());
    assert!(subdir.is_dir() && unknown.exists());
    let again = scan_reports(tmp.path(), &scan.cache).unwrap();
    assert_eq!(again.cache.len(), 52);
    assert_eq!(again.reports.len(), 50);
}

#[test]
fn self_test_cleanup_preserves_small_crash_history() {
    let tmp = tempfile::tempdir().unwrap();
    let crash = "bpcrash_20261107_090000_1_01_t1.txt";
    write_report(tmp.path(), crash, "first-chance exception #1");
    age_report(&tmp.path().join(crash));
    for n in 0..55 {
        let name = format!("bpcrash_20261108_0900{n:02}_1_01_t1.txt");
        write_report(tmp.path(), &name, "load-time self-test (armed)");
        age_report(&tmp.path().join(name));
    }
    let scan = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert!(scan.cleanup_warning.is_none());
    assert_eq!(scan.reports.len(), 1);
    assert_eq!(scan.reports[0].name, crash);
    assert_eq!(scan.cache.len(), 3);
    assert!(tmp.path().join(crash).exists());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 3);
}

#[test]
fn pruning_defers_recent_or_changed_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "bpcrash_20261107_090400_1_01_t1.txt";
    write_report(tmp.path(), name, "UE fatal crash");
    let path = tmp.path().join(name);
    let current = file_stamp(&fs::metadata(&path).unwrap());
    assert!(!prune_report(&path, current).unwrap());
    assert!(path.exists());
    let old_time = SystemTime::now() - Duration::from_secs(120);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    let old = file_stamp(&fs::metadata(&path).unwrap());
    write_report(tmp.path(), name, "another UE fatal crash");
    assert!(!prune_report(&path, old).unwrap());
    assert!(path.exists());
}

#[test]
fn malformed_timestamps_are_excluded() {
    assert!(report_timestamp("bpcrash_bad.txt").is_none());
    assert_eq!(
        report_timestamp("bpcrash_20261107_115333_2_03_t2.txt").as_deref(),
        Some("2026-11-07 11:53:33")
    );
}

#[test]
fn history_search_preserves_report_reason_across_cached_scans() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "bpcrash_20261107_090400_1_01_t1.txt";
    write_report(tmp.path(), name, "UE fatal crash");
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert_eq!(first.reports[0].reason, "UE fatal crash");
    let second = scan_reports(tmp.path(), &first.cache).unwrap();
    assert_eq!(second.reports[0].reason, "UE fatal crash");
}

#[test]
fn history_selection_clears_pending_delete_confirmation() {
    let mut history = CrashHistory::default();
    let first = PathBuf::from("first.txt");
    history.set_selection(Some(first.clone()));
    history.delete_confirmation = Some(history.key_for(&first));
    history.set_selection(Some(PathBuf::from("second.txt")));
    assert!(history.delete_confirmation.is_none());
    assert!(history.detail.is_none());
    assert!(history.detail_pending.is_none());
}

#[test]
fn history_refresh_invalidates_delete_confirmation_when_report_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "bpcrash_20261107_090400_1_03_t1.txt";
    write_report(tmp.path(), name, "UE fatal crash");
    let path = tmp.path().join(name);
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    let mut history = CrashHistory {
        reports: first.reports,
        cache: first.cache,
        ..Default::default()
    };
    history.set_selection(Some(path.clone()));
    history.delete_confirmation = Some(history.key_for(&path));
    write_report(tmp.path(), name, "UE fatal crash with appended analysis");
    let next = scan_reports(tmp.path(), &history.cache).unwrap();
    let (sender, receiver) = mpsc::channel();
    assert!(sender.send(Ok(next)).is_ok());
    history.pending = Some(receiver);
    history.poll_refresh();
    assert_eq!(history.selected.as_ref(), Some(&path));
    assert!(history.delete_confirmation.is_none());
}

#[test]
fn history_scan_failure_preserves_existing_reports_and_marks_status_stale() {
    let tmp = tempfile::tempdir().unwrap();
    write_report(
        tmp.path(),
        "bpcrash_20261107_090400_1_03_t1.txt",
        "UE fatal crash",
    );
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    let (sender, receiver) = mpsc::channel();
    assert!(sender.send(Err("Permission denied".into())).is_ok());
    let mut history = CrashHistory {
        reports: first.reports,
        cache: first.cache,
        pending: Some(receiver),
        ..Default::default()
    };
    history.poll_refresh();
    assert!(history.scan_failed);
    assert_eq!(history.error.as_deref(), Some("Permission denied"));
    assert_eq!(history.reports.len(), 1);
}

#[test]
fn history_summary_replaces_generic_exception_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bpcrash_20261211_140533_1_03_t1.txt");
    for (fields, expected) in [
        ("code : 0xC0000005 ACCESS_VIOLATION\n", "Access violation"),
        ("code : 0xC00000FD\n", "Stack overflow"),
        ("assert : Something failed\n", "Assertion failure"),
        (
            "assert : Failed to find function Client_SetStatusEffectIcon\n",
            "Blueprint incompatibility",
        ),
        ("", "Unknown exception"),
    ] {
        fs::write(&path, format!("=== BPCrashHandler report ===\nreason  : first-chance exception #1\n--- native context ---\n{fields}")).unwrap();
        let scanned = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
        let summary = scanned.reports[0].summary.as_ref().unwrap();
        assert_eq!(summary.label(), expected);
        let cached = scan_reports(tmp.path(), &scanned.cache).unwrap();
        assert_eq!(cached.reports[0].summary.as_ref(), Some(summary));
    }
}

#[test]
fn history_summary_refreshes_and_searches_appended_attribution() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bpcrash_20261211_140533_1_03_t1.txt");
    let header = "=== BPCrashHandler report ===\nreason  : first-chance exception #1\n--- native context ---\ncode : 0xC0000005 ACCESS_VIOLATION\n";
    fs::write(&path, header).unwrap();
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    assert_eq!(
        first.reports[0].summary.as_ref().unwrap().label(),
        "Access violation"
    );
    let triage = concat!(
        "--- mintfixed mod attribution (bpcrash.exe) ---\n",
        "result.snapshot_crash_match : installed_pak_size_and_mtime_match\n",
        "rank[1].mod : DRGLib\n",
        "rank[2].mod : Another Mod\n",
        "--- static Blueprint symbol evidence (bpcrash.exe) ---\n",
        "analysis.ownership : verified_current_installation\n",
        "static_mod_evidence.resolved_import[1].mod : Static Only (integration_order=7)\n",
    );
    fs::write(&path, format!("{header}{triage}")).unwrap();
    let next = scan_reports(tmp.path(), &first.cache).unwrap();
    let summary = next.reports[0].summary.as_ref().unwrap();
    assert_eq!(summary.label(), "Suspected: DRGLib (+1)");
    assert!(summary.matches("another mod"));
    assert!(!summary.matches("static only"));
}

#[test]
fn history_summary_prioritizes_verified_incompatible_mod() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bpcrash_20261211_140533_1_03_t1.txt");
    let body = concat!(
        "=== BPCrashHandler report ===\nreason  : first-chance exception #1\n",
        "--- native context ---\nassert : Failed to find function Client_SetStatusEffectIcon\n",
        "--- mintfixed mod attribution (bpcrash.exe) ---\n",
        "ownership.status : verified_current_installation\n",
        "result.snapshot_crash_match : installed_pak_size_and_mtime_match\n",
        "rank[1].mod : Broad Candidate\n",
        "--- blueprint compatibility (bpcrash.exe, from the paks) ---\n",
        "failure.function : Client_SetStatusEffectIcon\n",
        "stale_copy[1].package : fsd/content/character/bp_playercharacter\n",
        "stale_copy[1].relation : named_by_target_class\n",
        "stale_copy[1].ownership : effective\n",
        "stale_copy[1].mod[1] : StayInMyHands!.pak\n",
        "verdict : stale_copy\n",
    );
    fs::write(&path, body).unwrap();
    let first = scan_reports(tmp.path(), &ReportCache::new()).unwrap();
    let summary = first.reports[0].summary.as_ref().unwrap();
    assert_eq!(summary.label(), "Incompatible: StayInMyHands!.pak");
    assert!(summary.matches("broad candidate"));
    fs::write(
        &path,
        body.replace("verdict : stale_copy", "verdict : probable_stale_copy"),
    )
    .unwrap();
    let next = scan_reports(tmp.path(), &first.cache).unwrap();
    assert_eq!(
        next.reports[0].summary.as_ref().unwrap().label(),
        "Potential incompatibility: StayInMyHands!.pak"
    );
}

#[test]
fn disable_mod_everywhere_covers_profiles_groups_and_overrides() {
    use crate::state::{MemberOverrides, ModConfig, ModData, ModOrGroup};
    use mint_lib::mod_info::ModSpecification;
    let config = |url: &str, enabled: bool| ModConfig {
        id: crate::state::new_id(),
        spec: ModSpecification::new(url.into()),
        description: None,
        required: false,
        member_id: None,
        enabled,
        priority: 0,
    };
    let mut data = ModData::default();
    let mut member = config("/mods/bad.pak", false);
    let mut overrides = MemberOverrides::default();
    // Disabled by default but switched on in this profile only.
    overrides.set(&mut member, true);
    data.groups.get_mut("default").unwrap().mods.push(member);
    let default = data.profiles.get_mut("default").unwrap();
    default
        .mods
        .push(ModOrGroup::Individual(config("/mods/bad.pak", true)));
    default
        .mods
        .push(ModOrGroup::Individual(config("/mods/good.pak", true)));
    default.mods.push(ModOrGroup::Group {
        id: crate::state::new_id(),
        group_name: "default".into(),
        enabled: true,
        member_overrides: overrides,
    });
    let mut other = default.clone();
    other.id = crate::state::new_id();
    data.profiles.insert("other".into(), other);

    let changed = disable_mod_everywhere(&mut data, |mc| mc.spec.url.ends_with("bad.pak"));
    // Two individual entries and the group member enabled in both profiles.
    assert_eq!(changed, 4);
    for profile in data.profiles.values() {
        for item in &profile.mods {
            match item {
                ModOrGroup::Individual(mc) => {
                    assert_eq!(mc.enabled, mc.spec.url.ends_with("good.pak"));
                }
                ModOrGroup::Group {
                    member_overrides, ..
                } => {
                    let member = &data.groups["default"].mods[0];
                    assert!(!member_overrides.enabled(member));
                }
            }
        }
    }
    assert_eq!(
        disable_mod_everywhere(&mut data, |mc| mc.spec.url.ends_with("bad.pak")),
        0
    );
}
