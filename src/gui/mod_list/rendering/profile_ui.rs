// GUI profile rows and group rendering.
use crate::gui::*;

// Cached unlisted mods are warnings, not installation failures.
#[derive(Clone, Default)]
struct ModRowIssues {
    errors: Vec<&'static str>,
    unavailable: Option<&'static str>,
    uncached: bool,
    missing_local: bool,
}

impl ModRowIssues {
    fn set_unavailable(&mut self, cached: bool) {
        if cached {
            self.unavailable = Some("Cached version available.");
        } else {
            self.uncached = true;
        }
    }

    fn has_error(&self) -> bool {
        !self.errors.is_empty() || self.uncached || self.missing_local
    }

    fn diagnostic(&self) -> Option<crate::gui::diagnostics::BadgeDiagnostic> {
        use crate::gui::diagnostics::BadgeDiagnostic;
        if !self.errors.is_empty() {
            Some(BadgeDiagnostic::ModErrors)
        } else if self.missing_local {
            Some(BadgeDiagnostic::Missing)
        } else if self.uncached || self.unavailable.is_some() {
            Some(BadgeDiagnostic::Unavailable)
        } else {
            None
        }
    }

    fn tooltip(&self) -> String {
        if let Some(first) = self.errors.first() {
            let more = self.errors.len() - 1
                + usize::from(self.missing_local)
                + usize::from(self.uncached || self.unavailable.is_some());
            if more > 0 {
                format!("{} (+{more} more)", first.trim_end_matches('.'))
            } else {
                (*first).to_owned()
            }
        } else if self.missing_local {
            "Local mod file missing.".to_owned()
        } else if self.uncached {
            "Mod unavailable; no cached file.".to_owned()
        } else {
            self.unavailable.unwrap_or_default().to_owned()
        }
    }
}

// Badges describe the next installation, not every saved diagnostic finding.
// Keep the cached issues independent of enablement.
fn visible_mod_row_issues(
    parent_enabled: bool,
    member_enabled: bool,
    collect: impl FnOnce() -> ModRowIssues,
) -> ModRowIssues {
    if parent_enabled && member_enabled {
        collect()
    } else {
        ModRowIssues::default()
    }
}

// Sorted rows keep the original profile/member coordinates. The cloned config
// is only a comparison key; it is never written back to the profile.
fn flat_sort_rows(
    profile: &[ModOrGroup],
    groups: &BTreeMap<String, crate::state::ModGroup>,
) -> Vec<(usize, Option<usize>, ModConfig)> {
    let mut rows = Vec::new();
    let active = crate::state::folders::active_rows(profile);
    for (profile_index, item) in profile.iter().enumerate() {
        match item {
            ModOrGroup::Individual(mc) => {
                if !crate::gui::native_mods::not_in_mods_list(&mc.spec) {
                    rows.push((profile_index, None, mc.clone()));
                }
            }
            ModOrGroup::Group { group_name, .. } => {
                if let Some(group) = groups.get(group_name) {
                    for (member_index, mc) in group.mods.iter().enumerate() {
                        if !crate::gui::native_mods::not_in_mods_list(&mc.spec) {
                            let mut key = mc.clone();
                            key.enabled = active[profile_index] && mc.enabled;
                            rows.push((profile_index, Some(member_index), key));
                        }
                    }
                }
            }
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ModRowTint {
    #[default]
    None,
    /// A PAK fix that loses to the mod it patches; same amber as its badge.
    FixOverridden,
    Unavailable,
    Error,
}

impl ModRowTint {
    fn from_issues(has_error: bool, unavailable: bool) -> Self {
        if has_error {
            Self::Error
        } else if unavailable {
            Self::Unavailable
        } else {
            Self::None
        }
    }

    /// A fix that does nothing never outranks a real error or unavailable mod.
    fn with_fix_overridden(self, fix_overridden: bool) -> Self {
        if self == Self::None && fix_overridden {
            Self::FixOverridden
        } else {
            self
        }
    }

    fn accent(self, dark: bool) -> Option<egui::Color32> {
        let rgb = match (self, dark) {
            (Self::None, _) => return None,
            (Self::Error, true) => (146, 49, 56),
            (Self::Error, false) => (211, 85, 92),
            (Self::Unavailable | Self::FixOverridden, true) => (146, 100, 38),
            (Self::Unavailable | Self::FixOverridden, false) => (211, 150, 65),
        };
        Some(egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2))
    }
}

// Expanded groups tint their individual affected members, not the entire body.
fn group_row_tint(
    fully_closed: bool,
    has_error: bool,
    affected: bool,
    fix_overridden: bool,
) -> ModRowTint {
    if fully_closed {
        ModRowTint::from_issues(has_error, affected).with_fix_overridden(fix_overridden)
    } else {
        ModRowTint::None
    }
}

// Paint the issue tint behind the contents without changing row geometry.
fn show_issue_tinted_row<R>(
    ui: &mut Ui,
    frame: egui::Frame,
    row_tint: &std::cell::Cell<ModRowTint>,
    tint_individual: bool,
    render: impl FnOnce(&mut Ui, &mod_list_style::RemovalHover) -> R,
) -> egui::InnerResponse<R> {
    row_tint.set(ModRowTint::None);
    mod_list_style::show_removal_hover_row_with_style(ui, frame, render, |ui, frame| {
        if tint_individual && let Some(accent) = row_tint.get().accent(ui.visuals().dark_mode) {
            let visuals = ui.visuals();
            let base = if frame.fill == egui::Color32::TRANSPARENT {
                visuals.panel_fill
            } else {
                frame.fill
            };
            frame.fill = crate::gui::widget_style::blend(
                base,
                accent,
                if visuals.dark_mode { 24 } else { 14 },
            );
        }
    })
}

// Context-menu moves insert at the top of the destination list.
// The current group is never offered as a destination.
fn context_move_targets(source: Option<&str>, destinations: &[String]) -> Vec<Target> {
    let mut targets: Vec<_> = destinations
        .iter()
        .filter(|name| source != Some(name.as_str()))
        .map(|name| Target {
            group: Some(name.clone()),
            slot: 0,
        })
        .collect();
    if source.is_some() {
        targets.push(Target {
            group: None,
            slot: 0,
        });
    }
    targets
}

#[derive(Clone, Copy)]
enum ContextEntryAction {
    Toggle,
    Remove,
}

/// Names a single ignored dependency, unless that would make the menu very wide.
fn stop_ignoring_label(
    ignored: &[ModSpecification],
    title: impl Fn(&ModSpecification) -> String,
) -> String {
    match ignored {
        [dependency] => {
            let title = title(dependency);
            if title.chars().count() <= 40 {
                format!("Stop ignoring {title}")
            } else {
                "Stop ignoring 1 dependency".to_owned()
            }
        }
        _ => format!("Stop ignoring {} dependencies", ignored.len()),
    }
}

fn style_entry_menu(ui: &mut Ui) {
    crate::gui::widget_style::apply_menu_selection(ui);
    // Buttons and submenu triggers both use TextStyle::Button. Keep their
    // foreground fixed across interaction states so hover doesn't make a
    // submenu label appear larger or bolder than its neighbours.
    let spacing = ui.spacing_mut();
    spacing.button_padding = egui::vec2(6.0, 2.0);
    spacing.item_spacing.y = 2.0;
    let dark_mode = ui.visuals().dark_mode;
    let visuals = ui.visuals_mut();
    visuals.button_frame = true;
    let widgets = &mut visuals.widgets;
    let foreground = if dark_mode {
        egui::Color32::from_gray(180)
    } else {
        egui::Color32::from_gray(75)
    };
    widgets.open = widgets.hovered;
    widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.fg_stroke.color = foreground;
        state.bg_stroke = egui::Stroke::NONE;
        state.expansion = 0.0;
    }
}

// The same compact actions are used by mod names, group headers and sorted badges.
fn entry_menu_actions(ui: &mut Ui, enabled: bool, remove_hint: &str) -> Option<ContextEntryAction> {
    if ui
        .button(if enabled { "Disable" } else { "Enable" })
        .clicked()
    {
        ui.close_menu();
        return Some(ContextEntryAction::Toggle);
    }
    if ui.button("Remove").on_hover_text(remove_hint).clicked() {
        ui.close_menu();
        return Some(ContextEntryAction::Remove);
    }
    None
}

fn group_context_menu(
    response: &egui::Response,
    enabled: bool,
    more: impl FnOnce(&mut Ui),
) -> Option<ContextEntryAction> {
    let mut action = None;
    response.context_menu(|ui| {
        style_entry_menu(ui);
        action = entry_menu_actions(ui, enabled, "Remove folder and everything inside");
        more(ui);
    });
    action
}

// Inline badge: the group's color belongs to the badge, not the mod controls.
fn sorted_group_label(
    ui: &mut Ui,
    group: &str,
    enabled: bool,
    tint: Option<&str>,
) -> Option<ContextEntryAction> {
    let text = if enabled {
        group.to_owned()
    } else {
        format!("{group} (disabled)")
    };
    let dark = ui.visuals().dark_mode;
    let accent = mod_list_style::swatch_color(tint, dark);
    let base = ui.visuals().widgets.inactive.weak_bg_fill;
    let fill = crate::gui::widget_style::blend(base, accent, if enabled { 22 } else { 12 });
    let text_color = mod_list_style::group_header_text_color(ui, tint)
        .unwrap_or_else(|| ui.visuals().text_color());
    let font_size = (egui::TextStyle::Body.resolve(ui.style()).size - 1.0).max(11.0);
    let response = egui::Frame::new()
        .fill(fill)
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(5, 0))
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(180.0));
            ui.add(
                egui::Label::new(egui::RichText::new(text).size(font_size).color(text_color))
                    .truncate()
                    .sense(egui::Sense::click()),
            )
        })
        .inner;
    let reason = if enabled {
        format!("Folder: {group}")
    } else {
        format!("Folder: {group} (off; its mods keep their own switches)")
    };
    let response = icon_buttons::mod_row_badge_tooltip(
        response,
        &reason,
        |_| text_color,
        "Right-click for folder actions",
    );
    group_context_menu(&response, enabled, |_| {})
}

#[path = "group_or_mod_row.rs"]
mod group_or_mod_row;
#[path = "mod_row.rs"]
mod mod_row;

/// What the rows of one frame report back to `ui_profile`, applied after the list is drawn.
struct Ctx {
    needs_save: bool,
    open_badge_diagnostics: Option<crate::gui::diagnostics::BadgeDiagnostic>,
    open_updates: bool,
    toggle_sorted_group: bool,
    /// Create a folder inside this folder row.
    new_folder_in: Option<String>,
    /// Rename this folder row; whether it is open.
    rename_folder: Option<(String, bool)>,
    duplicate_folder: Option<String>,
    /// Copy this folder row into another profile: row ID and profile name.
    copy_folder: Option<(String, String)>,
    /// A dragged folder is over a row that already shows where it would land.
    folder_drop_claimed: bool,
    show_target: Option<unavailable_mods::ResolvedTarget>,
    scroll_to_match: bool,
    btn_remove: Option<(Option<String>, usize)>,
    add_deps: Option<Vec<ModSpecification>>,
    /// Ignore the missing dependencies of the mod whose menu was used, or stop ignoring them.
    ignore_dependencies: Option<bool>,
    drag: Option<(Drag, Target)>,
    menu_move: Option<(Drag, Target)>,
    file_group: Option<(String, group_controls::GroupFilePosition)>,
}

/// Everything a row reads while the list is drawn, borrowed apart from the mod data it edits.
struct RowEnv<'a> {
    profile_name: &'a str,
    sorting_config: &'a Option<SortingConfig>,
    recent_changes: &'a Option<std::sync::Arc<crate::state::installation_history::RecentChanges>>,
    newest_first: bool,
    store: &'a crate::providers::ModStore,
    native_mods_enabled: bool,
    bitfix_enabled: bool,
    mod_tags: crate::state::config::ModTagDisplay,
    search: &'a str,
    integrate_rid: &'a Option<MessageHandle<HashMap<ModSpecification, SpecFetchProgress>>>,
    status: &'a crate::gui::app::state::StatusUiState,
    diagnostics: &'a crate::gui::diagnostics::DiagnosticsState,
    issues: &'a crate::mod_identity::ProfileIssues,
    updates: &'a std::collections::BTreeMap<String, crate::gui::mod_updates::UpdateTooltip>,
    group_tints: &'a std::collections::BTreeMap<String, Option<String>>,
    group_profile_indices: &'a std::collections::BTreeMap<String, usize>,
    profile_names: &'a [String],
    move_destinations: &'a [String],
    // One snapshot per source, shared by group headers, sorted rows and members.
    row_metadata: &'a std::cell::RefCell<HashMap<ModSpecification, Option<ModInfo>>>,
    row_errors: &'a std::cell::RefCell<HashMap<ModSpecification, ModRowIssues>>,
    badge_ctx: &'a egui::Context,
    row_tint: &'a std::cell::Cell<ModRowTint>,
    modio_texture: &'a mut Option<egui::TextureHandle>,
    groups_to_open: &'a mut HashSet<(String, String)>,
}

impl RowEnv<'_> {
    fn row_info(&self, spec: &ModSpecification) -> Option<ModInfo> {
        self.row_metadata
            .borrow_mut()
            .entry(spec.clone())
            .or_insert_with(|| self.store.get_mod_info(spec))
            .clone()
    }

    /// The exact error conditions shared by individual rows and group headers.
    fn row_issues(&self, mc: &ModConfig, info: &Option<ModInfo>) -> ModRowIssues {
        self.row_errors
            .borrow_mut()
            .entry(mc.spec.clone())
            .or_insert_with(|| {
                let mut result = ModRowIssues::default();
                if !crate::gui::diagnostics::install_spec_eligible(
                    &mc.spec,
                    self.native_mods_enabled,
                    self.bitfix_enabled,
                ) {
                    return result;
                }
                if self.store.is_modio_unavailable(&mc.spec) {
                    // Only unavailable sources need a filesystem cache check. Reuse it for
                    // duplicate rows and group headers during this frame; throttle repeated
                    // checks between frames while still reacting to metadata changes.
                    let spec = &mc.spec;
                    let revision = self.store.metadata_revision();
                    let id = egui::Id::new(("mintfixed-unavailable-cache-badge", spec));
                    let now = Instant::now();
                    let previous = self
                        .badge_ctx
                        .data(|data| data.get_temp::<((u64, u64), Instant, bool)>(id));
                    let cached = match previous {
                        Some((key, checked, cached))
                            if key == revision
                                && now.duration_since(checked) < Duration::from_secs(1) =>
                        {
                            cached
                        }
                        _ => {
                            let cached = self.store.has_cached_modio_download(spec);
                            self.badge_ctx
                                .data_mut(|data| data.insert_temp(id, (revision, now, cached)));
                            cached
                        }
                    };
                    // A missing archive is always an error, even after acknowledgement.
                    if !unavailable_mods::keep_cached_version_hides_warning(
                        self.store.is_kept_modio_version(spec),
                        cached,
                    ) {
                        result.set_unavailable(cached);
                    }
                    self.badge_ctx.request_repaint_after(Duration::from_secs(1));
                }
                if self.diagnostics.missing_mod_file(&mc.spec) {
                    result.missing_local = true;
                }
                result.errors = self
                    .status
                    .matching_mod_error_summaries(&mc.spec, info.as_ref());
                result
            })
            .clone()
    }

    /// The right-click menu of a mod name. Returns whether Enable/Disable was chosen.
    #[allow(clippy::too_many_arguments)]
    fn move_menu(
        &self,
        ctx: &mut Ctx,
        response: &egui::Response,
        // The folder's name and row ID.
        (group, group_entry_id): (Option<&str>, Option<&str>),
        row_index: usize,
        mod_id: &str,
        spec: &str,
        enabled: bool,
    ) -> bool {
        let (profile_name, move_destinations, group_tint_snapshot) =
            (self.profile_name, self.move_destinations, self.group_tints);

        let mut toggle = false;
        response.context_menu(|ui| {
            style_entry_menu(ui);
            match entry_menu_actions(
                ui,
                enabled,
                if group.is_some() {
                    "Remove mod from this folder."
                } else {
                    "Remove mod from this profile."
                },
            ) {
                Some(ContextEntryAction::Toggle) => {
                    toggle = true;
                    return;
                }
                Some(ContextEntryAction::Remove) => {
                    ctx.btn_remove = Some((group.map(str::to_owned), row_index));
                    return;
                }
                None => {}
            }
            Drag::local_name_menu(ui, spec);
            let issues = self.issues;
            if !issues
                .missing_dependencies(group_entry_id, mod_id)
                .is_empty()
                && ui
                    .button("Ignore missing dependencies")
                    .on_hover_text(
                        "Don't warn about the ones missing now. The mod may not work without them.",
                    )
                    .clicked()
            {
                ctx.ignore_dependencies = Some(true);
                ui.close_menu();
                return;
            }
            let ignored = issues.ignored_dependencies(group_entry_id, mod_id);
            if !ignored.is_empty()
                && ui
                    .button(stop_ignoring_label(ignored, |dependency| {
                        crate::mod_identity::dependency_title(self.store, dependency)
                    }))
                    .clicked()
            {
                ctx.ignore_dependencies = Some(false);
                ui.close_menu();
                return;
            }

            let mut targets = context_move_targets(group, move_destinations);
            // The ungrouped target is a direct action, not a group destination.
            let ungrouped = targets
                .iter()
                .position(|target| target.group.is_none())
                .map(|index| targets.remove(index));
            if let Some(target) = ungrouped
                && ui
                    .button("Move out of folder")
                    .on_hover_text("Move to the profile list.")
                    .clicked()
            {
                ctx.menu_move = Some((
                    Drag::for_sorted_move(profile_name, group, row_index, mod_id),
                    target,
                ));
                ui.close_menu();
                return;
            }
            if targets.is_empty() {
                ui.add_enabled(false, egui::Button::new("Move to folder"))
                    .on_disabled_hover_text("No other folders available in this profile");
                return;
            }
            ui.menu_button("Move to folder", |ui| {
                style_entry_menu(ui);
                for target in targets {
                    let Some(name) = target.group.as_deref() else {
                        continue;
                    };
                    let tint = group_tint_snapshot.get(name).and_then(|t| t.as_deref());
                    let color = mod_list_style::group_header_text_color(ui, tint)
                        .unwrap_or_else(|| ui.visuals().text_color());
                    let label = egui::RichText::new(name).color(color);
                    if ui.button(label).clicked() {
                        ctx.menu_move = Some((
                            Drag::for_sorted_move(profile_name, group, row_index, mod_id),
                            target,
                        ));
                        ui.close_menu();
                    }
                }
            });
        });
        toggle
    }
}

/// The flat, sorted view: every listed mod and group member in one ordered list.
fn sorted_rows(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    profile: &mut [ModOrGroup],
) {
    let RowEnv {
        sorting_config,
        recent_changes,
        newest_first,
        row_tint,
        ..
    } = *env;
    let mut rows = flat_sort_rows(profile, groups);
    if recent_changes.is_some() {
        for (profile_index, member_index, key) in &mut rows {
            if member_index.is_some()
                && let ModOrGroup::Group { id, .. } = &profile[*profile_index]
            {
                key.id = format!("group:{id}:{}", key.id);
            }
        }
    }
    let items = rows.iter().map(|(_, _, key)| Some(key));
    let order = if let Some(recent) = &recent_changes {
        sorted_recent_indices(items, newest_first, |mc| recent.rank(&mc.id, &mc.spec.url))
    } else {
        sorted_mod_indices(items, sorting_config.as_ref(), |spec| env.row_info(spec))
    };
    let active = crate::state::folders::active_rows(profile);
    let mut toggled = None;
    for (visual_index, flat_index) in order.into_iter().enumerate() {
        let (profile_index, member_index, _) = &rows[flat_index];
        let profile_index = *profile_index;
        let frame = mod_list_style::row_frame(ui, visual_index, false, None, false, false);
        match (&mut profile[profile_index], *member_index) {
            (ModOrGroup::Individual(mc), None) => {
                let row = ui.push_id(("sorted-mod", mc.id.clone()), |ui| {
                    show_issue_tinted_row(ui, frame, row_tint, true, |ui, removal_hover| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.scope(|ui| {
                                ui.visuals_mut().widgets.hovered.weak_bg_fill = colors::DARK_RED;
                                ui.visuals_mut().widgets.active.weak_bg_fill = colors::DARKER_RED;
                                let response = icon_buttons::delete_button(ui)
                                    .on_hover_text_at_pointer("Delete mod");
                                removal_hover.record(&response);
                                if response.clicked() {
                                    ctx.btn_remove = Some((None, profile_index));
                                }
                            });
                            mod_row::mod_row(env, ctx, ui, None, None, true, profile_index, mc);
                        });
                    });
                });
                if ctx
                    .show_target
                    .as_ref()
                    .is_some_and(|t| t.group_entry_id.is_none() && t.mod_id == mc.id)
                {
                    row.response.scroll_to_me(Some(egui::Align::Center));
                    ctx.show_target = None;
                }
            }
            (ModOrGroup::Group { id, group_name, .. }, Some(index)) => {
                let Some(group) = groups.get_mut(group_name) else {
                    continue;
                };
                let Some(mc) = group.mods.get_mut(index) else {
                    continue;
                };
                let row = ui.push_id(("sorted-member", id.clone(), mc.id.clone()), |ui| {
                    show_issue_tinted_row(ui, frame, row_tint, true, |ui, removal_hover| {
                        ui.set_min_width(ui.available_width());
                        // Bound the cross-axis to a single row, just like ui.horizontal().
                        // with_layout alone would inherit the remaining scroll viewport.
                        ui.horizontal(|ui| {
                            ui.scope(|ui| {
                                ui.visuals_mut().widgets.hovered.weak_bg_fill = colors::DARK_RED;
                                ui.visuals_mut().widgets.active.weak_bg_fill = colors::DARKER_RED;
                                let response = icon_buttons::delete_button(ui)
                                    .on_hover_text_at_pointer("Remove mod from this folder");
                                removal_hover.record(&response);
                                if response.clicked() {
                                    ctx.btn_remove = Some((Some(group_name.clone()), index));
                                }
                            });
                            mod_row::mod_row(
                                env,
                                ctx,
                                ui,
                                Some(group_name),
                                Some(id.as_str()),
                                active[profile_index],
                                index,
                                mc,
                            );
                            if std::mem::take(&mut ctx.toggle_sorted_group) {
                                toggled = Some(profile_index);
                            }
                        });
                    });
                });
                if ctx
                    .show_target
                    .as_ref()
                    .is_some_and(|t| t.group_entry_id.as_ref() == Some(&*id) && t.mod_id == mc.id)
                {
                    row.response.scroll_to_me(Some(egui::Align::Center));
                    ctx.show_target = None;
                }
            }
            _ => {}
        }
    }
    if let Some(index) = toggled {
        // The badge shows whether the folder is really on, including the folders around it.
        crate::state::folders::set_active(profile, index, !active[index]);
        ctx.needs_save = true;
        ui.ctx().request_repaint();
    }
}

/// The rows directly inside one folder, or the top level of the profile.
#[allow(clippy::too_many_arguments)]
fn folder_rows(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    rows: &mut [ModOrGroup],
    // The enclosing folder row and its name.
    parent: Option<(usize, &str)>,
    parent_enabled: bool,
) {
    let RowEnv {
        profile_name,
        group_tints: group_tint_snapshot,
        row_tint,
        ..
    } = *env;
    let mut previous_group_row_tint: Option<&str> = None;
    let mut matching_color_run_offset: usize = 0;
    let shown: Vec<usize> = (0..rows.len())
        .filter(|index| {
            crate::state::folders::parent_index(rows, *index) == parent.map(|(index, _)| index)
        })
        .collect();
    for (position, index) in shown.into_iter().enumerate() {
        // Nested rows alternate by what is visible; the top level keeps its list position.
        let visual_index = if parent.is_some() { position } else { index };
        let item = &rows[index];
        // Compare only consecutive visible rows, not unrelated groups.
        let current_group_row_tint = match item {
            ModOrGroup::Group { group_name, .. } => group_tint_snapshot
                .get(group_name)
                .and_then(|tint| tint.as_deref()),
            _ => None,
        };
        let same_color_as_previous =
            mod_list_style::same_selected_color(previous_group_row_tint, current_group_row_tint);
        matching_color_run_offset = if same_color_as_previous {
            matching_color_run_offset + 1
        } else {
            0
        };
        let stripe_matching_color =
            current_group_row_tint.is_some() && matching_color_run_offset % 2 == 1;
        previous_group_row_tint = current_group_row_tint;

        if matches!(item, ModOrGroup::Individual(mc) if crate::gui::native_mods::not_in_mods_list(&mc.spec))
        {
            continue;
        }
        let is_group = matches!(item, ModOrGroup::Group { .. });
        let frame = mod_list_style::row_frame(
            ui,
            visual_index,
            is_group,
            current_group_row_tint,
            false,
            stripe_matching_color,
        );
        let frame = if matches!(item, ModOrGroup::Individual(mc)
            if Drag::is_selected(ui.ctx(), profile_name, &mc.id))
        {
            mod_list_style::selected_row_frame(ui, frame)
        } else {
            frame
        };
        let key = item.id().to_owned();
        let row = Drag::paint_row(ui, profile_name, None, index, &key, |ui| {
            show_issue_tinted_row(ui, frame, row_tint, true, |ui, removal_hover| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    Drag::handle(ui, profile_name, None, index, &key, is_group);
                    group_or_mod_row::group_or_mod_row(
                        env,
                        groups,
                        ctx,
                        ui,
                        rows,
                        index,
                        parent.map(|(_, name)| name),
                        parent_enabled,
                        removal_hover,
                    );
                });
            })
        });
        if let Some(source) =
            egui::DragAndDrop::payload::<Drag>(ui.ctx()).filter(|drag| drag.is_group)
        {
            // Rows are drawn inside out: the innermost row under the pointer wins, and the
            // folders around it must not draw a second marker.
            if source.carries_row(rows, index) {
                ctx.folder_drop_claimed |= ui.rect_contains_pointer(row.response.rect);
            } else if !ctx.folder_drop_claimed {
                ctx.folder_drop_claimed = group_controls::insertion_target(
                    ui,
                    &row.response,
                    &mut ctx.drag,
                    parent.map(|(_, name)| name),
                    index,
                );
            }
            continue;
        }
        if parent.is_some() {
            // A mod is dropped into a nested folder through its header or its members.
            continue;
        }
        // The group header already handles its three drop zones.
        // Do not paint a second, competing profile-row marker on top
        // of its highlight. Still handle gaps between rows.
        let mut group_row_area = row.response.rect;
        group_row_area.min.x = ui.max_rect().left();
        group_row_area.max.x = ui.max_rect().right();
        let group_handles_mod_drop = is_group
            && egui::DragAndDrop::payload::<Drag>(ui.ctx()).is_some()
            && ui.rect_contains_pointer(group_row_area);
        if !group_handles_mod_drop {
            group_controls::row_target(ui, &row.response, &mut ctx.drag, None, index);
        }
    }
}

/// The manual view: profile entries in their saved order, folders with their contents.
fn manual_rows(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    profile: &mut [ModOrGroup],
) {
    let (profile_name, sorting_config) = (env.profile_name, env.sorting_config);
    // Opening a folder has to open the folders around it as well.
    if !env.groups_to_open.is_empty() {
        for (index, item) in profile.iter().enumerate() {
            let ModOrGroup::Group { group_name, .. } = item else {
                continue;
            };
            if !env
                .groups_to_open
                .contains(&(profile_name.to_owned(), group_name.clone()))
            {
                continue;
            }
            for around in crate::state::folders::ancestors(profile, index) {
                if let ModOrGroup::Group { group_name, .. } = &profile[around] {
                    env.groups_to_open
                        .insert((profile_name.to_owned(), group_name.clone()));
                }
            }
        }
    }
    folder_rows(env, groups, ctx, ui, profile, None, true);
    // Treat all visible empty space below the last row as a top-level
    // insertion target. A single label only provided one row of hit area,
    // making it difficult to drag a mod out of the last expanded group.
    if ui.is_enabled()
        && sorting_config.is_none()
        && ctx.drag.is_none()
        && let Some(source) = egui::DragAndDrop::payload::<Drag>(ui.ctx())
    {
        let viewport = ui.clip_rect();
        let top = ui.cursor().top().max(viewport.top());
        if top < viewport.bottom() {
            let end_area =
                egui::Rect::from_min_max(egui::pos2(viewport.left(), top), viewport.right_bottom());
            if ui.rect_contains_pointer(end_area) {
                // Keep the insertion indicator at the end of the list,
                // regardless of how far into the blank area we hover.
                let marker = egui::Rect::from_center_size(
                    egui::pos2(end_area.center().x, top),
                    egui::vec2((end_area.width() - 16.0).max(0.0), 3.0),
                );
                ui.painter().rect_filled(
                    marker,
                    egui::CornerRadius::same(2),
                    ui.visuals().selection.stroke.color,
                );
                if ui.input(|input| input.pointer.any_released()) {
                    ctx.drag = Some((
                        (*source).clone(),
                        Target {
                            group: None,
                            slot: profile.len(),
                        },
                    ));
                }
            }
        }
    }
}

impl App {
    /// Recollect a profile's cached row issues only when the saved mods or the
    /// provider metadata changed; rows and Diagnostics read the same snapshot.
    pub(in crate::gui) fn refresh_profile_issues(&mut self, profile: &str) {
        let revision = (
            self.state.mod_data.revision(),
            self.state.store.metadata_revision(),
        );
        if self.profile_issues.get(profile).map(|entry| entry.0) != Some(revision) {
            let issues = crate::mod_identity::ProfileIssues::collect(
                &self.state.mod_data,
                profile,
                &self.state.store,
            );
            self.profile_issues
                .insert(profile.to_owned(), (revision, issues));
        }
    }

    pub(in crate::gui) fn ui_profile(
        &mut self,
        ui: &mut Ui,
        profile: &str,
    ) -> Option<(String, group_controls::GroupFilePosition)> {
        if egui::DragAndDrop::payload::<Drag>(ui.ctx()).is_some() {
            ui.style_mut().interaction.selectable_labels = false;
        }
        let profile_name = profile;
        let mut sorting_config = self.get_sorting_config();
        if sorting_config.is_some() {
            ui.horizontal(|ui| {
                ui.weak("Sorted view")
                    .on_hover_text("Display-only sorting. Manual order is unchanged.");
                if ui
                    .small_button("Switch to Manual")
                    .on_hover_text("Restore folder headers and drag-and-drop ordering")
                    .clicked()
                {
                    self.update_sorting_config(None, false);
                    sorting_config = None;
                }
            });
        }

        let newest_first = sorting_config
            .as_ref()
            .is_none_or(|config| config.is_ascending);
        let recent_changes = sorting_config
            .as_ref()
            .filter(|config| config.sort_category == SortBy::LastChanged)
            .map(|_| {
                // Refresh even after an installation completes without user input.
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                let Some(profile) = self.state.mod_data.profiles.get(profile_name) else {
                    return std::sync::Arc::new(Default::default());
                };
                recent_mod_changes(ui.ctx(), &self.state.dirs.data_dir, &profile.id)
            });
        Drag::begin_selection_frame(
            ui,
            profile_name,
            sorting_config.is_none(),
            &self.state.mod_data,
        );
        Drag::retain_valid_selection(ui.ctx(), profile_name, &self.state.mod_data);
        if sorting_config.is_none() && Drag::selection_mode(ui.ctx(), profile_name) {
            self.selection_toolbar(ui, profile_name);
        }
        self.refresh_profile_issues(profile);
        let issues = &self.profile_issues[profile].1;
        let updates: std::collections::BTreeMap<_, _> =
            if self.state.mod_data.active_profile == profile_name {
                self.mod_updates
                    .visible
                    .iter()
                    .map(|(spec, update)| (spec.clone(), update.tooltip_reason()))
                    .collect()
            } else {
                Default::default()
            };
        let ModData { profiles, .. } = self.state.mod_data.deref_mut().deref_mut();

        // Row rendering reads these while the profiles and groups above are edited.
        let profile_names: Vec<String> = profiles.keys().cloned().collect();
        let store = std::sync::Arc::clone(&self.state.store);
        let native_mods_enabled = self.state.config.native_mods_enabled;
        let bitfix_enabled = self.state.config.bitfix_enabled;
        let mod_tags = self.state.config.mod_tags;
        let search = self.search.search_string.clone();
        let integrate_rid = &self.install_state.integrate_rid;
        let status = &self.status_state;
        let diagnostics = &self.diagnostics;
        let modio_texture = &mut self.modio_texture_handle;
        let groups_to_open = &mut self.groups_to_open;
        let badge_ctx = ui.ctx().clone();
        let mut ctx = Ctx {
            needs_save: false,
            open_badge_diagnostics: None,
            open_updates: false,
            toggle_sorted_group: false,
            new_folder_in: None,
            rename_folder: None,
            duplicate_folder: None,
            copy_folder: None,
            folder_drop_claimed: false,
            show_target: self
                .status_state
                .show_mod_target
                .clone()
                .filter(|target| target.profile == profile_name),
            scroll_to_match: self.search.scroll_to_match,
            btn_remove: None,
            add_deps: None,
            ignore_dependencies: None,
            drag: None,
            menu_move: None,
            file_group: None,
        };

        let mut ui_profile = |ui: &mut Ui, profile: &mut ModProfile| {
            let ModProfile { mods, groups, .. } = profile;
            let profile = mods;
            let group_tint_snapshot: std::collections::BTreeMap<String, Option<String>> = groups
                .iter()
                .map(|(name, group)| (name.clone(), group.tint_color.clone()))
                .collect();

            // Snapshot the folders before borrowing individual rows mutably.
            // Manual and sorted views use the same destination list.
            let move_destinations: Vec<_> = profile
                .iter()
                .filter_map(|item| match item {
                    ModOrGroup::Group { group_name, .. } => {
                        groups.get(group_name).map(|_| group_name.clone())
                    }
                    _ => None,
                })
                .collect();
            let group_profile_indices: std::collections::BTreeMap<String, usize> = profile
                .iter()
                .enumerate()
                .filter_map(|(index, item)| match item {
                    ModOrGroup::Group { id, .. } => Some((id.clone(), index)),
                    _ => None,
                })
                .collect();
            // Share one per-source snapshot between headers, sorted rows and members.
            let row_metadata = std::cell::RefCell::new(HashMap::new());
            let row_errors = std::cell::RefCell::new(HashMap::new());
            let row_tint = std::cell::Cell::new(ModRowTint::None);
            let mut env = RowEnv {
                profile_name,
                sorting_config: &sorting_config,
                recent_changes: &recent_changes,
                newest_first,
                store: &store,
                native_mods_enabled,
                bitfix_enabled,
                mod_tags,
                search: &search,
                integrate_rid,
                status,
                diagnostics,
                issues,
                updates: &updates,
                group_tints: &group_tint_snapshot,
                group_profile_indices: &group_profile_indices,
                profile_names: &profile_names,
                move_destinations: &move_destinations,
                row_metadata: &row_metadata,
                row_errors: &row_errors,
                badge_ctx: &badge_ctx,
                row_tint: &row_tint,
                modio_texture: &mut *modio_texture,
                groups_to_open: &mut *groups_to_open,
            };
            if sorting_config.is_some() {
                sorted_rows(&mut env, groups, &mut ctx, ui, profile);
            } else {
                manual_rows(&mut env, groups, &mut ctx, ui, profile);
            }
        };

        // Keep the original manual scroll ID (including persisted collapse IDs).
        // Sorted mode gets its own scroll state and cannot move the manual view.
        let scroll = egui::ScrollArea::vertical();
        let scroll = if sorting_config.is_some() {
            scroll.id_salt(("flat-sorted-mod-list", profile_name))
        } else {
            scroll
        };
        mod_list_style::show_mod_list_scroll(ui, scroll, |ui| {
            group_controls::auto_scroll(ui, profile_name, sorting_config.is_none());
            if let Some(profile) = profiles.get_mut(profile) {
                ui_profile(ui, profile);
            } else {
                ui.label("no such profile");
            }
        });

        self.apply_row_actions(ui, profile, ctx)
    }

    /// The bar shown while selecting mods: count, Select all, Clear, Enable and Disable.
    fn selection_toolbar(&mut self, ui: &mut Ui, profile_name: &str) {
        let mut bulk_enabled = None;
        let count = Drag::selected_ids(ui.ctx(), profile_name).len();
        egui::Frame::new()
            .fill(widget_style::selection_toolbar_fill(ui.visuals()))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{count} selected"))
                            .color(widget_style::heading_color(ui.visuals())),
                    )
                    .on_hover_text(concat!(
                        "Ctrl+click: toggle individual mods. ",
                        "Shift+click: select a range. Ctrl+A: select every mod, including collapsed folders. Esc: exit selection.",
                    ));
                    if ui.button("Select all").on_hover_text("Select every mod in this profile, including collapsed folders (Ctrl+A)").clicked() {
                        Drag::select_all(ui.ctx(), profile_name, &self.state.mod_data);
                    }
                    if ui.add_enabled(count > 0, egui::Button::new("Clear")).clicked() {
                        Drag::clear_selected(ui.ctx(), profile_name);
                    }
                    if ui.add_enabled(count > 0, egui::Button::new("Enable")).on_hover_text("Enable selected mods in this profile; does not enable a disabled parent folder").clicked() {
                        bulk_enabled = Some(true);
                    }
                    if ui.add_enabled(count > 0, egui::Button::new("Disable")).on_hover_text("Disable selected mods in this profile").clicked() {
                        bulk_enabled = Some(false);
                    }

                });
            });
        if let Some(enabled) = bulk_enabled {
            let ids = Drag::selected_ids(ui.ctx(), profile_name);
            let before = self.state.mod_data.snapshot();
            let mut changed = 0;
            {
                let ModData { profiles, .. } = self.state.mod_data.deref_mut().deref_mut();
                if let Some(ModProfile { mods, groups, .. }) = profiles.get_mut(profile_name) {
                    for item in mods {
                        match item {
                            ModOrGroup::Individual(mc)
                                if ids.contains(&mc.id) && mc.enabled != enabled =>
                            {
                                mc.enabled = enabled;
                                changed += 1;
                            }
                            ModOrGroup::Group { group_name, .. } => {
                                if let Some(group) = groups.get_mut(group_name) {
                                    for mc in &mut group.mods {
                                        if ids.contains(&mc.id) && mc.enabled != enabled {
                                            mc.enabled = enabled;
                                            changed += 1;
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            if changed > 0 {
                match self.state.mod_data.save_or_restore(before) {
                    Ok(()) => {
                        self.status_state.last_action = Some(LastAction::success(format!(
                            "{} {changed} mods",
                            if enabled { "Enabled" } else { "Disabled" }
                        )));
                    }
                    Err(error) => {
                        self.status_state.last_action = Some(LastAction::failure(format!(
                            "Could not save selection changes: {error}"
                        )));
                    }
                }
                ui.ctx().request_repaint();
            }
        }
    }

    /// Open the rename box for the folder that `matches` its row ID and name.
    fn ask_folder_name(
        &mut self,
        profile: &str,
        matches: impl Fn(&str, &str) -> bool,
        is_open: bool,
    ) {
        let rows = self.state.mod_data.profiles.get(profile);
        self.pending_folder_rename = rows.into_iter().flat_map(|p| &p.mods).find_map(|row| {
            let ModOrGroup::Group { id, group_name, .. } = row else {
                return None;
            };
            matches(id, group_name).then(|| {
                crate::gui::dialogs::folder_rename::FolderRename::new(
                    profile, id, group_name, is_open,
                )
            })
        });
    }

    /// Apply what the rows asked for this frame (removals, moves, saves, focus requests) once
    /// the list is drawn, so no edit invalidates an index the traversal still uses.
    fn apply_row_actions(
        &mut self,
        ui: &mut Ui,
        profile: &str,
        mut ctx: Ctx,
    ) -> Option<(String, group_controls::GroupFilePosition)> {
        let profile_name = profile;
        if let Some((target, index)) = ctx.btn_remove {
            let data = self.state.mod_data.profiles.get(profile);
            if let Some(name) = target {
                if let Some(mc) = data.and_then(|p| p.groups.get(&name)?.mods.get(index)) {
                    let removal = FolderModRemoval {
                        profile: profile.to_owned(),
                        group_name: name,
                        mod_id: mc.id.clone(),
                        mod_name: self
                            .state
                            .store
                            .get_mod_info(&mc.spec)
                            .map(|info| info.name)
                            .unwrap_or_else(|| mc.spec.url.clone()),
                    };
                    self.remove_folder_mod(removal);
                }
            } else {
                // A folder takes everything inside along, so ask first unless there are no mods.
                let row_id = data.and_then(|p| match p.mods.get(index)? {
                    ModOrGroup::Group { id, .. } => {
                        (p.folder_contents(index).0 > 0).then(|| id.clone())
                    }
                    ModOrGroup::Individual(_) => None,
                });
                match row_id {
                    Some(row_id) => {
                        self.pending_folder_removal = Some(PendingFolderRemoval {
                            profile: profile.to_owned(),
                            row_id,
                        });
                    }
                    None => self.remove_profile_row(profile, index),
                }
            }
            ui.ctx().request_repaint();
        }

        // A right-click always moves the clicked mod, never a stale drag selection.
        let is_menu_move = ctx.menu_move.is_some();
        if ui.is_enabled()
            && let Some((source, dest)) = ctx.menu_move.or(ctx.drag)
        {
            let before = self.state.mod_data.snapshot();
            let destination_group = dest.group.clone();
            let selected_ids = if is_menu_move {
                Vec::new()
            } else {
                Drag::dragged_mod_ids(ui.ctx(), &source)
            };
            let batch_size = selected_ids.len();
            let result = if !source.is_group && batch_size > 1 {
                source.apply_batch(
                    &mut self.state.mod_data,
                    profile,
                    dest,
                    &self.state.store,
                    &selected_ids,
                )
            } else {
                source
                    .apply(&mut self.state.mod_data, profile, dest, &self.state.store)
                    .map(|_| (1, 0))
            };
            match result {
                Ok((moved, skipped)) => {
                    let feedback = if skipped > 0 {
                        Some(LastAction::warning(format!(
                            "Moved {moved} mods; skipped {skipped} duplicate(s)"
                        )))
                    } else if source.is_group {
                        is_menu_move.then(|| {
                            LastAction::success(match &destination_group {
                                Some(name) => format!("Moved folder into \"{name}\""),
                                None => "Moved folder to the top level".to_owned(),
                            })
                        })
                    } else if is_menu_move {
                        Some(LastAction::success(match &destination_group {
                            Some(name) => format!("Moved mod to \"{name}\""),
                            None => "Moved mod to the profile list".to_owned(),
                        }))
                    } else if batch_size > 1 && moved > 0 {
                        Some(LastAction::success(match &destination_group {
                            Some(name) => format!("Moved {moved} mods to \"{name}\""),
                            None => format!("Moved {moved} mods to the profile list"),
                        }))
                    } else {
                        None
                    };
                    if let Some(name) = destination_group {
                        self.groups_to_open.insert((profile.to_owned(), name));
                        ui.ctx().request_repaint();
                    }
                    match self.state.mod_data.save_or_restore(before) {
                        Ok(()) => {
                            ctx.needs_save = false;
                            if let Some(action) = feedback {
                                self.status_state.last_action = Some(action);
                            }
                            ui.ctx().request_repaint();
                        }
                        Err(error) => {
                            self.status_state.last_action =
                                Some(LastAction::failure(format!("Could not save move: {error}")));
                        }
                    }
                }
                Err(error) => {
                    self.status_state.last_action = Some(LastAction::failure(error.into()))
                }
            }
        }

        if let Some((row_id, is_open)) = ctx.rename_folder.take() {
            self.ask_folder_name(profile, |id, _| id == row_id, is_open);
            ui.ctx().request_repaint();
        }

        if let Some(row_id) = ctx.duplicate_folder.take() {
            let before = self.state.mod_data.snapshot();
            let duplicated = group_controls::duplicate_folder(
                self.state.mod_data.deref_mut().deref_mut(),
                profile,
                &row_id,
            );
            self.status_state.last_action = Some(match duplicated {
                Ok(name) => match self.state.mod_data.save_or_restore(before) {
                    Ok(()) => LastAction::success(format!("Duplicated folder as \"{name}\"")),
                    Err(error) => {
                        LastAction::failure(format!("Could not save the duplicate: {error}"))
                    }
                },
                Err(error) => {
                    **self.state.mod_data = before;
                    LastAction::failure(error.into())
                }
            });
            ui.ctx().request_repaint();
        }

        if let Some(parent) = ctx.new_folder_in.take() {
            let before = self.state.mod_data.snapshot();
            if let Some(name) = group_controls::create_folder_inside(
                self.state.mod_data.deref_mut().deref_mut(),
                profile,
                &parent,
            ) {
                match self.state.mod_data.save_or_restore(before) {
                    Ok(()) => {
                        self.groups_to_open
                            .insert((profile.to_owned(), name.clone()));
                        self.status_state.last_action =
                            Some(LastAction::success(format!("Created folder \"{name}\"")));
                        self.ask_folder_name(profile, |_, folder| folder == name, true);
                    }
                    Err(error) => {
                        self.status_state.last_action = Some(LastAction::failure(format!(
                            "Could not save the new folder: {error}"
                        )));
                    }
                }
                ui.ctx().request_repaint();
            }
        }

        if let Some((row_id, target)) = ctx.copy_folder.take() {
            let before = self.state.mod_data.snapshot();
            let copied = group_controls::copy_folder(
                self.state.mod_data.deref_mut().deref_mut(),
                profile,
                &row_id,
                &target,
            )
            .map_err(str::to_owned)
            .and_then(|name| match self.state.mod_data.save_or_restore(before) {
                Ok(()) => Ok(name),
                Err(error) => Err(format!("Could not save the copy: {error}")),
            });
            self.status_state.last_action = Some(match copied {
                Ok(name) => LastAction::success(format!(
                    "Copied to profile \"{target}\" as folder \"{name}\""
                )),
                Err(error) => LastAction::failure(error),
            });
            ui.ctx().request_repaint();
        }

        if let Some(add_deps) = ctx.add_deps {
            message::ResolveMods::send(self, ui.ctx(), add_deps, true);
        }

        self.search.scroll_to_match = ctx.scroll_to_match;
        if self
            .status_state
            .show_mod_target
            .as_ref()
            .is_some_and(|target| target.profile == profile_name)
        {
            self.status_state.show_mod_target = ctx.show_target;
        }

        if ctx.needs_save {
            if let Err(error) = self.state.mod_data.save() {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save mod-list changes: {error}"
                )));
            }
            ui.ctx().request_repaint();
        }
        if let Some(section) = ctx.open_badge_diagnostics {
            self.open_mod_error_diagnostics(ui.ctx(), section);
        } else if ctx.open_updates {
            self.open_update_diagnostics(ui.ctx());
        }
        ctx.file_group
    }
}

#[cfg(test)]
mod unavailable_badge_tests {
    use super::*;

    #[test]
    fn context_move_targets_exclude_source_and_insert_at_top() {
        let groups = vec!["A".to_owned(), "B".to_owned()];
        let targets = context_move_targets(Some("A"), &groups);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].group.as_deref(), Some("B"));
        assert_eq!(targets[0].slot, 0);
        assert!(targets[1].group.is_none());
        assert_eq!(targets[1].slot, 0);

        let targets = context_move_targets(None, &groups);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].group.as_deref(), Some("A"));
        assert_eq!(targets[0].slot, 0);
        assert_eq!(targets[1].slot, 0);
        assert!(targets.iter().all(|target| target.group.is_some()));
        assert!(context_move_targets(None, &[]).is_empty());
        let only_source = context_move_targets(Some("A"), &["A".to_owned()]);
        assert_eq!(only_source.len(), 1);
        assert!(only_source[0].group.is_none());
        assert_eq!(only_source[0].slot, 0);
    }

    #[test]
    fn disabled_mod_badges_hide_errors_and_warnings() {
        for (parent, member) in [(false, false), (false, true), (true, false)] {
            for cached in [false, true] {
                let issues = visible_mod_row_issues(parent, member, || {
                    let mut issues = ModRowIssues::default();
                    issues.set_unavailable(cached);
                    issues.errors.push("Invalid archive.");
                    issues
                });
                assert!(!issues.has_error());
                assert!(issues.unavailable.is_none());
            }
        }
        let issues = visible_mod_row_issues(true, true, || {
            let mut issues = ModRowIssues::default();
            issues.set_unavailable(true);
            issues
        });
        assert!(!issues.has_error());
        assert!(issues.unavailable.is_some());
        let issues = visible_mod_row_issues(true, true, || {
            let mut issues = ModRowIssues::default();
            issues.set_unavailable(false);
            issues
        });
        assert!(issues.has_error());
    }

    #[test]
    fn disabled_mod_badges_skip_collection_without_losing_diagnostics() {
        let original = ModRowIssues {
            errors: vec!["Invalid archive."],
            ..Default::default()
        };
        let collected = std::cell::Cell::new(0);
        let collect = || {
            collected.set(collected.get() + 1);
            original.clone()
        };
        assert!(!visible_mod_row_issues(true, false, collect).has_error());
        assert!(!visible_mod_row_issues(false, true, collect).has_error());
        assert_eq!(collected.get(), 0);
        assert!(original.has_error());
        assert!(visible_mod_row_issues(true, true, collect).has_error());
        assert_eq!(collected.get(), 1);
    }

    #[test]
    fn badge_diagnostics_routes_exact_issue_type() {
        use crate::gui::diagnostics::BadgeDiagnostic;
        let mut issues = ModRowIssues::default();
        assert_eq!(issues.diagnostic(), None);
        issues.set_unavailable(true);
        assert_eq!(issues.diagnostic(), Some(BadgeDiagnostic::Unavailable));
        assert!(!issues.has_error());
        let mut issues = ModRowIssues::default();
        issues.set_unavailable(false);
        assert!(issues.has_error());
        assert_eq!(issues.diagnostic(), Some(BadgeDiagnostic::Unavailable));
        issues.missing_local = true;
        assert_eq!(issues.diagnostic(), Some(BadgeDiagnostic::Missing));
        issues.errors.push("Invalid archive.");
        assert_eq!(issues.diagnostic(), Some(BadgeDiagnostic::ModErrors));
        assert_eq!(issues.tooltip(), "Invalid archive (+2 more)");
    }

    #[test]
    fn badge_diagnostics_tooltips_are_short() {
        let mut issues = ModRowIssues {
            errors: vec!["ZIP contains no PAK file."],
            ..Default::default()
        };
        assert_eq!(issues.tooltip(), "ZIP contains no PAK file.");
        issues.errors.push("PAK processing failed.");
        assert_eq!(issues.tooltip(), "ZIP contains no PAK file (+1 more)");
        assert!(!issues.tooltip().contains('\n'));
    }

    #[test]
    fn unavailable_row_tint_matches_badge_priority() {
        assert_eq!(ModRowTint::from_issues(false, false), ModRowTint::None);
        assert_eq!(
            ModRowTint::from_issues(false, true),
            ModRowTint::Unavailable
        );
        assert_eq!(ModRowTint::from_issues(true, false), ModRowTint::Error);
        assert_eq!(ModRowTint::from_issues(true, true), ModRowTint::Error);
        for dark in [false, true] {
            assert!(ModRowTint::None.accent(dark).is_none());
            assert_ne!(
                ModRowTint::Unavailable.accent(dark),
                ModRowTint::Error.accent(dark)
            );
        }
    }

    #[test]
    fn group_tint_is_applied_only_when_collapsed() {
        for (error, affected, expected) in [
            (false, false, ModRowTint::None),
            (false, true, ModRowTint::Unavailable),
            (true, true, ModRowTint::Error),
        ] {
            assert_eq!(group_row_tint(true, error, affected, false), expected);
            assert_eq!(
                group_row_tint(false, error, affected, false),
                ModRowTint::None
            );
        }
        // An overridden fix tints a closed group only when nothing worse is there.
        assert_eq!(
            group_row_tint(true, false, false, true),
            ModRowTint::FixOverridden
        );
        assert_eq!(
            group_row_tint(true, false, true, true),
            ModRowTint::Unavailable
        );
        assert_eq!(group_row_tint(true, true, true, true), ModRowTint::Error);
        assert_eq!(group_row_tint(false, false, false, true), ModRowTint::None);
        for dark in [false, true] {
            assert!(ModRowTint::FixOverridden.accent(dark).is_some());
        }
    }

    #[test]
    fn cached_unavailable_is_warning_only() {
        let mut issues = ModRowIssues::default();
        issues.set_unavailable(true);
        assert!(!issues.has_error());
        assert!(issues.unavailable.is_some());
        assert!(issues.tooltip().contains("Cached version available"));
    }

    #[test]
    fn uncached_unavailable_is_error() {
        let mut issues = ModRowIssues::default();
        issues.set_unavailable(false);
        assert!(issues.has_error());
        assert!(issues.unavailable.is_none());
    }

    #[test]
    fn genuine_error_takes_priority_over_cached_warning() {
        let mut issues = ModRowIssues::default();
        issues.set_unavailable(true);
        issues.errors.push("Missing PAK.");
        assert!(issues.has_error());
        assert_eq!(issues.tooltip(), "Missing PAK (+1 more)");
        assert_eq!(
            issues.diagnostic(),
            Some(crate::gui::diagnostics::BadgeDiagnostic::ModErrors)
        );
    }
}
