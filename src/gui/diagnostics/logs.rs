//! Diagnostic files retain the existing safe availability checks and report lookup.
use super::*;

pub(super) fn open_path(ctx: &egui::Context, path: &std::path::Path, label: &str) {
    if !path.exists() {
        LastAction::queue(
            ctx,
            LastActionStatus::Info(format!("{label} is not available yet")),
        );
    } else if let Err(error) = opener::open(path) {
        LastAction::queue_failure(ctx, format!("Could not open {label}: {error}"));
    }
}

// Expansion is temporary, not stored in egui's persistent memory.
fn group_id(title: &str) -> egui::Id {
    egui::Id::new(("diagnostics-file-group-v1", title))
}

fn group_is_open(ctx: &egui::Context, title: &str) -> bool {
    ctx.data(|data| data.get_temp::<bool>(group_id(title)))
        .unwrap_or(false)
}

fn set_group_open(ctx: &egui::Context, title: &str, open: bool) {
    ctx.data_mut(|data| data.insert_temp(group_id(title), open));
}

fn file_group(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let id = group_id(title);
    let mut open = group_is_open(ui.ctx(), title);
    let height = ui.spacing().interact_size.y.max(25.0);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let response = ui
        .interact(rect, id.with("header"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, ui.is_enabled(), title)
    });
    if response.clicked() {
        open = !open;
        set_group_open(ui.ctx(), title, open);
    }
    let visuals = ui.visuals();
    let color = widget_style::section_heading_color(visuals);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(
        rect,
        4_u8,
        widget_style::blend(
            visuals.panel_fill,
            visuals.text_color(),
            if response.hovered() { 17 } else { 10 },
        ),
    );
    let x = rect.left() + 10.0;
    let y = rect.center().y;
    let points = if open {
        [
            egui::pos2(x - 3.0, y - 2.0),
            egui::pos2(x, y + 1.0),
            egui::pos2(x + 3.0, y - 2.0),
        ]
    } else {
        [
            egui::pos2(x - 2.0, y - 3.0),
            egui::pos2(x + 1.0, y),
            egui::pos2(x - 2.0, y + 3.0),
        ]
    };
    painter.add(egui::Shape::line(
        points.to_vec(),
        egui::Stroke::new(1.2_f32, color),
    ));
    painter.text(
        egui::pos2(rect.left() + 22.0, y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::TextStyle::Body.resolve(ui.style()),
        color,
    );
    if open {
        ui.push_id(id, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 3,
                    top: 1,
                    bottom: 1,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    body(ui);
                });
        });
    }
}

fn file_notice(label: &str) -> Option<&'static str> {
    match label {
        "mintfixed-config.json" | "config.json (shared)" => {
            Some("May contain API credentials. Review and redact before sharing.")
        }
        "mint_installed.txt (DLLs)" => Some("Contains local source paths. Review before sharing."),
        _ => None,
    }
}

// Fixed-height rows avoid nested right-to-left layouts consuming scroll height.
// A known but absent file can still have its path copied, just as before.
fn file_row(
    ui: &mut Ui,
    index: usize,
    label: &str,
    path: Option<&std::path::Path>,
    unavailable: &str,
) {
    let id = ui.make_persistent_id(("diagnostic-file", label));
    let available = path.is_some_and(std::path::Path::is_file);
    let width = ui.available_width().max(0.0);
    let height = ui.spacing().interact_size.y.max(22.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let copy_left = (rect.right() - 26.0).max(rect.left());
    let name_rect = egui::Rect::from_min_max(rect.min, egui::pos2(copy_left, rect.bottom()));
    let copy_rect = egui::Rect::from_min_max(egui::pos2(copy_left, rect.top()), rect.max);
    let name_response = ui.interact(
        name_rect,
        id.with("open"),
        if available {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let name_response = if available {
        name_response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        name_response
    };
    name_response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            available && ui.is_enabled(),
            label,
        )
    });
    let visuals = ui.visuals();
    let painter = ui.painter().with_clip_rect(rect);
    let fill = widget_style::blend(
        visuals.panel_fill,
        visuals.text_color(),
        if name_response.hovered() && available {
            13
        } else if (index & 1) == 0 {
            5
        } else {
            8
        },
    );
    painter.rect_filled(rect, 3_u8, fill);
    let normal = widget_style::body_text_color(visuals);
    let secondary = widget_style::secondary_text_color(visuals);
    let dim = |color: Color32| widget_style::blend(color, visuals.panel_fill, 48);
    let color = if available { normal } else { dim(normal) };

    // "name.ext (role)": the role becomes a badge, the extension is dimmed.
    let (name, badge) = match label.rsplit_once(" (") {
        Some((name, rest)) if rest.ends_with(')') => (name, Some(&rest[..rest.len() - 1])),
        _ => (label, None),
    };
    // The group header already names Bitfix / DLLs, so those roles add no pill.
    let badge = badge.filter(|role| !matches!(*role, "Bitfix" | "DLLs"));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 5 => (stem, Some(ext)),
        _ => (name, None),
    };

    // Small coloured dot by file type instead of a drawn document glyph.
    let dot = match ext {
        Some("log") => Color32::LIGHT_BLUE,
        Some("json") => widget_style::blend(
            widget_style::selection_accent(visuals),
            visuals.text_color(),
            35,
        ),
        Some("txt") => secondary,
        _ => secondary,
    };
    painter.circle_filled(
        egui::pos2(rect.left() + 11.0, rect.center().y),
        3.0,
        if available { dot } else { dim(dot) },
    );

    // Right side: size and age, or why the file is missing.
    let small = egui::TextStyle::Small.resolve(ui.style());
    let meta = file_meta(path);
    let meta_galley = painter.layout_no_wrap(meta, small.clone(), secondary);
    let meta_right = copy_left - 4.0;
    let meta_left = (meta_right - meta_galley.size().x).max(rect.left());
    painter.galley(
        egui::pos2(meta_left, rect.center().y - meta_galley.size().y / 2.0),
        meta_galley,
        secondary,
    );

    let label_left = (rect.left() + 22.0).min(copy_left);
    let label_clip = egui::Rect::from_min_max(
        egui::pos2(label_left, rect.top()),
        egui::pos2((meta_left - 8.0).max(label_left), rect.bottom()),
    );
    let text_painter = painter.with_clip_rect(label_clip);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let stem_galley = text_painter.layout_no_wrap(stem.to_owned(), body.clone(), color);
    let mut x = label_left;
    let stem_width = stem_galley.size().x;
    text_painter.galley(
        egui::pos2(x, rect.center().y - stem_galley.size().y / 2.0),
        stem_galley,
        color,
    );
    x += stem_width;
    if let Some(ext) = ext {
        let ext_galley = text_painter.layout_no_wrap(format!(".{ext}"), body, secondary);
        let width = ext_galley.size().x;
        text_painter.galley(
            egui::pos2(x, rect.center().y - ext_galley.size().y / 2.0),
            ext_galley,
            secondary,
        );
        x += width;
    }
    if let Some(badge) = badge {
        // Same colour language as the rest of the app: amber stays reserved for warnings,
        // so "latest" uses the green selection accent and "shared" stays neutral.
        let accent = widget_style::selection_accent(visuals);
        let (tag_fg, tag_fill, tag_border) = if badge.starts_with("latest") {
            (
                widget_style::blend(accent, visuals.text_color(), 45),
                widget_style::blend(fill, accent, 30),
                widget_style::blend(fill, accent, 60),
            )
        } else {
            (
                secondary,
                widget_style::blend(fill, visuals.text_color(), 12),
                widget_style::blend(fill, visuals.text_color(), 26),
            )
        };
        let tag_fg = if available { tag_fg } else { dim(tag_fg) };
        let galley = text_painter.layout_no_wrap(badge.to_owned(), small, tag_fg);
        let size = galley.size();
        // Same shape as the mod-row badges: 16 px high, 4 px corners, 1 px border.
        let pill = egui::Rect::from_min_size(
            egui::pos2(x + 8.0, rect.center().y - 8.0),
            egui::vec2(size.x + 10.0, 16.0),
        );
        text_painter.rect_filled(pill, 4.0, tag_fill);
        text_painter.rect_stroke(
            pill,
            4.0,
            egui::Stroke::new(1.0_f32, tag_border),
            egui::StrokeKind::Inside,
        );
        text_painter.galley(
            egui::pos2(pill.left() + 5.0, pill.center().y - size.y / 2.0),
            galley,
            tag_fg,
        );
    }

    // The shared copy button, always visible, in its own hit target.
    let copy = path.filter(|_| copy_rect.width() >= 16.0).map(|_| {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(copy_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| icon_buttons::compact_copy_url_button(ui).on_hover_text("Copy path"),
        )
        .inner
    });
    let name_response = if path.is_some() {
        let mut tooltip = if available {
            "Click to open".to_owned()
        } else {
            "Not generated yet".to_owned()
        };
        if let Some(notice) = file_notice(label) {
            tooltip.push('\n');
            tooltip.push_str(notice);
        }
        name_response.on_hover_text(tooltip)
    } else {
        name_response.on_hover_text(unavailable)
    };
    if let Some(path) = path {
        if available && name_response.clicked() {
            open_path(ui.ctx(), path, label);
        }
        if copy.is_some_and(|copy| copy.clicked()) {
            ui.ctx().copy_text(path.display().to_string());
            LastAction::queue_success(ui.ctx(), format!("Copied {label} path to clipboard"));
        }
    }
}

fn file_meta(path: Option<&std::path::Path>) -> String {
    let Some(path) = path else {
        return "none yet".to_owned();
    };
    let Ok(meta) = std::fs::metadata(path) else {
        return "not generated yet".to_owned();
    };
    if !meta.is_file() {
        return "not generated yet".to_owned();
    }
    let size = human_size(meta.len());
    match meta.modified().ok().and_then(|time| time.elapsed().ok()) {
        Some(age) => format!("{size}, {}", relative_age(age.as_secs())),
        None => size,
    }
}

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn relative_age(secs: u64) -> String {
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86400),
    }
}

fn latest_report_label(path: Option<&std::path::Path>, fallback: &str, role: &str) -> String {
    let name = path
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or(fallback);
    format!("{name} ({role})")
}

pub(super) fn show(ui: &mut Ui, state: &State) {
    let config_dir = &state.dirs.config_dir;
    let cache_dir = &state.dirs.cache_dir;
    let data_dir = &state.dirs.data_dir;
    let installation = state
        .config
        .drg_pak_path
        .as_deref()
        .and_then(|pak| mint_lib::DRGInstallation::from_pak_path(pak).ok());
    // Non-floating bar (as in the mod lists) so it never overlaps the copy buttons.
    crate::gui::mod_list::mod_list_style::show_mod_list_scroll(
        ui,
        egui::ScrollArea::vertical().id_salt("diagnostics-files"),
        |ui| {
            file_group(ui, "Installation & diagnostics", |ui| {
                let files = [
                    "mint.log",
                    "installation_state.json",
                    crate::integrate::conflict_report::FILE_NAME,
                    "mod_errors.json",
                ];
                for (index, name) in files.into_iter().enumerate() {
                    file_row(ui, index, name, Some(&data_dir.join(name)), "");
                }
                let lint = crate::gui::settings::windows::latest_lint_report(
                    &data_dir.join("lint-reports"),
                );
                let label =
                    latest_report_label(lint.as_deref(), "lint_*.txt", "latest lint report");
                file_row(
                    ui,
                    files.len(),
                    &label,
                    lint.as_deref(),
                    "No saved lint reports yet",
                );
            });
            file_group(ui, "History", |ui| {
                let name = crate::state::installation_history::FILE_NAME;
                file_row(ui, 0, name, Some(&data_dir.join(name)), "");
            });
            file_group(ui, "Game & integration", |ui| {
                if let Some(installation) = &installation {
                    let bin = installation.binaries_directory();
                    let logs = installation.root.join("Saved").join("Logs");
                    for (index, (name, path)) in [
                        ("FSD.log", logs.join("FSD.log")),
                        ("mint_hook.log", bin.join("mint_hook.log")),
                        ("bitfix.txt", bin.join("bitfix.txt")),
                        (
                            "mint_installed.txt (Bitfix)",
                            bin.join("bitfix").join("mint_installed.txt"),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        file_row(ui, index, name, Some(&path), "");
                    }
                } else {
                    ui.weak("Configure the DRG path to show game files.");
                }
            });
            file_group(ui, "DLL Mods", |ui| {
                if let Some(installation) = &installation {
                    let bin = installation.binaries_directory();
                    let storage = crate::native_mods::storage_dir(data_dir, installation);
                    for (index, (name, path)) in [
                        (
                            mint_lib::native_manifest::BOOTSTRAP,
                            bin.join(mint_lib::native_manifest::BOOTSTRAP),
                        ),
                        (
                            "mint_installed.txt (DLLs)",
                            storage.join(mint_lib::native_manifest::MANIFEST),
                        ),
                        ("mint_owned.txt", storage.join("mint_owned.txt")),
                        (
                            mint_lib::native_manifest::STATUS,
                            storage.join(mint_lib::native_manifest::STATUS),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        file_row(ui, index, name, Some(&path), "");
                    }
                } else {
                    ui.weak("Configure the DRG path to show DLL files.");
                }
            });
            file_group(ui, "Crash Reporter", |ui| {
                if let Some(installation) = &installation {
                    let reporter = installation.binaries_directory().join("mintfixed-bpcrash");
                    for (index, name) in [
                        "bpcrash-loader.log",
                        "bpcrash_status.txt",
                        "crash_context.json",
                        "package_ownership.json",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        file_row(ui, index, name, Some(&reporter.join(name)), "");
                    }
                    let latest = crate::gui::settings::windows::diagnostics_latest_reports(
                        ui.ctx(),
                        &reporter,
                    );
                    let unavailable = match &latest {
                        None => "Looking for reports…",
                        Some(Err(error)) => error.as_str(),
                        Some(Ok(_)) => "No matching report found",
                    };
                    let reports = latest.as_ref().and_then(|result| result.as_ref().ok());
                    for (index, (path, role)) in [
                        (
                            reports.and_then(|reports| reports.crash.as_deref()),
                            "latest crash",
                        ),
                        (
                            reports.and_then(|reports| reports.self_test.as_deref()),
                            "latest self-test",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let label = latest_report_label(path, "bpcrash_*.txt", role);
                        file_row(ui, index + 4, &label, path, unavailable);
                    }
                } else {
                    ui.weak("Configure the DRG path to show crash files.");
                }
            });
            file_group(ui, "Configuration & cache", |ui| {
                let files = [
                    (
                        "mintfixed-config.json",
                        crate::state::compatibility::native_config_path(config_dir),
                    ),
                    ("config.json (shared)", config_dir.join("config.json")),
                    (
                        "mintfixed-mod_data.json",
                        crate::state::compatibility::native_mod_data_path(config_dir),
                    ),
                    ("mod_data.json (shared)", config_dir.join("mod_data.json")),
                    (
                        "mintfixed-compatibility.json",
                        config_dir.join("mintfixed-compatibility.json"),
                    ),
                    (
                        "mintfixed-cache.json",
                        crate::providers::native_cache_path(cache_dir),
                    ),
                    ("cache.json (shared)", cache_dir.join("cache.json")),
                    (
                        "deprecated_mods.json",
                        cache_dir.join("deprecated_mods.json"),
                    ),
                    (
                        "excluded_mod_imports.json",
                        cache_dir.join("excluded_mod_imports.json"),
                    ),
                ];
                let count = files.len();
                for (index, (name, path)) in files.into_iter().enumerate() {
                    file_row(ui, index, name, Some(&path), "");
                }
                let journal = config_dir.join("local_mod_consolidation.json");
                if journal.is_file() {
                    file_row(
                        ui,
                        count,
                        "local_mod_consolidation.json",
                        Some(&journal),
                        "",
                    );
                }
            });
        },
    );
}

#[cfg(test)]
mod file_list_tests {
    use super::*;

    #[test]
    fn file_meta_formats_are_plain_ascii() {
        assert_eq!(human_size(900), "900 B");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(relative_age(5), "just now");
        assert_eq!(relative_age(120), "2 min ago");
        assert_eq!(relative_age(7200), "2 h ago");
        assert_eq!(relative_age(3 * 86400), "3 d ago");
        assert_eq!(file_meta(None), "none yet");
    }

    #[test]
    fn diagnostics_file_groups_start_collapsed_each_session() {
        let ctx = egui::Context::default();
        let titles = [
            "Installation & diagnostics",
            "History",
            "Game & integration",
            "DLL Mods",
            "Crash Reporter",
            "Configuration & cache",
        ];
        for title in titles {
            assert!(!group_is_open(&ctx, title));
            set_group_open(&ctx, title, true);
            assert!(group_is_open(&ctx, title));
        }
        let fresh = egui::Context::default();
        for title in titles {
            assert!(!group_is_open(&fresh, title));
        }
    }

    #[test]
    fn sensitive_diagnostic_files_warn_before_sharing() {
        for name in ["mintfixed-config.json", "config.json (shared)"] {
            assert!(file_notice(name).unwrap().contains("API credentials"));
        }
        assert!(
            file_notice("mint_installed.txt (DLLs)")
                .unwrap()
                .contains("local source paths")
        );
        assert_eq!(file_notice("mint.log"), None);
    }

    #[test]
    fn diagnostics_file_labels_distinguish_latest_reports() {
        let path = std::path::Path::new("reports/bpcrash_test.txt");
        assert_eq!(
            latest_report_label(Some(path), "bpcrash_*.txt", "latest crash"),
            "bpcrash_test.txt (latest crash)"
        );
        assert_eq!(
            latest_report_label(None, "bpcrash_*.txt", "latest self-test"),
            "bpcrash_*.txt (latest self-test)"
        );
    }
}
