use super::*;
use crate::providers::ModResolution;
use crate::state::{ModConfig, ModProfile_v0_1_0};

fn spec(url: &str) -> ModSpecification {
    ModSpecification {
        url: url.to_owned(),
    }
}

fn member(url: &str) -> ModConfig {
    ModConfig {
        id: crate::state::new_id(),
        description: None,
        spec: spec(url),
        required: false,
        enabled: true,
        priority: 0,
        ignored_dependencies: Vec::new(),
    }
}

fn info(url: &str) -> ModInfo {
    ModInfo {
        provider: "modio",
        name: url.to_owned(),
        spec: spec(url),
        versions: vec![],
        resolution: ModResolution::resolvable(url.to_owned().into()),
        suggested_require: false,
        suggested_dependencies: vec![],
        modio_tags: None,
        modio_id: None,
    }
}

#[test]
fn pins_identify_aliases_without_network_or_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    assert_eq!(
        Artifact::cached(&store, &spec("https://mod.io/g/drg/m/old#123/10")),
        Artifact::cached(&store, &spec("https://mod.io/g/drg/m/new#123/10"))
    );
    assert_ne!(
        Artifact::cached(&store, &spec("https://mod.io/g/drg/m/old#123/10")),
        Artifact::cached(&store, &spec("https://mod.io/g/drg/m/old#123/11"))
    );
}

#[test]
fn unknown_versions_are_pending_not_guessed_from_similar_names() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let data = Data {
        bitfix_scripts: Vec::new(),
        active_profile: "p".into(),
        profiles: BTreeMap::from([(
            "p".into(),
            ModProfile_v0_1_0 {
                groups: Default::default(),
                id: crate::state::new_id(),
                mods: vec![
                    ModOrGroup::Individual(member("https://mod.io/g/drg/m/example")),
                    ModOrGroup::Individual(member("https://mod.io/g/drg/m/example-2")),
                ],
            },
        )]),
    };
    let issues = ProfileIssues::collect(&data, "p", &store);
    assert!(issues.version_conflicts.is_empty());
    assert!(issues.duplicates.is_empty());
    assert_eq!(issues.pending.len(), 2);
    // A confirmed missing mod is no longer waiting for metadata. Other unknown
    // entries must remain pending, and no fabricated identity is introduced.
    store.mark_modio_unavailable(&spec("https://mod.io/g/drg/m/example"));
    let issues = ProfileIssues::collect(&data, "p", &store);
    assert_eq!(issues.pending.len(), 1);
    assert!(issues.pending[0].ends_with("/example-2"));
    assert!(issues.version_conflicts.is_empty());
    store.clear_modio_unavailable(&spec("https://mod.io/g/drg/m/example"));
    assert_eq!(ProfileIssues::collect(&data, "p", &store).pending.len(), 2);
}
#[test]
fn readding_latest_or_its_pin_promotes_disabled_standalone_but_other_versions_remain_distinct() {
    let dir = tempfile::tempdir().unwrap();
    // Use the current versioned format so numeric mod IDs are decoded via
    // the cache reader's numeric-key compatibility path.
    let cache = serde_json::json!({"version": "0.0.0", "cache": {"modio": {
        "type": "ModioCache", "mod_id_map": {"speedometer": 123},
        "modfile_blobs": {}, "dependencies": {}, "last_update_time": null,
        "mods": {"123": {"name_id": "speedometer", "name": "Speedometer",
            "latest_modfile": 10, "modfiles": [], "tags": []}}
    }}});
    std::fs::write(
        dir.path().join("cache.json"),
        serde_json::to_vec(&cache).unwrap(),
    )
    .unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let latest = "https://mod.io/g/drg/m/speedometer";
    let pin = "https://mod.io/g/drg/m/speedometer#123/10";
    // An old or renamed URL slug must not override the real cached title.
    // The fixture deliberately has no cached dependency metadata.
    let mut issues_data = Data {
        bitfix_scripts: Vec::new(),
        active_profile: "p".into(),
        profiles: BTreeMap::from([(
            "p".into(),
            ModProfile_v0_1_0 {
                groups: Default::default(),
                id: crate::state::new_id(),
                mods: vec![
                    ModOrGroup::Individual(member("https://mod.io/g/drg/m/old-slug#123/10")),
                    ModOrGroup::Individual(member("https://mod.io/g/drg/m/old-slug#123/11")),
                ],
            },
        )]),
    };
    let issues = ProfileIssues::collect(&issues_data, "p", &store);
    assert_eq!(issues.version_conflicts.len(), 1);
    assert_eq!(issues.version_conflicts[0].name, "Speedometer");
    assert_eq!(issues.version_conflicts[0].mod_id, 123);
    {
        let ModOrGroup::Individual(member) =
            &mut issues_data.profiles.get_mut("p").unwrap().mods[1]
        else {
            panic!()
        };
        member.enabled = false;
    }
    let issues = ProfileIssues::collect(&issues_data, "p", &store);
    assert!(issues.version_conflicts.is_empty());
    {
        let ModOrGroup::Individual(member) =
            &mut issues_data.profiles.get_mut("p").unwrap().mods[1]
        else {
            panic!()
        };
        member.enabled = true;
    }
    let issues = ProfileIssues::collect(&issues_data, "p", &store);
    assert_eq!(issues.version_conflicts.len(), 1);
    assert!(issues.version_conflicts[0].blocks_installation());
    let mut existing = member(latest);
    existing.enabled = false;
    let mut profile = ModProfile_v0_1_0 {
        groups: Default::default(),
        id: crate::state::new_id(),
        mods: vec![ModOrGroup::Individual(existing)],
    };
    assert!(promote_standalone(&mut profile, &spec(pin), &store));
    assert!(promote_standalone(&mut profile, &spec(latest), &store));
    assert_eq!(profile.mods.len(), 1);
    let ModOrGroup::Individual(existing) = &profile.mods[0] else {
        panic!()
    };
    assert!(existing.enabled);
    assert_eq!(existing.spec.url, latest);
    assert!(!promote_standalone(
        &mut profile,
        &spec("https://mod.io/g/drg/m/speedometer#123/11"),
        &store
    ));

    let mut resolved = HashMap::from([(spec(latest), info(pin)), (spec(pin), info(pin))]);
    let explicit = take_explicit(
        vec![spec(latest), spec(pin), spec(latest)],
        &mut resolved,
        &store,
    );
    assert_eq!(explicit.len(), 1);
    assert_eq!(explicit[0].0, spec(latest));
    assert!(
        resolved.is_empty(),
        "Skipped aliases must not return as dependencies"
    );
}

#[test]
fn renamed_local_copies_match_and_edits_invalidate_identity() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let a = dir.path().join("original.pak");
    let b = dir.path().join("renamed.pak");
    std::fs::write(&a, b"pak content one").unwrap();
    std::fs::copy(&a, &b).unwrap();
    let a = spec(a.to_str().unwrap());
    let b = spec(b.to_str().unwrap());
    store.refresh_local_files(&[a.clone(), b.clone()]);
    let revision = store.metadata_revision();
    assert_eq!(Artifact::cached(&store, &a), Artifact::cached(&store, &b));
    let mut profile = ModProfile_v0_1_0 {
        groups: Default::default(),
        id: crate::state::new_id(),
        mods: vec![ModOrGroup::Individual(member(&a.url))],
    };
    assert!(promote_standalone(&mut profile, &b, &store));
    // Same length, different bytes: no filename/length-based assumption.
    std::fs::write(&b.url, b"pak content two").unwrap();
    store.refresh_local_files(&[a.clone(), b.clone()]);
    assert_ne!(revision, store.metadata_revision());
    assert_ne!(Artifact::cached(&store, &a), Artifact::cached(&store, &b));
    let mut profile = ModProfile_v0_1_0 {
        groups: Default::default(),
        id: crate::state::new_id(),
        mods: vec![ModOrGroup::Individual(member(&a.url))],
    };
    assert!(!promote_standalone(&mut profile, &b, &store));
    std::fs::remove_file(&b.url).unwrap();
    store.refresh_local_files(std::slice::from_ref(&b));
    assert!(store.cached_local_file(&b).is_none());
}

#[test]
fn readding_moves_to_top_removes_old_copies_and_preserves_other_versions_and_groups() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let pin = "https://mod.io/g/drg/m/a#123/10";
    let alias = "https://mod.io/g/drg/m/renamed#123/10";
    let different = "https://mod.io/g/drg/m/a#123/11";
    let mut old = member(pin);
    old.enabled = false;
    old.priority = 42;
    old.required = true;
    let mut profile = ModProfile_v0_1_0 {
        groups: Default::default(),
        id: crate::state::new_id(),
        mods: vec![
            ModOrGroup::Individual(member("unrelated")),
            ModOrGroup::Individual(old),
            ModOrGroup::Group {
                parent: None,
                id: crate::state::new_id(),
                group_name: "Tools".into(),
                enabled: true,
            },
            ModOrGroup::Individual(member(pin)),
            ModOrGroup::Individual(member(different)),
        ],
    };
    assert!(promote_standalone(&mut profile, &spec(alias), &store));
    assert_eq!(profile.mods.len(), 4);
    let ModOrGroup::Individual(top) = &profile.mods[0] else {
        panic!()
    };
    assert_eq!(top.spec, spec(alias));
    assert!(top.enabled && top.required);
    assert_eq!(top.priority, 42);
    assert!(matches!(&profile.mods[1], ModOrGroup::Individual(mc) if mc.spec.url == "unrelated"));
    assert!(
        matches!(&profile.mods[2], ModOrGroup::Group { group_name, .. } if group_name == "Tools")
    );
    assert!(matches!(&profile.mods[3], ModOrGroup::Individual(mc) if mc.spec.url == different));
    assert!(promote_standalone(&mut profile, &spec(alias), &store));
    assert_eq!(profile.mods.len(), 4);
}

#[test]
fn keep_newest_version_only_disables_older_entries_in_selected_profile() {
    use crate::state::ModGroup;
    let old = "https://mod.io/g/drg/m/example#123/99";
    let new = "https://mod.io/g/drg/m/example#123/10";
    let other = "https://mod.io/g/drg/m/other#456/99";
    let mut data = Data {
        bitfix_scripts: Vec::new(),
        active_profile: "p".into(),
        profiles: BTreeMap::from([
            (
                "p".into(),
                ModProfile_v0_1_0 {
                    groups: Default::default(),
                    id: crate::state::new_id(),
                    mods: vec![
                        ModOrGroup::Individual(member(old)),
                        ModOrGroup::Individual(member(new)),
                        ModOrGroup::Group {
                            parent: None,
                            id: crate::state::new_id(),
                            group_name: "Shared".into(),
                            enabled: true,
                        },
                    ],
                },
            ),
            (
                "q".into(),
                ModProfile_v0_1_0 {
                    groups: Default::default(),
                    id: crate::state::new_id(),
                    mods: vec![ModOrGroup::Group {
                        parent: None,
                        id: crate::state::new_id(),
                        group_name: "Shared".into(),
                        enabled: true,
                    }],
                },
            ),
        ]),
    }
    .with_folders(BTreeMap::from([(
        "Shared".into(),
        ModGroup {
            id: crate::state::new_id(),
            description: None,
            tint_color: None,
            mods: vec![member(old), member(other)],
        },
    )]));
    let conflict = VersionConflict {
        mod_id: 123,
        name: "Example".into(),
        files: BTreeMap::from([(99, vec![]), (10, vec![])]),
    };
    let lookup = |spec: &ModSpecification| crate::providers::modio::pinned_file(&spec.url);
    assert_eq!(
        disable_older_version_entries(&mut data, "p", &conflict, 42, lookup),
        0
    );
    assert_eq!(
        disable_older_version_entries(&mut data, "p", &conflict, 10, lookup),
        2
    );
    assert_eq!(
        enabled_members(&data, "p")
            .iter()
            .map(|member| member.spec.url.as_str())
            .collect::<Vec<_>>(),
        [new, other]
    );
    assert_eq!(
        enabled_members(&data, "q")
            .iter()
            .map(|member| member.spec.url.as_str())
            .collect::<Vec<_>>(),
        [old, other]
    );
    assert!(data.profiles["q"].groups["Shared"].mods[0].enabled);
    assert_eq!(data.profiles["p"].mods.len(), 3);
    assert_eq!(
        disable_older_version_entries(&mut data, "p", &conflict, 10, lookup),
        0
    );
}

#[test]
fn pinned_metadata_is_independent_of_version_identity_and_counts_unique_sources() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let mut data = Data::default();
    let profile = data.active_profile.clone();
    let a = "https://mod.io/g/drg/m/example#123/10";
    let b = "https://mod.io/g/drg/m/example#123/11";
    let mut disabled = member("https://mod.io/g/drg/m/disabled#456/1");
    disabled.enabled = false;
    data.profiles.get_mut(&profile).unwrap().mods = vec![
        ModOrGroup::Individual(member(a)),
        ModOrGroup::Individual(member(a)),
        ModOrGroup::Individual(member(b)),
        ModOrGroup::Individual(disabled),
    ];
    let issues = ProfileIssues::collect(&data, &profile, &store);
    assert_eq!(issues.pending, vec![a.to_owned(), b.to_owned()]);
    assert_eq!(issues.version_conflicts.len(), 1);
    store.mark_modio_unavailable(&spec(a));
    assert!(
        ProfileIssues::collect(&data, &profile, &store)
            .pending
            .is_empty()
    );
    store.clear_modio_unavailable(&spec(a));
    assert_eq!(
        ProfileIssues::collect(&data, &profile, &store)
            .pending
            .len(),
        2
    );
}

#[test]
fn pak_fix_losing_to_its_mod_is_reported_and_repaired() {
    let rule = mint_lib::mod_replacements::pak_fix_rules()
        .iter()
        .find(|rule| rule.original.is_some())
        .expect("a PAK fix rule with a mod.io original");
    let dir = tempfile::tempdir().unwrap();
    let store = ModStore::new(dir.path(), &HashMap::new()).unwrap();
    let mut fix = member(&rule.replacement);
    let mut original = member(rule.original.as_deref().unwrap());
    fix.priority = 1;
    original.priority = 0;
    let fix_id = fix.id.clone();
    let mut data = Data {
        bitfix_scripts: Vec::new(),
        active_profile: "p".into(),
        profiles: BTreeMap::from([(
            "p".into(),
            ModProfile_v0_1_0 {
                groups: Default::default(),
                id: crate::state::new_id(),
                mods: vec![
                    ModOrGroup::Individual(fix.clone()),
                    ModOrGroup::Individual(original.clone()),
                ],
            },
        )]),
    };
    // Higher priority, or equal priority and listed first: the fix wins.
    assert!(overridden_pak_fixes(&data, "p", &store).is_empty());
    fix.priority = 0;
    data.profiles.get_mut("p").unwrap().mods[0] = ModOrGroup::Individual(fix.clone());
    assert!(overridden_pak_fixes(&data, "p", &store).is_empty());

    // Equal priority but listed after its mod, or a lower priority: the mod wins.
    data.profiles.get_mut("p").unwrap().mods.reverse();
    let found = overridden_pak_fixes(&data, "p", &store);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].fix_id, fix_id);
    assert_eq!(found[0].repaired_priority(), Some(1));
    assert!(repair_pak_fix_priority(&mut data, "p", &found[0]));
    assert!(overridden_pak_fixes(&data, "p", &store).is_empty());

    // A disabled mod cannot override anything.
    original.priority = 5;
    original.enabled = false;
    data.profiles.get_mut("p").unwrap().mods[0] = ModOrGroup::Individual(original);
    assert!(overridden_pak_fixes(&data, "p", &store).is_empty());
}

#[test]
fn ignoring_hides_only_the_dependencies_that_were_missing_then() {
    let url = |slug: &str| format!("https://mod.io/g/drg/m/{slug}");
    // Mod 1 needs the listed mods, which are 2 and 3.
    let store_with = |needs: &[u32]| {
        let dir = tempfile::tempdir().unwrap();
        let mods: serde_json::Map<_, _> = ["needy", "first", "second"]
            .iter()
            .zip(1..)
            .map(|(slug, id)| {
                let file = serde_json::json!({"id": id + 10, "date_added": 0,
                    "version": null, "changelog": null});
                let info = serde_json::json!({"name_id": slug, "name": slug,
                    "latest_modfile": id + 10, "modfiles": [file], "tags": []});
                (id.to_string(), info)
            })
            .collect();
        let cache = serde_json::json!({"version": "0.0.0", "cache": {"modio": {
            "type": "ModioCache",
            "mod_id_map": {"needy": 1, "first": 2, "second": 3},
            "mods": mods,
            "dependencies": {"1": needs, "2": [], "3": []},
            "modfile_blobs": {},
            "last_update_time": null,
        }}});
        std::fs::write(dir.path().join("cache.json"), cache.to_string()).unwrap();
        let token = HashMap::from([("oauth".to_owned(), "test".to_owned())]);
        let store = ModStore::new(dir.path(), &HashMap::from([("modio".into(), token)])).unwrap();
        (dir, store)
    };
    let mut data = Data::default();
    let mut needy = member(&url("needy"));
    let id = needy.id.clone();
    needy.ignored_dependencies = vec![spec(&url("first"))];
    let mods = &mut data.get_active_profile_mut().mods;
    mods.push(ModOrGroup::Individual(needy));
    let found = |data: &Data, store: &ModStore| {
        let issues = ProfileIssues::collect(data, "default", store);
        let titles = |list: &[ModSpecification]| -> Vec<_> {
            list.iter()
                .map(|dep| dependency_title(store, dep))
                .collect()
        };
        (
            titles(issues.missing_dependencies(None, &id)),
            titles(issues.ignored_dependencies(None, &id)),
        )
    };
    let none = Vec::<String>::new();
    let (_dir, store) = store_with(&[2]);
    assert_eq!(found(&data, &store), (none.clone(), vec!["first".into()]));
    // An update that needs another mod warns about that one.
    let (_dir, updated) = store_with(&[2, 3]);
    assert_eq!(
        found(&data, &updated),
        (vec!["second".into()], vec!["first".into()])
    );
    // It is saved with the mod, and copies of the profile keep it.
    let json = serde_json::to_string(&data).unwrap();
    let loaded: Data = serde_json::from_str(&json).unwrap();
    assert_eq!(found(&loaded, &store).1, ["first"]);
    let copy = data.get_active_profile().duplicate();
    let ModOrGroup::Individual(copied) = &copy.mods[0] else {
        panic!("expected the mod")
    };
    assert_eq!(copied.ignored_dependencies.len(), 1);
    // With the dependency there, there is nothing to ignore.
    let first = ModOrGroup::Individual(member(&url("first")));
    data.get_active_profile_mut().mods.push(first);
    assert_eq!(found(&data, &store), (none.clone(), none));
}
