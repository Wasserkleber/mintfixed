use super::*;

#[test]
fn diagnostics_has_four_distinct_sections_and_defaults_to_overview() {
    assert_eq!(Section::default(), Section::Overview);
    let labels = Section::ALL.map(Section::label);
    assert_eq!(
        labels,
        [
            "Overview",
            "Lint mods",
            "Installation history",
            "Logs & files"
        ]
    );
}

#[test]
fn diagnostics_conflicts_distinguish_zero_from_reused_pak() {
    assert_eq!(overview::conflict_label(Some(0)), "No conflicts recorded");
    assert_eq!(overview::conflict_label(Some(1)), "1 conflict resolved");
    assert_eq!(overview::conflict_label(None), "Not rescanned (PAK reused)");
    let report = crate::installation::report::InstallReport {
        asset_conflicts: None,
        ..Default::default()
    };
    let mut state = DiagnosticsState::default();
    state.record_install(&report, false);
    let snapshot = state.last_install.unwrap();
    assert!(!snapshot.verified);
    assert_eq!(snapshot.conflicts, None);
}

#[test]
fn diagnostics_missing_file_scan_ignores_remote_and_deduplicates() {
    let dir = tempfile::tempdir().unwrap();
    let present = dir.path().join("present.pak");
    std::fs::write(&present, b"pak").unwrap();
    let missing = dir
        .path()
        .join("missing.pak")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        overview::missing_paths(vec![
            present.to_string_lossy().into_owned(),
            missing.clone(),
            missing.clone(),
            "https://example.com/remote.pak".to_owned(),
        ]),
        vec![missing]
    );
}
