//! Live configuration findings and explicitly labelled installation/scan snapshots.
use super::*;
use crate::gui::app::state::ModErrorKind;
use std::sync::{Arc, OnceLock};

pub(super) struct MissingScan {
    checked: std::time::Instant,
    has_paths: bool,
    previous: Vec<String>,
    profile: String,
    revision: u64,
    result: Arc<OnceLock<Result<Vec<String>, String>>>,
}

impl MissingScan {
    fn paths(&self) -> &[String] {
        match self.result.get() {
            Some(Ok(paths)) => paths,
            _ => &self.previous,
        }
    }

    fn current(&self, profile: &str, revision: u64) -> bool {
        self.profile == profile && self.revision == revision
    }
}

impl super::DiagnosticsState {
    pub(in crate::gui) fn missing_mod_file(&self, spec: &ModSpecification) -> bool {
        self.missing.as_ref().is_some_and(|scan| {
            scan.paths()
                .binary_search_by(|path| path.as_str().cmp(&spec.url))
                .is_ok()
        })
    }
}

// Live findings are profile-scoped, but the error store itself is global.
// Include disabled entries and groups; effective enablement is a separate concern.
#[derive(Default)]
struct ActiveDiagnosticScope {
    profile: String,
    profile_id: Option<String>,
    groups: BTreeSet<String>,
    paths: BTreeSet<String>,
}

impl ActiveDiagnosticScope {
    fn new(data: &crate::state::ModData_v0_1_0, profile: &str) -> Self {
        let mut scope = Self {
            profile: profile.to_owned(),
            ..Default::default()
        };
        let Some(active) = data.profiles.get(profile) else {
            return scope;
        };
        scope.profile_id = Some(active.id.clone());
        for entry in &active.mods {
            match entry {
                ModOrGroup::Individual(member) => {
                    scope.paths.insert(member.spec.url.clone());
                }
                ModOrGroup::Group { group_name, .. } => {
                    if scope.groups.insert(group_name.clone())
                        && let Some(group) = data.groups.get(group_name)
                    {
                        scope
                            .paths
                            .extend(group.mods.iter().map(|member| member.spec.url.clone()));
                    }
                }
            }
        }
        scope
    }

    fn includes_location(&self, location: &DiagnosticModErrorLocation) -> bool {
        self.profile_id.is_some()
            && match (&location.profile, &location.group) {
                (Some(profile), _) => profile == &self.profile,
                (None, Some(group)) => self.groups.contains(group),
                (None, None) => false,
            }
    }

    fn includes_unavailable(&self, location: &unavailable_mods::Location) -> bool {
        self.profile_id
            .as_deref()
            .is_some_and(|id| location.belongs_to_profile(id))
    }

    fn filter_missing_paths(&self, paths: &[String]) -> Vec<String> {
        paths
            .iter()
            .filter(|path| self.paths.contains(*path))
            .cloned()
            .collect()
    }
}

pub(super) fn missing_paths(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .filter(|path| missing_local_files::is_missing_local_path(path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn conflict_label(count: Option<usize>) -> String {
    match count {
        Some(0) => "No conflicts recorded".to_owned(),
        Some(1) => "1 conflict resolved".to_owned(),
        Some(count) => format!("{count} conflicts resolved"),
        None => "Not rescanned (PAK reused)".to_owned(),
    }
}

// Full-width diagnostic rows, independent of the default collapsing-header style.
#[derive(Clone, Copy)]
enum OverviewRow {
    Unavailable,
    Missing,
    Dependencies,
    Conflicts,
    Fixes,
    Installation,
    ModErrors,
}

impl OverviewRow {
    #[cfg(test)]
    const ALL: [Self; 7] = [
        Self::ModErrors,
        Self::Unavailable,
        Self::Missing,
        Self::Dependencies,
        Self::Conflicts,
        Self::Fixes,
        Self::Installation,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::ModErrors => "Mod errors",
            Self::Unavailable => "Unavailable mods",
            Self::Missing => "Missing local files",
            Self::Dependencies => "Dependency and version warnings",
            Self::Conflicts => "Installed PAK conflicts",
            Self::Fixes => "PAK fix recommendations",
            Self::Installation => "Installation state",
        }
    }

    fn id(self) -> egui::Id {
        egui::Id::new(("mintfixed-diagnostics-overview-row-v1", self as usize))
    }

    fn is_open(self, ctx: &egui::Context) -> bool {
        ctx.data(|data| data.get_temp::<bool>(self.id()))
            .unwrap_or(false)
    }

    fn set_open(self, ctx: &egui::Context, open: bool) {
        ctx.data_mut(|data| data.insert_temp(self.id(), open));
    }

    fn icon(self, painter: &egui::Painter, center: egui::Pos2, color: Color32) {
        let stroke = egui::Stroke::new(1.2, color);
        let p = |x: f32, y: f32| center + egui::vec2(x, y);
        let line = |a: (f32, f32), b: (f32, f32)| {
            painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
        };
        let path = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| p(x, y)).collect(),
                stroke,
            ));
        };
        match self {
            Self::ModErrors => {
                painter.circle_stroke(center, 5.5, stroke);
                line((-2.5, -2.5), (2.5, 2.5));
                line((-2.5, 2.5), (2.5, -2.5));
            }
            Self::Unavailable => {
                painter.circle_stroke(center, 5.5, stroke);
                line((-3.5, 3.5), (3.5, -3.5));
            }
            Self::Missing => path(&[
                (-6., 4.),
                (-6., -4.),
                (-1., -4.),
                (1., -2.),
                (6., -2.),
                (6., 4.),
                (-6., 4.),
            ]),
            Self::Dependencies => {
                line((-4., -3.), (-4., 3.));
                path(&[(-4., 1.), (3., 1.), (3., -3.)]);
                for (x, y) in [(-4., -4.), (-4., 4.), (3., -4.)] {
                    painter.circle_stroke(p(x, y), 1.6, stroke);
                }
            }
            Self::Conflicts => {
                path(&[(-6., -2.), (0., -5.), (6., -2.), (0., 1.), (-6., -2.)]);
                path(&[(-6., 1.), (0., 4.), (6., 1.)]);
            }
            Self::Fixes => path(&[
                (-5., 5.),
                (-6., 3.),
                (-1., -2.),
                (-1., -5.),
                (2., -6.),
                (1., -3.),
                (3., -1.),
                (6., -2.),
                (5., 1.),
                (2., 2.),
                (-3., 6.),
                (-5., 5.),
            ]),
            Self::Installation => {
                painter.circle_stroke(center, 5.5, stroke);
                path(&[(-3., 0.), (-1., 2.), (3., -2.)]);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RowTone {
    Neutral,
    Healthy,
    Info,
    Warning,
    Error,
}

impl RowTone {
    fn color(self, visuals: &egui::Visuals) -> Color32 {
        match self {
            Self::Neutral => widget_style::secondary_text_color(visuals),
            Self::Healthy => {
                if visuals.dark_mode {
                    Color32::from_rgb(145, 183, 157)
                } else {
                    Color32::from_rgb(40, 105, 66)
                }
            }
            Self::Info => {
                if visuals.dark_mode {
                    Color32::from_rgb(140, 172, 199)
                } else {
                    Color32::from_rgb(49, 91, 126)
                }
            }
            Self::Warning => visuals.warn_fg_color,
            Self::Error => visuals.error_fg_color,
        }
    }
}

fn overview_row(
    ui: &mut Ui,
    row: OverviewRow,
    status: &str,
    tone: RowTone,
    body: impl FnOnce(&mut Ui),
) {
    let id = row.id();
    let mut open = row.is_open(ui.ctx());
    // Allocate one full-width interactive response; the body is a separate scope.
    let width = ui.available_width().max(0.0);
    let height = ui.spacing().interact_size.y.max(25.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let response = ui
        .interact(rect, id.with("header"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        open = !open;
        row.set_open(ui.ctx(), open);
    }
    let visuals = ui.visuals();
    let fill = widget_style::blend(
        visuals.panel_fill,
        visuals.text_color(),
        if response.hovered() {
            17
        } else if (row as usize & 1) == 0 {
            10
        } else {
            13
        },
    );
    let painter = &ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4_u8, fill);
    let y = rect.center().y;
    let x = rect.left() + 10.0;
    let chevron = if open {
        [
            egui::pos2(x - 3., y - 2.),
            egui::pos2(x, y + 1.),
            egui::pos2(x + 3., y - 2.),
        ]
    } else {
        [
            egui::pos2(x - 2., y - 3.),
            egui::pos2(x + 1., y),
            egui::pos2(x - 2., y + 3.),
        ]
    };
    painter.add(egui::Shape::line(
        chevron.to_vec(),
        egui::Stroke::new(1.2, widget_style::secondary_text_color(visuals)),
    ));
    let color = tone.color(visuals);
    row.icon(painter, egui::pos2(rect.left() + 27., y), color);
    let status_font = egui::TextStyle::Small.resolve(ui.style());
    let status_galley = painter.layout_no_wrap(status.to_owned(), status_font, color);
    let title_left = (rect.left() + 40.).min(rect.right());
    let right = (rect.right() - 8.).max(title_left);
    let status_width = status_galley
        .size()
        .x
        .min((right - title_left).max(0.) * 0.46);
    let status_left = right - status_width;
    let title_right = (status_left - 8.).max(title_left);
    let title_clip = egui::Rect::from_min_max(
        egui::pos2(title_left, rect.top()),
        egui::pos2(title_right, rect.bottom()),
    );
    let status_clip = egui::Rect::from_min_max(
        egui::pos2(status_left, rect.top()),
        egui::pos2(right, rect.bottom()),
    );
    painter.with_clip_rect(title_clip).text(
        egui::pos2(title_left, y),
        egui::Align2::LEFT_CENTER,
        row.title(),
        egui::TextStyle::Body.resolve(ui.style()),
        widget_style::section_heading_color(visuals),
    );
    painter.with_clip_rect(status_clip).galley(
        egui::pos2(status_left, y - status_galley.size().y * 0.5),
        status_galley,
        color,
    );
    if open {
        egui::Frame::new()
            .fill(widget_style::blend(
                ui.visuals().panel_fill,
                ui.visuals().text_color(),
                3,
            ))
            .corner_radius(4_u8)
            .inner_margin(egui::Margin {
                left: 18,
                right: 6,
                top: if matches!(row, OverviewRow::Installation) {
                    0
                } else {
                    4
                },
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.push_id(id, body);
            });
    }
}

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
fn conflict_row_surface(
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

fn conflict_text(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    font: egui::FontId,
    color: Color32,
) {
    if rect.width() > 0.0 && rect.height() > 0.0 {
        painter.with_clip_rect(rect).text(
            egui::pos2(rect.left(), rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            color,
        );
    }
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

fn show_conflict_groups(ui: &mut Ui, groups: &[crate::installation::report::AssetConflictGroup]) {
    for (index, group) in groups.iter().enumerate() {
        let id = conflict_row_id(group);
        let height = ui
            .text_style_height(&egui::TextStyle::Body)
            .max(ui.spacing().interact_size.y)
            .max(23.0);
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
    let body_height = ui.text_style_height(&egui::TextStyle::Body);
    let small_height = ui.text_style_height(&egui::TextStyle::Small);
    let height = if dir.is_empty() {
        body_height.max(22.0)
    } else {
        (body_height + small_height + 5.0).max(30.0)
    };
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
    let right = (rect.right() - 6.0).max(left);
    let rule = conflict_rule_label(item);
    let rule_width = painter
        .layout_no_wrap(rule.to_owned(), small.clone(), muted)
        .size()
        .x
        .min((right - left) * 0.35);
    let text_right = (right - rule_width - 7.0).max(left);
    let band = |x1, y1, x2, y2| egui::Rect::from_min_max(egui::pos2(x1, y1), egui::pos2(x2, y2));
    if dir.is_empty() {
        conflict_text(
            &painter,
            band(left, rect.top(), text_right, rect.bottom()),
            name,
            font,
            color,
        );
    } else {
        let top = rect.top() + 2.0;
        conflict_text(
            &painter,
            band(left, top, text_right, top + body_height),
            name,
            font,
            color,
        );
        conflict_text(
            &painter,
            band(left, top + body_height, text_right, rect.bottom()),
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
        let icon = egui::Image::new(egui::include_image!("../../../assets/icons/copy_url.svg"))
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

type EnabledErrorSpecs = Option<Arc<Vec<(ModSpecification, Option<ModInfo>)>>>;
type EnabledErrorRevision = (String, u64, (u64, u64), bool, bool);

impl App {
    pub(in crate::gui) fn poll_diagnostics_missing(&mut self, ctx: &egui::Context) {
        if self
            .diagnostics
            .missing
            .as_ref()
            .is_some_and(|scan| scan.has_paths)
        {
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }
        let profile = self.state.mod_data.active_profile.clone();
        let revision = self.state.mod_data.revision();
        // Never start concurrent filesystem scans or inspect archives during a write.
        if self
            .diagnostics
            .missing
            .as_ref()
            .is_some_and(|scan| scan.result.get().is_none())
            || self.diagnostics_busy()
        {
            return;
        }
        let needs_scan = self.diagnostics.refresh_requested
            || self.diagnostics.missing.as_ref().is_none_or(|scan| {
                !scan.current(&profile, revision)
                    || (scan.has_paths
                        && scan.checked.elapsed() >= std::time::Duration::from_secs(3))
            });
        if !needs_scan {
            return;
        }
        self.diagnostics.refresh_requested = false;
        let previous = self
            .diagnostics
            .missing
            .as_ref()
            .filter(|scan| scan.profile == profile)
            .map(|scan| scan.paths().to_vec())
            .unwrap_or_default();
        let paths = ActiveDiagnosticScope::new(&self.state.mod_data, &profile)
            .paths
            .into_iter()
            .filter(|path| crate::state::local_files::looks_like_local_path(path))
            .filter(|path| {
                !crate::gui::native_mods::not_in_mods_list(&ModSpecification::new(path.clone()))
            })
            .collect::<Vec<_>>();
        let has_paths = !paths.is_empty();
        let result = Arc::new(OnceLock::new());
        let worker_result = Arc::clone(&result);
        let repaint = ctx.clone();
        if !has_paths {
            let _ = result.set(Ok(Vec::new()));
        } else if let Err(error) = std::thread::Builder::new()
            .name("mintfixed-diagnostics-missing".into())
            .spawn(move || {
                let _ = worker_result.set(Ok(missing_paths(paths)));
                repaint.request_repaint();
            })
        {
            let _ = result.set(Err(format!("Could not start missing-file scan: {error}")));
        }
        if has_paths {
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }
        self.diagnostics.missing = Some(MissingScan {
            checked: std::time::Instant::now(),
            has_paths,
            previous,
            profile,
            revision,
            result,
        });
    }

    pub(super) fn show_diagnostics_overview(&mut self, ui: &mut Ui) {
        let installing = self.install_operation_busy();
        super::conflict_lookup::ConflictLookup::poll(
            &mut self.diagnostics.conflict_lookup,
            ui.ctx(),
            self.state.config.drg_pak_path.as_deref(),
            &self.state.dirs.data_dir,
            installing,
        );
        let busy = self.diagnostics_busy();
        let profile = self.state.mod_data.active_profile.clone();
        let revision = self.state.mod_data.revision();
        let mut show_target = None;
        let focus_id = egui::Id::new("mintfixed-mod-error-focus");
        let pending_focus = ui
            .ctx()
            .data(|data| data.get_temp::<(ModSpecification, Instant)>(focus_id))
            .filter(|(_, since)| since.elapsed() < Duration::from_secs(30));
        let mut focus = pending_focus.as_ref().map(|(spec, _)| spec.clone());

        let enabled_revision = (
            profile.clone(),
            revision,
            self.state.store.metadata_revision(),
            self.state.config.bitfix_enabled,
            self.state.config.native_mods_enabled,
        );
        let enabled_id = egui::Id::new("diagnostics-enabled-error-specs");
        let cached = ui
            .ctx()
            .data(|data| data.get_temp::<(EnabledErrorRevision, EnabledErrorSpecs)>(enabled_id));
        let enabled_specs = if let Some((_, specs)) =
            cached.filter(|(key, _)| key == &enabled_revision)
        {
            specs
        } else {
            let specs = self
                .state
                .mod_data
                .try_ordered_install_entries(&profile)
                .ok()
                .map(|entries| {
                    entries
                        .into_iter()
                        .filter(|entry| {
                            mint_lib::mod_replacements::removal_for(&entry.spec).is_none()
                                && (self.state.config.bitfix_enabled
                                    || !crate::bitfix::is_patch_spec(&entry.spec))
                                && (self.state.config.native_mods_enabled
                                    || !crate::native_mods::is_native_spec(&entry.spec))
                        })
                        .map(|entry| {
                            let info = self.state.store.get_mod_info(&entry.spec);
                            (entry.spec, info)
                        })
                        .collect::<Vec<_>>()
                })
                .map(Arc::new);
            ui.ctx()
                .data_mut(|data| data.insert_temp(enabled_id, (enabled_revision, specs.clone())));
            specs
        };
        let mut remove_error_target = None;
        let mut show_lint = false;
        let mut rescan_conflicts = false;
        egui::ScrollArea::vertical().id_salt("diagnostics-overview").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let scope = ActiveDiagnosticScope::new(&self.state.mod_data, &profile);
            let errors: Vec<_> = self.status_state.problematic_errors().filter_map(|(key, message)| {
                let locations = self.diagnostic_mod_error_locations_scoped(&key, Some(&scope));
                (!locations.is_empty()).then_some((key, message, locations))
            }).collect();
            let count = errors.len();
            let enabled_count = enabled_specs.as_ref().map(|specs| {
                errors.iter().filter(|(key, _, _)| specs.iter().any(|(spec, info)| key.matches(spec, info.as_ref()))).count()
            });
            let error_status = match (count, enabled_count) {
                (0, _) => "No recorded errors".to_owned(),
                (count, Some(enabled)) => format!("{count} recorded · {enabled} enabled"),
                (count, None) => format!("{count} recorded"),
            };
            let error_tone = if count == 0 { RowTone::Healthy }
                else if enabled_count == Some(0) { RowTone::Warning }
                else { RowTone::Error };
            overview_row(ui, OverviewRow::ModErrors, &error_status, error_tone, |ui| {
                if errors.is_empty() {
                    ui.weak("No recorded mod errors in this profile.");
                    return;
                }
                let mut visual_index = 0;
                for (key, message, locations) in &errors {
                    let message = *message;
                let (reported_name, detail) = diagnostic_mod_error_parts(message);
                let fallback = key.label();
                let name = locations.first().map(|location| location.name.as_str())
                    .or(reported_name).unwrap_or(&fallback);
                let (kind, explanation) = diagnostic_mod_error_description(self.status_state.problematic_error_kind(key), detail);
                let row_height = ui.text_style_height(&egui::TextStyle::Body);
                ui.spacing_mut().interact_size.y = row_height;
                ui.spacing_mut().button_padding.y = 0.0;
                mod_list_style::row_frame(ui, visual_index, false, None, true, false).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if locations.len() == 1 {
                                let location = &locations[0];
                                ui.add_enabled_ui(!busy && self.pending_group_mod_removal.is_none(), |ui| {
                                    if icon_buttons::compact_delete_button(ui).on_hover_text(location.remove_tooltip()).clicked() {
                                        remove_error_target = Some(location.clone());
                                    }
                                });
                            }
                            if icon_buttons::compact_copy_url_button(ui).on_hover_text("Copy error").clicked() {
                                ui.ctx().copy_text(message.to_owned());
                                LastAction::queue_success(ui.ctx(), "Error copied to clipboard".into());
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let font_id = egui::TextStyle::Body.resolve(ui.style());
                                let mut job = egui::text::LayoutJob::default();
                                for (part, color) in [
                                    (name, widget_style::subheading_color(ui.visuals())),
                                    ("  ·  ", widget_style::secondary_text_color(ui.visuals())),
                                    (kind, ui.visuals().error_fg_color),
                                    ("  ·  ", widget_style::secondary_text_color(ui.visuals())),
                                    (explanation, widget_style::secondary_text_color(ui.visuals())),
                                ] {
                                    job.append(part, 0.0, egui::TextFormat {
                                        font_id: font_id.clone(),
                                        color,
                                        ..Default::default()
                                    });
                                }
                                let selection = match enabled_specs.as_ref() {
                                    Some(specs) if specs.iter().any(|(spec, info)| key.matches(spec, info.as_ref())) => "Enabled in current profile; retry installation to confirm.",
                                    Some(_) => "Recorded error; not enabled in current profile.",
                                    None => "Current profile selection could not be determined.",
                                };
                                let mut tooltip = format!("{message}\n\n{selection}");
                                // Show source paths, not mod.io IDs, in error tooltips.
                                if matches!(key, crate::gui::app::state::ProblematicModKey::Source(_)) {
                                    tooltip.push_str(&format!("\n{}", key.label()));
                                }
                                for location in locations {
                                    tooltip.push('\n');
                                    tooltip.push_str(&location.label());
                                }
                                let response = ui.add(egui::Label::new(job).truncate()).on_hover_text(tooltip);
                                if focus.as_ref().is_some_and(|spec| {
                                    let info = self.state.store.get_mod_info(spec);
                                    key.matches(spec, info.as_ref())
                                }) {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                    focus = None;
                                }
                            });
                        });
                    });
                });
                visual_index += 1;
                if locations.len() > 1 {
                    for location in locations {
                        mod_list_style::row_frame(ui, visual_index, false, None, true, false).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(location.label());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_enabled_ui(!busy && self.pending_group_mod_removal.is_none(), |ui| {
                                        if icon_buttons::compact_delete_button(ui).on_hover_text(location.remove_tooltip()).clicked() {
                                            remove_error_target = Some(location.clone());
                                        }
                                    });
                                });
                            });
                        });
                        visual_index += 1;
                    }
                }
                }
            });
            let count = self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)).count();
            let status = format!("{count} saved {}", if count == 1 { "entry" } else { "entries" });
            if std::mem::take(&mut self.diagnostics.focus_unavailable) {
                OverviewRow::Unavailable.set_open(ui.ctx(), true);
            }
            overview_row(ui, OverviewRow::Unavailable, &status,
                if count == 0 { RowTone::Healthy } else { RowTone::Warning }, |ui| {
                if count == 0 {
                    ui.weak("No unavailable mods in this profile.");
                    return;
                }
                let refresh = ui.add_enabled(!busy, mint_text_button("Refresh cache status")).clicked();
                let store = &self.state.store;
                unavailable_mods::check_downloads(self.status_state.unavailable_overview.entries.iter_mut().filter(|location| scope.includes_unavailable(location)), refresh,
                    |spec| store.has_cached_modio_download(spec));
                for (index, location) in self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)).enumerate() {
                    mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let target = location.target.as_ref().and_then(|target| target.resolve(&self.state.mod_data));
                            if ui.add_enabled(!busy && target.is_some(), mint_text_button("Show in Mods"))
                                .on_disabled_hover_text("Entry is not in a current profile, or an operation is active.").clicked()
                            {
                                show_target = target;
                            }
                            ui.vertical(|ui| {
                                let response = ui.add(egui::Label::new(&location.label).wrap());
                                if focus.as_ref().is_some_and(|spec| spec == &location.spec) {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                    focus = None;
                                }
                                let color = if location.is_cached() { ui.visuals().text_color() } else { ui.visuals().warn_fg_color };
                                ui.colored_label(color, location.cache_status());
                            });
                        });
                    });
                }
            });
            let missing = self.diagnostics.missing.as_ref().filter(|scan| scan.current(&profile, revision));
            let previous_result = missing.filter(|scan| scan.result.get().is_none() && !scan.previous.is_empty())
                .map(|scan| Ok::<_, String>(scan.previous.clone()));
            let result = missing.and_then(|scan| scan.result.get()).or(previous_result.as_ref());
            let scoped_result = result.map(|result| result.as_ref().map(|paths| scope.filter_missing_paths(paths)).map_err(Clone::clone));
            let result = scoped_result.as_ref();
            let (status, tone) = match result {
                Some(Ok(paths)) if paths.is_empty() => ("0 missing".to_owned(), RowTone::Healthy),
                Some(Ok(paths)) => (format!("{} missing", paths.len()), RowTone::Error),
                Some(Err(_)) => ("Scan failed".to_owned(), RowTone::Error),
                None if missing.is_some() => ("Checking…".to_owned(), RowTone::Info),
                None => ("Not checked".to_owned(), RowTone::Neutral),
            };
            overview_row(ui, OverviewRow::Missing, &status, tone, |ui| {
                match result {
                    Some(Ok(paths)) if paths.is_empty() => { ui.weak("No missing local mod files in this profile."); }
                    Some(Ok(paths)) => {
                        for (index, path) in paths.iter().enumerate() {
                            mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if icon_buttons::copy_url_button(ui, None).on_hover_text("Copy file path").clicked() {
                                        ui.ctx().copy_text(path.clone());
                                        LastAction::queue_success(ui.ctx(), "File path copied to clipboard".into());
                                    }
                                    let response = ui.add(egui::Label::new(path).wrap());
                                    if focus.as_ref().is_some_and(|spec| spec.url == *path) {
                                        response.scroll_to_me(Some(egui::Align::Center));
                                        focus = None;
                                    }
                                });
                            });
                        }
                    }
                    Some(Err(error)) => { ui.colored_label(ui.visuals().error_fg_color, error); }
                    None => { ui.weak(if busy { "Waiting for the current operation." } else { "Checking local files…" }); }
                }
            });
            self.show_diagnostics_dependencies(ui, &profile);
            let saved = self.diagnostics.conflict_lookup.as_ref()
                .and_then(|lookup| lookup.result.clone());
            let report = saved.as_ref().and_then(|result| result.as_ref().ok())
                .and_then(|result| result.as_deref());
            let status = if self.state.config.drg_pak_path.is_none() {
                "Game path not set".to_owned()
            } else if installing {
                "Installing…".to_owned()
            } else {
                match &saved {
                    Some(Ok(Some(report))) => conflict_label(Some(report.count)),
                    Some(Ok(None)) => "Not scanned".to_owned(),
                    Some(Err(_)) => "Report unavailable".to_owned(),
                    None => "Checking…".to_owned(),
                }
            };
            let tone = match &saved {
                Some(Ok(Some(report))) if report.count > 0 => RowTone::Warning,
                Some(Ok(Some(_))) => RowTone::Healthy,
                Some(Err(_)) => RowTone::Warning,
                None if self.state.config.drg_pak_path.is_some() => RowTone::Info,
                _ => RowTone::Neutral,
            };
            overview_row(ui, OverviewRow::Conflicts, &status, tone, |ui| {
                if let Some(report) = report {
                    ui.weak(super::conflict_lookup::scan_age(report.scanned_unix_seconds))
                        .on_hover_text("Saved report matches the installed PAK fingerprint and file stamp.");
                    show_conflict_groups(ui, &report.groups);
                } else if let Some(Err(error)) = &saved {
                    ui.colored_label(ui.visuals().warn_fg_color, error);
                } else if matches!(&saved, Some(Ok(None))) {
                    ui.weak("No matching conflict report. Install or rescan to recover it.");
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.add(mint_text_button("Open mint.log")).clicked() {
                        super::logs::open_path(ui.ctx(), &self.state.dirs.data_dir.join("mint.log"), "mint.log");
                    }
                    if ui.add(mint_text_button("Lint current profile")).clicked() { show_lint = true; }
                    if ui.add_enabled(!busy && self.state.config.drg_pak_path.is_some(), mint_text_button("Rescan conflicts"))
                        .on_hover_text("Runs installation checks and rescans the conflicts. Keeps the PAK if the integration fingerprint still matches; otherwise installs the changed profile.")
                        .clicked() {
                        rescan_conflicts = true;
                    }
                });
            });
            let (fix_status, has_fixes) = self.refresh_diagnostics_pak_fixes(ui, &profile);
            overview_row(ui, OverviewRow::Fixes, &fix_status,
                if has_fixes { RowTone::Info } else if fix_status == "Check failed" { RowTone::Warning } else { RowTone::Neutral }, |ui| {
                self.show_pak_fix_recommendations(ui, &profile);
            });
            let (status, tone) = if self.state.config.drg_pak_path.is_none() {
                ("Game path not set", RowTone::Neutral)
            } else if self.install_state.integrate_rid.is_some() {
                ("Installing…", RowTone::Info)
            } else if self.diagnostics.pending_installation {
                ("Installation required", RowTone::Warning)
            } else {
                ("No pending changes reported", RowTone::Healthy)
            };
            overview_row(ui, OverviewRow::Installation, status, tone, |ui| {
                use crate::state::installation_state::{ChangeTone, PendingChange, PENDING_GROUPS};
                if self.state.config.drg_pak_path.is_none() {
                    ui.weak("Configure the DRG path in Settings.");
                } else if self.install_state.integrate_rid.is_some() {
                    ui.weak("Verification resumes after installation completes.");
                } else if self.diagnostics.pending_installation {
                    let tracker = &self.install_state.installation_tracker;
                    ui.scope(|ui| {
                        // mintfixed-installation-name-first-v2: native group rows with a trailing status.
                        // mintfixed-installation-uniform-spacing-v1
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let mut visible_group_index = 0;
                        for group in PENDING_GROUPS {
                            // Merge by exact source identity, not display name. Unidentified
                            // changes stay separate; repeated events keep their multiplicity.
                            let mut rows: Vec<Vec<&PendingChange>> = Vec::new();
                            let mut by_source = std::collections::HashMap::<&str, usize>::new();
                            for change in tracker.diagnostic_changes().filter(|change| change.group == group) {
                                if let Some(source) = change.specification.as_deref() {
                                    if let Some(&index) = by_source.get(source) {
                                        rows[index].push(change);
                                        continue;
                                    }
                                    by_source.insert(source, rows.len());
                                }
                                rows.push(vec![change]);
                            }
                            if rows.is_empty() { continue; }
                            let title = if group == "Installation files and verification" { "Installation" } else { group };
                            // mintfixed-installation-collapsible-v1: same interaction and chevron as OverviewRow.
                            let id = egui::Id::new(("mintfixed-installation-diagnostic-group", group));
                            // mintfixed-installation-native-header-stripes-v1
                            let height = ui.spacing().interact_size.y.max(22.0);
                            let (response, open, _) = conflict_row_surface(ui, id, visible_group_index, height, false);
                            visible_group_index += 1;
                            let rect = response.rect;
                            let visuals = ui.visuals();
                            let painter = ui.painter().with_clip_rect(rect);
                            let y = rect.center().y;
                            let count = rows.len();
                            let count_text = format!("{count} {}", if count == 1 { "item" } else { "items" });
                            let count_galley = painter.layout_no_wrap(count_text, egui::TextStyle::Small.resolve(ui.style()), widget_style::secondary_text_color(visuals));
                            let title_left = (rect.left() + 22.0).min(rect.right());
                            let right = (rect.right() - 8.0).max(title_left);
                            let count_width = count_galley.size().x.min((right - title_left) * 0.4);
                            let count_left = right - count_width;
                            let title_right = (count_left - 6.0).max(title_left);
                            painter.with_clip_rect(egui::Rect::from_min_max(egui::pos2(title_left, rect.top()), egui::pos2(title_right, rect.bottom())))
                                .text(egui::pos2(title_left, y), egui::Align2::LEFT_CENTER, title, egui::TextStyle::Body.resolve(ui.style()), widget_style::section_heading_color(visuals));
                            painter.with_clip_rect(egui::Rect::from_min_max(egui::pos2(count_left, rect.top()), egui::pos2(right, rect.bottom())))
                                .galley(egui::pos2(count_left, y - count_galley.size().y * 0.5), count_galley, widget_style::secondary_text_color(visuals));
                            if !open { continue; }
                            for (index, changes) in rows.into_iter().enumerate() {
                                let first = changes[0];
                                let description = first.description.as_str();
                                let action_for = |description: &str| -> &'static str {
                                    match description {
                                        "Selected for installation" => "Selected",
                                        "Removed from installation" => "Removed",
                                        "Trust granted" => "Trust granted",
                                        "Trust revoked" => "Trust revoked",
                                        "Trusted file digest changed" => "Trust changed",
                                        "Local file contents changed" => "File changed",
                                        "Disabled -> Enabled" => "Enabled",
                                        "Enabled -> Disabled" => "Disabled",
                                        s if s.starts_with("Resolved version changed") || s.starts_with("Mintfixed version:") => "Version changed",
                                        s if s.starts_with("Relative load order:") => "Order changed",
                                        s if s.starts_with("Installed file missing or unreadable:") => "Missing",
                                        s if s.starts_with("Unexpected installed file:") => "Unexpected",
                                        s if s.starts_with("Installed file changed:") => "File changed",
                                        "No verified installation record" | "Installation verification failed" | "Invalid profile references" | "Could not save installation verification state" | "A selected mod or installation file could not be verified" | "An installed component is missing or unreadable" => "Check required",
                                        _ => "Changed",
                                    }
                                };
                                let name = if let Some(source) = &first.specification {
                                    let spec = crate::providers::ModSpecification::new(source.clone());
                                    self.state.store.get_mod_info(&spec).map(|info| info.name).unwrap_or_else(|| {
                                        if source.contains("://") { source.clone() }
                                        else { source.rsplit(['/', '\\']).next().unwrap_or(source).to_owned() }
                                    })
                                } else {
                                    match description {
                                        "Disabled -> Enabled" | "Enabled -> Disabled" => title.to_owned(),
                                        "Mintfixed build changed" => "Mintfixed build".to_owned(),
                                        "DRG game PAK changed" => "DRG game PAK".to_owned(),
                                        s if s.starts_with("Mintfixed version:") => "Mintfixed version".to_owned(),
                                        s if s.starts_with("DRG installation:") => "DRG installation".to_owned(),
                                        s => s.strip_prefix("Installed file missing or unreadable: ")
                                            .or_else(|| s.strip_prefix("Unexpected installed file: "))
                                            .or_else(|| s.strip_prefix("Installed file changed: "))
                                            .unwrap_or(s).to_owned(),
                                    }
                                };
                                let mut hover = changes.iter().map(|change| change.description.as_str()).collect::<Vec<_>>().join("\n");
                                if let Some(source) = &first.specification {
                                    hover.push('\n');
                                    hover.push_str(source);
                                }
                                let mut actions: Vec<(&str, ChangeTone, usize)> = Vec::new();
                                for change in &changes {
                                    let action = action_for(&change.description);
                                    if let Some((_, _, count)) = actions.iter_mut().find(|(label, tone, _)| *label == action && *tone == change.tone) {
                                        *count += 1;
                                    } else {
                                        actions.push((action, change.tone, 1));
                                    }
                                }
                                let neutral = widget_style::body_text_color(ui.visuals());
                                let font_id = egui::TextStyle::Body.resolve(ui.style());
                                let mut status_job = egui::text::LayoutJob::default();
                                for (i, (action, tone, count)) in actions.iter().enumerate() {
                                    let color = match tone {
                                        ChangeTone::Added => RowTone::Healthy.color(ui.visuals()),
                                        ChangeTone::Removed => widget_style::blend(RowTone::Error.color(ui.visuals()), neutral, 50),
                                        ChangeTone::Modified => widget_style::blend(RowTone::Warning.color(ui.visuals()), neutral, 25),
                                    };
                                    if i > 0 {
                                        status_job.append(" · ", 0.0, egui::TextFormat { font_id: font_id.clone(), color: neutral, ..Default::default() });
                                    }
                                    let label = if *count > 1 { format!("{action} ({count})") } else { (*action).to_owned() };
                                    status_job.append(&label, 0.0, egui::TextFormat { font_id: font_id.clone(), color, ..Default::default() });
                                }
                                // mintfixed-installation-equal-row-height-v1
                                let width = ui.available_width().max(0.0);
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                                let fill = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
                                let painter = ui.painter().with_clip_rect(rect);
                                painter.rect_filled(rect, 0_u8, fill);
                                let status_galley = painter.layout_job(status_job);
                                let left = (rect.left() + 22.0).min(rect.right());
                                let right = (rect.right() - 6.0).max(left);
                                let status_width = status_galley.size().x.min((right - left) * 0.55);
                                let status_left = right - status_width;
                                let name_right = (status_left - 8.0).max(left);
                                conflict_text(&painter, egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(name_right, rect.bottom())), &name, font_id, widget_style::subheading_color(ui.visuals()));
                                painter.with_clip_rect(egui::Rect::from_min_max(egui::pos2(status_left, rect.top()), egui::pos2(right, rect.bottom())))
                                    .galley(egui::pos2(status_left, rect.center().y - status_galley.size().y * 0.5), status_galley, neutral);
                                response.on_hover_text(&hover);
                            }
                        }
                    });
                } else {
                    ui.weak("No pending changes to display.");
                }
            });
        });
        if focus.is_none() {
            ui.ctx()
                .data_mut(|data| data.remove::<(ModSpecification, Instant)>(focus_id));
        } else {
            // A worker normally requests repaint on completion; also bound the
            // lifetime of targets for errors which have since disappeared.
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        if let Some(location) = remove_error_target {
            self.remove_diagnostic_mod_error(location, ui.ctx());
        } else if let Some(target) = show_target {
            self.navigate_to_diagnostic_mod(ui.ctx(), target);
        } else if show_lint {
            self.diagnostics.section = Section::Lint;
        } else if rescan_conflicts {
            self.rescan_asset_conflicts(ui.ctx());
        }
    }

    fn show_diagnostics_dependencies(&mut self, ui: &mut Ui, profile: &str) {
        let revision = (
            self.state.mod_data.revision(),
            self.state.store.metadata_revision(),
        );
        let Some(data) = self.state.mod_data.profiles.get(profile) else {
            return;
        };
        if self.profile_issues.get(profile).map(|entry| entry.0) != Some(revision) {
            let issues = crate::mod_identity::ProfileIssues::collect(
                &self.state.mod_data,
                profile,
                &self.state.store,
            );
            self.profile_issues
                .insert(profile.to_owned(), (revision, issues));
        }
        let issues = &self.profile_issues[profile].1;
        // Cache the summary with the same revision key as the dependency index.
        let count_id = egui::Id::new(("diagnostics-dependency-count", profile));
        let cached = ui.data(|data| data.get_temp::<((u64, (u64, u64)), usize)>(count_id));
        let affected = if let Some((_, count)) = cached.filter(|(key, _)| *key == revision) {
            count
        } else {
            let mut affected = 0;
            for entry in &data.mods {
                match entry {
                    ModOrGroup::Individual(member) => {
                        affected +=
                            (!issues.missing_dependencies(None, &member.id).is_empty()) as usize;
                    }
                    ModOrGroup::Group { id, group_name, .. } => {
                        if let Some(group) = self.state.mod_data.groups.get(group_name) {
                            affected += group
                                .mods
                                .iter()
                                .filter(|member| {
                                    !issues.missing_dependencies(Some(id), &member.id).is_empty()
                                })
                                .count();
                        }
                    }
                }
            }
            ui.data_mut(|data| data.insert_temp(count_id, (revision, affected)));
            affected
        };
        let warnings = affected + issues.versions.len();
        let (status, tone) = if warnings > 0 {
            (format!("{warnings} warnings"), RowTone::Warning)
        } else if !issues.pending.is_empty() {
            ("Metadata incomplete".to_owned(), RowTone::Info)
        } else {
            ("No cached warnings".to_owned(), RowTone::Healthy)
        };
        overview_row(ui, OverviewRow::Dependencies, &status, tone, |ui| {
            let mut count = 0;
            let mut show_member =
                |ui: &mut Ui, group: Option<&str>, member: &crate::state::ModConfig| {
                    let missing = issues.missing_dependencies(group, &member.id);
                    if !missing.is_empty() {
                        let name = self
                            .state
                            .store
                            .get_mod_info(&member.spec)
                            .map(|info| info.name)
                            .unwrap_or_else(|| member.spec.url.clone());
                        mod_list_style::row_frame(ui, count, false, None, false, false).show(
                            ui,
                            |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.colored_label(ui.visuals().warn_fg_color, name);
                                for dep in missing {
                                    ui.label(&dep.url);
                                }
                            },
                        );
                        count += 1;
                    }
                };
            for entry in &data.mods {
                match entry {
                    ModOrGroup::Individual(member) => show_member(ui, None, member),
                    ModOrGroup::Group { id, group_name, .. } => {
                        if let Some(group) = self.state.mod_data.groups.get(group_name) {
                            for member in &group.mods {
                                show_member(ui, Some(id), member);
                            }
                        }
                    }
                }
            }
            if count == 0 {
                ui.weak("No missing suggested dependencies in the cached metadata.");
            }
            for warning in &issues.versions {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
            if !issues.pending.is_empty() {
                ui.weak(format!(
                    "{} entries have unresolved version metadata; findings may be incomplete.",
                    issues.pending.len()
                ));
            }
        });
    }
}

// One physical entry per profile or shared group, not one per group reference.
#[derive(Clone)]
struct DiagnosticModErrorLocation {
    profile: Option<String>,
    group: Option<String>,
    mod_id: String,
    name: String,
    key: crate::gui::app::state::ProblematicModKey,
}

impl DiagnosticModErrorLocation {
    fn label(&self) -> String {
        if let Some(group) = &self.group {
            format!("Shared group: {group}")
        } else {
            format!("Profile: {}", self.profile.as_deref().unwrap_or_default())
        }
    }

    fn remove_tooltip(&self) -> &'static str {
        if self.group.is_some() {
            "Remove mod from shared group"
        } else {
            "Remove mod from this profile"
        }
    }
}

fn diagnostic_mod_error_parts(message: &str) -> (Option<&str>, &str) {
    if let Some((name, detail)) = message.strip_prefix("mod \"").and_then(|message| {
        message
            .split_once("\": failed to integrate: ")
            .or_else(|| message.split_once("\": download failed: "))
    }) {
        (Some(name), detail)
    } else {
        (None, message)
    }
}

fn diagnostic_mod_error_description(kind: ModErrorKind, detail: &str) -> (&'static str, &str) {
    match kind {
        ModErrorKind::UnsupportedUe4ss => (
            "Unsupported mod type · UE4SS",
            "UE4SS mods cannot be installed through mintfixed.",
        ),
        ModErrorKind::MissingPak => ("Missing PAK", "ZIP archive does not contain a PAK file."),
        ModErrorKind::Pak => ("PAK error", detail),
        ModErrorKind::FileAccess => ("File access error", detail),
        ModErrorKind::Provider | ModErrorKind::ProviderMetadata => ("Provider error", detail),
        ModErrorKind::Other => ("Mod error", detail),
    }
}

impl App {
    fn diagnostic_mod_error_locations(
        &self,
        key: &crate::gui::app::state::ProblematicModKey,
    ) -> Vec<DiagnosticModErrorLocation> {
        self.diagnostic_mod_error_locations_scoped(key, None)
    }

    fn diagnostic_mod_error_locations_scoped(
        &self,
        key: &crate::gui::app::state::ProblematicModKey,
        scope: Option<&ActiveDiagnosticScope>,
    ) -> Vec<DiagnosticModErrorLocation> {
        let mut locations = Vec::new();
        let mut add =
            |member: &crate::state::ModConfig, profile: Option<&str>, group: Option<&str>| {
                let info = self.state.store.get_mod_info(&member.spec);
                if key.matches(&member.spec, info.as_ref()) {
                    locations.push(DiagnosticModErrorLocation {
                        profile: profile.map(str::to_owned),
                        group: group.map(str::to_owned),
                        mod_id: member.id.clone(),
                        name: info
                            .map(|info| info.name)
                            .unwrap_or_else(|| member.spec.url.clone()),
                        key: key.clone(),
                    });
                }
            };
        for (profile, data) in &self.state.mod_data.profiles {
            if scope.is_some_and(|scope| scope.profile_id.is_none() || scope.profile != *profile) {
                continue;
            }
            for entry in &data.mods {
                if let ModOrGroup::Individual(member) = entry {
                    add(member, Some(profile.as_str()), None);
                }
            }
        }
        for (group, data) in &self.state.mod_data.groups {
            if scope.is_some_and(|scope| !scope.groups.contains(group)) {
                continue;
            }
            for member in &data.mods {
                add(member, None, Some(group.as_str()));
            }
        }
        locations.sort_by(|a, b| {
            (&a.profile, &a.group, &a.mod_id).cmp(&(&b.profile, &b.group, &b.mod_id))
        });
        locations
    }

    fn remove_diagnostic_mod_error(
        &mut self,
        location: DiagnosticModErrorLocation,
        ctx: &egui::Context,
    ) {
        if self.diagnostics_busy() || self.pending_group_mod_removal.is_some() {
            return;
        }
        let scope =
            ActiveDiagnosticScope::new(&self.state.mod_data, &self.state.mod_data.active_profile);
        // Re-resolve the exact stable entry, not every copy of a mod.io ID.
        if !self
            .status_state
            .problematic_errors()
            .any(|(key, _)| key == location.key)
            || !self
                .diagnostic_mod_error_locations_scoped(&location.key, Some(&scope))
                .iter()
                .filter(|current| scope.includes_location(current))
                .any(|current| {
                    current.profile == location.profile
                        && current.group == location.group
                        && current.mod_id == location.mod_id
                })
        {
            return;
        }
        if let Some(group_name) = location.group {
            self.pending_group_mod_removal = Some(PendingGroupModRemoval {
                group_name,
                mod_id: location.mod_id,
                mod_name: location.name,
            });
            ctx.request_repaint();
            return;
        }
        let Some(profile_name) = location.profile else {
            return;
        };
        let before = self.state.mod_data.deref().deref().clone();
        let Some(profile) = self.state.mod_data.profiles.get_mut(&profile_name) else {
            return;
        };
        let Some(index) = profile.mods.iter().position(
            |entry| matches!(entry, ModOrGroup::Individual(member) if member.id == location.mod_id),
        ) else {
            return;
        };
        profile.mods.remove(index);
        match self.state.mod_data.save() {
            Ok(()) => {
                self.profile_issues.clear();
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Removed mod {:?} from profile {:?}",
                    location.name, profile_name
                )));
                if self
                    .diagnostic_mod_error_locations(&location.key)
                    .is_empty()
                {
                    self.status_state.remove_problematic_key(&location.key);
                }
            }
            Err(error) => {
                *self.state.mod_data.deref_mut().deref_mut() = before;
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save mod removal: {error}"
                )));
            }
        }
        ctx.request_repaint();
    }

    /// Prune stale entries on configuration or provider metadata revisions, not on every row.
    pub(in crate::gui) fn prune_mod_errors(&mut self) {
        let revision = (
            self.state.mod_data.revision(),
            self.state.store.metadata_revision(),
        );
        if self.status_state.mod_error_revision == Some(revision) {
            return;
        }
        self.status_state.mod_error_revision = Some(revision);
        let keys: Vec<_> = self
            .status_state
            .problematic_errors()
            .map(|(key, _)| key)
            .collect();
        if keys.is_empty() {
            return;
        }
        let specs: Vec<_> = crate::mod_identity::all_specs(&self.state.mod_data)
            .into_iter()
            .map(|spec| {
                let info = self.state.store.get_mod_info(&spec);
                (spec, info)
            })
            .collect();
        let removed: Vec<_> = keys
            .into_iter()
            .filter(|key| {
                !specs.iter().any(|(spec, info)| {
                    key.matches(spec, info.as_ref())
                        || (info.is_none()
                            && self.status_state.unresolved_archive_reference(key, spec))
                })
            })
            .collect();
        for key in removed {
            self.status_state.remove_problematic_key(&key);
        }
    }

    pub(in crate::gui) fn open_mod_error_diagnostics(&mut self, ctx: &egui::Context) {
        self.open_diagnostics(super::Section::Overview);
        OverviewRow::ModErrors.set_open(ctx, true);
        OverviewRow::Missing.set_open(ctx, true);
        let scope =
            ActiveDiagnosticScope::new(&self.state.mod_data, &self.state.mod_data.active_profile);
        if self
            .status_state
            .unavailable_overview
            .entries
            .iter()
            .any(|location| scope.includes_unavailable(location))
        {
            OverviewRow::Unavailable.set_open(ctx, true);
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod diagnostic_mod_error_redesign_tests {
    use super::*;

    #[test]
    fn ue4ss_error_has_clean_name_and_short_description() {
        let (name, detail) = diagnostic_mod_error_parts(
            "mod \"Shield Transfer Indicators\": failed to integrate: This mod requires UE4SS and does not contain a PAK file. UE4SS mods are not supported by mintfixed.",
        );
        assert_eq!(name, Some("Shield Transfer Indicators"));
        assert_eq!(
            diagnostic_mod_error_description(ModErrorKind::UnsupportedUe4ss, detail),
            (
                "Unsupported mod type · UE4SS",
                "UE4SS mods cannot be installed through mintfixed."
            )
        );
    }

    #[test]
    fn unrelated_errors_keep_their_full_detail() {
        let error = "download failed: server unavailable";
        assert_eq!(diagnostic_mod_error_parts(error), (None, error));
        assert_eq!(
            diagnostic_mod_error_description(ModErrorKind::Other, error),
            ("Mod error", error)
        );
    }
}

#[cfg(test)]
mod overview_row_tests {
    use super::*;

    #[test]
    fn diagnostics_overview_rows_start_collapsed_each_session() {
        let ctx = egui::Context::default();
        for row in OverviewRow::ALL {
            assert!(!row.is_open(&ctx));
            row.set_open(&ctx, true);
            assert!(row.is_open(&ctx));
        }
        // A new context represents restarting the application.
        let restarted = egui::Context::default();
        for row in OverviewRow::ALL {
            assert!(!row.is_open(&restarted));
            assert!(row.is_open(&ctx));
            row.set_open(&ctx, false);
            assert!(!row.is_open(&ctx));
        }
    }

    #[test]
    fn diagnostics_overview_row_ids_are_distinct() {
        let ids = OverviewRow::ALL.map(OverviewRow::id);
        for (i, id) in ids.iter().enumerate() {
            assert!(!ids[..i].contains(id));
        }
    }
}

#[cfg(test)]
mod profile_scoped_diagnostics_tests {
    use super::*;

    #[test]
    fn profile_scoped_diagnostics_includes_only_its_saved_entries_and_groups() {
        let member = |id: &str, url: &str| {
            serde_json::json!({
                "id": id, "spec": {"url": url}, "required": false, "enabled": false
            })
        };
        let data: crate::state::ModData_v0_1_0 = serde_json::from_value(serde_json::json!({
            "active_profile": "A",
            "profiles": {
                "A": {"id": "profile-a", "mods": [member("a", "a.pak"),
                    {"id": "ref-a", "group_name": "shared", "enabled": false}]},
                "B": {"id": "profile-b", "mods": [member("b", "b.pak")]}
            },
            "groups": {
                "shared": {"id": "group-shared", "mods": [member("s", "shared.pak")]},
                "unused": {"id": "group-unused", "mods": [member("u", "unused.pak")]}
            }
        }))
        .unwrap();
        let all = ["a.pak", "b.pak", "shared.pak", "unused.pak"].map(str::to_owned);
        let a = ActiveDiagnosticScope::new(&data, "A");
        let b = ActiveDiagnosticScope::new(&data, "B");
        assert_eq!(
            a.filter_missing_paths(&all),
            vec!["a.pak".to_owned(), "shared.pak".to_owned()]
        );
        assert_eq!(b.filter_missing_paths(&all), vec!["b.pak".to_owned()]);
        let locations = unavailable_mods::entries(&data, |_| true, |spec| spec.url.clone());
        assert_eq!(
            locations
                .iter()
                .filter(|entry| a.includes_unavailable(entry))
                .count(),
            2
        );
        assert_eq!(
            locations
                .iter()
                .filter(|entry| b.includes_unavailable(entry))
                .count(),
            1
        );
        let location = |profile: Option<&str>, group: Option<&str>| DiagnosticModErrorLocation {
            profile: profile.map(str::to_owned),
            group: group.map(str::to_owned),
            mod_id: "test".into(),
            name: "test".into(),
            key: crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(
                "test.pak".to_owned(),
            )),
        };
        assert!(a.includes_location(&location(Some("A"), None)));
        assert!(!b.includes_location(&location(Some("A"), None)));
        assert!(a.includes_location(&location(None, Some("shared"))));
        assert!(!b.includes_location(&location(None, Some("shared"))));
        assert!(!a.includes_location(&location(None, Some("unused"))));
        assert!(
            !ActiveDiagnosticScope::new(&data, "missing")
                .includes_location(&location(Some("missing"), None))
        );
    }
}
