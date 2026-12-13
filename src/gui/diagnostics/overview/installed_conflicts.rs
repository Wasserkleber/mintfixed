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

// Draw the same compact, full-width interactive surface at both hierarchy levels.
// A package's copy button occupies a separate hit target, not the toggle target.
pub(super) fn conflict_row_surface(
    ui: &mut Ui,
    id: egui::Id,
    index: usize,
    height: f32,
    copy: bool,
) -> (egui::Response, bool, Option<egui::Rect>) {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let copy_rect = (copy && rect.width() >= 48.0)
        .then(|| egui::Rect::from_min_max(egui::pos2(rect.right() - 29.0, rect.top()), rect.max));
    let mut click_rect = rect;
    if let Some(copy_rect) = copy_rect {
        click_rect.max.x = copy_rect.left();
    }
    let response = ui
        .interact(click_rect, id.with("header"), egui::Sense::click())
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
        egui::Stroke::new(1.2, widget_style::secondary_text_color(visuals)),
    ));
    (response, open, copy_rect)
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

pub(super) fn show_conflict_groups(
    ui: &mut Ui,
    groups: &[crate::installation::report::AssetConflictGroup],
) {
    for (index, group) in groups.iter().enumerate() {
        let id = conflict_row_id(group);
        let height = widget_style::diagnostic_row_height(ui);
        let (response, open, _) = conflict_row_surface(ui, id, index, height, false);
        let rect = response.rect;
        let painter = ui.painter().with_clip_rect(rect);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let muted = widget_style::secondary_text_color(ui.visuals());
        let winner = RowTone::Healthy.color(ui.visuals());
        let loser = RowTone::Warning.color(ui.visuals());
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
            let stroke = egui::Stroke::new(1.0, muted);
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
                    left: 13,
                    right: 3,
                    top: 3,
                    bottom: 3,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (item_index, item) in group.items.iter().enumerate() {
                        show_conflict_package(
                            ui,
                            id.with(("item", item_index, &item.label)),
                            item_index,
                            item,
                        );
                    }
                });
        }
    }
}

fn show_conflict_package(
    ui: &mut Ui,
    id: egui::Id,
    index: usize,
    item: &crate::installation::report::AssetConflictItem,
) {
    let (name, dir) = conflict_package_title(item);
    let height = widget_style::diagnostic_row_height(ui);
    let (response, open, copy_rect) =
        conflict_row_surface(ui, id, index, height, !item.paths.is_empty());
    let rect = response.rect;
    let painter = ui.painter().with_clip_rect(rect);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let muted = widget_style::secondary_text_color(ui.visuals());
    let color = widget_style::section_heading_color(ui.visuals());
    let icon_color = RowTone::Info.color(ui.visuals());
    let center = egui::pos2(rect.left() + 27.0, rect.center().y);
    let p = |x: f32, y: f32| center + egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.0, icon_color);
    painter.add(egui::Shape::line(
        vec![
            p(-5., -6.),
            p(1., -6.),
            p(5., -2.),
            p(5., 6.),
            p(-5., 6.),
            p(-5., -6.),
        ],
        stroke,
    ));
    painter.add(egui::Shape::line(
        vec![p(1., -6.), p(1., -2.), p(5., -2.)],
        stroke,
    ));
    let left = (rect.left() + 39.0).min(rect.right());
    let right = (copy_rect.map_or(rect.right(), |copy| copy.left()) - 6.0).max(left);
    let rule = conflict_rule_label(item);
    let rule_width = painter
        .layout_no_wrap(rule.to_owned(), small.clone(), muted)
        .size()
        .x
        .min((right - left) * 0.35);
    let text_right = (right - rule_width - 7.0).max(left);
    let band = |x1, y1, x2, y2| egui::Rect::from_min_max(egui::pos2(x1, y1), egui::pos2(x2, y2));
    let available = (text_right - left).max(0.0);
    // Keep the asset name prominent; use the remaining width for its muted path.
    // Long names and directories are clipped to disjoint bands, never wrapped.
    let name_width = if dir.is_empty() {
        available
    } else {
        painter
            .layout_no_wrap(name.to_owned(), font.clone(), color)
            .size()
            .x
            .min(available * 0.65)
    };
    conflict_text(
        &painter,
        band(left, rect.top(), left + name_width, rect.bottom()),
        name,
        font,
        color,
    );
    if !dir.is_empty() {
        let dir_left = (left + name_width + 10.0).min(text_right);
        conflict_text(
            &painter,
            band(dir_left, rect.top(), text_right, rect.bottom()),
            dir,
            small.clone(),
            muted,
        );
    }
    conflict_text(
        &painter,
        band(right - rule_width, rect.top(), right, rect.bottom()),
        rule,
        small,
        muted,
    );
    if let Some(copy_rect) = copy_rect {
        let icon = egui::Image::new(egui::include_image!(
            "../../../../assets/icons/copy_url.svg"
        ))
        .fit_to_exact_size(egui::vec2(13.0, 13.0))
        .tint(muted);
        if ui
            .put(
                copy_rect.shrink(2.0),
                egui::Button::image(icon).frame(false),
            )
            .clicked()
        {
            ui.ctx().copy_text(conflict_copy_paths(item));
            LastAction::queue_success(ui.ctx(), "Asset paths copied to clipboard".into());
        }
    }
    if open {
        ui.push_id(id.with("files"), |ui| {
            egui::Frame::new()
                .fill(widget_style::blend(
                    ui.visuals().panel_fill,
                    ui.visuals().text_color(),
                    2,
                ))
                .corner_radius(3_u8)
                .inner_margin(egui::Margin {
                    left: 20,
                    right: 4,
                    top: 2,
                    bottom: 2,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (file_index, entry) in item.paths.iter().enumerate() {
                        let (path, rule) = conflict_file_parts(entry);
                        ui.push_id(file_index, |ui| {
                            ui.horizontal(|ui| {
                                if icon_buttons::copy_url_button(ui, None).clicked() {
                                    ui.ctx().copy_text(path.to_owned());
                                    LastAction::queue_success(
                                        ui.ctx(),
                                        "Asset path copied to clipboard".into(),
                                    );
                                }
                                ui.add(egui::Label::new(RichText::new(path).small()).wrap());
                                if rule == "last wins" {
                                    ui.label(RichText::new(rule).small().weak());
                                }
                            });
                        });
                    }
                });
        });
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
