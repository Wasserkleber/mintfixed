// mintfixed-uniform-diagnostics-rows-v1
//! Live configuration findings and explicitly labelled installation/scan snapshots.
use super::*;
use crate::gui::app::state::ModErrorKind;
use std::sync::{Arc, OnceLock};

// mintfixed-stable-refresh-geometry-v1
// A periodic scan is not a new finding. While existing findings are visible,
// never insert a transient "Checking local files..." row above them.
// A genuinely failed scan still exposes its error instead of hiding it.
fn show_missing_scan_status(ui: &mut Ui, count: usize, checking: bool, scan_error: Option<&str>) {
    if let Some(error) = scan_error {
        ui.colored_label(ui.visuals().warn_fg_color, error);
    } else if count == 0 {
        ui.weak(if checking {
            "Checking local files..."
        } else {
            "No errors for enabled mods."
        });
    }
}

pub(super) struct MissingScan {
    checked: std::time::Instant,
    has_paths: bool,
    previous: Vec<String>,
    previous_completed: bool,
    profile: String,
    revision: u64,
    result: Arc<OnceLock<Result<Vec<String>, String>>>,
}

impl MissingScan {
    fn has_completed_snapshot(&self) -> bool {
        self.previous_completed || matches!(self.result.get(), Some(Ok(_)))
    }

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
// mintfixed-enabled-diagnostic-scope-v1
// The full scope remains available for scans, pruning and removal validation.
#[derive(Default)]
struct ActiveDiagnosticScope {
    profile: String,
    profile_id: Option<String>,
    groups: BTreeSet<String>,
    paths: BTreeSet<String>,
    only_enabled: bool,
    // Error rows refer to physical group members; unavailable rows refer to
    // exact profile occurrences (the same group can be attached more than once).
    members: BTreeSet<(Option<String>, String)>,
    occurrences: BTreeSet<(Option<String>, String)>,
}

impl ActiveDiagnosticScope {
    fn new(data: &crate::state::ModData_v0_1_0, profile: &str) -> Self {
        Self::with_disabled(data, profile, true)
    }

    fn with_disabled(
        data: &crate::state::ModData_v0_1_0,
        profile: &str,
        show_disabled: bool,
    ) -> Self {
        let mut scope = Self {
            profile: profile.to_owned(),
            only_enabled: !show_disabled,
            ..Default::default()
        };
        let Some(active) = data.profiles.get(profile) else {
            return scope;
        };
        scope.profile_id = Some(active.id.clone());
        for entry in &active.mods {
            match entry {
                ModOrGroup::Individual(member) if show_disabled || member.enabled => {
                    scope.paths.insert(member.spec.url.clone());
                    scope.members.insert((None, member.id.clone()));
                    scope.occurrences.insert((None, member.id.clone()));
                }
                ModOrGroup::Group {
                    id,
                    group_name,
                    enabled,
                    member_overrides,
                    ..
                } if show_disabled || *enabled => {
                    scope.groups.insert(group_name.clone());
                    if let Some(group) = data.groups.get(group_name) {
                        for member in &group.mods {
                            if show_disabled || member_overrides.enabled(member) {
                                scope.paths.insert(member.spec.url.clone());
                                scope
                                    .members
                                    .insert((Some(group_name.clone()), member.id.clone()));
                                scope
                                    .occurrences
                                    .insert((Some(id.clone()), member.id.clone()));
                            }
                        }
                    }
                }
                _ => {}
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
            && (!self.only_enabled
                || self
                    .members
                    .contains(&(location.group.clone(), location.mod_id.clone())))
    }

    fn includes_unavailable(&self, location: &unavailable_mods::Location) -> bool {
        self.profile_id
            .as_deref()
            .is_some_and(|id| location.belongs_to_profile(id))
            && (!self.only_enabled || location.belongs_to_occurrences(&self.occurrences))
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
    Dependencies,
    Conflicts,
    Fixes,
    Installation,
    ModErrors,
    Versions,
    Metadata,
}

impl OverviewRow {
    const ALL: [Self; 8] = [
        Self::ModErrors,
        Self::Unavailable,
        Self::Dependencies,
        Self::Versions,
        Self::Metadata,
        Self::Conflicts,
        Self::Fixes,
        Self::Installation,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::ModErrors => "Mod errors",
            Self::Unavailable => "Unavailable mods",

            Self::Dependencies => "Dependency warnings",
            Self::Versions => "Version conflicts",
            Self::Metadata => "mod.io metadata",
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

            Self::Metadata => {
                painter.circle_stroke(center, 5.5, stroke);
                line((0., -3.), (0., 0.));
                line((0., 0.), (2.5, 1.5));
            }
            Self::Versions => {
                path(&[(-5., -4.), (3., -4.), (3., 2.), (-5., 2.), (-5., -4.)]);
                path(&[(-3., 5.), (6., 5.), (6., -1.)]);
                line((-3., -1.), (1., -1.));
            }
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

// mintfixed-pak-fix-header-actions-v1
fn pak_fix_header_button(
    ui: &Ui,
    rect: egui::Rect,
    id: egui::Id,
    icon: egui::Image<'_>,
    enabled: bool,
    tooltip: &str,
) -> bool {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return false;
    }
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let visuals = ui.visuals();
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 3_u8, visuals.widgets.hovered.weak_bg_fill);
    }
    let color = if enabled && response.hovered() {
        visuals.text_color()
    } else if enabled {
        widget_style::secondary_text_color(visuals)
    } else {
        widget_style::blend(visuals.panel_fill, visuals.weak_text_color(), 55)
    };
    let size = rect.width().min(rect.height()).min(14.0);
    icon.tint(color).paint_at(
        ui,
        egui::Rect::from_center_size(rect.center(), egui::vec2(size, size)),
    );
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(tooltip).clicked() && enabled
}

// mintfixed-separate-version-warnings-v1
// Independent summary counts; unknown metadata must not look like a clean scan.
// mintfixed-compact-version-conflicts-v1
// mintfixed-enabled-version-errors-v1
fn version_conflict_status(errors: usize, pending: bool) -> (String, RowTone) {
    if errors > 0 {
        (
            format!("{errors} {}", if errors == 1 { "error" } else { "errors" }),
            RowTone::Error,
        )
    } else if pending {
        ("No known conflicts".to_owned(), RowTone::Info)
    } else {
        ("No conflicts".to_owned(), RowTone::Healthy)
    }
}

fn version_conflict_row(
    ui: &mut Ui,
    index: usize,
    conflict: &crate::mod_identity::VersionConflict,
    store: &crate::providers::ModStore,
    can_resolve: bool,
    selected: &mut Option<(u32, u32)>,
) {
    let height = widget_style::diagnostic_row_height(ui);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let painter = ui.painter().with_clip_rect(rect);
    let fill = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
    painter.rect_filled(rect, 0_u8, fill);
    debug_assert!(conflict.blocks_installation());
    let color = ui.visuals().error_fg_color;
    let label = format!("{} enabled versions", conflict.enabled_versions);
    let small = egui::TextStyle::Small.resolve(ui.style());
    let status = painter.layout_no_wrap(label, small.clone(), color);
    let left = (rect.left() + 5.0).min(rect.right());
    let button_width = (painter
        .layout_no_wrap(
            "Keep newest".to_owned(),
            small.clone(),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 10.0)
        .ceil();
    let button_right = (rect.right() - 3.0).max(left);
    let button_left =
        (button_right - button_width.min((rect.width() * 0.48 - 4.0).max(0.0))).max(left);
    let button_rect = egui::Rect::from_min_max(
        egui::pos2(button_left, rect.top()),
        egui::pos2(button_right, rect.bottom()),
    );
    let right = (button_left - 6.0).max(left);
    let status_left = right - status.size().x.min((right - left) * 0.55);
    conflict_text(
        &painter,
        egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2((status_left - 6.0).max(left), rect.bottom()),
        ),
        &conflict.name,
        egui::TextStyle::Body.resolve(ui.style()),
        widget_style::subheading_color(ui.visuals()),
    );
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            egui::pos2(status_left, rect.top()),
            egui::pos2(right, rect.bottom()),
        ))
        .galley(
            egui::pos2(status_left, rect.center().y - status.size().y * 0.5),
            status,
            color,
        );
    let id = ui.make_persistent_id(("version-conflict", conflict.mod_id));
    let hover_rect = egui::Rect::from_min_max(rect.min, egui::pos2(button_left, rect.bottom()));
    let response = ui.interact(hover_rect, id, egui::Sense::hover());
    let newest = store.cached_newest_modio_version(conflict.mod_id, conflict.files.keys().copied());
    if button_rect.width() > 0.0 {
        let mut action = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id.with("keep-newest"))
                .max_rect(button_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        action.set_clip_rect(action.clip_rect().intersect(button_rect));
        action.spacing_mut().item_spacing = egui::Vec2::ZERO;
        action.spacing_mut().interact_size = egui::vec2(0.0, height);
        action.spacing_mut().button_padding = egui::vec2(5.0, 0.0);
        action.visuals_mut().widgets.hovered.expansion = 0.0;
        action.visuals_mut().widgets.active.expansion = 0.0;
        if action
            .add_enabled(
                can_resolve && newest.is_some(),
                mint_text_button(egui::RichText::new("Keep newest").small())
                    .truncate()
                    .min_size(egui::vec2(button_rect.width(), height)),
            )
            .on_hover_text(
                "Disable older enabled versions in this profile. Keep the newest upload.",
            )
            .on_disabled_hover_text(if newest.is_none() {
                "Cannot determine the newest version from cached upload dates."
            } else {
                "A mod operation is in progress."
            })
            .clicked()
            && let Some(file) = newest
        {
            *selected = Some((conflict.mod_id, file));
        }
    }
    // Same delayed paint-only hover approach as the dependency rows. No Area
    // or popup hitbox can obscure the underlying row and trigger flicker.
    let ctx = ui.ctx();
    let hover_id = id.with("version-hover");
    let pass = ctx.cumulative_pass_nr();
    let delay = ctx.style().interaction.tooltip_delay.max(0.0);
    let (now, suppress) = ctx.input(|input| {
        (
            input.time,
            input.pointer.any_down() || input.time_since_last_scroll() < delay,
        )
    });
    if !response.hovered() || suppress {
        ctx.data_mut(|data| data.remove::<(f64, u64)>(hover_id));
        return;
    }
    let start = ctx.data_mut(|data| {
        let start = data
            .get_temp::<(f64, u64)>(hover_id)
            .filter(|(_, last_pass)| pass.saturating_sub(*last_pass) <= 1)
            .map_or(now, |(start, _)| start);
        data.insert_temp(hover_id, (start, pass));
        start
    });
    let remaining = delay - (now - start).max(0.0) as f32;
    if remaining > 0.0 {
        ctx.request_repaint_after_secs(remaining);
        return;
    }
    let rect = diagnostic_tooltip_column_anchor(
        rect,
        left,
        status_left,
        right,
        ui.input(|input| input.pointer.hover_pos()),
    );
    paint_version_conflict_tooltip(ui, id, rect, conflict, color, store);
}

fn version_tooltip_label(version: Option<&str>) -> String {
    match version.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("Version: {name}"),
        None => "Version name unavailable".to_owned(),
    }
}

#[cfg(test)]
#[test]
fn readable_version_tooltip_labels_do_not_fall_back_to_file_ids() {
    assert_eq!(version_tooltip_label(Some("1.8")), "Version: 1.8");
    assert_eq!(
        version_tooltip_label(Some("  ")),
        "Version name unavailable"
    );
    assert_eq!(version_tooltip_label(None), "Version name unavailable");
}

fn paint_version_conflict_tooltip(
    ui: &Ui,
    id: egui::Id,
    rect: egui::Rect,
    conflict: &crate::mod_identity::VersionConflict,
    color: Color32,
    store: &crate::providers::ModStore,
) {
    let ctx = ui.ctx();
    let screen = ctx.screen_rect().shrink(6.0);
    if screen.width() < 80.0 || screen.height() < 100.0 {
        return;
    }
    let width = screen.width().min(380.0);
    let padding = 8.0;
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            id.with("version-paint-only"),
        ))
        .with_clip_rect(screen);
    let visuals = ui.visuals();
    let heading = widget_style::section_heading_color(visuals);
    let muted = widget_style::secondary_text_color(visuals);
    let body = egui::TextStyle::Body.resolve(ui.style());

    let mut lines = Vec::new();
    let mut height = padding;
    let mut push =
        |label: String, font: egui::FontId, tint: Color32, gap: f32, stripe: Option<Color32>| {
            let inset = if stripe.is_some() { 5.0 } else { 0.0 };
            let galley = painter.layout(label, font, tint, width - 2.0 * (padding + inset));
            let h = galley.size().y + if stripe.is_some() { 4.0 } else { 0.0 };
            height += gap;
            lines.push((height, h, inset, galley, tint, stripe));
            height += h;
        };
    push(
        "Conflicting enabled versions".to_owned(),
        body.clone(),
        color,
        0.0,
        None,
    );
    push(conflict.name.clone(), body.clone(), heading, 3.0, None);

    push(
        "Disable all but one version before installing.".to_owned(),
        body.clone(),
        muted,
        5.0,
        None,
    );
    for (index, (file, places)) in conflict.files.iter().enumerate() {
        let stripe = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
        // mintfixed-readable-version-tooltip-v1
        let version = store.cached_modio_version_label(conflict.mod_id, *file);
        let title = version_tooltip_label(version.as_deref());
        push(
            format!("{title} · {}", places.join(", ")),
            body.clone(),
            heading,
            3.0,
            Some(stripe),
        );
    }
    let size = egui::vec2(width, (height + padding).min(screen.height()));
    let origin = dependency_tooltip_position(screen, rect, size);
    let bounds = egui::Rect::from_min_size(origin, size);
    let painter = painter.with_clip_rect(bounds);
    let [r, g, b, _] = visuals.panel_fill.to_array();
    painter.rect_filled(bounds, 5_u8, Color32::from_rgb(r, g, b));
    painter.rect_stroke(
        bounds,
        5_u8,
        egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Inside,
    );
    for (y, h, inset, galley, tint, stripe) in lines {
        let left = origin.x + padding;
        let top = origin.y + y;
        if let Some(fill) = stripe {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(left, top),
                    egui::vec2(width - 2.0 * padding, h),
                ),
                3_u8,
                fill,
            );
        }
        painter.galley(
            egui::pos2(left + inset, top + if stripe.is_some() { 2.0 } else { 0.0 }),
            galley,
            tint,
        );
    }
}

#[cfg(test)]
mod compact_version_conflict_tests {
    use super::*;

    #[test]
    fn compact_version_conflict_severity() {
        let mut conflict = crate::mod_identity::VersionConflict {
            mod_id: 123,
            name: "Example".into(),
            files: BTreeMap::new(),
            enabled_versions: 1,
        };
        assert!(!conflict.blocks_installation());
        assert_eq!(version_conflict_status(0, false).0, "No conflicts");
        assert!(matches!(
            version_conflict_status(0, false).1,
            RowTone::Healthy
        ));
        assert!(matches!(version_conflict_status(0, true).1, RowTone::Info));
        conflict.enabled_versions = 2;
        assert!(conflict.blocks_installation());
        assert!(matches!(
            version_conflict_status(1, false).1,
            RowTone::Error
        ));
        assert_eq!(version_conflict_status(2, false).0, "2 errors");
    }
}

fn diagnostic_warning_status(warnings: usize, metadata_incomplete: bool) -> (String, RowTone) {
    if warnings > 0 {
        (
            format!(
                "{warnings} {}",
                if warnings == 1 { "warning" } else { "warnings" }
            ),
            RowTone::Warning,
        )
    } else if metadata_incomplete {
        ("Metadata incomplete".to_owned(), RowTone::Info)
    } else {
        ("No cached warnings".to_owned(), RowTone::Healthy)
    }
}

// mintfixed-metadata-diagnostics-v1
fn unresolved_metadata_status(count: usize) -> (String, RowTone) {
    if count == 0 {
        ("No unresolved entries".to_owned(), RowTone::Healthy)
    } else {
        (format!("{count} awaiting metadata"), RowTone::Info)
    }
}

// ProfileIssues stores the original source with a location prefix. The source
// is more useful in the list than an internal index or a guessed mod name.
fn unresolved_metadata_url(entry: &str) -> &str {
    entry.rsplit_once(": ").map_or(entry, |(_, url)| url)
}

fn show_unresolved_metadata(ui: &mut Ui, pending: &[String]) {
    let (status, tone) = unresolved_metadata_status(pending.len());
    overview_row(ui, OverviewRow::Metadata, &status, tone, |ui| {
        widget_style::diagnostic_row_spacing(ui);
        if pending.is_empty() {
            ui.weak("No entries awaiting metadata.");
            return;
        }
        for (index, entry) in pending.iter().enumerate() {
            let url = unresolved_metadata_url(entry);
            ui.push_id(index, |ui| {
                mod_list_style::row_frame(ui, index, false, None, true, false).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(widget_style::diagnostic_row_height(ui));
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_buttons::compact_copy_url_button(ui)
                                .on_hover_text("Copy mod URL")
                                .clicked()
                            {
                                ui.ctx().copy_text(url.to_owned());
                                LastAction::queue_success(
                                    ui.ctx(),
                                    "Mod URL copied to clipboard".into(),
                                );
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(url).truncate()).on_hover_text(url);
                            });
                        });
                    });
                });
            });
        }
    });
}

#[cfg(test)]
mod unresolved_metadata_diagnostics_tests {
    use super::*;

    #[test]
    fn unresolved_metadata_diagnostics_has_independent_header_and_status() {
        let ctx = egui::Context::default();
        assert_ne!(OverviewRow::Metadata.id(), OverviewRow::Versions.id());
        assert_ne!(OverviewRow::Metadata.id(), OverviewRow::Dependencies.id());
        assert!(
            OverviewRow::ALL
                .iter()
                .any(|row| row.id() == OverviewRow::Metadata.id())
        );
        OverviewRow::Metadata.set_open(&ctx, true);
        assert!(!OverviewRow::Versions.is_open(&ctx));
        assert!(!OverviewRow::Dependencies.is_open(&ctx));
        assert_eq!(unresolved_metadata_status(0).0, "No unresolved entries");
        assert_eq!(unresolved_metadata_status(2).0, "2 awaiting metadata");
        assert!(matches!(unresolved_metadata_status(1).1, RowTone::Info));
    }

    #[test]
    fn unresolved_metadata_diagnostics_extracts_source_without_location() {
        let url = "https://mod.io/g/drg/m/example";
        assert_eq!(
            unresolved_metadata_url(&format!("Standalone #1: {url}")),
            url
        );
        assert_eq!(
            unresolved_metadata_url(&format!("Tools: HUD #2: {url}")),
            url
        );
        assert_eq!(unresolved_metadata_url(url), url);
    }
}

fn overview_row(
    ui: &mut Ui,
    row: OverviewRow,
    status: &str,
    tone: RowTone,
    body: impl FnOnce(&mut Ui),
) {
    overview_row_with_actions(ui, row, status, tone, None, body);
}

fn overview_row_with_actions(
    ui: &mut Ui,
    row: OverviewRow,
    status: &str,
    tone: RowTone,
    recheck_enabled: Option<bool>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let id = row.id();
    let mut open = row.is_open(ui.ctx());
    // Allocate one full-width interactive response; the body is a separate scope.
    let width = ui.available_width().max(0.0);
    let height = ui.spacing().interact_size.y.max(25.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    // Separate fixed hit targets for header actions; no overlapping toggle response.
    let mut click_rect = rect;
    if recheck_enabled.is_some() {
        click_rect.max.x -= 48.0_f32.min(rect.width());
    }
    let response = ui
        .interact(click_rect, id.with("header"), egui::Sense::click())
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
    let title_left = (rect.left() + 40.).min(click_rect.right());
    let right = (click_rect.right() - 8.).max(title_left);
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
    let mut recheck = false;
    if let Some(enabled) = recheck_enabled {
        let button_width = ((rect.right() - click_rect.right()) * 0.5).max(0.0);
        let browse_rect = egui::Rect::from_min_max(
            egui::pos2(click_rect.right(), rect.top()),
            egui::pos2(click_rect.right() + button_width, rect.bottom()),
        );
        let recheck_rect =
            egui::Rect::from_min_max(egui::pos2(browse_rect.right(), rect.top()), rect.max);
        if pak_fix_header_button(
            ui,
            browse_rect,
            id.with("browse-pak-fixes"),
            egui::Image::new(egui::include_image!(
                "../../../assets/icons/pak_fix_browse.svg"
            )),
            true,
            "Browse PAK fixes",
        ) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(
                "https://github.com/Elytras/drg-pakfixes",
            ));
        }
        recheck = pak_fix_header_button(
            ui,
            recheck_rect,
            id.with("recheck-pak-fixes"),
            egui::Image::new(egui::include_image!(
                "../../../assets/icons/pak_fix_recheck.svg"
            )),
            enabled,
            "Recheck local and upstream PAK fixes",
        );
    }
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
                top: if matches!(row, OverviewRow::Installation | OverviewRow::Conflicts) {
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
    recheck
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
    // mintfixed-compact-conflict-package-v1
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
        let previous_completed =
            self.diagnostics.missing.as_ref().is_some_and(|scan| {
                scan.current(&profile, revision) && scan.has_completed_snapshot()
            });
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
            previous_completed,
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
        let mut keep_cached_target = None;
        let focus_id = egui::Id::new("mintfixed-mod-error-focus");
        let pending_focus = ui
            .ctx()
            .data(|data| data.get_temp::<(ModSpecification, Instant)>(focus_id))
            .filter(|(_, since)| since.elapsed() < Duration::from_secs(30));
        let mut focus = pending_focus.as_ref().map(|(spec, _)| spec.clone());

        let mut remove_error_target = None;
        let mut show_lint = false;
        let mut rescan_conflicts = false;
        // mintfixed-hidden-diagnostics-scrollbar-v1
        // Keep wheel scrolling, but allocate no scrollbar or hover gutter.
        let mut painted_offset = 0.0;
        let scroll_output = egui::ScrollArea::vertical()
            .id_salt("diagnostics-overview")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .drag_to_scroll(false)
            .show_viewport(ui, |ui, viewport| {
                painted_offset = viewport.min.y;
            ui.spacing_mut().item_spacing.y = 3.0;
            let scope = ActiveDiagnosticScope::with_disabled(&self.state.mod_data, &profile, false);
            // mintfixed-merged-missing-errors-v1
            let missing = self.diagnostics.missing.as_ref().filter(|scan| scan.current(&profile, revision));
            let missing_paths = missing.filter(|scan| !matches!(scan.result.get(), Some(Err(_)))).map(|scan| scope.filter_missing_paths(scan.paths())).unwrap_or_default();
            let missing_scan_error = missing.and_then(|scan| scan.result.get()).and_then(|result| result.as_ref().err()).cloned();
            let checking_missing = missing.is_none_or(|scan| {
                scan.result.get().is_none() && !scan.has_completed_snapshot()
            });
            // mintfixed-diagnostics-hover-performance-v1
            // Resolve locations only when profile, metadata, or diagnostic keys change.
            // A mouse move must not repeatedly probe every local mod on disk.
            let lookup_keys: Vec<_> = self.status_state.problematic_errors()
                .map(|(key, _)| key)
                .chain(missing_paths.iter().map(|path| {
                    crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(path.clone()))
                }))
                .collect();
            let lookup_revision = (profile.clone(), revision, self.state.store.metadata_revision());
            let location_cache_id = egui::Id::new("mintfixed-diagnostics-error-locations-v1");
            let cached = ui.ctx().data(|data| data.get_temp::<Arc<DiagnosticLocationCache>>(location_cache_id));
            let location_cache = if let Some(cached) = cached.filter(|cached| {
                cached.revision == lookup_revision && cached.keys == lookup_keys
            }) {
                cached
            } else {
                let rows = lookup_keys.iter().map(|key| {
                    self.diagnostic_mod_error_locations_scoped(key, Some(&scope))
                }).collect();
                let cache = Arc::new(DiagnosticLocationCache {
                    revision: lookup_revision,
                    keys: lookup_keys,
                    rows,
                });
                ui.ctx().data_mut(|data| data.insert_temp(location_cache_id, Arc::clone(&cache)));
                cache
            };
            let find_locations = |key: &crate::gui::app::state::ProblematicModKey| {
                location_cache.keys.iter().position(|candidate| candidate == key)
                    .map(|index| location_cache.rows[index].clone()).unwrap_or_default()
            };
            let mut errors: Vec<_> = self.status_state.problematic_errors().filter_map(|(key, message)| {
                let locations = find_locations(&key);
                (!locations.is_empty()).then_some((key, message, locations))
            }).collect();
            // A live missing-file finding takes precedence over a recorded
            // error for the same exact local source. Other records stay intact.
            errors.retain(|(key, _, _)| !is_live_missing_source(key, &missing_paths));
            for path in &missing_paths {
                let key = crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(path.clone()));
                let mut locations = find_locations(&key);
                if locations.is_empty() {
                    continue;
                }
                for location in &mut locations {
                    location.name = std::path::Path::new(path).file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone());
                }
                errors.push((key, "Local mod file is missing or inaccessible.", locations));
            }
            let count = errors.len();
            let (error_status, error_tone) = if count > 0 {
                (format!("{count} {}", if count == 1 { "error" } else { "errors" }), RowTone::Error)
            } else if missing_scan_error.is_some() {
                ("File scan failed".to_owned(), RowTone::Warning)
            } else if checking_missing {
                ("Checking local files...".to_owned(), RowTone::Info)
            } else {
                ("No errors".to_owned(), RowTone::Healthy)
            };
            overview_row(ui, OverviewRow::ModErrors, &error_status, error_tone, |ui| {
                show_missing_scan_status(ui, errors.len(), checking_missing, missing_scan_error.as_deref());
                if errors.is_empty() {
                    return;
                }
                let mut visual_index = 0;
                for (key, message, locations) in &errors {
                    let message = *message;
                let (reported_name, detail) = diagnostic_mod_error_parts(message);
                let fallback = key.label();
                let name = locations.first().map(|location| location.name.as_str())
                    .or(reported_name).unwrap_or(&fallback);
                let (kind, explanation) = if is_live_missing_source(key, &missing_paths) {
                    ("Missing local file", "File not found or inaccessible.")
                } else {
                    diagnostic_mod_error_description(self.status_state.problematic_error_kind(key), detail)
                };
                // mintfixed-diagnostics-native-row-height-v1
                // Match the normal Mods/Bitfix control height, not just the text.
                widget_style::diagnostic_row_spacing(ui);
                mod_list_style::row_frame(ui, visual_index, false, None, true, false).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(widget_style::diagnostic_row_height(ui));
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
                                ui.ctx().copy_text(if is_live_missing_source(key, &missing_paths) {
                                    format!("{message}\n{}", key.label())
                                } else {
                                    message.to_owned()
                                });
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
                                // mintfixed-clean-mod-error-tooltips-v1
                                let tooltip = format!("{kind}\n{explanation}");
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
                    ui.set_min_height(widget_style::diagnostic_row_height(ui));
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
            let store = &self.state.store;
            let total = self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)).count();
            // Recheck downloaded archives at most once per second while Diagnostics is visible.
            // Metadata revisions invalidate the check after Update cache or an acknowledgement.
            if total > 0 {
                let check_id = egui::Id::new(("mintfixed-kept-cache-check", &profile));
                let revision = (revision, store.metadata_revision());
                let now = Instant::now();
                let previous = ui.ctx().data(|data| data.get_temp::<((u64, (u64, u64)), Instant)>(check_id));
                let refresh = previous.is_none_or(|(old, checked)| old != revision || now.duration_since(checked) >= Duration::from_secs(1));
                unavailable_mods::check_downloads(self.status_state.unavailable_overview.entries.iter_mut().filter(|location| scope.includes_unavailable(location)), refresh,
                    |spec| store.has_cached_modio_download(spec));
                if refresh {
                    ui.ctx().data_mut(|data| data.insert_temp(check_id, (revision, now)));
                }
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            let kept = self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)
                && unavailable_mods::keep_cached_version_hides_warning(store.is_kept_modio_version(&location.spec), location.is_cached())).count();
            let count = total - kept;
            let status = if kept == 0 {
                format!("{count} affected {}", if count == 1 { "entry" } else { "entries" })
            } else {
                format!("{count} affected · {kept} kept")
            };
            if std::mem::take(&mut self.diagnostics.focus_unavailable) {
                OverviewRow::Unavailable.set_open(ui.ctx(), true);
            }
            overview_row(ui, OverviewRow::Unavailable, &status,
                if count == 0 { RowTone::Healthy } else { RowTone::Warning }, |ui| {
                if total == 0 {
                    ui.weak("No unavailable enabled mods.");
                    return;
                }
                // mintfixed-unavailable-rows-v4

                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // mintfixed-diagnostics-native-row-height-v1
                    // Match the normal Mods/Bitfix control height, not just the text.
                    widget_style::diagnostic_row_spacing(ui);
                    for (index, location) in self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)).enumerate() {
                        let target = location.target.as_ref().and_then(|target| target.resolve(&self.state.mod_data));
                        // mintfixed-verified-unavailable-install-v1
                        let installed = !installing && self.install_state.installation_tracker
                            .is_verified_modio_file(store.cached_modio_file(&location.spec));
                        let acknowledged = store.is_kept_modio_version(&location.spec);
                        let kept = unavailable_mods::keep_cached_version_hides_warning(acknowledged, location.is_cached());
                        let availability = location.diagnostic_availability(installed);
                        let status = if kept {
                            if installed { "Using cached version — installed" } else { "Using cached version" }
                        } else { availability.label() };
                        let status_tone = if availability.is_healthy() {
                            RowTone::Healthy
                        } else if availability.is_missing() {
                            RowTone::Error
                        } else {
                            RowTone::Warning
                        };
                        let tooltip = format!("{}\n\n{status}", location.label);
                        mod_list_style::row_frame(ui, index, false, None, true, false).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                    ui.set_min_height(widget_style::diagnostic_row_height(ui));
                            ui.horizontal(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if acknowledged {
                                        if ui.add_enabled(!busy, mint_text_button("Restore warning"))
                                            .on_hover_text("Show unavailable warnings for this exact version again. The version remains pinned.")
                                            .clicked() {
                                            keep_cached_target = Some((location.clone(), false));
                                        }
                                    } else if location.is_cached() && ui.add_enabled(!busy && target.is_some(), mint_text_button("Keep cached version"))
                                        .on_hover_text("Pin this downloaded version and dismiss its warning. Shared group edits affect every profile using the group. The acknowledgement applies to this exact pinned version.")
                                        .clicked() {
                                        keep_cached_target = Some((location.clone(), true));
                                    }
                                    if ui.add_enabled(!busy && target.is_some(), mint_text_button("Show in Mods"))
                                        .on_disabled_hover_text("Entry is not in a current profile, or an operation is active.")
                                        .clicked()
                                    {
                                        show_target = target;
                                    }
                                    if icon_buttons::compact_copy_url_button(ui)
                                        .on_hover_text(format!("Copy mod URL\n{}", location.spec.url))
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(location.spec.url.clone());
                                        LastAction::queue_success(ui.ctx(), "Mod URL copied to clipboard".into());
                                    }
                                    let status_color = status_tone.color(ui.visuals());
                                    ui.add(egui::Label::new(egui::RichText::new(status).color(status_color)).truncate())
                                        .on_hover_text(status);
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        let name = egui::RichText::new(location.name.as_str())
                                            .color(widget_style::subheading_color(ui.visuals()));
                                        let response = ui.add(egui::Label::new(name).truncate())
                                            .on_hover_text(&tooltip);
                                        if focus.as_ref().is_some_and(|spec| spec == &location.spec) {
                                            response.scroll_to_me(Some(egui::Align::Center));
                                            focus = None;
                                        }
                                    });
                                });
                            });
                        });
                    }
                });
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
            let can_recheck_fixes = !self.diagnostics_busy();
            let recheck_fixes = overview_row_with_actions(
                ui, OverviewRow::Fixes, &fix_status,
                if has_fixes { RowTone::Info } else if fix_status == "Check failed" { RowTone::Warning } else { RowTone::Neutral }, Some(can_recheck_fixes), |ui| {
                    self.show_pak_fix_recommendations(ui, &profile);
                });
            if recheck_fixes {
                self.recheck_diagnostics_pak_fixes(ui, &profile);
            }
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
                            let height = widget_style::diagnostic_row_height(ui);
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
        // Redo only a pass with an invalid painted offset; do not double normal frames.
        if diagnostics_scroll_needs_relayout(
            painted_offset,
            scroll_output.content_size.y,
            scroll_output.inner_rect.height(),
        ) {
            ui.ctx()
                .request_discard("Diagnostics scroll bounds changed");
        }
        if focus.is_none() {
            ui.ctx()
                .data_mut(|data| data.remove::<(ModSpecification, Instant)>(focus_id));
        } else {
            // A worker normally requests repaint on completion; also bound the
            // lifetime of targets for errors which have since disappeared.
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        if let Some((location, keep)) = keep_cached_target {
            self.change_kept_cached_version(location, keep, ui.ctx());
        } else if let Some(location) = remove_error_target {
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
        let cache_id = egui::Id::new(("diagnostics-dependency-rows-v1", &data.id));
        let cached = ui.data(|d| {
            d.get_temp::<(DependencyWarningRevision, DependencyWarningSnapshot)>(cache_id)
        });
        let snapshot = if let Some((_, snapshot)) = cached.filter(|(key, _)| *key == revision) {
            snapshot
        } else {
            let store = &self.state.store;
            let mut grouped = BTreeMap::new();
            let mut affected = 0;
            let mut collect_member = |group: Option<&str>, member: &crate::state::ModConfig| {
                let missing = issues.missing_dependencies(group, &member.id);
                if missing.is_empty() {
                    return;
                }
                affected += 1;
                let name = store
                    .get_mod_info(&member.spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| member.spec.url.clone());
                record_dependency_warnings(&mut grouped, missing, &name);
            };
            for entry in &data.mods {
                match entry {
                    ModOrGroup::Individual(member) => collect_member(None, member),
                    ModOrGroup::Group { id, group_name, .. } => {
                        if let Some(group) = self.state.mod_data.groups.get(group_name) {
                            for member in &group.mods {
                                collect_member(Some(id), member);
                            }
                        }
                    }
                }
            }
            let rows = grouped
                .into_iter()
                .map(|(source, mut names)| {
                    names.sort_unstable();
                    let target = dependency_warning_target(&source);
                    let title = dependency_warning_title(store, &source);
                    DependencyWarningRow {
                        source,
                        target,
                        title,
                        affected: names.len(),
                        affected_names: names,
                    }
                })
                .collect::<Vec<_>>();
            let snapshot = Arc::new((affected, rows));
            ui.data_mut(|d| d.insert_temp(cache_id, (revision, snapshot.clone())));
            snapshot
        };
        let (affected, rows) = snapshot.as_ref();
        let (status, tone) = diagnostic_warning_status(*affected, false);
        let can_add = !self.diagnostics_busy()
            && self.resolve_state.pending_replacement_addition.is_none()
            && self.state.mod_data.active_profile == profile;
        let mut selected = None;
        overview_row(ui, OverviewRow::Dependencies, &status, tone, |ui| {
            widget_style::diagnostic_row_spacing(ui);
            for (index, row) in rows.iter().enumerate() {
                if dependency_warning_row(ui, index, row, can_add) {
                    selected = Some(row.target.clone());
                }
            }
            if rows.is_empty() {
                ui.weak("No missing dependencies found in cached metadata.");
            }
        });
        let (version_status, version_tone) =
            version_conflict_status(issues.version_conflicts.len(), !issues.pending.is_empty());
        let mut resolve_version = None;
        let can_resolve_version =
            !self.diagnostics_busy() && self.resolve_state.pending_replacement_addition.is_none();
        overview_row(
            ui,
            OverviewRow::Versions,
            &version_status,
            version_tone,
            |ui| {
                widget_style::diagnostic_row_spacing(ui);
                if issues.version_conflicts.is_empty() {
                    ui.weak("No known version conflicts.");
                }

                for (index, conflict) in issues.version_conflicts.iter().enumerate() {
                    version_conflict_row(
                        ui,
                        index,
                        conflict,
                        &self.state.store,
                        can_resolve_version,
                        &mut resolve_version,
                    );
                }
            },
        );
        show_unresolved_metadata(ui, &issues.pending);
        if let Some(target) = selected
            && !self.diagnostics_busy()
            && self.resolve_state.pending_replacement_addition.is_none()
            && self.state.mod_data.active_profile == profile
        {
            message::ResolveMods::send(self, ui.ctx(), vec![target], true);
        }
        if let Some((mod_id, newest)) = resolve_version {
            self.keep_newest_diagnostic_version(ui.ctx(), profile, mod_id, newest);
        }
    }
}

// mintfixed-compact-dependency-warnings-v1
struct DependencyWarningRow {
    source: ModSpecification,
    target: ModSpecification,
    title: String,
    affected: usize,
    affected_names: Vec<String>,
}

type DependencyWarningRevision = (u64, (u64, u64));
type DependencyWarningSnapshot = Arc<(usize, Vec<DependencyWarningRow>)>;

fn dependency_warning_target(source: &ModSpecification) -> ModSpecification {
    source.replacement_rule().map_or_else(
        || source.clone(),
        |rule| ModSpecification::new(rule.replacement.clone()),
    )
}

fn record_dependency_warnings(
    rows: &mut BTreeMap<ModSpecification, Vec<String>>,
    missing: &[ModSpecification],
    member_name: &str,
) {
    // One affected entry per dependency, even if metadata repeats that URL.
    for dep in missing.iter().collect::<BTreeSet<_>>() {
        rows.entry(dep.clone())
            .or_default()
            .push(member_name.to_owned());
    }
}

fn dependency_warning_title(
    store: &crate::providers::ModStore,
    source: &ModSpecification,
) -> String {
    if let Some(rule) = source.replacement_rule() {
        return format!(
            "{} (recommended: {})",
            rule.original_name, rule.replacement_name
        );
    }
    if let Some(info) = store.get_mod_info(source) {
        return info.name;
    }
    source
        .url
        .strip_prefix("https://mod.io/g/drg/m/")
        .and_then(|path| path.split(['#', '/']).next())
        .filter(|slug| !slug.is_empty())
        .map_or_else(|| source.url.clone(), |slug| slug.replace('-', " "))
}

// mintfixed-dependency-tooltip-paint-only-v1
// No Area, child Ui, or tooltip widget: an overlay must never participate in
// hit testing or trigger an egui sizing pass when it first appears.
// mintfixed-diagnostics-tooltip-column-anchor-v2
// Keep one hover timer per row. Only the overlay's anchor changes when the
// pointer crosses from the name to the trailing status. Do not create another
// widget, Area, or response: paint-only tooltips must not capture input.
fn diagnostic_tooltip_column_anchor(
    row: egui::Rect,
    name_left: f32,
    status_left: f32,
    status_right: f32,
    pointer: Option<egui::Pos2>,
) -> egui::Rect {
    let name_left = name_left.clamp(row.left(), row.right());
    let status_left = status_left.clamp(name_left, row.right());
    let status_right = status_right.clamp(status_left, row.right());
    let (left, right) = if pointer.is_some_and(|pos| pos.x >= status_left) {
        (status_left, status_right)
    } else {
        (name_left, status_left)
    };
    egui::Rect::from_min_max(egui::pos2(left, row.top()), egui::pos2(right, row.bottom()))
}

#[cfg(test)]
#[test]
fn diagnostics_tooltip_column_anchors() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
    let row = egui::Rect::from_min_max(egui::pos2(20.0, 150.0), egui::pos2(980.0, 170.0));
    let size = egui::vec2(380.0, 200.0);
    // Dependency status ends before its action button; version status ends
    // near the right edge. Both should anchor to their own status column.
    for (status_left, status_right) in [(770.0, 850.0), (850.0, 974.0)] {
        let name = diagnostic_tooltip_column_anchor(
            row,
            25.0,
            status_left,
            status_right,
            Some(egui::pos2(50.0, 160.0)),
        );
        assert_eq!(
            dependency_tooltip_position(screen, name, size),
            egui::pos2(25.0, 174.0)
        );
        let count = diagnostic_tooltip_column_anchor(
            row,
            25.0,
            status_left,
            status_right,
            Some(egui::pos2(status_left + 2.0, 160.0)),
        );
        assert_eq!(count.left(), status_left);
        assert_eq!(count.right(), status_right);
        let pos = dependency_tooltip_position(screen, count, size);
        assert!(pos.x > 500.0);
        assert!(screen.contains_rect(egui::Rect::from_min_size(pos, size)));
        assert_eq!(pos.y, 174.0);
        // Moving within the count itself must not move the tooltip.
        assert_eq!(
            count,
            diagnostic_tooltip_column_anchor(
                row,
                25.0,
                status_left,
                status_right,
                Some(egui::pos2(status_right - 1.0, 160.0))
            )
        );
        let low = count.translate(egui::vec2(0.0, 480.0));
        let pos = dependency_tooltip_position(screen, low, size);
        assert_eq!(pos.y, low.top() - 4.0 - size.y);
    }
}

fn dependency_tooltip_position(
    screen: egui::Rect,
    row: egui::Rect,
    size: egui::Vec2,
) -> egui::Pos2 {
    let x = row
        .left()
        .clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
    let y = if row.bottom() + 4.0 + size.y <= screen.bottom() {
        row.bottom() + 4.0
    } else if row.top() - 4.0 - size.y >= screen.top() {
        row.top() - 4.0 - size.y
    } else if screen.bottom() - row.bottom() >= row.top() - screen.top() {
        row.bottom() + 4.0
    } else {
        row.top() - 4.0 - size.y
    };
    egui::pos2(
        x,
        y.clamp(screen.top(), (screen.bottom() - size.y).max(screen.top())),
    )
}

fn paint_dependency_tooltip(ui: &Ui, id: egui::Id, rect: egui::Rect, row: &DependencyWarningRow) {
    let ctx = ui.ctx();
    let screen = ctx.screen_rect().shrink(6.0);
    if screen.width() < 80.0 || screen.height() < 100.0 {
        return;
    }
    let width = screen.width().min(380.0);
    let padding = 8.0;
    let inner_width = width - 2.0 * padding;
    // Unregistered paint layer: egui paints it above ordinary windows, but
    // there is no AreaState or WidgetRect to interfere with hover detection.
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            id.with("paint-only"),
        ))
        .with_clip_rect(screen);
    let visuals = ui.visuals();
    let heading = widget_style::section_heading_color(visuals);
    let muted = widget_style::secondary_text_color(visuals);
    let text = widget_style::body_text_color(visuals);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let mut lines = Vec::new();
    let mut height = padding;
    {
        let mut push = |label: String,
                        font: egui::FontId,
                        color: egui::Color32,
                        gap: f32,
                        stripe: Option<egui::Color32>| {
            let inset = if stripe.is_some() { 5.0 } else { 0.0 };
            let galley = painter.layout(label, font, color, inner_width - 2.0 * inset);
            height += gap;
            let row_height = galley.size().y + if stripe.is_some() { 2.0 } else { 0.0 };
            lines.push((height, row_height, inset, galley, color, stripe));
            height += row_height;
        };
        push(
            "Missing dependency".to_owned(),
            body.clone(),
            visuals.warn_fg_color,
            0.0,
            None,
        );
        push(row.source.url.clone(), small.clone(), muted, 2.0, None);
        if row.source != row.target {
            push(
                "Recommended replacement".to_owned(),
                body.clone(),
                heading,
                6.0,
                None,
            );
            push(row.target.url.clone(), small.clone(), muted, 2.0, None);
        }
        push(
            format!("Affected entries ({})", row.affected),
            body.clone(),
            heading,
            7.0,
            None,
        );
    }
    // Build the header first, then append only rows that fit the viewport.
    // A very large list must not force an oversized overlay over the app.
    let mut shown = 0;
    for (index, name) in row.affected_names.iter().enumerate() {
        let stripe = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
        let galley = painter.layout(name.clone(), body.clone(), text, inner_width - 10.0);
        let row_height = galley.size().y + 2.0;
        let footer_reserve = if index + 1 < row.affected_names.len() {
            small.size + 10.0
        } else {
            0.0
        };
        if height + 1.0 + row_height + padding + footer_reserve > screen.height() {
            break;
        }
        height += 1.0;
        lines.push((height, row_height, 5.0, galley, text, Some(stripe)));
        height += row_height;
        shown += 1;
    }
    if shown < row.affected_names.len() {
        let galley = painter.layout_no_wrap(
            format!(
                "+ {} more affected entries",
                row.affected_names.len() - shown
            ),
            small,
            muted,
        );
        height += 3.0;
        lines.push((height, galley.size().y, 0.0, galley.clone(), muted, None));
        height += galley.size().y;
    }
    let size = egui::vec2(width, (height + padding).min(screen.height()));
    let origin = dependency_tooltip_position(screen, rect, size);
    let bounds = egui::Rect::from_min_size(origin, size);
    let painter = painter.with_clip_rect(bounds);
    let [r, g, b, _] = visuals.panel_fill.to_array();
    painter.rect_filled(bounds, 5_u8, egui::Color32::from_rgb(r, g, b));
    painter.rect_stroke(
        bounds,
        5_u8,
        egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Inside,
    );
    for (y, row_height, inset, galley, color, stripe) in lines {
        let left = origin.x + padding;
        let top = origin.y + y;
        if let Some(fill) = stripe {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(left, top),
                    egui::vec2(inner_width, row_height),
                ),
                3_u8,
                fill,
            );
        }
        painter.galley(
            egui::pos2(left + inset, top + if stripe.is_some() { 1.0 } else { 0.0 }),
            galley,
            color,
        );
    }
}

fn stable_dependency_tooltip(
    ui: &Ui,
    id: egui::Id,
    rect: egui::Rect,
    row: &DependencyWarningRow,
    hovered: bool,
) {
    let ctx = ui.ctx();
    let hover_id = id.with("stable-tooltip-hover");
    let pass = ctx.cumulative_pass_nr();
    let delay = ctx.style().interaction.tooltip_delay.max(0.0);
    let (now, suppress) = ctx.input(|input| {
        (
            input.time,
            input.pointer.any_down() || input.time_since_last_scroll() < delay,
        )
    });
    if !hovered || suppress {
        ctx.data_mut(|data| data.remove::<(f64, u64)>(hover_id));
        return;
    }
    let start = ctx.data_mut(|data| {
        let start = data
            .get_temp::<(f64, u64)>(hover_id)
            .filter(|(_, last_pass)| pass.saturating_sub(*last_pass) <= 1)
            .map_or(now, |(start, _)| start);
        data.insert_temp(hover_id, (start, pass));
        start
    });
    let remaining = delay - (now - start).max(0.0) as f32;
    if remaining > 0.0 {
        ctx.request_repaint_after_secs(remaining);
        return;
    }
    paint_dependency_tooltip(ui, id, rect, row);
}

#[cfg(test)]
mod stable_dependency_hover_tests {
    use super::*;

    #[test]
    fn dependency_hover_anchor_fits_screen() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let high = egui::Rect::from_min_size(egui::pos2(20.0, 100.0), egui::vec2(300.0, 20.0));
        let low = high.translate(egui::vec2(0.0, 400.0));
        let size = egui::vec2(380.0, 200.0);
        assert_eq!(
            dependency_tooltip_position(screen, high, size),
            egui::pos2(20.0, 124.0)
        );
        assert_eq!(
            dependency_tooltip_position(screen, low, size),
            egui::pos2(20.0, 296.0)
        );
        let tall = egui::vec2(380.0, 580.0);
        let pos = dependency_tooltip_position(screen, high, tall);
        assert!(screen.contains_rect(egui::Rect::from_min_size(pos, tall)));
    }
}

fn dependency_warning_row(
    ui: &mut Ui,
    index: usize,
    row: &DependencyWarningRow,
    can_add: bool,
) -> bool {
    // mintfixed-compact-dependency-button-v1
    let height = widget_style::diagnostic_row_height(ui);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let fill = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0_u8, fill);
    let button_width = (painter
        .layout_no_wrap(
            "Add dependency".to_owned(),
            egui::TextStyle::Small.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 10.0)
        .ceil()
        .min((rect.width() * 0.48 - 4.0).max(0.0));
    let button_right = (rect.right() - 3.0).max(rect.left());
    let button_left = (button_right - button_width).max(rect.left());
    let button_rect = egui::Rect::from_min_max(
        egui::pos2(button_left, rect.top()),
        egui::pos2(button_right, rect.bottom()),
    );
    let left = (rect.left() + 5.0).min(button_left);
    let right = (button_left - 6.0).max(left);
    let status = format!("{} affected", row.affected);
    let font = egui::TextStyle::Small.resolve(ui.style());
    let warning = ui.visuals().warn_fg_color;
    let status_galley = painter.layout_no_wrap(status, font, warning);
    let status_left = right - status_galley.size().x.min((right - left) * 0.42);
    let name_right = (status_left - 6.0).max(left);
    conflict_text(
        &painter,
        egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(name_right, rect.bottom()),
        ),
        &row.title,
        egui::TextStyle::Body.resolve(ui.style()),
        widget_style::subheading_color(ui.visuals()),
    );
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            egui::pos2(status_left, rect.top()),
            egui::pos2(right, rect.bottom()),
        ))
        .galley(
            egui::pos2(status_left, rect.center().y - status_galley.size().y * 0.5),
            status_galley,
            warning,
        );
    let id = ui.make_persistent_id(("missing-dependency", &row.source.url));
    // One hover target for the name and affected count. Crossing between
    // them must not reset the tooltip or create a second tooltip area.
    let hover_rect = egui::Rect::from_min_max(rect.min, egui::pos2(button_left, rect.bottom()));
    let hovered = ui
        .interact(hover_rect, id.with("details"), egui::Sense::hover())
        .hovered();
    let tooltip_anchor = diagnostic_tooltip_column_anchor(
        rect,
        left,
        status_left,
        right,
        ui.input(|input| input.pointer.hover_pos()),
    );
    stable_dependency_tooltip(ui, id, tooltip_anchor, row, hovered);
    if button_rect.width() <= 0.0 {
        return false;
    }
    // A separate bounded child keeps the row geometry independent of hover state.
    let mut action = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("action"))
            .max_rect(button_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    action.set_clip_rect(action.clip_rect().intersect(button_rect));
    action.spacing_mut().item_spacing = egui::Vec2::ZERO;
    action.spacing_mut().interact_size = egui::vec2(0.0, height);
    action.spacing_mut().button_padding = egui::vec2(5.0, 0.0);
    action.visuals_mut().widgets.hovered.expansion = 0.0;
    action.visuals_mut().widgets.active.expansion = 0.0;
    action
        .add_enabled(
            can_add,
            mint_text_button(egui::RichText::new("Add dependency").small())
                .truncate()
                .min_size(egui::vec2(button_rect.width(), height)),
        )
        .on_hover_text(format!("Add or enable {}", row.target.url))
        .clicked()
}

#[cfg(test)]
mod compact_dependency_warning_tests {
    use super::*;

    #[test]
    fn dependency_warning_groups_repeated_requirements() {
        let dep = ModSpecification::new("https://mod.io/g/drg/m/mod-hub#1792770".into());
        let mut rows = BTreeMap::new();
        record_dependency_warnings(&mut rows, &[dep.clone(), dep.clone()], "First");
        record_dependency_warnings(&mut rows, std::slice::from_ref(&dep), "Second");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[&dep], vec!["First".to_owned(), "Second".to_owned()]);
    }

    #[test]
    fn dependency_warning_add_uses_recommended_replacement() {
        let hub = ModSpecification::new("https://mod.io/g/drg/m/mod-hub#1792770".into());
        assert_eq!(
            dependency_warning_target(&hub).url,
            "https://mod.io/g/drg/m/elytras-mod-manager"
        );
        let other = ModSpecification::new("https://mod.io/g/drg/m/other".into());
        assert_eq!(dependency_warning_target(&other), other);
    }
}

// A cache of physical locations for the currently displayed keys only.
// mintfixed-stable-diagnostics-expansion-v1
// egui 0.31 paints the content at the old offset, then clamps the offset
// against the new content size at the end of ScrollArea::show_viewport.
// A collapsed section must not present that intermediate, out-of-bounds frame.
fn diagnostics_scroll_needs_relayout(
    painted_offset: f32,
    content_height: f32,
    viewport_height: f32,
) -> bool {
    painted_offset > (content_height - viewport_height).max(0.0) + 0.5
}

struct DiagnosticLocationCache {
    revision: (String, u64, (u64, u64)),
    keys: Vec<crate::gui::app::state::ProblematicModKey>,
    rows: Vec<Vec<DiagnosticModErrorLocation>>,
}

fn diagnostic_key_may_match(
    key: &crate::gui::app::state::ProblematicModKey,
    spec: &ModSpecification,
) -> bool {
    use crate::gui::app::state::ProblematicModKey;
    match key {
        ProblematicModKey::Source(source) => source.url == spec.url,
        ProblematicModKey::Modio(_) | ProblematicModKey::ModioArchive(..) => {
            spec.url.starts_with("https://mod.io/g/drg/m/")
        }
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

// Compare exact source paths, never names or mod.io identities.
fn is_live_missing_source(
    key: &crate::gui::app::state::ProblematicModKey,
    paths: &[String],
) -> bool {
    match key {
        crate::gui::app::state::ProblematicModKey::Source(spec) => paths.contains(&spec.url),
        _ => false,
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
                if !diagnostic_key_may_match(key, &member.spec) {
                    return;
                }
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
        if let Some(scope) = scope {
            locations.retain(|location| scope.includes_location(location));
        }
        locations.sort_by(|a, b| {
            (&a.profile, &a.group, &a.mod_id).cmp(&(&b.profile, &b.group, &b.mod_id))
        });
        locations
    }

    // mintfixed-keep-cached-version-v1
    fn change_kept_cached_version(
        &mut self,
        location: unavailable_mods::Location,
        keep: bool,
        ctx: &egui::Context,
    ) {
        if self.diagnostics_busy() {
            return;
        }
        if !keep {
            self.status_state.last_action = Some(
                match self
                    .state
                    .store
                    .set_kept_modio_version(&location.spec, false)
                {
                    Ok(()) => LastAction::success(
                        "Unavailable warning restored (version remains pinned)".into(),
                    ),
                    Err(error) => LastAction::failure(error.to_string()),
                },
            );
            ctx.request_repaint();
            return;
        }
        let Some(pinned) = self.state.store.keep_cached_spec(&location.spec) else {
            self.status_state.last_action = Some(LastAction::failure(
                "The exact cached version is no longer available".into(),
            ));
            ctx.request_repaint();
            return;
        };
        // Save the profile first. A failed acknowledgement leaves a safe, explicit
        // pin with its warning intact; never claim it was kept if persistence failed.
        let before = self.state.mod_data.deref().deref().clone();
        if !unavailable_mods::pin_cached_target(&mut self.state.mod_data, &location, pinned.clone())
        {
            self.status_state.last_action = Some(LastAction::failure(
                "The mod entry changed; try again".into(),
            ));
            ctx.request_repaint();
            return;
        }
        if let Err(error) = self.state.mod_data.save() {
            *self.state.mod_data.deref_mut().deref_mut() = before;
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not pin cached version: {error}"
            )));
            ctx.request_repaint();
            return;
        }
        self.profile_issues.clear();
        self.status_state.last_action = Some(
            match self.state.store.set_kept_modio_version(&pinned, true) {
                Ok(()) => LastAction::success("Keeping cached version".into()),
                Err(error) => LastAction::failure(format!(
                    "Version pinned, but warning not dismissed: {error}"
                )),
            },
        );
        ctx.request_repaint();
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
        let still_missing = match &location.key {
            crate::gui::app::state::ProblematicModKey::Source(spec) => {
                missing_local_files::is_missing_local_path(&spec.url)
            }
            _ => false,
        };
        if (!still_missing
            && !self
                .status_state
                .problematic_errors()
                .any(|(key, _)| key == location.key))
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

    // mintfixed-version-warning-toolbar-v1
    pub(in crate::gui) fn open_version_warning_diagnostics(&mut self, ctx: &egui::Context) {
        self.open_diagnostics(super::Section::Overview);
        self.diagnostics.focus_unavailable = false;
        self.status_state.status_details = None;
        self.status_state.status_locations.clear();
        self.status_state.live_unavailable_details = false;
        focus_version_warning_section(ctx);
        ctx.request_repaint();
    }

    pub(in crate::gui) fn open_mod_error_diagnostics(
        &mut self,
        ctx: &egui::Context,
        section: super::BadgeDiagnostic,
    ) {
        self.open_diagnostics(super::Section::Overview);
        // A prior navigation request must not reopen an unrelated section.
        self.diagnostics.focus_unavailable = false;
        focus_badge_section(ctx, section);
        ctx.request_repaint();
    }
}

// Badge navigation is intentionally exclusive; ordinary overview clicks retain their behavior.
fn focus_badge_section(ctx: &egui::Context, section: super::BadgeDiagnostic) {
    let target = match section {
        super::BadgeDiagnostic::ModErrors => OverviewRow::ModErrors,
        super::BadgeDiagnostic::Missing => OverviewRow::ModErrors,
        super::BadgeDiagnostic::Unavailable => OverviewRow::Unavailable,
    };
    for row in OverviewRow::ALL {
        row.set_open(ctx, row.id() == target.id());
    }
}

#[cfg(test)]
mod diagnostic_mod_error_redesign_tests {
    use super::*;

    #[test]
    fn badge_diagnostics_opens_only_requested_section() {
        let ctx = egui::Context::default();
        for (section, expected) in [
            (
                super::super::BadgeDiagnostic::ModErrors,
                OverviewRow::ModErrors,
            ),
            (
                super::super::BadgeDiagnostic::Missing,
                OverviewRow::ModErrors,
            ),
            (
                super::super::BadgeDiagnostic::Unavailable,
                OverviewRow::Unavailable,
            ),
        ] {
            for row in OverviewRow::ALL {
                row.set_open(&ctx, true);
            }
            focus_badge_section(&ctx, section);
            for row in OverviewRow::ALL {
                assert_eq!(row.is_open(&ctx), row.id() == expected.id());
            }
        }
    }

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

#[cfg(test)]
mod disabled_diagnostics_tests {
    use super::*;

    fn fixture() -> crate::state::ModData_v0_1_0 {
        let member = |id: &str, url: &str, enabled: bool| serde_json::json!({"id": id, "spec": {"url": url}, "required": false, "enabled": enabled});
        let group = |id: &str, enabled: bool| serde_json::json!({"id": id, "group_name": "shared", "enabled": enabled});
        serde_json::from_value(serde_json::json!({
            "active_profile": "A",
            "profiles": {
                "A": {"id": "profile-a", "mods": [member("a", "same.pak", true), member("b", "same.pak", false), member("c", "disabled.pak", false), group("off", false), group("on", true)]},
                "B": {"id": "profile-b", "mods": [group("other", false)]}
            },
            "groups": {"shared": {"id": "shared-id", "mods": [member("s", "shared.pak", true), member("d", "group-disabled.pak", false)]}}
        })).unwrap()
    }

    fn error_location(group: Option<&str>, id: &str) -> DiagnosticModErrorLocation {
        DiagnosticModErrorLocation {
            profile: group.is_none().then(|| "A".to_owned()),
            group: group.map(str::to_owned),
            mod_id: id.to_owned(),
            name: id.to_owned(),
            key: crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(
                "same.pak".to_owned(),
            )),
        }
    }

    #[test]
    fn disabled_diagnostics_filters_physical_entries_and_missing_paths() {
        let data = fixture();
        let scope = ActiveDiagnosticScope::with_disabled(&data, "A", false);
        assert!(scope.includes_location(&error_location(None, "a")));
        assert!(!scope.includes_location(&error_location(None, "b")));
        assert!(scope.includes_location(&error_location(Some("shared"), "s")));
        assert!(!scope.includes_location(&error_location(Some("shared"), "d")));
        let paths = [
            "same.pak",
            "disabled.pak",
            "shared.pak",
            "group-disabled.pak",
        ]
        .map(str::to_owned);
        assert_eq!(
            scope.filter_missing_paths(&paths),
            vec!["same.pak", "shared.pak"]
        );
        let all = ActiveDiagnosticScope::with_disabled(&data, "A", true);
        assert!(all.includes_location(&error_location(None, "b")));
        assert!(all.includes_location(&error_location(Some("shared"), "d")));
        assert_eq!(all.filter_missing_paths(&paths), paths.to_vec());
    }

    #[test]
    fn disabled_diagnostics_unavailable_counts_use_exact_occurrences() {
        let data = fixture();
        let locations = unavailable_mods::entries(&data, |_| true, |spec| spec.url.clone());
        let scope = ActiveDiagnosticScope::with_disabled(&data, "A", false);
        let visible: Vec<_> = locations
            .iter()
            .filter(|location| scope.includes_unavailable(location))
            .collect();
        assert_eq!(visible.len(), 2);
        assert!(
            visible
                .iter()
                .any(|location| location.spec.url == "same.pak")
        );
        assert!(visible.iter().any(|location| {
            location
                .target
                .as_ref()
                .unwrap()
                .resolve(&data)
                .unwrap()
                .group_entry_id
                .as_deref()
                == Some("on")
        }));
        let all = ActiveDiagnosticScope::with_disabled(&data, "A", true);
        assert_eq!(
            locations
                .iter()
                .filter(|location| all.includes_unavailable(location))
                .count(),
            7
        );
        let disabled_profile = ActiveDiagnosticScope::with_disabled(&data, "B", false);
        assert!(
            !locations
                .iter()
                .any(|location| disabled_profile.includes_unavailable(location))
        );
    }

    #[test]
    fn disabled_diagnostics_respects_overrides_and_reenable() {
        let mut data = fixture();
        let group = data.groups.get_mut("shared").unwrap();
        let profile = data.profiles.get_mut("A").unwrap();
        let ModOrGroup::Group {
            member_overrides, ..
        } = &mut profile.mods[4]
        else {
            panic!("expected group")
        };
        member_overrides.set(&mut group.mods[0], false);
        member_overrides.set(&mut group.mods[1], true);
        let ModOrGroup::Individual(member) = &mut profile.mods[2] else {
            panic!("expected mod")
        };
        member.enabled = true;
        let scope = ActiveDiagnosticScope::with_disabled(&data, "A", false);
        assert!(!scope.includes_location(&error_location(Some("shared"), "s")));
        assert!(scope.includes_location(&error_location(Some("shared"), "d")));
        assert!(scope.includes_location(&error_location(None, "c")));
        let locations = unavailable_mods::entries(&data, |_| true, |spec| spec.url.clone());
        assert_eq!(
            locations
                .iter()
                .filter(|location| scope.includes_unavailable(location))
                .count(),
            3
        );
    }
}

#[cfg(test)]
mod merged_missing_errors_tests {
    use super::*;
    use crate::gui::app::state::ProblematicModKey;

    #[test]
    fn merged_missing_errors_match_exact_source_and_clear_when_restored() {
        let missing = ProblematicModKey::Source(ModSpecification::new("mods/a.pak".into()));
        let other = ProblematicModKey::Source(ModSpecification::new("other/a.pak".into()));
        let paths = vec!["mods/a.pak".to_owned()];
        assert!(is_live_missing_source(&missing, &paths));
        assert!(!is_live_missing_source(&other, &paths));
        assert!(!is_live_missing_source(
            &ProblematicModKey::Modio(1),
            &paths
        ));
        assert!(!is_live_missing_source(&missing, &[]));
    }

    #[test]
    fn merged_missing_errors_badge_opens_mod_errors_only() {
        let ctx = egui::Context::default();
        for row in OverviewRow::ALL {
            row.set_open(&ctx, true);
        }
        focus_badge_section(&ctx, super::super::BadgeDiagnostic::Missing);
        for row in OverviewRow::ALL {
            assert_eq!(row.is_open(&ctx), row.id() == OverviewRow::ModErrors.id());
        }
    }
}

#[cfg(test)]
mod diagnostics_hover_performance_tests {
    use super::*;
    use crate::gui::app::state::ProblematicModKey;

    #[test]
    fn diagnostics_hover_performance_skips_unrelated_local_sources() {
        let spec = |url: &str| ModSpecification::new(url.to_owned());
        let key = ProblematicModKey::Source(spec("mods/a.pak"));
        assert!(diagnostic_key_may_match(&key, &spec("mods/a.pak")));
        assert!(!diagnostic_key_may_match(&key, &spec("mods/b.pak")));
        for key in [
            ProblematicModKey::Modio(42),
            ProblematicModKey::ModioArchive(42, 7),
        ] {
            assert!(!diagnostic_key_may_match(&key, &spec("mods/a.pak")));
            assert!(diagnostic_key_may_match(
                &key,
                &spec("https://mod.io/g/drg/m/example#42/7")
            ));
        }
    }
}

#[cfg(test)]
mod diagnostics_expansion_tests {
    use super::*;

    #[test]
    fn diagnostics_expansion_relayouts_only_out_of_bounds_offsets() {
        assert!(diagnostics_scroll_needs_relayout(150.0, 400.0, 400.0));
        assert!(diagnostics_scroll_needs_relayout(150.0, 500.0, 400.0));
        assert!(!diagnostics_scroll_needs_relayout(100.0, 500.0, 400.0));
        assert!(!diagnostics_scroll_needs_relayout(100.0, 800.0, 400.0));
        assert!(!diagnostics_scroll_needs_relayout(0.0, 200.0, 400.0));
        assert!(!diagnostics_scroll_needs_relayout(0.25, 200.0, 400.0));
    }
}

#[cfg(test)]
mod separate_version_warning_tests {
    use super::*;

    #[test]
    fn separate_version_warnings_have_independent_expansion_state() {
        let ctx = egui::Context::default();
        let deps = OverviewRow::Dependencies;
        let versions = OverviewRow::Versions;
        assert_ne!(deps.id(), versions.id());
        assert!(OverviewRow::ALL.iter().any(|row| row.id() == versions.id()));
        assert!(!deps.is_open(&ctx));
        assert!(!versions.is_open(&ctx));
        deps.set_open(&ctx, true);
        assert!(!versions.is_open(&ctx));
        versions.set_open(&ctx, true);
        deps.set_open(&ctx, false);
        assert!(versions.is_open(&ctx));
    }

    #[test]
    fn separate_version_warnings_status_counts_and_incomplete_metadata() {
        assert_eq!(diagnostic_warning_status(17, false).0, "17 warnings");
        assert_eq!(diagnostic_warning_status(1, false).0, "1 warning");
        assert_eq!(diagnostic_warning_status(0, true).0, "Metadata incomplete");
        assert!(matches!(
            diagnostic_warning_status(0, true).1,
            RowTone::Info
        ));
        assert!(matches!(
            diagnostic_warning_status(0, false).1,
            RowTone::Healthy
        ));
        assert!(matches!(
            diagnostic_warning_status(1, true).1,
            RowTone::Warning
        ));
    }
}

fn focus_version_warning_section(ctx: &egui::Context) {
    for row in OverviewRow::ALL {
        row.set_open(ctx, row.id() == OverviewRow::Versions.id());
    }
}

#[cfg(test)]
mod version_warning_toolbar_navigation_tests {
    use super::*;

    #[test]
    fn version_warning_toolbar_opens_only_versions() {
        let ctx = egui::Context::default();
        for row in OverviewRow::ALL {
            row.set_open(&ctx, true);
        }
        focus_version_warning_section(&ctx);
        for row in OverviewRow::ALL {
            assert_eq!(row.is_open(&ctx), row.id() == OverviewRow::Versions.id());
        }
    }
}

#[cfg(test)]
mod diagnostics_refresh_geometry_tests {
    use super::*;

    fn next_row_position(count: usize, checking: bool) -> f32 {
        let ctx = egui::Context::default();
        let mut y = 0.0;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show_missing_scan_status(ui, count, checking, None);
                for _ in 0..count {
                    ui.label("Recorded error");
                }
                y = ui.next_widget_position().y;
            });
        });
        y
    }

    #[test]
    fn diagnostics_refresh_geometry_does_not_move_following_headers() {
        for count in [0, 1, 3, 15] {
            assert_eq!(
                next_row_position(count, true),
                next_row_position(count, false)
            );
        }
    }

    #[test]
    fn diagnostics_refresh_geometry_retains_completed_empty_snapshot() {
        let mut scan = MissingScan {
            checked: std::time::Instant::now(),
            has_paths: true,
            previous: Vec::new(),
            previous_completed: false,
            profile: "test".into(),
            revision: 1,
            result: Arc::new(OnceLock::new()),
        };
        assert!(!scan.has_completed_snapshot());
        assert!(scan.result.set(Ok(Vec::new())).is_ok());
        assert!(scan.has_completed_snapshot());
        scan.previous_completed = scan.has_completed_snapshot();
        scan.result = Arc::new(OnceLock::new());
        assert!(scan.has_completed_snapshot());
        assert!(scan.paths().is_empty());
    }
}

// mintfixed-keep-newest-version-v1
impl App {
    fn keep_newest_diagnostic_version(
        &mut self,
        ctx: &egui::Context,
        profile: &str,
        mod_id: u32,
        newest: u32,
    ) {
        if self.diagnostics_busy()
            || self.resolve_state.pending_replacement_addition.is_some()
            || self.state.mod_data.active_profile != profile
        {
            return;
        }
        // Re-evaluate the exact enabled entries and upload dates on click.
        let issues = crate::mod_identity::ProfileIssues::collect(
            &self.state.mod_data,
            profile,
            &self.state.store,
        );
        let Some(conflict) = issues
            .version_conflicts
            .iter()
            .find(|conflict| conflict.mod_id == mod_id)
        else {
            return;
        };
        if self
            .state
            .store
            .cached_newest_modio_version(mod_id, conflict.files.keys().copied())
            != Some(newest)
        {
            return;
        }
        let before = self.state.mod_data.deref().deref().clone();
        let store = &self.state.store;
        let changed = crate::mod_identity::disable_older_version_entries(
            self.state.mod_data.deref_mut().deref_mut(),
            profile,
            conflict,
            newest,
            |spec| store.cached_modio_file(spec),
        );
        if changed == 0 {
            return;
        }
        match self.state.mod_data.save() {
            Ok(()) => {
                self.profile_issues.remove(profile);
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Disabled {changed} older {} of {}",
                    if changed == 1 { "entry" } else { "entries" },
                    conflict.name,
                )));
            }
            Err(error) => {
                *self.state.mod_data.deref_mut().deref_mut() = before;
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save version conflict resolution: {error}"
                )));
            }
        }
        ctx.request_repaint();
    }
}
