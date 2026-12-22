//! Installed PAK conflict rows, package expansion and copy actions.
use super::*;

// Conflict expansion is session-only. The saved JSON contains findings, not UI state.
fn conflict_row_open(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|data| data.get_temp::<bool>(id)).unwrap_or(false)
}

fn set_conflict_row_open(ctx: &egui::Context, id: egui::Id, open: bool) {
    ctx.data_mut(|data| data.insert_temp(id, open));
}

fn conflict_row_id(group: &crate::installation::report::AssetConflictGroup) -> egui::Id {
    egui::Id::new((
        "diagnostics-conflict-row-v2",
        &group.winner,
        group.winner_order,
        &group.skipped,
        group.skipped_order,
    ))
}

// Compact, full-width, expandable row surface shared by the conflict lists.
pub(super) fn conflict_row_surface(
    ui: &mut Ui,
    id: egui::Id,
    index: usize,
    height: f32,
) -> (egui::Response, bool) {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let response = ui
        .interact(rect, id.with("header"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut open = conflict_row_open(ui.ctx(), id);
    if response.clicked() {
        open = !open;
        set_conflict_row_open(ui.ctx(), id, open);
    }
    let visuals = ui.visuals();
    let fill = widget_style::blend(
        visuals.panel_fill,
        visuals.text_color(),
        if response.hovered() || response.has_focus() {
            17
        } else if (index & 1) == 0 {
            10
        } else {
            13
        },
    );
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4_u8, fill);
    let center = egui::pos2(rect.left() + 10.0, rect.center().y);
    let points = if open {
        [(-3., -2.), (0., 1.), (3., -2.)]
    } else {
        [(-2., -3.), (1., 0.), (-2., 3.)]
    };
    painter.add(egui::Shape::line(
        points
            .into_iter()
            .map(|(x, y)| center + egui::vec2(x, y))
            .collect(),
        egui::Stroke::new(1.2_f32, widget_style::secondary_text_color(visuals)),
    ));
    (response, open)
}

fn conflict_item_count(items: &[crate::installation::report::AssetConflictItem]) -> String {
    let count = items.len();
    let noun = if items.iter().all(|item| item.label.starts_with("Package: ")) && count != 0 {
        if count == 1 { "package" } else { "packages" }
    } else if items.iter().all(|item| item.label.starts_with("File: ")) && count != 0 {
        if count == 1 { "file" } else { "files" }
    } else if count == 1 {
        "item"
    } else {
        "items"
    };
    format!("{count} {noun}")
}

fn conflict_file_parts(entry: &str) -> (&str, &str) {
    // The existing report schema appends the rule to each original file path.
    match entry.rsplit_once(" — ") {
        Some((path, rule @ ("first wins" | "last wins"))) => (path, rule),
        _ => (entry, ""),
    }
}

fn conflict_copy_paths(item: &crate::installation::report::AssetConflictItem) -> String {
    item.paths
        .iter()
        .map(|entry| conflict_file_parts(entry).0)
        .collect::<Vec<_>>()
        .join("\n")
}

fn conflict_rule_label(item: &crate::installation::report::AssetConflictItem) -> &'static str {
    let mut first = false;
    let mut last = false;
    for path in &item.paths {
        match conflict_file_parts(path).1 {
            "first wins" => first = true,
            "last wins" => last = true,
            _ => return "",
        }
    }
    match (first, last) {
        (true, true) => "Mixed rules",
        (true, false) => "",
        (false, true) => "Last wins",
        _ => "",
    }
}

fn conflict_package_title(item: &crate::installation::report::AssetConflictItem) -> (&str, &str) {
    let is_package = item.label.starts_with("Package: ");
    let canonical = item
        .label
        .strip_prefix("Package: ")
        .or_else(|| item.label.strip_prefix("File: "))
        .unwrap_or(&item.label);
    // Recover the original spelling from a matching sidecar when possible.
    let path = item
        .paths
        .iter()
        .map(|entry| conflict_file_parts(entry).0)
        .filter_map(|path| {
            if is_package {
                path.rsplit_once('.').map(|(stem, _)| stem)
            } else {
                Some(path)
            }
        })
        .find(|path| path.eq_ignore_ascii_case(canonical))
        .unwrap_or(canonical);
    path.rsplit_once('/')
        .map_or((path, ""), |(dir, name)| (name, dir))
}

fn paint_conflict_mod(
    painter: &egui::Painter,
    rect: egui::Rect,
    name: &str,
    order: usize,
    font: &egui::FontId,
    color: Color32,
    muted: Color32,
) {
    let order = format!(" #{order}");
    let order_width = painter
        .layout_no_wrap(order.clone(), font.clone(), muted)
        .size()
        .x;
    let name_width = painter
        .layout_no_wrap(name.to_owned(), font.clone(), color)
        .size()
        .x
        .min((rect.width() - order_width).max(0.0));
    let mut name_rect = rect;
    name_rect.max.x = rect.left() + name_width;
    conflict_text(painter, name_rect, name, font.clone(), color);
    let mut order_rect = rect;
    order_rect.min.x = name_rect.right();
    conflict_text(painter, order_rect, &order, font.clone(), muted);
}

pub(super) fn show_conflict_groups<'a>(
    ui: &mut Ui,
    groups: impl IntoIterator<Item = &'a crate::installation::report::AssetConflictGroup>,
) {
    for (index, group) in groups.into_iter().enumerate() {
        let id = conflict_row_id(group);
        let height = widget_style::diagnostic_row_height(ui);
        let (response, open) = conflict_row_surface(ui, id, index, height);
        let rect = response.rect;
        let painter = ui.painter().with_clip_rect(rect);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let muted = widget_style::secondary_text_color(ui.visuals());
        // A PAK fix overriding its own mod is expected: no winner/loser colours.
        let (winner, loser) = if group.pak_fix {
            (muted, muted)
        } else {
            (
                RowTone::Healthy.color(ui.visuals()),
                RowTone::Warning.color(ui.visuals()),
            )
        };
        let count = conflict_item_count(&group.items);
        let left = (rect.left() + 23.0).min(rect.right());
        let right = (rect.right() - 7.0).max(left);
        let count_width = painter
            .layout_no_wrap(count.clone(), small.clone(), muted)
            .size()
            .x
            .min((right - left) * 0.25);
        let count_left = right - count_width;
        let mods_right = (count_left - 7.0).max(left);
        let arrow_width = (mods_right - left).min(20.0);
        let names_width = (mods_right - left - arrow_width).max(0.0);
        let winner_needed = painter
            .layout_no_wrap(
                format!("{} #{}", group.winner, group.winner_order),
                font.clone(),
                winner,
            )
            .size()
            .x;
        let loser_needed = painter
            .layout_no_wrap(
                format!("{} #{}", group.skipped, group.skipped_order),
                font.clone(),
                loser,
            )
            .size()
            .x;
        let winner_width = if winner_needed + loser_needed <= names_width {
            winner_needed
        } else {
            winner_needed.min((names_width - loser_needed).max(names_width * 0.42))
        };
        let arrow_left = left + winner_width;
        let band = |x1, x2| {
            egui::Rect::from_min_max(egui::pos2(x1, rect.top()), egui::pos2(x2, rect.bottom()))
        };
        paint_conflict_mod(
            &painter,
            band(left, arrow_left),
            &group.winner,
            group.winner_order,
            &font,
            winner,
            muted,
        );
        if arrow_width >= 12.0 {
            let x = arrow_left + arrow_width / 2.0;
            let y = rect.center().y;
            let stroke = egui::Stroke::new(1.0_f32, muted);
            painter.line_segment([egui::pos2(x - 5.0, y), egui::pos2(x + 4.0, y)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    egui::pos2(x + 1.0, y - 3.0),
                    egui::pos2(x + 4.0, y),
                    egui::pos2(x + 1.0, y + 3.0),
                ],
                stroke,
            ));
        }
        paint_conflict_mod(
            &painter,
            band(arrow_left + arrow_width, mods_right),
            &group.skipped,
            group.skipped_order,
            &font,
            loser,
            muted,
        );
        conflict_text(&painter, band(count_left, right), &count, small, muted);
        if open {
            egui::Frame::new()
                .fill(widget_style::blend(
                    ui.visuals().panel_fill,
                    ui.visuals().text_color(),
                    3,
                ))
                .corner_radius(4_u8)
                .inner_margin(egui::Margin {
                    left: 6,
                    right: 3,
                    top: 3,
                    bottom: 3,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    show_conflict_assets(ui, id, group);
                });
        }
    }
}

// How many assets a conflict lists before the rest sit behind "Show more".
const CONFLICT_ASSET_LIMIT: usize = 8;

// One flat list per conflict: the common folder on disk is printed once as a subheading,
// then one short row per asset. No further expansion level.
fn show_conflict_assets(
    ui: &mut Ui,
    id: egui::Id,
    group: &crate::installation::report::AssetConflictGroup,
) {
    let muted = widget_style::secondary_text_color(ui.visuals());
    let more_id = id.with("show-all-assets");
    let show_all = conflict_row_open(ui.ctx(), more_id);
    let mut by_dir: std::collections::BTreeMap<
        &str,
        Vec<(usize, &crate::installation::report::AssetConflictItem)>,
    > = Default::default();
    for (index, item) in group.items.iter().enumerate() {
        by_dir
            .entry(conflict_package_title(item).1)
            .or_default()
            .push((index, item));
    }
    let total = group.items.len();
    let mut shown = 0;
    'dirs: for (dir, items) in by_dir {
        if !show_all && shown >= CONFLICT_ASSET_LIMIT {
            break;
        }
        if !dir.is_empty() {
            ui.add(egui::Label::new(RichText::new(dir).color(muted)).truncate());
        }
        for (index, item) in items {
            if !show_all && shown >= CONFLICT_ASSET_LIMIT {
                break 'dirs;
            }
            show_conflict_asset(ui, id.with(("asset", index)), shown, item);
            shown += 1;
        }
    }
    if total > CONFLICT_ASSET_LIMIT {
        let text = if show_all {
            "Show fewer".to_owned()
        } else {
            format!("Show {} more", total - shown)
        };
        if ui
            .add(egui::Label::new(RichText::new(text).color(muted)).sense(egui::Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            set_conflict_row_open(ui.ctx(), more_id, !show_all);
        }
    }
}

// A fixed-height asset row. The shared copy button copies every file path of the
// asset; the hover text lists them.
fn show_conflict_asset(
    ui: &mut Ui,
    id: egui::Id,
    index: usize,
    item: &crate::installation::report::AssetConflictItem,
) {
    let (name, _) = conflict_package_title(item);
    let height = widget_style::diagnostic_row_height(ui) + 2.0;
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let response = ui
        .interact(rect, id, egui::Sense::hover())
        .on_hover_text(format!(
            "{} path{}\n{}",
            item.paths.len(),
            if item.paths.len() == 1 { "" } else { "s" },
            conflict_copy_paths(item)
        ));
    let hovered = response.hovered();
    let visuals = ui.visuals();
    let fill = widget_style::blend(
        visuals.panel_fill,
        visuals.text_color(),
        if hovered {
            17
        } else if (index & 1) == 0 {
            6
        } else {
            9
        },
    );
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 3_u8, fill);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let muted = widget_style::secondary_text_color(visuals);
    let color = widget_style::section_heading_color(visuals);

    let left = rect.left() + 10.0;
    let copy_width = 26.0;
    let right = rect.right() - 6.0;
    let rule = conflict_rule_label(item);
    let rule_galley = painter.layout_no_wrap(rule.to_owned(), small.clone(), muted);
    let rule_left = (right - copy_width - rule_galley.size().x).max(left);
    painter.galley(
        egui::pos2(rule_left, rect.center().y - rule_galley.size().y / 2.0),
        rule_galley,
        muted,
    );

    let text_painter = painter.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2((rule_left - 6.0).max(left), rect.bottom()),
    ));
    let name_galley = text_painter.layout_no_wrap(name.to_owned(), font, color);
    let mut x = left + name_galley.size().x;
    text_painter.galley(
        egui::pos2(left, rect.center().y - name_galley.size().y / 2.0),
        name_galley,
        color,
    );
    // Extension chips (uasset, uexp, ...) replace the repeated per-file rows.
    let mut exts: Vec<&str> = item
        .paths
        .iter()
        .filter_map(|entry| {
            conflict_file_parts(entry)
                .0
                .rsplit_once('.')
                .map(|(_, ext)| ext)
        })
        .collect();
    exts.sort_unstable();
    exts.dedup();
    for ext in exts {
        let galley = text_painter.layout_no_wrap(ext.to_owned(), small.clone(), muted);
        let size = galley.size();
        let pill = egui::Rect::from_min_size(
            egui::pos2(x + 6.0, rect.center().y - size.y / 2.0 - 1.0),
            egui::vec2(size.x + 8.0, size.y + 2.0),
        );
        text_painter.rect_filled(
            pill,
            6_u8,
            widget_style::blend(fill, visuals.text_color(), 12),
        );
        text_painter.galley(pill.min + egui::vec2(4.0, 1.0), galley, muted);
        x = pill.right();
    }

    let copy_rect = egui::Rect::from_min_max(
        egui::pos2(rect.right() - copy_width - 2.0, rect.top()),
        egui::pos2(rect.right() - 2.0, rect.bottom()),
    );
    let copy = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(copy_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| icon_buttons::compact_copy_url_button(ui).on_hover_text("Copy paths"),
        )
        .inner;
    if copy.clicked() {
        ui.ctx().copy_text(conflict_copy_paths(item));
        LastAction::queue_success(ui.ctx(), "Asset paths copied to clipboard".into());
    }
}

#[cfg(test)]
mod conflict_header_session_tests {
    use super::*;
    use crate::installation::report::AssetConflictItem;

    #[test]
    fn diagnostics_conflict_headers_reset_once_per_session() {
        let ctx = egui::Context::default();
        let pair = egui::Id::new("pair");
        let item = pair.with("item");
        assert!(!conflict_row_open(&ctx, pair));
        set_conflict_row_open(&ctx, pair, true);
        set_conflict_row_open(&ctx, item, true);
        assert!(conflict_row_open(&ctx, pair));
        assert!(conflict_row_open(&ctx, item));
        let restarted = egui::Context::default();
        assert!(!conflict_row_open(&restarted, pair));
        assert!(!conflict_row_open(&restarted, item));
        set_conflict_row_open(&ctx, pair, false);
        assert!(!conflict_row_open(&ctx, pair));
        assert!(conflict_row_open(&ctx, item));
    }

    #[test]
    fn diagnostics_conflict_package_names_rules_and_copy_paths() {
        let item = AssetConflictItem {
            label: "Package: fsd/content/lib_f_input".into(),
            paths: vec![
                "FSD/Content/LIB_F_Input.uasset — first wins".into(),
                "FSD/Content/LIB_F_Input.uexp — last wins".into(),
            ],
        };
        assert_eq!(
            conflict_package_title(&item),
            ("LIB_F_Input", "FSD/Content")
        );
        assert_eq!(conflict_rule_label(&item), "Mixed rules");
        assert_eq!(
            conflict_copy_paths(&item),
            "FSD/Content/LIB_F_Input.uasset\nFSD/Content/LIB_F_Input.uexp"
        );
        assert_eq!(conflict_item_count(&[item]), "1 package");
        assert_eq!(
            conflict_file_parts("unrecognized — filename"),
            ("unrecognized — filename", "")
        );
    }
}
