use super::*;

#[test]
fn group_affected_names_are_searchable_case_insensitively() {
    let mods = vec![
        "RainbowNitra.pak".to_owned(),
        "Custom Difficulty 2".to_owned(),
    ];
    assert!(affected_matches(&mods, "rainbownitra"));
    assert!(affected_matches(&mods, "difficulty"));
    assert!(!affected_matches(&mods, "unrelated"));
    assert!(!affected_matches(&[], "rainbow"));
}

#[test]
fn history_transitions_use_plain_text() {
    let change = Change::Reordered {
        name: "example.pak".into(),
        from: 21,
        to: 23,
    };
    assert_eq!(
        change_display(&change).1,
        "example.pak (21 to 23, relative to retained mods)"
    );
    assert!(matches_filter(&change, "21 to 23", false));
    let change = Change::Updated {
        before: "old".into(),
        after: "new".into(),
    };
    assert_eq!(change_display(&change).1, "old to new");
    assert_eq!(
        summary_display("Priority: example (1 → 2)").1,
        "example (1 to 2)"
    );
}

#[test]
fn history_display_preserves_classification_and_colons() {
    assert_eq!(
        summary_display("Disabled: A: B (folder test)"),
        ("Disabled", "A: B (folder test)".to_owned())
    );
    assert_eq!(
        summary_display("Source/version: old → new"),
        ("Source/version", "old to new".to_owned())
    );
    assert_eq!(
        change_display(&Change::Removed("old.pak".into())),
        ("Unselected", "old.pak".to_owned())
    );
    assert_eq!(
        change_display(&Change::RemovedFromList("old.pak".into())),
        ("Removed", "old.pak".to_owned())
    );
}

#[test]
fn history_filter_matches_type_and_name_and_hides_read_only_changes() {
    let change = Change::Disabled("RainbowNitra.pak".into());
    assert!(matches_filter(&change, "rainbownitra", false));
    assert!(matches_filter(&change, "disabled", false));
    assert!(!matches_filter(&change, "enabled", false));
    assert!(!matches_filter(&change, "", true));
    assert_eq!(change_count(1), "1 change");
    assert_eq!(change_count(2), "2 changes");
}
