use super::*;
use crate::providers::ModResolution;
use crate::state::ModGroup;
use mint_lib::mod_info::ModioTags;

fn mod_config(name: &str) -> ModConfig {
    ModConfig {
        id: crate::state::new_id(),
        description: None,
        spec: ModSpecification::new(name.to_owned()),
        enabled: true,
        required: false,
        priority: 0,
        ignored_dependencies: Vec::new(),
    }
}

#[test]
fn unavailable_group_warning_includes_disabled_members() {
    let available = mod_config("available");
    let mut disabled_deleted = mod_config("deleted-a");
    disabled_deleted.enabled = false;
    let deleted_b = mod_config("deleted-b");
    let members = [available, disabled_deleted, deleted_b];
    let names = unavailable_group_mod_names(
        &members,
        |spec| spec.url.starts_with("deleted-"),
        |spec| spec.url.clone(),
    );
    assert_eq!(names, vec!["deleted-a".to_owned(), "deleted-b".to_owned()]);
}

#[test]
fn unavailable_group_warning_is_absent_for_healthy_members() {
    let members = [mod_config("available"), mod_config("local-file")];
    let names = unavailable_group_mod_names(&members, |_| false, |spec| spec.url.clone());
    assert!(names.is_empty());
}

fn sorting(sort_category: SortBy, is_ascending: bool) -> SortingConfig {
    SortingConfig {
        sort_category,
        is_ascending,
    }
}

#[test]
fn last_changed_sort_keeps_unknown_last_and_preserves_groups() {
    let a = mod_config("old");
    let b = mod_config("new");
    let c = mod_config("unknown");
    let items = [Some(&c), Some(&a), Some(&b), None, Some(&c), Some(&b)];
    let rank = |mc: &ModConfig| match mc.spec.url.as_str() {
        "old" => Some(1),
        "new" => Some(2),
        _ => None,
    };
    assert_eq!(sorted_recent_indices(items, true, rank), [2, 1, 0, 3, 5, 4]);
    assert_eq!(
        sorted_recent_indices(items, false, rank),
        [1, 2, 0, 3, 5, 4]
    );
}

#[test]
fn sorting_preserves_group_boundaries_and_manual_order() {
    let mods = [
        mod_config("z"),
        mod_config("a"),
        mod_config("y"),
        mod_config("b"),
    ];
    let entries = [
        None,
        Some(&mods[0]),
        Some(&mods[1]),
        None,
        None,
        Some(&mods[2]),
        Some(&mods[3]),
        None,
    ];
    let before = serde_json::to_value(&mods).unwrap();
    assert_eq!(
        sorted_mod_indices(entries, Some(&sorting(SortBy::Name, false)), |_| None),
        [0, 2, 1, 3, 4, 6, 5, 7]
    );
    assert_eq!(
        sorted_mod_indices(entries, Some(&sorting(SortBy::Name, true)), |_| None),
        [0, 1, 2, 3, 4, 5, 6, 7]
    );
    assert_eq!(
        sorted_mod_indices(entries, None, |_| panic!(
            "Manual order must not query metadata"
        )),
        (0..entries.len()).collect::<Vec<_>>()
    );
    assert_eq!(serde_json::to_value(&mods).unwrap(), before);
}

#[test]
fn all_sort_categories_support_both_directions_and_missing_metadata() {
    let mut alpha = mod_config("alpha");
    alpha.priority = 10;
    let mut zulu = mod_config("zulu");
    zulu.enabled = false;
    zulu.priority = 20;
    let metadata = |spec: &ModSpecification| {
        let first = spec.url == "alpha";
        Some(ModInfo {
            provider: if first { "file" } else { "modio" },
            name: spec.url.clone(),
            spec: spec.clone(),
            versions: vec![],
            resolution: ModResolution::resolvable(spec.url.clone().into()),
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_id: None,
            modio_tags: Some(ModioTags {
                qol: false,
                gameplay: false,
                audio: false,
                visual: false,
                framework: false,
                versions: Default::default(),
                required_status: if first {
                    RequiredStatus::Optional
                } else {
                    RequiredStatus::RequiredByAll
                },
                approval_status: if first {
                    ApprovalStatus::Verified
                } else {
                    ApprovalStatus::Sandbox
                },
            }),
        })
    };
    for category in SortBy::iter() {
        for direction in [false, true] {
            let config = sorting(category, direction);
            let calls = std::cell::Cell::new(0);
            let order = sorted_mod_indices([Some(&zulu), Some(&alpha)], Some(&config), |spec| {
                calls.set(calls.get() + 1);
                metadata(spec)
            });
            // The default Enabled direction (true) puts enabled mods first.
            let expected = match (category, direction) {
                (SortBy::Enabled, true) => [1, 0],
                (SortBy::Enabled, false) => [0, 1],
                (_, true) => [0, 1],
                (_, false) => [1, 0],
            };
            assert_eq!(order, expected, "{category:?}, direction={direction}");
            assert_eq!(calls.get(), 2);
            let order =
                sorted_mod_indices([Some(&zulu), None, Some(&alpha)], Some(&config), |_| None);
            assert_eq!(order, [0, 1, 2]);
            assert!(sorted_mod_indices([], Some(&config), |_| None).is_empty());
            assert_eq!(
                sorted_mod_indices([None, None], Some(&config), |_| None),
                [0, 1]
            );
            assert_eq!(
                sorted_mod_indices([Some(&alpha), Some(&alpha)], Some(&config), |_| None),
                [0, 1]
            );
        }
    }
}

#[test]
fn adjacent_mods_sort_with_one_missing_metadata() {
    let mut known = mod_config("alpha");
    known.priority = 10;
    let mut missing = mod_config("zulu");
    missing.enabled = false;
    missing.priority = 20;
    let metadata = ModInfo {
        provider: "modio",
        name: "Alpha".to_owned(),
        spec: known.spec.clone(),
        versions: vec![],
        resolution: ModResolution::resolvable(known.spec.url.clone().into()),
        suggested_require: false,
        suggested_dependencies: vec![],
        modio_id: None,
        modio_tags: Some(ModioTags {
            qol: false,
            gameplay: false,
            audio: false,
            visual: false,
            framework: false,
            versions: Default::default(),
            required_status: RequiredStatus::Optional,
            approval_status: ApprovalStatus::Verified,
        }),
    };
    for (category, normal, reversed) in [
        (SortBy::Enabled, ["zulu", "alpha"], ["alpha", "zulu"]),
        (SortBy::Name, ["zulu", "alpha"], ["alpha", "zulu"]),
        (SortBy::Priority, ["alpha", "zulu"], ["zulu", "alpha"]),
        (SortBy::Provider, ["zulu", "alpha"], ["alpha", "zulu"]),
        (SortBy::RequiredStatus, ["zulu", "alpha"], ["alpha", "zulu"]),
        (
            SortBy::ApprovalCategory,
            ["zulu", "alpha"],
            ["alpha", "zulu"],
        ),
    ] {
        for (direction, expected) in [(false, normal), (true, reversed)] {
            for mods in [[&known, &missing], [&missing, &known]] {
                let order = sorted_mod_indices(
                    mods.map(Some),
                    Some(&sorting(category, direction)),
                    |spec| (spec.url == known.spec.url).then(|| metadata.clone()),
                );
                let sorted_urls: Vec<_> = order
                    .iter()
                    .map(|&index| mods[index].spec.url.as_str())
                    .collect();
                assert_eq!(
                    sorted_urls, expected,
                    "{category:?}, direction={direction}, first={}",
                    mods[0].spec.url
                );
            }
        }
    }
}

#[test]
fn adjacent_mods_sort_with_both_missing_metadata() {
    let mut alpha = mod_config("alpha");
    alpha.priority = 10;
    let mut zulu = mod_config("zulu");
    zulu.enabled = false;
    zulu.priority = 20;
    for (category, normal, reversed) in [
        (SortBy::Enabled, ["zulu", "alpha"], ["alpha", "zulu"]),
        (SortBy::Name, ["alpha", "zulu"], ["zulu", "alpha"]),
        (SortBy::Priority, ["alpha", "zulu"], ["zulu", "alpha"]),
        (SortBy::Provider, ["alpha", "zulu"], ["alpha", "zulu"]),
        (SortBy::RequiredStatus, ["alpha", "zulu"], ["alpha", "zulu"]),
        (
            SortBy::ApprovalCategory,
            ["alpha", "zulu"],
            ["alpha", "zulu"],
        ),
    ] {
        for (direction, expected) in [(false, normal), (true, reversed)] {
            for mods in [[&alpha, &zulu], [&zulu, &alpha]] {
                let order =
                    sorted_mod_indices(mods.map(Some), Some(&sorting(category, direction)), |_| {
                        None
                    });
                let sorted_urls: Vec<_> = order
                    .iter()
                    .map(|&index| mods[index].spec.url.as_str())
                    .collect();
                assert_eq!(
                    sorted_urls, expected,
                    "{category:?}, direction={direction}, first={}",
                    mods[0].spec.url
                );
            }
        }
    }
}

struct TestApp {
    app: App,
    context: egui::Context,
    directory: tempfile::TempDir,
}

impl TestApp {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let context = egui::Context::default();
        let dirs = Dirs::from_path(directory.path()).unwrap();
        // UI fixtures must not depend on the build's optional first-run preset.
        std::fs::write(
            dirs.config_dir.join("mod_data.json"),
            serde_json::to_vec(&crate::state::VersionAnnotatedModData::default()).unwrap(),
        )
        .unwrap();
        let app = App::new(
            &eframe::CreationContext::_new_kittest(context.clone()),
            dirs,
            None,
        )
        .unwrap();
        Self {
            app,
            context,
            directory,
        }
    }

    fn local_mod(&self, name: &str) -> ModConfig {
        let path = self.directory.path().join(name);
        std::fs::write(&path, b"UI test fixture").unwrap();
        mod_config(path.to_str().unwrap())
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| self.app.ui_profile(ui, "default"));
            },
        )
    }

    fn click(&mut self, pos: egui::Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }

    fn open_group(&mut self, name: &str) {
        let output = self.frame(vec![]);
        self.click(text_rect(&output, name).center());
        self.frame(vec![]);
    }
}

fn text_rect(output: &egui::FullOutput, text: &str) -> egui::Rect {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(egui::Rect::from_min_size(shape.pos, shape.galley.size()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Text not rendered: {text}"))
}

#[test]
fn grouped_profile_renders_every_sort_mode_after_reload() {
    let mut test = TestApp::new();
    let alpha = test.local_mod("alpha.pak");
    let zulu = test.local_mod("zulu.pak");
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![
        ModOrGroup::Individual(zulu.duplicate()),
        ModOrGroup::Individual(alpha.duplicate()),
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Group".into(),
            enabled: true,
        },
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Empty".into(),
            enabled: false,
        },
    ];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Group".into(),
            ModGroup {
                tint_color: None,
                id: crate::state::new_id(),
                description: None,
                mods: vec![zulu, alpha],
            },
        );
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert("Empty".into(), ModGroup::default());
    test.app.state.mod_data.save().unwrap();
    let original = serde_json::to_value(&*test.app.state.mod_data).unwrap();
    test.open_group("Group");
    test.open_group("Empty");
    for category in SortBy::iter() {
        for direction in [false, true] {
            test.app.update_sorting_config(Some(category), direction);
            test.app.state = State::init(Dirs::from_path(test.directory.path()).unwrap()).unwrap();
            let output = test.frame(vec![]);
            assert!(text_rect(&output, "Group").is_positive());
            assert!(
                !output.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Empty"
                )),
                "Empty folders must not render in sorted mode"
            );
            assert_eq!(
                serde_json::to_value(&*test.app.state.mod_data).unwrap(),
                original
            );
        }
    }
    test.app.update_sorting_config(None, false);
    let output = test.frame(vec![]);
    assert!(text_rect(&output, "zulu.pak").top() < text_rect(&output, "alpha.pak").top());
    assert_eq!(
        serde_json::to_value(&*test.app.state.mod_data).unwrap(),
        original
    );
}

#[test]
fn sorted_group_toggle_preserves_identical_standalone_entry() {
    let mut test = TestApp::new();
    let alpha = test.local_mod("alpha.pak");
    let zulu = test.local_mod("zulu.pak");
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Group".into(),
            enabled: true,
        },
        ModOrGroup::Individual(alpha.duplicate()),
    ];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Group".into(),
            ModGroup {
                tint_color: None,
                id: crate::state::new_id(),
                description: None,
                mods: vec![zulu, alpha],
            },
        );
    let second_profile = test.app.state.mod_data.profiles["default"].duplicate();
    test.app
        .state
        .mod_data
        .profiles
        .insert("second".into(), second_profile);
    test.app.update_sorting_config(Some(SortBy::Name), false);
    let output = test.frame(vec![]);
    let alpha_rect = text_rect(&output, "alpha.pak");
    let zulu_rect = text_rect(&output, "zulu.pak");
    assert!(alpha_rect.top() < zulu_rect.top());
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "⚠"
            ))
            .count(),
        0,
        "An identical standalone entry and folder member should not warn"
    );
    // The toggle now paints a rounded rectangular track and a square thumb.
    // Locate the enabled track on zulu's row, not the old circular thumb.
    let toggle_pos = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(shape)
                if (shape.fill == egui::Color32::from_rgb(49, 126, 89)
                    || shape.fill == egui::Color32::from_rgb(45, 119, 82))
                    && shape.rect.width() > shape.rect.height() * 1.5
                    && (shape.rect.center().y - zulu_rect.center().y).abs() < 12.0
                    && shape.rect.right() < zulu_rect.left() =>
            {
                Some(shape.rect.center())
            }
            _ => None,
        })
        .min_by(|a, b| {
            (a.y - zulu_rect.center().y)
                .abs()
                .total_cmp(&(b.y - zulu_rect.center().y).abs())
        })
        .expect("Folder member toggle track is rendered");
    test.click(toggle_pos);
    assert!(!test.app.state.mod_data.get_active_profile().groups["Group"].mods[0].enabled);
    assert!(test.app.state.mod_data.get_active_profile().groups["Group"].mods[1].enabled);
    let reloaded = State::init(Dirs::from_path(test.directory.path()).unwrap()).unwrap();
    assert_eq!(
        reloaded.mod_data.get_active_profile().groups["Group"]
            .mods
            .len(),
        2
    );
    for (profile, expected) in [("default", false), ("second", true)] {
        let mut includes_zulu = false;
        reloaded.mod_data.for_each_enabled_mod(profile, |mc| {
            includes_zulu |= mc.spec.url.ends_with("zulu.pak");
        });
        assert_eq!(includes_zulu, expected, "profile {profile}");
    }
}

#[test]
fn flat_sort_crosses_group_boundaries_and_respects_effective_enablement() {
    let mut test = TestApp::new();
    let standalone = test.local_mod("m-middle.pak");
    let alpha = test.local_mod("a-first.pak");
    let mut zulu = test.local_mod("z-last.pak");
    let disabled = test.local_mod("b-disabled.pak");
    zulu.enabled = false;
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Tools".into(),
            enabled: true,
        },
        ModOrGroup::Individual(standalone),
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Off".into(),
            enabled: false,
        },
    ];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Tools".into(),
            ModGroup {
                mods: vec![zulu, alpha],
                ..Default::default()
            },
        );
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Off".into(),
            ModGroup {
                mods: vec![disabled],
                ..Default::default()
            },
        );
    let before = serde_json::to_value(&*test.app.state.mod_data).unwrap();
    test.app.update_sorting_config(Some(SortBy::Name), false);
    let output = test.frame(vec![]);
    let y = |name| text_rect(&output, name).top();
    assert!(y("a-first.pak") < y("b-disabled.pak"));
    assert!(y("b-disabled.pak") < y("m-middle.pak"));
    assert!(y("m-middle.pak") < y("z-last.pak"));
    assert!(text_rect(&output, "Off (disabled)").is_positive());
    test.app.update_sorting_config(Some(SortBy::Enabled), true);
    let output = test.frame(vec![]);
    let y = |name| text_rect(&output, name).top();
    assert!(y("a-first.pak") < y("b-disabled.pak"));
    assert!(y("m-middle.pak") < y("z-last.pak"));
    assert_eq!(
        serde_json::to_value(&*test.app.state.mod_data).unwrap(),
        before
    );
}

#[test]
fn flat_sorted_group_badge_is_inline() {
    let mut test = TestApp::new();
    let member = test.local_mod("a-inline.pak");
    let standalone = test.local_mod("z-standalone.pak");
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: "Inline folder".into(),
            enabled: true,
        },
        ModOrGroup::Individual(standalone),
    ];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Inline folder".into(),
            ModGroup {
                mods: vec![member],
                tint_color: Some("red".into()),
                ..Default::default()
            },
        );
    let before = serde_json::to_value(&*test.app.state.mod_data).unwrap();
    test.app.update_sorting_config(Some(SortBy::Name), false);
    let output = test.frame(vec![]);
    let name = text_rect(&output, "a-inline.pak");
    let badge = text_rect(&output, "Inline folder");
    assert!(
        badge.left() >= name.right(),
        "badge must follow the mod name"
    );
    assert!(
        badge.left() - name.right() < 30.0,
        "badge must not float to the right"
    );
    assert!(
        (badge.center().y - name.center().y).abs() < 6.0,
        "badge must be on the same row"
    );
    assert!(text_rect(&output, "z-standalone.pak").top() > name.top());
    assert_eq!(
        serde_json::to_value(&*test.app.state.mod_data).unwrap(),
        before
    );
}

#[test]
fn flat_sort_restores_collapsed_manual_groups() {
    let mut test = TestApp::new();
    let member = test.local_mod("hidden-member.pak");
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![ModOrGroup::Group {
        parent: None,
        id: crate::state::new_id(),
        group_name: "Collapsed".into(),
        enabled: true,
    }];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Collapsed".into(),
            ModGroup {
                mods: vec![member],
                ..Default::default()
            },
        );
    let before = serde_json::to_value(&*test.app.state.mod_data).unwrap();
    let has_member =
        |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| matches!(
        &shape.shape, egui::Shape::Text(text) if text.galley.text() == "hidden-member.pak"
    ))
        };
    assert!(!has_member(&test.frame(vec![])));
    test.app.update_sorting_config(Some(SortBy::Name), false);
    assert!(has_member(&test.frame(vec![])));
    test.app.update_sorting_config(None, false);
    assert!(!has_member(&test.frame(vec![])));
    assert_eq!(
        serde_json::to_value(&*test.app.state.mod_data).unwrap(),
        before
    );
}

#[test]
fn flat_sort_move_preserves_effective_enabled_state() {
    let mut test = TestApp::new();
    let member = test.local_mod("move-member.pak");
    let id = member.id.clone();
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![ModOrGroup::Group {
        parent: None,
        id: crate::state::new_id(),
        group_name: "Off".into(),
        enabled: false,
    }];
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Off".into(),
            ModGroup {
                mods: vec![member],
                ..Default::default()
            },
        );
    let second = test.app.state.mod_data.profiles["default"].duplicate();
    test.app
        .state
        .mod_data
        .profiles
        .insert("second".into(), second);
    let drag = Drag::for_sorted_move("default", Some("Off"), 0, &id);
    drag.apply(
        &mut test.app.state.mod_data,
        "default",
        Target {
            group: None,
            slot: 1,
        },
        &test.app.state.store,
    )
    .unwrap();
    assert!(
        test.app.state.mod_data.get_active_profile().groups["Off"]
            .mods
            .is_empty()
    );
    assert!(
        matches!(&test.app.state.mod_data.profiles["default"].mods[1], ModOrGroup::Individual(mc) if mc.id == id && !mc.enabled)
    );
    assert_eq!(test.app.state.mod_data.profiles["second"].mods.len(), 1);
}

#[test]
fn last_changed_direction_is_always_newest_first() {
    let mut test = TestApp::new();
    // Legacy configurations must also render newest first.
    test.app.state.config.sorting_config = Some(sorting(SortBy::LastChanged, false));
    let legacy = test.app.get_sorting_config().unwrap();
    assert!(legacy.sort_category == SortBy::LastChanged);
    assert!(legacy.is_ascending);

    for direction in [false, true] {
        test.app
            .update_sorting_config(Some(SortBy::LastChanged), direction);
        assert!(test.app.get_sorting_config().unwrap().is_ascending);
        assert!(
            test.app
                .state
                .config
                .sorting_config
                .as_ref()
                .unwrap()
                .is_ascending
        );
    }

    // Other sorting modes keep their reversible direction.
    for direction in [false, true] {
        test.app
            .update_sorting_config(Some(SortBy::Name), direction);
        assert_eq!(
            test.app.get_sorting_config().unwrap().is_ascending,
            direction
        );
    }
}

#[test]
fn sorted_individual_delete_targets_the_displayed_mod() {
    let mut test = TestApp::new();
    let alpha = test.local_mod("alpha.pak");
    let zulu = test.local_mod("zulu.pak");
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![ModOrGroup::Individual(zulu), ModOrGroup::Individual(alpha)];
    test.app.update_sorting_config(Some(SortBy::Name), false);
    let delete_capture_id = egui::Id::new("mintfixed-test-delete-button-rects");
    test.context.data_mut(|data| {
        data.insert_temp(delete_capture_id, Vec::<egui::Rect>::new());
    });
    let output = test.frame(vec![]);
    assert!(text_rect(&output, "alpha.pak").top() < text_rect(&output, "zulu.pak").top());
    // Locate the actual delete hitbox on the first displayed (alpha) row,
    // without depending on the icon tint or a painted button background.
    let alpha_row = text_rect(&output, "alpha.pak");
    let delete_rects = test.context.data_mut(|data| {
        let rects = data.get_temp::<Vec<egui::Rect>>(delete_capture_id);
        data.remove::<Vec<egui::Rect>>(delete_capture_id);
        rects.expect("delete buttons recorded during frame")
    });
    let delete_pos = delete_rects
        .iter()
        .find(|rect| {
            (rect.center().y - alpha_row.center().y).abs() < 12.0 && rect.right() < alpha_row.left()
        })
        .expect("SVG delete button visible on alpha row")
        .center();
    test.click(delete_pos);
    let mods = &test.app.state.mod_data.profiles["default"].mods;
    assert_eq!(mods.len(), 1);
    assert!(matches!(&mods[0], ModOrGroup::Individual(mc) if mc.spec.url.ends_with("zulu.pak")));
}

#[test]
fn dropping_files_on_closed_group_prepends_batch_and_opens_it() {
    let mut test = TestApp::new();
    let existing = test.local_mod("existing.pak");
    let a = test.local_mod("a.pak").spec;
    let b = test.local_mod("b.pak").spec;
    test.app
        .state
        .mod_data
        .get_active_profile_mut()
        .groups
        .insert(
            "Tools".into(),
            ModGroup {
                tint_color: None,
                id: crate::state::new_id(),
                description: None,
                mods: vec![existing],
            },
        );
    test.app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods = vec![ModOrGroup::Group {
        parent: None,
        id: crate::state::new_id(),
        group_name: "Tools".into(),
        enabled: true,
    }];
    test.frame(vec![]);
    group_controls::add_files(
        &mut test.app,
        "default".into(),
        "Tools".into(),
        group_controls::GroupFilePosition::Start,
        Ok(vec![a.clone(), b.clone()]),
    );
    let mods = &test.app.state.mod_data.get_active_profile().groups["Tools"].mods;
    assert_eq!((&mods[0].spec, &mods[1].spec), (&a, &b));
    assert!(
        test.app
            .groups_to_open
            .contains(&("default".into(), "Tools".into()))
    );
    test.frame(vec![]);
    assert!(test.app.groups_to_open.is_empty());
}

/// "Outer" with one mod and "Inner" with one mod, both at the top level.
fn two_folders(test: &mut TestApp) {
    let rows = ["Outer", "Inner"].map(|name| {
        let member = test.local_mod(&format!("{}.pak", name.to_lowercase()));
        test.app
            .state
            .mod_data
            .get_active_profile_mut()
            .groups
            .insert(
                name.into(),
                ModGroup {
                    mods: vec![member],
                    ..Default::default()
                },
            );
        ModOrGroup::Group {
            parent: None,
            id: crate::state::new_id(),
            group_name: name.into(),
            enabled: true,
        }
    });
    let profile = test.app.state.mod_data.profiles.get_mut("default").unwrap();
    profile.mods = rows.into();
}

fn row_parent(test: &TestApp, name: &str) -> Option<String> {
    let rows = &test.app.state.mod_data.profiles["default"].mods;
    let index = rows.iter().position(
        |row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == name),
    )?;
    let around = crate::state::folders::parent_index(rows, index)?;
    match &rows[around] {
        ModOrGroup::Group { group_name, .. } => Some(group_name.clone()),
        ModOrGroup::Individual(_) => None,
    }
}

fn drag_row(test: &mut TestApp, from: &str, to: impl Fn(egui::Rect) -> egui::Pos2) {
    let output = test.frame(vec![]);
    let source = text_rect(&output, from);
    let rows = &test.app.state.mod_data.profiles["default"].mods;
    let index = rows
        .iter()
        .position(|row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == from))
        .unwrap();
    let drag = Drag::for_folder_move("default", index, rows[index].id());
    let end = to(text_rect(&output, "Outer"));
    // Press on the row and carry it, exactly as the grip does.
    test.frame(vec![
        egui::Event::PointerMoved(source.center()),
        egui::Event::PointerButton {
            pos: source.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
    ]);
    egui::DragAndDrop::set_payload(&test.context, drag);
    test.frame(vec![egui::Event::PointerMoved(end)]);
    test.frame(vec![egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    }]);
    test.frame(vec![]);
}

#[test]
fn dragging_a_folder_onto_another_puts_it_inside_and_nested_rows_render() {
    let mut test = TestApp::new();
    two_folders(&mut test);
    drag_row(&mut test, "Inner", |outer| outer.center());
    assert_eq!(row_parent(&test, "Inner").as_deref(), Some("Outer"));
    // Opening the inner folder opens the one around it.
    test.app
        .groups_to_open
        .insert(("default".into(), "Inner".into()));
    let mut output = test.frame(vec![]);
    for _ in 0..40 {
        output = test.frame(vec![]);
    }
    let outer = text_rect(&output, "Outer");
    let inner = text_rect(&output, "Inner");
    let inner_mod = text_rect(&output, "inner.pak");
    let outer_mod = text_rect(&output, "outer.pak");
    assert!(outer.top() < inner.top() && inner.top() < inner_mod.top());
    assert!(inner_mod.top() < outer_mod.top());
    assert!(outer.left() < inner.left(), "inner folders are indented");
    let installed: Vec<_> = test
        .app
        .state
        .mod_data
        .ordered_install_specs("default")
        .iter()
        .map(|spec| spec.url.ends_with("inner.pak"))
        .collect();
    assert_eq!(installed, [true, false], "installs in the order shown");
}

#[test]
fn dragging_a_folder_beside_another_keeps_it_at_the_same_level() {
    let mut test = TestApp::new();
    two_folders(&mut test);
    drag_row(&mut test, "Inner", |outer| {
        egui::pos2(outer.center().x, outer.top() - 2.0)
    });
    assert_eq!(row_parent(&test, "Inner"), None);
    let rows = &test.app.state.mod_data.profiles["default"].mods;
    assert!(matches!(&rows[0], ModOrGroup::Group { group_name, .. } if group_name == "Inner"));
}

#[test]
fn a_folder_cannot_be_dropped_into_its_own_contents() {
    let mut test = TestApp::new();
    two_folders(&mut test);
    let rows = &mut test
        .app
        .state
        .mod_data
        .profiles
        .get_mut("default")
        .unwrap()
        .mods;
    crate::state::folders::move_folder(rows, 1, Some(0), 2).unwrap();
    let outer = 1;
    let drag = Drag::for_folder_move("default", outer, rows[outer].id());
    let result = drag.apply(
        &mut test.app.state.mod_data,
        "default",
        Target {
            group: Some("Inner".into()),
            slot: 2,
        },
        &test.app.state.store,
    );
    assert!(result.is_err());
    assert_eq!(row_parent(&test, "Inner").as_deref(), Some("Outer"));
}

#[test]
fn a_new_folder_inside_another_gets_a_free_name() {
    let mut test = TestApp::new();
    two_folders(&mut test);
    let outer = test.app.state.mod_data.profiles["default"].mods[0]
        .id()
        .to_owned();
    for expected in ["New folder", "New folder (2)"] {
        let data = test.app.state.mod_data.deref_mut().deref_mut();
        let name = group_controls::create_folder_inside(data, "default", &outer).unwrap();
        assert_eq!(name, expected);
        assert_eq!(row_parent(&test, expected).as_deref(), Some("Outer"));
    }
}

#[test]
fn a_long_mod_name_does_not_widen_the_rows_below_it() {
    let mut test = TestApp::new();
    let long = test.local_mod(&format!("{}.pak", "long_name_".repeat(20)));
    let (inside, below) = (test.local_mod("inside.pak"), test.local_mod("below.pak"));
    let profile = test.app.state.mod_data.get_active_profile_mut();
    let group = ModGroup {
        mods: vec![long, inside],
        ..Default::default()
    };
    crate::state::attach_group(profile, "Folder", group);
    profile.mods.push(ModOrGroup::Individual(below));
    test.app.state.mod_data.save().unwrap();
    test.open_group("Folder");
    for sorted in [None, Some(SortBy::Name)] {
        test.app.update_sorting_config(sorted, true);
        let mut output = test.frame(vec![]);
        for _ in 0..40 {
            output = test.frame(vec![]);
        }
        text_rect(&output, "inside.pak");
        let mut names = 0;
        for shape in &output.shapes {
            let right = match &shape.shape {
                egui::Shape::Text(text) => {
                    names += usize::from(text.galley.text().starts_with("long_name_"));
                    text.pos.x + text.galley.size().x
                }
                egui::Shape::Rect(rect) => rect.rect.right(),
                _ => continue,
            };
            assert!(right <= 1000.0, "{right} is outside the window");
        }
        assert_eq!(names, 1);
    }
}
