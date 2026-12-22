//! Profile metadata, dependency warnings and version-conflict actions.
use super::*;

// Independent summary counts; unknown metadata must not look like a clean scan.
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

fn diagnostic_action_width(ui: &Ui, painter: &egui::Painter, label: &str) -> f32 {
    (painter
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().button_padding.x * 2.0)
        .ceil()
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
    let label = format!("{} enabled versions", conflict.files.len());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let status = painter.layout_no_wrap(label, small, color);
    let left = (rect.left() + 5.0).min(rect.right());
    let button_width = diagnostic_action_width(ui, &painter, "Keep newest");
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
        action.spacing_mut().button_padding.y = 0.0;
        action.visuals_mut().widgets.hovered.expansion = 0.0;
        action.visuals_mut().widgets.active.expansion = 0.0;
        if action
            .add_enabled(
                can_resolve && newest.is_some(),
                mint_text_button("Keep newest")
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
    if !diagnostic_hover_ready(ui, id.with("version-hover"), response.hovered()) {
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
        egui::Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color),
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
            files: BTreeMap::from([(1, Vec::new())]),
        };
        assert!(!conflict.blocks_installation());
        assert_eq!(version_conflict_status(0, false).0, "No conflicts");
        assert!(matches!(
            version_conflict_status(0, false).1,
            RowTone::Healthy
        ));
        assert!(matches!(version_conflict_status(0, true).1, RowTone::Info));
        conflict.files.insert(2, Vec::new());
        assert!(conflict.blocks_installation());
        assert!(matches!(
            version_conflict_status(1, false).1,
            RowTone::Error
        ));
        assert_eq!(version_conflict_status(2, false).0, "2 errors");
    }
}

fn diagnostic_warning_status(warnings: usize) -> (String, RowTone) {
    if warnings > 0 {
        (
            format!(
                "{warnings} {}",
                if warnings == 1 { "warning" } else { "warnings" }
            ),
            RowTone::Warning,
        )
    } else {
        ("No cached warnings".to_owned(), RowTone::Healthy)
    }
}

fn unresolved_metadata_status(count: usize) -> (String, RowTone) {
    if count == 0 {
        ("No entries awaiting metadata".to_owned(), RowTone::Healthy)
    } else {
        (format!("{count} awaiting metadata"), RowTone::Info)
    }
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
            let url = entry.as_str();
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
        assert_eq!(
            unresolved_metadata_status(0).0,
            "No entries awaiting metadata"
        );
        assert_eq!(unresolved_metadata_status(2).0, "2 awaiting metadata");
        assert!(matches!(unresolved_metadata_status(1).1, RowTone::Info));
    }
}

impl App {
    pub(super) fn show_diagnostics_dependencies(&mut self, ui: &mut Ui, profile: &str) {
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
            let mut ignored = BTreeMap::new();
            let mut affected = 0;
            let mut collect_member = |group: Option<&str>, member: &crate::state::ModConfig| {
                let missing = issues.missing_dependencies(group, &member.id);
                let not_warned = issues.ignored_dependencies(group, &member.id);
                if missing.is_empty() && not_warned.is_empty() {
                    return;
                }
                affected += usize::from(!missing.is_empty());
                let name = store
                    .get_mod_info(&member.spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| member.spec.url.clone());
                record_dependency_warnings(&mut grouped, missing, &name);
                record_dependency_warnings(&mut ignored, not_warned, &name);
            };
            for entry in &data.mods {
                match entry {
                    ModOrGroup::Individual(member) => collect_member(None, member),
                    ModOrGroup::Group { id, group_name, .. } => {
                        if let Some(group) = data.groups.get(group_name) {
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
                    let title = crate::mod_identity::dependency_title(store, &source);
                    DependencyWarningRow {
                        source,
                        target,
                        title,
                        affected: names.len(),
                        affected_names: names,
                    }
                })
                .collect::<Vec<_>>();
            let ignored = ignored
                .into_iter()
                .map(|(source, mut names)| {
                    names.sort_unstable();
                    let title = crate::mod_identity::dependency_title(store, &source);
                    (title, names.join(", "))
                })
                .collect();
            let snapshot = Arc::new(DependencyWarnings {
                affected,
                rows,
                ignored,
            });
            ui.data_mut(|d| d.insert_temp(cache_id, (revision, snapshot.clone())));
            snapshot
        };
        let DependencyWarnings {
            affected,
            rows,
            ignored,
        } = snapshot.as_ref();
        let (status, tone) = diagnostic_warning_status(*affected);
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
            if !ignored.is_empty() {
                egui::CollapsingHeader::new(
                    egui::RichText::new(format!("Ignored ({})", ignored.len())).weak(),
                )
                .id_salt("ignored-dependencies")
                .show(ui, |ui| {
                    for (dependency, mods) in ignored {
                        ui.weak(format!("{dependency} — ignored by {mods}"))
                            .on_hover_text(
                                "To be warned again, right-click the mod in the mod list.",
                            );
                    }
                });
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

struct DependencyWarningRow {
    source: ModSpecification,
    target: ModSpecification,
    title: String,
    affected: usize,
    affected_names: Vec<String>,
}

type DependencyWarningRevision = (u64, (u64, u64));
type DependencyWarningSnapshot = Arc<DependencyWarnings>;

struct DependencyWarnings {
    /// How many mods have a warning.
    affected: usize,
    rows: Vec<DependencyWarningRow>,
    /// Ignored dependencies by name, with the mods that ignore them.
    ignored: Vec<(String, String)>,
}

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

// No Area, child Ui, or tooltip widget: an overlay must never participate in
// hit testing or trigger an egui sizing pass when it first appears.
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
        egui::Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color),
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

fn diagnostic_hover_ready(ui: &Ui, hover_id: egui::Id, hovered: bool) -> bool {
    let ctx = ui.ctx();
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
        return false;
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
        return false;
    }
    true
}

fn stable_dependency_tooltip(
    ui: &Ui,
    id: egui::Id,
    rect: egui::Rect,
    row: &DependencyWarningRow,
    hovered: bool,
) {
    if !diagnostic_hover_ready(ui, id.with("stable-tooltip-hover"), hovered) {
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
    let height = widget_style::diagnostic_row_height(ui);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let fill = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0_u8, fill);
    let button_width = diagnostic_action_width(ui, &painter, "Add dependency")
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
    action.spacing_mut().button_padding.y = 0.0;
    action.visuals_mut().widgets.hovered.expansion = 0.0;
    action.visuals_mut().widgets.active.expansion = 0.0;
    action
        .add_enabled(
            can_add,
            mint_text_button("Add dependency")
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
            tracing::warn!("Version conflict for mod {mod_id} no longer exists");
            return;
        };
        if self
            .state
            .store
            .cached_newest_modio_version(mod_id, conflict.files.keys().copied())
            != Some(newest)
        {
            tracing::warn!("Newest cached file for mod {mod_id} changed before resolution");
            return;
        }
        let before = self.state.mod_data.snapshot();
        let store = &self.state.store;
        let changed = crate::mod_identity::disable_older_version_entries(
            self.state.mod_data.deref_mut().deref_mut(),
            profile,
            conflict,
            newest,
            |spec| store.cached_modio_file(spec),
        );
        if changed == 0 {
            tracing::warn!("Version conflict for mod {mod_id} changed before resolution");
            return;
        }
        match self.state.mod_data.save_or_restore(before) {
            Ok(()) => {
                self.profile_issues.remove(profile);
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Disabled {changed} older {} of {}",
                    if changed == 1 { "entry" } else { "entries" },
                    conflict.name,
                )));
            }
            Err(error) => {
                tracing::error!(
                    "Could not save version conflict resolution for mod {mod_id}, file {newest}: {error}"
                );
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save version conflict resolution: {error}"
                )));
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod dependency_status_tests {
    use super::*;

    #[test]
    fn dependency_status_counts_warnings() {
        assert_eq!(diagnostic_warning_status(17).0, "17 warnings");
        assert_eq!(diagnostic_warning_status(1).0, "1 warning");
        assert!(matches!(diagnostic_warning_status(0).1, RowTone::Healthy));
        assert!(matches!(diagnostic_warning_status(1).1, RowTone::Warning));
    }
}
