//! Live configuration findings and explicitly labelled installation/scan snapshots.
use super::*;
use crate::gui::app::state::{ModErrorKind, invalid_pak_path_messages};
use std::sync::{Arc, OnceLock};

mod findings;
mod installed_conflicts;
use installed_conflicts::{conflict_row_surface, show_conflict_groups};

fn unavailable_section_tone(count: usize, missing_download: bool) -> RowTone {
    if count == 0 {
        RowTone::Healthy
    } else if missing_download {
        RowTone::Error
    } else {
        RowTone::Warning
    }
}

// A periodic scan is not a new finding. Keep the existing rows stable while
// refreshing, but expose a genuinely failed scan.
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
        Self::with_filter(data, profile, show_disabled, |_| true)
    }

    fn with_filter(
        data: &crate::state::ModData_v0_1_0,
        profile: &str,
        show_disabled: bool,
        eligible: impl Fn(&ModSpecification) -> bool,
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
                ModOrGroup::Individual(member)
                    if (show_disabled || member.enabled) && eligible(&member.spec) =>
                {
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
                            if (show_disabled || member_overrides.enabled(member))
                                && eligible(&member.spec)
                            {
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
    Updates,
}

impl OverviewRow {
    const ALL: [Self; 9] = [
        Self::ModErrors,
        Self::Unavailable,
        Self::Dependencies,
        Self::Versions,
        Self::Metadata,
        Self::Conflicts,
        Self::Fixes,
        Self::Installation,
        Self::Updates,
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
            Self::Updates => "Available updates",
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
        let stroke = egui::Stroke::new(1.2_f32, color);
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

            Self::Updates => {
                line((0., 5.), (0., -5.));
                path(&[(-4., -1.), (0., -5.), (4., -1.)]);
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

use widget_style::RowTone;

fn pak_fix_header_button(
    ui: &Ui,
    rect: egui::Rect,
    id: egui::Id,
    icon: egui::Image<'_>,
    enabled: bool,
    filled: bool,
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
    // Same resting look as the copy-URL buttons: a visible fill and a full-strength
    // glyph before hover. A caller-painted highlight (cache update) replaces the fill.
    let fill = if enabled && (response.hovered() || response.has_focus()) {
        Some(visuals.widgets.hovered.weak_bg_fill)
    } else if !filled {
        None
    } else if enabled {
        Some(icon_buttons::idle_fill(visuals))
    } else {
        Some(widget_style::blend(
            visuals.panel_fill,
            icon_buttons::idle_fill(visuals),
            50,
        ))
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect.shrink(1.0), 3_u8, fill);
    }
    let color = if enabled && response.hovered() {
        visuals.strong_text_color()
    } else if enabled {
        visuals.text_color()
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

fn overview_row(
    ui: &mut Ui,
    row: OverviewRow,
    status: &str,
    tone: RowTone,
    body: impl FnOnce(&mut Ui),
) {
    overview_row_with_actions(ui, row, status, tone, None, false, body);
}

fn overview_row_with_actions(
    ui: &mut Ui,
    row: OverviewRow,
    status: &str,
    tone: RowTone,
    recheck_enabled: Option<bool>,
    highlight_cache_update: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let id = row.id();
    let mut open = row.is_open(ui.ctx());
    // Separate fixed hit targets for header actions; no overlapping toggle response.
    let trailing = match (recheck_enabled, row) {
        (None, _) => 0.0,
        (Some(_), OverviewRow::Updates) => 24.0,
        (Some(_), _) => 48.0,
    };
    let header = widget_style::overview_header(
        ui,
        id,
        widget_style::OverviewHeaderStyle {
            title: row.title(),
            status,
            color: tone.color(ui.visuals()),
            accent: None,
            stripe: row as usize,
            trailing,
        },
        &mut open,
        |_, painter, center, color| row.icon(painter, center, color),
    );
    if header.toggled {
        row.set_open(ui.ctx(), open);
    }
    let (rect, click_rect) = (header.rect, header.click_rect);
    let mut recheck = false;
    if let Some(enabled) = recheck_enabled {
        if matches!(row, OverviewRow::Updates) {
            let button_rect =
                egui::Rect::from_min_max(egui::pos2(click_rect.right(), rect.top()), rect.max);
            let highlighted = highlight_cache_update && enabled && ui.is_enabled();
            if highlighted {
                let accent = mod_list_style::swatch_color(Some("green"), ui.visuals().dark_mode);
                ui.painter().rect_filled(
                    button_rect.shrink(1.0),
                    3_u8,
                    widget_style::blend(ui.visuals().panel_fill, accent, 25),
                );
                ui.painter().rect_stroke(
                    button_rect.shrink(1.0),
                    3_u8,
                    egui::Stroke::new(1.0_f32, accent),
                    egui::StrokeKind::Inside,
                );
            }
            recheck = pak_fix_header_button(
                ui,
                button_rect,
                id.with("update-cache"),
                egui::Image::new(egui::include_image!(
                    "../../../assets/icons/pak_fix_recheck.svg"
                )),
                enabled && ui.is_enabled(),
                !highlighted,
                if enabled {
                    "Check cached mods for updates."
                } else {
                    "Wait for the current operation to finish or configure the DRG path in Settings."
                },
            );
        } else {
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
                true,
                "Recheck local and upstream PAK fixes",
            );
        }
    }
    if open {
        let top = if matches!(row, OverviewRow::Installation | OverviewRow::Conflicts) {
            0
        } else {
            4
        };
        widget_style::overview_body(ui, id, top, None, body);
    }
    recheck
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
        let mut update_cache_requested = false;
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
                // The scope copies every enabled entry's identifiers; rebuild it only when the
                // saved data or the component switches change, not on every frame.
                let scope_key = (
                    profile.clone(),
                    revision,
                    self.state.config.native_mods_enabled,
                    self.state.config.bitfix_enabled,
                );
                let scope_id = egui::Id::new("mintfixed-diagnostics-active-scope");
                let scope = match ui.ctx().data(|data| {
                    data.get_temp::<(Arc<(String, u64, bool, bool)>, Arc<ActiveDiagnosticScope>)>(
                        scope_id,
                    )
                }) {
                    Some((key, scope)) if *key == scope_key => scope,
                    _ => {
                        let scope = Arc::new(ActiveDiagnosticScope::with_filter(
                            &self.state.mod_data,
                            &profile,
                            false,
                            |spec| self.eligible_install_spec(spec),
                        ));
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                scope_id,
                                (Arc::new(scope_key.clone()), Arc::clone(&scope)),
                            )
                        });
                        scope
                    }
                };
                self.diagnostics_mod_errors_row(
                    ui,
                    &scope,
                    &profile,
                    revision,
                    busy,
                    &mut focus,
                    &mut remove_error_target,
                );
                update_cache_requested = self.diagnostics_updates_row(ui, busy);
                self.diagnostics_unavailable_row(
                    ui,
                    &scope,
                    &profile,
                    revision,
                    installing,
                    busy,
                    &mut focus,
                    &mut keep_cached_target,
                    &mut show_target,
                );

                self.show_diagnostics_dependencies(ui, &profile);
                let (lint, rescan) = self.diagnostics_conflicts_row(ui, installing, busy);
                show_lint |= lint;
                rescan_conflicts |= rescan;
                let overridden = self.overridden_pak_fixes(&profile);
                let (fix_status, has_fixes) = self.refresh_diagnostics_pak_fixes(ui, &profile);
                let can_recheck_fixes = !self.diagnostics_busy();
                let tone = if !overridden.is_empty() || fix_status == "Check failed" {
                    RowTone::Warning
                } else if has_fixes {
                    RowTone::Info
                } else {
                    RowTone::Neutral
                };
                // A fix that does nothing outranks new recommendations in the summary.
                let fix_status = match overridden.len() {
                    0 => fix_status,
                    1 => "1 fix overridden by its mod".to_owned(),
                    count => format!("{count} fixes overridden by their mods"),
                };
                let mut repair = None;
                let recheck_fixes = overview_row_with_actions(
                    ui,
                    OverviewRow::Fixes,
                    &fix_status,
                    tone,
                    Some(can_recheck_fixes),
                    false,
                    |ui| {
                        repair = show_overridden_pak_fixes(ui, &overridden, busy);
                        self.show_pak_fix_recommendations(ui, &profile);
                    },
                );
                if let Some(fix) = repair {
                    self.repair_pak_fix_priority(&profile, &fix);
                }
                if recheck_fixes {
                    self.recheck_diagnostics_pak_fixes(ui, &profile);
                }
                self.diagnostics_installation_row(ui);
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
        } else if update_cache_requested {
            self.start_update_cache(ui.ctx());
        }
    }

    /// Enabled PAK fixes of this profile that lose to the mod they patch.
    fn overridden_pak_fixes(
        &mut self,
        profile: &str,
    ) -> Vec<crate::mod_identity::OverriddenPakFix> {
        if !self.state.mod_data.profiles.contains_key(profile) {
            return Vec::new();
        }
        self.refresh_profile_issues(profile);
        self.profile_issues[profile].1.overridden_pak_fixes.clone()
    }

    fn repair_pak_fix_priority(
        &mut self,
        profile: &str,
        fix: &crate::mod_identity::OverriddenPakFix,
    ) {
        let before = self.state.mod_data.snapshot();
        if !crate::mod_identity::repair_pak_fix_priority(&mut self.state.mod_data, profile, fix) {
            return;
        }
        self.status_state.last_action = Some(match self.state.mod_data.save_or_restore(before) {
            Ok(()) => {
                self.profile_issues.remove(profile);
                LastAction::success(format!(
                    "{} now loads ahead of {}",
                    fix.fix_name, fix.mod_name
                ))
            }
            Err(error) => LastAction::failure(format!("Could not save fix priority: {error}")),
        });
    }

    /// The Mod errors row: recorded errors and missing local files of enabled mods.
    #[allow(clippy::too_many_arguments)]
    fn diagnostics_mod_errors_row(
        &mut self,
        ui: &mut Ui,
        scope: &ActiveDiagnosticScope,
        profile: &str,
        revision: u64,
        busy: bool,
        focus: &mut Option<ModSpecification>,
        remove_error_target: &mut Option<DiagnosticModErrorLocation>,
    ) {
        let missing = self
            .diagnostics
            .missing
            .as_ref()
            .filter(|scan| scan.current(profile, revision));
        let missing_paths = missing
            .filter(|scan| !matches!(scan.result.get(), Some(Err(_))))
            .map(|scan| scope.filter_missing_paths(scan.paths()))
            .unwrap_or_default();
        let missing_scan_error = missing
            .and_then(|scan| scan.result.get())
            .and_then(|result| result.as_ref().err())
            .cloned();
        let checking_missing = missing
            .is_none_or(|scan| scan.result.get().is_none() && !scan.has_completed_snapshot());
        // Resolve locations only when profile, metadata, or diagnostic keys change.
        // A mouse move must not repeatedly probe every local mod on disk.
        let lookup_keys: Vec<_> = self
            .status_state
            .problematic_errors()
            .map(|(key, _)| key)
            .chain(missing_paths.iter().map(|path| {
                crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(
                    path.clone(),
                ))
            }))
            .collect();
        let lookup_revision = (
            profile.to_owned(),
            revision,
            self.state.store.metadata_revision(),
            self.state.config.native_mods_enabled,
            self.state.config.bitfix_enabled,
        );
        let location_cache_id = egui::Id::new("mintfixed-diagnostics-error-locations-v1");
        let cached = ui
            .ctx()
            .data(|data| data.get_temp::<Arc<DiagnosticLocationCache>>(location_cache_id));
        let location_cache = if let Some(cached) =
            cached.filter(|cached| cached.revision == lookup_revision && cached.keys == lookup_keys)
        {
            cached
        } else {
            let rows = lookup_keys
                .iter()
                .map(|key| self.diagnostic_mod_error_locations_scoped(key, Some(scope)))
                .collect();
            let cache = Arc::new(DiagnosticLocationCache {
                revision: lookup_revision,
                keys: lookup_keys,
                rows,
            });
            ui.ctx()
                .data_mut(|data| data.insert_temp(location_cache_id, Arc::clone(&cache)));
            cache
        };
        let find_locations = |key: &crate::gui::app::state::ProblematicModKey| {
            location_cache
                .keys
                .iter()
                .position(|candidate| candidate == key)
                .map(|index| location_cache.rows[index].clone())
                .unwrap_or_default()
        };
        let mut errors: Vec<_> = self
            .status_state
            .problematic_errors()
            .filter_map(|(key, message)| {
                let locations = find_locations(&key);
                (!locations.is_empty()).then_some((key, message, locations))
            })
            .collect();
        // A live missing-file finding takes precedence over a recorded
        // error for the same exact local source. Other records stay intact.
        errors.retain(|(key, _, _)| !is_live_missing_source(key, &missing_paths));
        for path in &missing_paths {
            let key = crate::gui::app::state::ProblematicModKey::Source(ModSpecification::new(
                path.clone(),
            ));
            let mut locations = find_locations(&key);
            if locations.is_empty() {
                continue;
            }
            for location in &mut locations {
                location.name = std::path::Path::new(path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
            }
            errors.push((key, "Local mod file is missing or inaccessible.", locations));
        }
        let count = errors.len();
        let (error_status, error_tone) = if count > 0 {
            (
                format!("{count} {}", if count == 1 { "error" } else { "errors" }),
                RowTone::Error,
            )
        } else if missing_scan_error.is_some() {
            ("File scan failed".to_owned(), RowTone::Warning)
        } else if checking_missing {
            ("Checking local files...".to_owned(), RowTone::Info)
        } else {
            ("No errors".to_owned(), RowTone::Healthy)
        };
        overview_row(
            ui,
            OverviewRow::ModErrors,
            &error_status,
            error_tone,
            |ui| {
                show_missing_scan_status(
                    ui,
                    errors.len(),
                    checking_missing,
                    missing_scan_error.as_deref(),
                );
                if errors.is_empty() {
                    return;
                }
                let mut visual_index = 0;
                for (key, message, locations) in &errors {
                    let message = *message;
                    let (reported_name, detail) = diagnostic_mod_error_parts(message);
                    let fallback = key.label();
                    let name = locations
                        .first()
                        .map(|location| location.name.as_str())
                        .or(reported_name)
                        .unwrap_or(&fallback);
                    let (kind, explanation) = if is_live_missing_source(key, &missing_paths) {
                        ("Missing local file", "File not found or inaccessible.")
                    } else {
                        diagnostic_mod_error_description(
                            self.status_state.problematic_error_kind(key),
                            detail,
                        )
                    };
                    // Match the normal Mods/Bitfix control height, not just the text.
                    widget_style::diagnostic_row_spacing(ui);
                    mod_list_style::row_frame(ui, visual_index, false, None, true, false).show(
                        ui,
                        |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.set_min_height(widget_style::diagnostic_row_height(ui));
                            ui.horizontal(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if locations.len() == 1 {
                                        let location = &locations[0];
                                        ui.add_enabled_ui(
                                            !busy && self.pending_group_mod_removal.is_none(),
                                            |ui| {
                                                if icon_buttons::compact_delete_button(ui)
                                                    .on_hover_text(location.remove_tooltip())
                                                    .clicked()
                                                {
                                                    *remove_error_target = Some(location.clone());
                                                }
                                            },
                                        );
                                    }
                                    if icon_buttons::compact_copy_url_button(ui)
                                        .on_hover_text("Copy error")
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(
                                            if is_live_missing_source(key, &missing_paths) {
                                                format!("{message}\n{}", key.label())
                                            } else {
                                                message.to_owned()
                                            },
                                        );
                                        LastAction::queue_success(
                                            ui.ctx(),
                                            "Error copied to clipboard".into(),
                                        );
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        let font_id = egui::TextStyle::Body.resolve(ui.style());
                                        let mut job = egui::text::LayoutJob::default();
                                        for (part, color) in [
                                            (name, widget_style::subheading_color(ui.visuals())),
                                            (
                                                "  ·  ",
                                                widget_style::secondary_text_color(ui.visuals()),
                                            ),
                                            (kind, ui.visuals().error_fg_color),
                                            (
                                                "  ·  ",
                                                widget_style::secondary_text_color(ui.visuals()),
                                            ),
                                            (
                                                explanation,
                                                widget_style::secondary_text_color(ui.visuals()),
                                            ),
                                        ] {
                                            job.append(
                                                part,
                                                0.0,
                                                egui::TextFormat {
                                                    font_id: font_id.clone(),
                                                    color,
                                                    ..Default::default()
                                                },
                                            );
                                        }
                                        let response = ui.add(egui::Label::new(job).truncate());
                                        if focus.as_ref().is_some_and(|spec| {
                                            let info = self.state.store.get_mod_info(spec);
                                            key.matches(spec, info.as_ref())
                                        }) {
                                            response.scroll_to_me(Some(egui::Align::Center));
                                            *focus = None;
                                        }
                                    });
                                });
                            });
                        },
                    );
                    visual_index += 1;
                    if locations.len() > 1 {
                        for location in locations {
                            mod_list_style::row_frame(ui, visual_index, false, None, true, false)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.set_min_height(widget_style::diagnostic_row_height(ui));
                                    ui.horizontal(|ui| {
                                        ui.label(location.label());
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.add_enabled_ui(
                                                    !busy
                                                        && self.pending_group_mod_removal.is_none(),
                                                    |ui| {
                                                        if icon_buttons::compact_delete_button(ui)
                                                            .on_hover_text(
                                                                location.remove_tooltip(),
                                                            )
                                                            .clicked()
                                                        {
                                                            *remove_error_target =
                                                                Some(location.clone());
                                                        }
                                                    },
                                                );
                                            },
                                        );
                                    });
                                });
                            visual_index += 1;
                        }
                    }
                }
            },
        );
    }

    /// The Updates row: mods with a newer version than the cached one. Returns whether
    /// Update cache was clicked.
    fn diagnostics_updates_row(&mut self, ui: &mut Ui, busy: bool) -> bool {
        let mut unique = std::collections::BTreeMap::new();
        for (spec, update) in &self.mod_updates.visible {
            unique.entry(update.mod_id).or_insert((spec, update));
        }
        let mut updates: Vec<_> = unique.into_values().collect();
        updates.sort_by_key(|(_, update)| update.latest.name.to_lowercase());
        let update_focus_id = egui::Id::new("mintfixed-mod-update-focus");
        let update_focus = ui
            .ctx()
            .data_mut(|data| data.get_temp::<String>(update_focus_id));
        let focus_mod_id = update_focus
            .as_ref()
            .and_then(|spec| self.mod_updates.visible.get(spec))
            .map(|update| update.mod_id);
        let status = if updates.is_empty() {
            self.mod_updates
                .overview_status(self.active_profile_id().as_deref())
                .to_owned()
        } else {
            format!(
                "{} mod{}",
                updates.len(),
                if updates.len() == 1 { "" } else { "s" }
            )
        };
        let tone = if updates.is_empty() && status != "No known updates" {
            RowTone::Neutral
        } else {
            RowTone::Healthy
        };
        overview_row_with_actions(
            ui,
            OverviewRow::Updates,
            &status,
            tone,
            Some(!busy && self.state.config.drg_pak_path.is_some()),
            !updates.is_empty(),
            |ui| {
                if updates.is_empty() {
                    ui.weak("No updates available");
                    return;
                }
                for (index, (_, update)) in updates.into_iter().enumerate() {
                    let row = mod_list_style::row_frame(ui, index, false, None, true, false).show(
                        ui,
                        |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.set_min_height(widget_style::diagnostic_row_height(ui));
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(&update.latest.name).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(update.latest_label())
                                            .color(RowTone::Healthy.color(ui.visuals())),
                                    );
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(12.0, 12.0),
                                        egui::Sense::hover(),
                                    );
                                    let stroke = egui::Stroke::new(
                                        1.2_f32,
                                        widget_style::secondary_text_color(ui.visuals()),
                                    );
                                    widget_style::paint_version_arrow(ui.painter(), rect, stroke);
                                    ui.label(
                                        RichText::new(update.installed_label())
                                            .color(widget_style::subheading_color(ui.visuals())),
                                    );
                                });
                            });
                        },
                    );
                    if focus_mod_id == Some(update.mod_id) {
                        row.response.scroll_to_me(Some(Align::Center));
                        ui.ctx()
                            .data_mut(|data| data.remove::<String>(update_focus_id));
                    }
                }
            },
        )
    }

    /// The Unavailable row: enabled mods mod.io no longer serves, cached or not.
    #[allow(clippy::too_many_arguments)]
    fn diagnostics_unavailable_row(
        &mut self,
        ui: &mut Ui,
        scope: &ActiveDiagnosticScope,
        profile: &str,
        revision: u64,
        installing: bool,
        busy: bool,
        focus: &mut Option<ModSpecification>,
        keep_cached_target: &mut Option<(unavailable_mods::Location, bool)>,
        show_target: &mut Option<unavailable_mods::ResolvedTarget>,
    ) {
        let store = &self.state.store;
        let total = self
            .status_state
            .unavailable_overview
            .entries
            .iter()
            .filter(|location| scope.includes_unavailable(location))
            .count();
        // Recheck downloaded archives at most once per second while Diagnostics is visible.
        // Metadata revisions invalidate the check after Update cache or an acknowledgement.
        if total > 0 {
            let check_id = egui::Id::new(("mintfixed-kept-cache-check", &profile));
            let revision = (revision, store.metadata_revision());
            let now = Instant::now();
            let previous = ui
                .ctx()
                .data(|data| data.get_temp::<((u64, (u64, u64)), Instant)>(check_id));
            let refresh = previous.is_none_or(|(old, checked)| {
                old != revision || now.duration_since(checked) >= Duration::from_secs(1)
            });
            unavailable_mods::check_downloads(
                self.status_state
                    .unavailable_overview
                    .entries
                    .iter_mut()
                    .filter(|location| scope.includes_unavailable(location)),
                refresh,
                |spec| store.has_cached_modio_download(spec),
            );
            if refresh {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(check_id, (revision, now)));
            }
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        let kept = self
            .status_state
            .unavailable_overview
            .entries
            .iter()
            .filter(|location| {
                scope.includes_unavailable(location)
                    && unavailable_mods::keep_cached_version_hides_warning(
                        store.is_kept_modio_version(&location.spec),
                        location.is_cached(),
                    )
            })
            .count();
        let count = total - kept;
        let missing_download = self
            .status_state
            .unavailable_overview
            .entries
            .iter()
            .any(|location| scope.includes_unavailable(location) && !location.is_cached());
        let status = if kept == 0 {
            format!(
                "{count} affected {}",
                if count == 1 { "entry" } else { "entries" }
            )
        } else {
            format!("{count} affected · {kept} kept")
        };
        if std::mem::take(&mut self.diagnostics.focus_unavailable) {
            OverviewRow::Unavailable.set_open(ui.ctx(), true);
        }
        overview_row(
            ui,
            OverviewRow::Unavailable,
            &status,
            unavailable_section_tone(count, missing_download),
            |ui| {
                if total == 0 {
                    ui.weak("No unavailable enabled mods.");
                    return;
                }

                ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // Match the normal Mods/Bitfix control height, not just the text.
                widget_style::diagnostic_row_spacing(ui);
                for (index, location) in self.status_state.unavailable_overview.entries.iter().filter(|location| scope.includes_unavailable(location)).enumerate() {
                    let target = location.target.as_ref().and_then(|target| target.resolve(&self.state.mod_data));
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
                                        *keep_cached_target = Some((location.clone(), false));
                                    }
                                } else if location.is_cached() && ui.add_enabled(!busy && target.is_some(), mint_text_button("Keep cached version"))
                                    .on_hover_text("Pin this downloaded version and dismiss its warning. Shared group edits affect every profile using the group. The acknowledgement applies to this exact pinned version.")
                                    .clicked() {
                                    *keep_cached_target = Some((location.clone(), true));
                                }
                                if ui.add_enabled(!busy && target.is_some(), mint_text_button("Show in Mods"))
                                    .on_disabled_hover_text("Entry is not in a current profile, or an operation is active.")
                                    .clicked()
                                {
                                    *show_target = target;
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
                                        *focus = None;
                                    }
                                });
                            });
                        });
                    });
                }
            });
            },
        );
    }

    /// The asset conflicts row. Returns whether Lint or Rescan conflicts was clicked.
    fn diagnostics_conflicts_row(
        &mut self,
        ui: &mut Ui,
        installing: bool,
        busy: bool,
    ) -> (bool, bool) {
        let mut show_lint = false;
        let mut rescan_conflicts = false;
        let saved = self
            .diagnostics
            .conflict_lookup
            .as_ref()
            .and_then(|lookup| lookup.result.clone());
        let report = saved
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|result| result.as_deref());
        // A PAK fix overriding the mod it patches is intended, not a conflict.
        let (real, fixes) = report.map_or((0, 0), |report| {
            report.groups.iter().fold((0, 0), |(real, fixes), group| {
                if group.pak_fix {
                    (real, fixes + group.items.len())
                } else {
                    (real + group.items.len(), fixes)
                }
            })
        });
        let status = if self.state.config.drg_pak_path.is_none() {
            "Game path not set".to_owned()
        } else if installing {
            "Installing…".to_owned()
        } else {
            match &saved {
                Some(Ok(Some(_))) => conflict_label(Some(real)),
                Some(Ok(None)) => "Not scanned".to_owned(),
                Some(Err(_)) => "Report unavailable".to_owned(),
                None => "Checking…".to_owned(),
            }
        };
        let tone = match &saved {
            Some(Ok(Some(_))) if real > 0 => RowTone::Warning,
            Some(Ok(Some(_))) => RowTone::Healthy,
            Some(Err(_)) => RowTone::Warning,
            None if self.state.config.drg_pak_path.is_some() => RowTone::Info,
            _ => RowTone::Neutral,
        };
        overview_row(ui, OverviewRow::Conflicts, &status, tone, |ui| {
            if let Some(report) = report {
                show_conflict_groups(ui, report.groups.iter().filter(|group| !group.pak_fix));
                if fixes > 0 {
                    ui.add_space(4.0);
                    ui.weak("Expected: PAK fixes overriding the mod they fix");
                    show_conflict_groups(ui, report.groups.iter().filter(|group| group.pak_fix));
                }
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
        (show_lint, rescan_conflicts)
    }

    /// The Installation row: what the next Install would change.
    fn diagnostics_installation_row(&mut self, ui: &mut Ui) {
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
            use crate::state::installation_state::{ChangeTone, PENDING_GROUPS, PendingChange};
            if self.state.config.drg_pak_path.is_none() {
                ui.weak("Configure the DRG path in Settings.");
            } else if self.install_state.integrate_rid.is_some() {
                ui.weak("Verification resumes after installation completes.");
            } else if self.diagnostics.pending_installation {
                let tracker = &self.install_state.installation_tracker;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let mut visible_group_index = 0;
                    for group in PENDING_GROUPS {
                        // Merge by exact source identity, not display name. Unidentified
                        // changes stay separate; repeated events keep their multiplicity.
                        let mut rows: Vec<Vec<&PendingChange>> = Vec::new();
                        let mut by_source = std::collections::HashMap::<&str, usize>::new();
                        for change in tracker
                            .diagnostic_changes()
                            .filter(|change| change.group == group)
                        {
                            if let Some(source) = change.specification.as_deref() {
                                if let Some(&index) = by_source.get(source) {
                                    rows[index].push(change);
                                    continue;
                                }
                                by_source.insert(source, rows.len());
                            }
                            rows.push(vec![change]);
                        }
                        if rows.is_empty() {
                            continue;
                        }
                        let title = if group == "Installation files and verification" {
                            "Installation"
                        } else {
                            group
                        };
                        let id = egui::Id::new(("mintfixed-installation-diagnostic-group", group));
                        let height = widget_style::diagnostic_row_height(ui);
                        let (response, open) =
                            conflict_row_surface(ui, id, visible_group_index, height);
                        visible_group_index += 1;
                        let rect = response.rect;
                        let visuals = ui.visuals();
                        let painter = ui.painter().with_clip_rect(rect);
                        let y = rect.center().y;
                        let count = rows.len();
                        let count_text =
                            format!("{count} {}", if count == 1 { "item" } else { "items" });
                        let count_galley = painter.layout_no_wrap(
                            count_text,
                            egui::TextStyle::Small.resolve(ui.style()),
                            widget_style::secondary_text_color(visuals),
                        );
                        let title_left = (rect.left() + 22.0).min(rect.right());
                        let right = (rect.right() - 8.0).max(title_left);
                        let count_width = count_galley.size().x.min((right - title_left) * 0.4);
                        let count_left = right - count_width;
                        let title_right = (count_left - 6.0).max(title_left);
                        painter
                            .with_clip_rect(egui::Rect::from_min_max(
                                egui::pos2(title_left, rect.top()),
                                egui::pos2(title_right, rect.bottom()),
                            ))
                            .text(
                                egui::pos2(title_left, y),
                                egui::Align2::LEFT_CENTER,
                                title,
                                egui::TextStyle::Body.resolve(ui.style()),
                                widget_style::section_heading_color(visuals),
                            );
                        painter
                            .with_clip_rect(egui::Rect::from_min_max(
                                egui::pos2(count_left, rect.top()),
                                egui::pos2(right, rect.bottom()),
                            ))
                            .galley(
                                egui::pos2(count_left, y - count_galley.size().y * 0.5),
                                count_galley,
                                widget_style::secondary_text_color(visuals),
                            );
                        if !open {
                            continue;
                        }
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
                                    s if s.starts_with("Resolved version changed")
                                        || s.starts_with("Mintfixed version:") =>
                                    {
                                        "Version changed"
                                    }
                                    s if s.starts_with("Relative load order:") => "Order changed",
                                    s if s.starts_with("Installed file missing or unreadable:") => {
                                        "Missing"
                                    }
                                    s if s.starts_with("Unexpected installed file:") => {
                                        "Unexpected"
                                    }
                                    s if s.starts_with("Installed file changed:") => "File changed",
                                    "No verified installation record"
                                    | "Installation verification failed"
                                    | "Invalid profile references"
                                    | "Could not save installation verification state"
                                    | "A selected mod or installation file could not be verified"
                                    | "An installed component is missing or unreadable" => {
                                        "Check required"
                                    }
                                    _ => "Changed",
                                }
                            };
                            let name = if let Some(source) = &first.specification {
                                let spec = crate::providers::ModSpecification::new(source.clone());
                                self.state
                                    .store
                                    .get_mod_info(&spec)
                                    .map(|info| info.name)
                                    .unwrap_or_else(|| {
                                        if source.contains("://") {
                                            source.clone()
                                        } else {
                                            source
                                                .rsplit(['/', '\\'])
                                                .next()
                                                .unwrap_or(source)
                                                .to_owned()
                                        }
                                    })
                            } else {
                                match description {
                                    "Disabled -> Enabled" | "Enabled -> Disabled" => {
                                        title.to_owned()
                                    }
                                    "Mintfixed build changed" => "Mintfixed build".to_owned(),
                                    "DRG game PAK changed" => "DRG game PAK".to_owned(),
                                    s if s.starts_with("Mintfixed version:") => {
                                        "Mintfixed version".to_owned()
                                    }
                                    s if s.starts_with("DRG installation:") => {
                                        "DRG installation".to_owned()
                                    }
                                    s => s
                                        .strip_prefix("Installed file missing or unreadable: ")
                                        .or_else(|| s.strip_prefix("Unexpected installed file: "))
                                        .or_else(|| s.strip_prefix("Installed file changed: "))
                                        .unwrap_or(s)
                                        .to_owned(),
                                }
                            };
                            let mut hover = changes
                                .iter()
                                .map(|change| change.description.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            if let Some(source) = &first.specification {
                                hover.push('\n');
                                hover.push_str(source);
                            }
                            let mut actions: Vec<(&str, ChangeTone, usize)> = Vec::new();
                            for change in &changes {
                                let action = action_for(&change.description);
                                if let Some((_, _, count)) =
                                    actions.iter_mut().find(|(label, tone, _)| {
                                        *label == action && *tone == change.tone
                                    })
                                {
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
                                    ChangeTone::Removed => widget_style::blend(
                                        RowTone::Error.color(ui.visuals()),
                                        neutral,
                                        50,
                                    ),
                                    ChangeTone::Modified => widget_style::blend(
                                        RowTone::Warning.color(ui.visuals()),
                                        neutral,
                                        25,
                                    ),
                                };
                                if i > 0 {
                                    status_job.append(
                                        " · ",
                                        0.0,
                                        egui::TextFormat {
                                            font_id: font_id.clone(),
                                            color: neutral,
                                            ..Default::default()
                                        },
                                    );
                                }
                                let label = if *count > 1 {
                                    format!("{action} ({count})")
                                } else {
                                    (*action).to_owned()
                                };
                                status_job.append(
                                    &label,
                                    0.0,
                                    egui::TextFormat {
                                        font_id: font_id.clone(),
                                        color,
                                        ..Default::default()
                                    },
                                );
                            }
                            let width = ui.available_width().max(0.0);
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(width, height),
                                egui::Sense::hover(),
                            );
                            let fill =
                                mod_list_style::row_frame(ui, index, false, None, true, false).fill;
                            let painter = ui.painter().with_clip_rect(rect);
                            painter.rect_filled(rect, 0_u8, fill);
                            let status_galley = painter.layout_job(status_job);
                            let left = (rect.left() + 22.0).min(rect.right());
                            let right = (rect.right() - 6.0).max(left);
                            let status_width = status_galley.size().x.min((right - left) * 0.55);
                            let status_left = right - status_width;
                            let name_right = (status_left - 8.0).max(left);
                            conflict_text(
                                &painter,
                                egui::Rect::from_min_max(
                                    egui::pos2(left, rect.top()),
                                    egui::pos2(name_right, rect.bottom()),
                                ),
                                &name,
                                font_id,
                                widget_style::subheading_color(ui.visuals()),
                            );
                            painter
                                .with_clip_rect(egui::Rect::from_min_max(
                                    egui::pos2(status_left, rect.top()),
                                    egui::pos2(right, rect.bottom()),
                                ))
                                .galley(
                                    egui::pos2(
                                        status_left,
                                        rect.center().y - status_galley.size().y * 0.5,
                                    ),
                                    status_galley,
                                    neutral,
                                );
                            response.on_hover_text(&hover);
                        }
                    }
                });
            } else {
                ui.weak("No pending changes to display.");
            }
        });
    }
}

// A cache of physical locations for the currently displayed keys only.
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
    revision: (String, u64, (u64, u64), bool, bool),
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
        ModErrorKind::Pak => (
            "PAK error",
            invalid_pak_path_messages(detail).map_or(detail, |(_, full)| full),
        ),
        ModErrorKind::PakInspection => ("Asset inspection incomplete", detail),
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
                    Err(error) => {
                        tracing::error!(
                            "Could not restore unavailable warning for {}: {error}",
                            location.spec.url
                        );
                        LastAction::failure(error.to_string())
                    }
                },
            );
            ctx.request_repaint();
            return;
        }
        let Some(pinned) = self.state.store.keep_cached_spec(&location.spec) else {
            tracing::warn!(
                "Cannot keep cached version for {}: exact cached file or metadata is unavailable",
                location.spec.url
            );
            self.status_state.last_action = Some(LastAction::failure(
                "The exact cached version is no longer available".into(),
            ));
            ctx.request_repaint();
            return;
        };
        // Save the profile first. A failed acknowledgement leaves a safe, explicit
        // pin with its warning intact; never claim it was kept if persistence failed.
        let before = self.state.mod_data.snapshot();
        if !unavailable_mods::pin_cached_target(&mut self.state.mod_data, &location, pinned.clone())
        {
            tracing::warn!(
                "Cannot keep cached version for {}: saved entry changed",
                location.spec.url
            );
            self.status_state.last_action = Some(LastAction::failure(
                "The mod entry changed; try again".into(),
            ));
            ctx.request_repaint();
            return;
        }
        if let Err(error) = self.state.mod_data.save_or_restore(before) {
            tracing::error!("Could not pin cached version {}: {error}", pinned.url);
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
                Err(error) => {
                    tracing::error!(
                        "Version {} pinned, but warning not dismissed: {error}",
                        pinned.url
                    );
                    LastAction::failure(format!(
                        "Version pinned, but warning not dismissed: {error}"
                    ))
                }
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
        let before = self.state.mod_data.snapshot();
        let Some(profile) = self.state.mod_data.profiles.get_mut(&profile_name) else {
            return;
        };
        let Some(index) = profile.mods.iter().position(
            |entry| matches!(entry, ModOrGroup::Individual(member) if member.id == location.mod_id),
        ) else {
            return;
        };
        profile.mods.remove(index);
        match self.state.mod_data.save_or_restore(before) {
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

    pub(in crate::gui) fn open_diagnostic_target(
        &mut self,
        ctx: &egui::Context,
        target: super::DiagnosticTarget,
    ) {
        self.open_diagnostics(super::Section::Overview);
        self.diagnostics.focus_unavailable = false;
        self.status_state.status_details = None;
        self.status_state.status_locations.clear();
        self.status_state.live_unavailable_details = false;
        focus_diagnostic_target(ctx, target);
        ctx.request_repaint();
    }

    pub(in crate::gui) fn open_update_diagnostics(&mut self, ctx: &egui::Context) {
        self.open_diagnostics(super::Section::Overview);
        self.diagnostics.focus_unavailable = false;
        self.status_state.status_details = None;
        self.status_state.status_locations.clear();
        self.status_state.live_unavailable_details = false;
        ctx.data_mut(|data| {
            data.remove::<(ModSpecification, Instant)>(egui::Id::new("mintfixed-mod-error-focus"))
        });
        for row in OverviewRow::ALL {
            row.set_open(ctx, matches!(row, OverviewRow::Updates));
        }
        ctx.request_repaint();
    }

    pub(in crate::gui) fn open_mod_error_diagnostics(
        &mut self,
        ctx: &egui::Context,
        section: super::BadgeDiagnostic,
    ) {
        self.open_diagnostic_target(ctx, badge_target(section));
    }
}

// Badge navigation is intentionally exclusive; ordinary overview clicks retain their behavior.
fn badge_target(section: super::BadgeDiagnostic) -> super::DiagnosticTarget {
    use super::{BadgeDiagnostic, DiagnosticTarget};
    match section {
        BadgeDiagnostic::ModErrors | BadgeDiagnostic::Missing => DiagnosticTarget::ModErrors,
        BadgeDiagnostic::Unavailable => DiagnosticTarget::Unavailable,
        BadgeDiagnostic::PakFixes => DiagnosticTarget::PakFixes,
    }
}

fn focus_diagnostic_target(ctx: &egui::Context, target: super::DiagnosticTarget) {
    use super::DiagnosticTarget;
    for row in OverviewRow::ALL {
        let open = match target {
            DiagnosticTarget::ModErrors => matches!(row, OverviewRow::ModErrors),
            DiagnosticTarget::Unavailable => matches!(row, OverviewRow::Unavailable),
            DiagnosticTarget::ModErrorsAndUnavailable => {
                matches!(row, OverviewRow::ModErrors | OverviewRow::Unavailable)
            }
            DiagnosticTarget::Versions => matches!(row, OverviewRow::Versions),
            DiagnosticTarget::Metadata => matches!(row, OverviewRow::Metadata),
            DiagnosticTarget::MetadataAndUnavailable => {
                matches!(row, OverviewRow::Metadata | OverviewRow::Unavailable)
            }
            DiagnosticTarget::PakFixes => matches!(row, OverviewRow::Fixes),
        };
        row.set_open(ctx, open);
    }
}

/// Each fix that does nothing, with a button that puts it one priority above
/// its mod. Returns the fix to repair.
fn show_overridden_pak_fixes(
    ui: &mut Ui,
    fixes: &[crate::mod_identity::OverriddenPakFix],
    busy: bool,
) -> Option<crate::mod_identity::OverriddenPakFix> {
    let mut repair = None;
    for fix in fixes {
        ui.horizontal_wrapped(|ui| {
            let button = ui.add_enabled(
                !busy && fix.repaired_priority().is_some(),
                egui::Button::new("Fix priority").small(),
            );
            if button
                .on_hover_text(match fix.repaired_priority() {
                    Some(priority) => format!("Set this fix's priority to {priority}"),
                    None => "The mod already has the highest possible priority.".to_owned(),
                })
                .clicked()
            {
                repair = Some(fix.clone());
            }
            ui.colored_label(ui.visuals().warn_fg_color, &fix.fix_name);
            ui.weak(format!(
                "is overridden by {} (priority {} vs {})",
                fix.mod_name, fix.mod_priority, fix.fix_priority
            ));
        });
    }
    if !fixes.is_empty() {
        ui.add_space(4.0);
    }
    repair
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
            focus_diagnostic_target(&ctx, badge_target(section));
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
        focus_diagnostic_target(&ctx, badge_target(super::super::BadgeDiagnostic::Missing));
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
    fn separate_version_conflicts_have_independent_expansion_state() {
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
}

#[cfg(test)]
mod version_conflict_toolbar_navigation_tests {
    use super::*;

    #[test]
    fn version_conflict_toolbar_opens_only_versions() {
        let ctx = egui::Context::default();
        for row in OverviewRow::ALL {
            row.set_open(&ctx, true);
        }
        focus_diagnostic_target(&ctx, super::super::DiagnosticTarget::Versions);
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

#[cfg(test)]
mod diagnostic_routing_tests {
    use super::*;

    #[test]
    fn unavailable_section_matches_install_blocking_severity() {
        assert!(matches!(
            unavailable_section_tone(0, false),
            RowTone::Healthy
        ));
        assert!(matches!(
            unavailable_section_tone(2, false),
            RowTone::Warning
        ));
        assert!(matches!(unavailable_section_tone(2, true), RowTone::Error));
    }

    #[test]
    fn mixed_failures_open_all_relevant_sections() {
        let ctx = egui::Context::default();
        for (target, expected) in [
            (
                super::super::DiagnosticTarget::ModErrorsAndUnavailable,
                OverviewRow::ModErrors,
            ),
            (
                super::super::DiagnosticTarget::MetadataAndUnavailable,
                OverviewRow::Metadata,
            ),
        ] {
            focus_diagnostic_target(&ctx, target);
            for row in OverviewRow::ALL {
                assert_eq!(
                    row.is_open(&ctx),
                    row.id() == expected.id() || row.id() == OverviewRow::Unavailable.id()
                );
            }
        }
    }
}

#[cfg(test)]
#[test]
fn invalid_pak_paths_have_concise_diagnostics() {
    assert_eq!(
        diagnostic_mod_error_description(
            ModErrorKind::Pak,
            "mod \"Example.pak\": invalid PAK asset path 'RogueCore/Content/Icon.uasset' (mount point '../../../RogueCore/'). Full details.",
        ),
        ("PAK error", "Rogue Core mod; incompatible with DRG.")
    );
    assert_eq!(
        diagnostic_mod_error_description(
            ModErrorKind::Pak,
            "invalid PAK asset path 'FSD/Jellyfish/Broken.uasset' (mount point '../../../FSD/').",
        ),
        ("PAK error", "Invalid asset path or mount point.")
    );
    assert_eq!(
        diagnostic_mod_error_description(ModErrorKind::Pak, "corrupt PAK index"),
        ("PAK error", "corrupt PAK index")
    );
}
