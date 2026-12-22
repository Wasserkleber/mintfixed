//! One profile entry of the manual Mods list: a loose mod, or a group header with its members.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn group_or_mod_row(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    rows: &mut [ModOrGroup],
    row_index: usize,
    parent_name: Option<&str>,
    parent_enabled: bool,
    removal_hover: &mod_list_style::RemovalHover,
) {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.hovered.weak_bg_fill = colors::DARK_RED;
        ui.visuals_mut().widgets.active.weak_bg_fill = colors::DARKER_RED;
        let response = match &rows[row_index] {
            ModOrGroup::Group { .. } => icon_buttons::delete_button(ui)
                .on_hover_text_at_pointer("Remove folder and everything inside"),
            ModOrGroup::Individual(_) => icon_buttons::delete_button(ui)
                .on_hover_text_at_pointer("Remove mod from this profile"),
        };
        removal_hover.record(&response);
        if response.clicked() {
            ctx.btn_remove = Some((None, row_index));
        };
    });

    // A folder also draws the folders inside it, which are other rows of the same list. Edit a
    // copy of the folder's own row and put it back, so the list is never missing a row.
    if matches!(rows[row_index], ModOrGroup::Group { .. }) {
        let mut row = rows[row_index].clone();
        folder_row(
            env,
            groups,
            ctx,
            ui,
            &mut row,
            rows,
            row_index,
            parent_name,
            parent_enabled,
        );
        rows[row_index] = row;
        return;
    }
    if let ModOrGroup::Individual(mc) = &mut rows[row_index] {
        {
            let row = ui.push_id(("mod", row_index), |ui| {
                mod_row::mod_row(env, ctx, ui, None, None, true, row_index, mc);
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
    }
}

#[allow(clippy::too_many_arguments)]
fn folder_row(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    row: &mut ModOrGroup,
    rows: &mut [ModOrGroup],
    row_index: usize,
    parent_name: Option<&str>,
    parent_enabled: bool,
) {
    let RowEnv {
        profile_name,
        sorting_config,
        row_tint,
        ..
    } = *env;
    match row {
        ModOrGroup::Individual(_) => {}
        ModOrGroup::Group {
            id: group_entry_id,
            group_name,
            enabled,
            ..
        } => {
            let toggle = ui.scope(|ui| {
                if !parent_enabled {
                    // Like the mods in a switched-off folder: the switch is kept but has no effect.
                    ui.multiply_opacity(0.5);
                }
                ui.add(toggle_switch(enabled))
            });
            if toggle
                .inner
                .on_hover_text_at_pointer(if *enabled && !parent_enabled {
                    "Enabled? The folder around it is off, so nothing in here is installed."
                } else if *enabled {
                    "Enabled?"
                } else {
                    "Enabled? While the folder is off, its mods are not installed, so their \
                     warnings and update badges are hidden."
                })
                .changed()
            {
                ctx.needs_save = true;
            }
            // On only together with every folder around it.
            let active = parent_enabled && *enabled;
            let inner_folders = crate::state::folders::descendants(rows, row_index);
            // Nowhere for a dragged folder to go: itself, or a folder inside it.
            let accepts_folder = egui::DragAndDrop::payload::<Drag>(ui.ctx())
                .is_some_and(|drag| drag.is_group && !drag.carries_row(rows, row_index));
            let open = !env.groups_to_open.is_empty()
                && env
                    .groups_to_open
                    .remove(&(profile_name.to_owned(), group_name.clone()));
            let selected_group_tint = groups
                .get(group_name)
                .and_then(|group| group.tint_color.clone());
            let group_description = groups
                .get(group_name)
                .and_then(|group| group.description.clone())
                .filter(|text| !text.trim().is_empty());
            // This folder first, then every folder inside it, with what each one really has on.
            let row_states = crate::state::folders::active_rows(rows);
            let mut contents = vec![(groups.get(group_name), active)];
            for index in &inner_folders {
                if let ModOrGroup::Group { group_name, .. } = &rows[*index] {
                    let active = active && row_states[*index];
                    contents.push((groups.get(group_name), active));
                }
            }
            let group_member_count = contents
                .iter()
                .map(|(group, ..)| group.map_or(0, |group| group.mods.len()))
                .sum();
            let GroupSummary {
                has_error: group_has_error,
                diagnostic: group_diagnostic,
                issue_tooltip: group_issue_tooltip,
                has_error_or_unavailable: group_has_error_or_unavailable,
                has_fix_overridden: group_has_fix_overridden,
                update_count: group_update_count,
                matching_search: matching_mod_in_group,
            } = group_summary(env, &contents);
            // egui::CollapsingState::body requires a vertical layout for indentation.
            let (header_response, body_response, fully_closed) = ui
                .vertical(|ui| {
                    // Keep the group title clickable and render its help icon
                    // independently, on the same header row.
                    let mut collapse =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            ui.make_persistent_id((profile_name, group_name.as_str())),
                            false,
                        );
                    if open {
                        collapse.set_open(true);
                    }
                    let fully_open = collapse.openness(ui.ctx()) >= 1.0;
                    let fully_closed = collapse.openness(ui.ctx()) <= 0.0;
                    // Tinted names are slightly desaturated for legibility on
                    // the existing colored header background in both themes.
                    let group_header_color =
                        mod_list_style::group_header_text_color(ui, selected_group_tint.as_deref());
                    let group_title = group_header::title(
                        ui,
                        group_name.as_str(),
                        group_header_color,
                        selected_group_tint.is_none(),
                        fully_closed && matching_mod_in_group,
                    );
                    let mut title_clicked = false;
                    // egui draws its built-in collapse arrow before the header
                    // callback, so tint its foreground only while painting this
                    // group header. Save/restore widget styling for the mod rows.
                    let previous_arrow_widgets = group_header_color.map(|color| {
                        let widgets = &mut ui.visuals_mut().widgets;
                        let previous = widgets.clone();
                        for state in [
                            &mut widgets.inactive,
                            &mut widgets.hovered,
                            &mut widgets.active,
                            &mut widgets.open,
                        ] {
                            state.fg_stroke.color = color;
                        }
                        previous
                    });
                    let mut header = collapse.show_header(ui, |ui| {
                        if sorting_config.is_none() && Drag::selection_mode(ui.ctx(), profile_name)
                        {
                            let ids: Vec<_> = inner_folders
                                .iter()
                                .filter_map(|index| match &rows[*index] {
                                    ModOrGroup::Group { group_name, .. } => Some(group_name),
                                    ModOrGroup::Individual(_) => None,
                                })
                                .chain(std::iter::once(&*group_name))
                                .filter_map(|name| groups.get(name))
                                .flat_map(|group| &group.mods)
                                .filter(|mc| !crate::gui::native_mods::not_in_mods_list(&mc.spec))
                                .map(|mc| mc.id.clone())
                                .collect();
                            Drag::group_selection_checkbox(ui, profile_name, &ids);
                        }
                        let selected_color = groups
                            .get(group_name)
                            .and_then(|group| group.tint_color.clone());
                        let (title_response, requested_color, remove_description, error_clicked) =
                            group_header::render_contents(
                                ui,
                                egui::Id::new((
                                    "mintfixed-group-color-popup",
                                    profile_name,
                                    group_entry_id.as_str(),
                                )),
                                group_title,
                                group_member_count,
                                group_issue_tooltip.as_deref(),
                                group_has_error,
                                group_has_error_or_unavailable,
                                group_update_count,
                                selected_color.as_deref(),
                                group_description.as_deref(),
                            );
                        title_clicked = title_response.clicked();
                        let more = |ui: &mut Ui| {
                            folder_menu(
                                env,
                                ctx,
                                ui,
                                rows,
                                row_index,
                                group_entry_id,
                                parent_name,
                                !fully_closed,
                            )
                        };
                        match group_context_menu(&title_response, *enabled, more) {
                            Some(ContextEntryAction::Toggle) => {
                                *enabled = !*enabled;
                                ctx.needs_save = true;
                                ui.ctx().request_repaint();
                            }
                            Some(ContextEntryAction::Remove) => {
                                ctx.btn_remove = Some((None, row_index));
                            }
                            None => {}
                        }
                        if error_clicked {
                            if group_diagnostic.is_none() && group_update_count > 0 {
                                ctx.open_updates = true;
                                ui.ctx().data_mut(|data| {
                                    data.remove::<String>(egui::Id::new(
                                        "mintfixed-mod-update-focus",
                                    ))
                                });
                            } else {
                                ctx.open_badge_diagnostics = group_diagnostic;
                            }
                            ui.ctx().data_mut(|data| {
                                data.remove::<(ModSpecification, Instant)>(egui::Id::new(
                                    "mintfixed-mod-error-focus",
                                ))
                            });
                        }
                        if remove_description && let Some(group) = groups.get_mut(group_name) {
                            group.description = None;
                            ctx.needs_save = true;
                            ui.ctx().request_repaint();
                        }
                        if let Some(color) = requested_color
                            && let Some(group) = groups.get_mut(group_name)
                        {
                            group.tint_color = color;
                            ctx.needs_save = true;
                            ui.ctx().request_repaint();
                        }
                    });
                    if title_clicked {
                        header.toggle();
                    }
                    let (_toggle_response, header_contents, body_response) = header.body(|ui| {
                        // The tinted arrow must not recolor the group's mods.
                        if let Some(previous) = &previous_arrow_widgets {
                            ui.visuals_mut().widgets = previous.clone();
                        }
                        if !inner_folders.is_empty() {
                            folder_rows(
                                env,
                                groups,
                                ctx,
                                ui,
                                rows,
                                Some((row_index, group_name)),
                                active,
                            );
                        }
                        let Some(group) = groups.get_mut(group_name) else {
                            return;
                        };
                        group_members(
                            env,
                            ctx,
                            ui,
                            group,
                            group_name,
                            group_entry_id,
                            active,
                            selected_group_tint.as_deref(),
                            fully_open,
                        );
                    });
                    // Closed groups have no body, so restore the header UI too.
                    if let Some(previous) = previous_arrow_widgets {
                        ui.visuals_mut().widgets = previous;
                    }
                    let header_response = header_contents.response;
                    if fully_closed && matching_mod_in_group && ctx.scroll_to_match {
                        header_response.scroll_to_me(None);
                        ctx.scroll_to_match = false;
                    }
                    let body_response = body_response.map(|body| body.response);
                    (header_response, body_response, fully_closed)
                })
                .inner;
            group_drop_target::render_group_drop_target(
                ui,
                &header_response,
                body_response.as_ref(),
                fully_closed,
                profile_name,
                group_name.as_str(),
                parent_name,
                row_index,
                rows.len(),
                accepts_folder,
                sorting_config.is_none(),
                env.groups_to_open,
                &mut ctx.file_group,
                &mut ctx.drag,
                &mut ctx.folder_drop_claimed,
            );
            row_tint.set(group_row_tint(
                fully_closed,
                group_has_error,
                group_has_error_or_unavailable,
                group_has_fix_overridden,
            ));
        }
    }
}

/// The folder-only entries of a folder's right-click menu.
#[allow(clippy::too_many_arguments)]
fn folder_menu(
    env: &RowEnv,
    ctx: &mut Ctx,
    ui: &mut Ui,
    rows: &[ModOrGroup],
    row_index: usize,
    row_id: &str,
    parent_name: Option<&str>,
    is_open: bool,
) {
    ui.separator();
    if ui.button("Rename…").clicked() {
        ctx.rename_folder = Some((row_id.to_owned(), is_open));
        ui.close_menu();
    }
    if ui
        .button("Duplicate")
        .on_hover_text("Copy this folder and everything in it, right below it.")
        .clicked()
    {
        ctx.duplicate_folder = Some(row_id.to_owned());
        ui.close_menu();
    }
    ui.separator();
    if ui
        .button("New folder inside")
        .on_hover_text("Create an empty folder in this one.")
        .clicked()
    {
        ctx.new_folder_in = Some(row_id.to_owned());
        ui.close_menu();
    }
    let move_to = |ctx: &mut Ctx, group: Option<String>| {
        ctx.menu_move = Some((
            Drag::for_folder_move(env.profile_name, row_index, row_id),
            Target {
                group,
                slot: rows.len(),
            },
        ));
    };
    if parent_name.is_some()
        && ui
            .button("Move to top level")
            .on_hover_text("Take this folder out of the folder around it.")
            .clicked()
    {
        move_to(ctx, None);
        ui.close_menu();
    }
    let others: Vec<&String> = env
        .profile_names
        .iter()
        .filter(|name| name.as_str() != env.profile_name)
        .collect();
    if !others.is_empty() {
        ui.menu_button("Copy to profile", |ui| {
            style_entry_menu(ui);
            for name in others {
                if ui
                    .button(name)
                    .on_hover_text(
                        "Adds an independent copy of this folder and everything in it at the top \
                         of that profile.",
                    )
                    .clicked()
                {
                    ctx.copy_folder = Some((row_id.to_owned(), name.clone()));
                    ui.close_menu();
                }
            }
        });
    }
    let destinations: Vec<&String> = rows
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            *index != row_index && !crate::state::folders::is_inside(rows, *index, row_index)
        })
        .filter_map(|(_, row)| match row {
            ModOrGroup::Group { group_name, .. } => Some(group_name),
            ModOrGroup::Individual(_) => None,
        })
        .filter(|name| Some(name.as_str()) != parent_name)
        .collect();
    if destinations.is_empty() {
        return;
    }
    ui.menu_button("Move into folder", |ui| {
        style_entry_menu(ui);
        for name in destinations {
            let tint = env.group_tints.get(name).and_then(|tint| tint.as_deref());
            let color = mod_list_style::group_header_text_color(ui, tint)
                .unwrap_or_else(|| ui.visuals().text_color());
            if ui
                .button(egui::RichText::new(name).color(color))
                .on_hover_text("Moves the folder and everything in it.")
                .clicked()
            {
                move_to(ctx, Some(name.clone()));
                ui.close_menu();
            }
        }
    });
}

/// What a group header shows about its members, collapsed or not.
struct GroupSummary {
    has_error: bool,
    diagnostic: Option<crate::gui::diagnostics::BadgeDiagnostic>,
    issue_tooltip: Option<String>,
    /// A member is an error or unavailable, so the header badge is not just a fix.
    has_error_or_unavailable: bool,
    /// An enabled PAK fix in the group loses to the mod it patches.
    has_fix_overridden: bool,
    update_count: usize,
    /// A member matches the search even though the collapsed group hides it.
    matching_search: bool,
}

fn group_summary(
    env: &RowEnv,
    contents: &[(Option<&crate::state::ModGroup>, bool)],
) -> GroupSummary {
    let (search_text, updates) = (env.search, env.updates);
    // Check effectively enabled members even when the group is collapsed.
    let group_has_error;
    let group_has_error_or_unavailable;
    let group_has_fix_overridden;
    let mut group_diagnostic = None;
    // Every mod in the folder and the folders inside it, with whether it is really on.
    let members = || {
        contents.iter().flat_map(|(group, enabled)| {
            group
                .iter()
                .flat_map(|group| &group.mods)
                .map(move |mc| (mc, *enabled, mc.enabled))
        })
    };
    let group_issue_tooltip = {
        let mut errors = 0;
        let mut unavailable = 0;
        let mut overridden = 0;
        for (mc, enabled, member_enabled) in members() {
            if crate::gui::native_mods::not_in_mods_list(&mc.spec) {
                continue;
            }
            let issues = visible_mod_row_issues(enabled, member_enabled, || {
                let info = env.row_info(&mc.spec);
                env.row_issues(mc, &info)
            });
            group_diagnostic = group_diagnostic.max(issues.diagnostic());
            if issues.has_error() {
                errors += 1;
            } else if issues.unavailable.is_some() {
                unavailable += 1;
            } else if enabled && member_enabled && env.issues.overridden_pak_fix(&mc.id).is_some() {
                // Same rule as the row badge: a worse issue on the row wins.
                overridden += 1;
            }
        }
        group_has_error = errors > 0;
        group_has_error_or_unavailable = errors + unavailable > 0;
        group_has_fix_overridden = overridden > 0;
        let base = match (errors, unavailable) {
            (0, 0) => None,
            (0, n) => Some(format!(
                "{n} unavailable mod{}",
                if n == 1 { "" } else { "s" }
            )),
            (n, 0) => Some(format!(
                "{n} mod{} with errors",
                if n == 1 { "" } else { "s" }
            )),
            (n, m) => Some(format!(
                "{n} mod{} with errors; {m} unavailable",
                if n == 1 { "" } else { "s" }
            )),
        };
        let fixes = (overridden > 0).then(|| {
            format!(
                "{overridden} fix{} overridden by {}",
                if overridden == 1 { "" } else { "es" },
                if overridden == 1 {
                    "its mod"
                } else {
                    "their mods"
                }
            )
        });
        match (base, fixes) {
            (Some(base), Some(fixes)) => Some(format!("{base}; {fixes}")),
            (base, fixes) => base.or(fixes),
        }
    };
    if group_has_fix_overridden {
        // Lowest priority: any real error or unavailable mod keeps its own target.
        group_diagnostic =
            group_diagnostic.max(Some(crate::gui::diagnostics::BadgeDiagnostic::PakFixes));
    }
    let group_update_count = if group_issue_tooltip.is_none() {
        members()
            .filter(|(mc, enabled, member_enabled)| {
                *enabled && *member_enabled && updates.contains_key(&mc.spec.url)
            })
            .count()
    } else {
        0
    };
    // Match children even when the collapsing group does not render their rows.
    let search_needle = search_text.to_lowercase();
    let matching_mod_in_group = !search_needle.trim().is_empty()
        && members().any(|(mc, ..)| {
            let display_name = env
                .row_info(&mc.spec)
                .map(|info| info.name)
                .unwrap_or_else(|| mc.spec.url.clone());
            display_name.to_lowercase().contains(&search_needle)
        });
    GroupSummary {
        has_error: group_has_error,
        diagnostic: group_diagnostic,
        issue_tooltip: group_issue_tooltip,
        has_error_or_unavailable: group_has_error_or_unavailable,
        has_fix_overridden: group_has_fix_overridden,
        update_count: group_update_count,
        matching_search: matching_mod_in_group,
    }
}

/// The member rows inside an open group.
#[allow(clippy::too_many_arguments)]
fn group_members(
    env: &mut RowEnv,
    ctx: &mut Ctx,
    ui: &mut Ui,
    group: &mut crate::state::ModGroup,
    group_name: &str,
    group_entry_id: &str,
    enabled: bool,
    selected_group_tint: Option<&str>,
    fully_open: bool,
) {
    let RowEnv {
        profile_name,
        sorting_config,
        recent_changes,
        newest_first,
        store,
        row_tint,
        ..
    } = *env;
    let order = if let Some(recent) = &recent_changes {
        sorted_recent_indices(group.mods.iter().map(Some), newest_first, |mc| {
            recent.rank(&mc.id, &mc.spec.url)
        })
    } else {
        sorted_mod_indices(
            group.mods.iter().map(Some),
            sorting_config.as_ref(),
            |spec| store.get_mod_info(spec),
        )
    };
    let external_drag = group_controls::external_file_drag(ui.ctx());
    for (visual_index, index) in order.into_iter().enumerate() {
        if crate::gui::native_mods::not_in_mods_list(&group.mods[index].spec) {
            continue;
        }
        let drag_preview_key = group.mods[index].id.clone();
        let member = Drag::paint_row(
            ui,
            profile_name,
            Some(group_name),
            index,
            &drag_preview_key,
            |ui| {
                let base_frame = mod_list_style::row_frame(
                    ui,
                    visual_index,
                    false,
                    selected_group_tint,
                    true,
                    false,
                );
                let frame = if Drag::is_selected(ui.ctx(), profile_name, &group.mods[index].id) {
                    mod_list_style::selected_row_frame(ui, base_frame)
                } else {
                    base_frame
                };
                show_issue_tinted_row(ui, frame, row_tint, true, |ui, removal_hover| {
                    ui.set_min_width(ui.available_width());
                    ui.push_id(("group", group_name, index), |ui| {
                        ui.horizontal(|ui| {
                            if sorting_config.is_none() {
                                Drag::handle(
                                    ui,
                                    profile_name,
                                    Some(group_name),
                                    index,
                                    &group.mods[index].id,
                                    false,
                                );
                            }
                            ui.scope(|ui| {
                                ui.visuals_mut().widgets.hovered.weak_bg_fill = colors::DARK_RED;
                                ui.visuals_mut().widgets.active.weak_bg_fill = colors::DARKER_RED;
                                let response = icon_buttons::delete_button(ui)
                                    .on_hover_text_at_pointer("Remove mod from this folder");
                                removal_hover.record(&response);
                                if response.clicked() {
                                    ctx.btn_remove = Some((Some(group_name.to_owned()), index));
                                }
                            });
                            mod_row::mod_row(
                                env,
                                ctx,
                                ui,
                                Some(group_name),
                                Some(group_entry_id),
                                enabled,
                                index,
                                &mut group.mods[index],
                            );
                        });
                    })
                })
                .inner
            },
        );

        // Wait for the expansion animation so scrolling uses the full row position.
        if fully_open
            && ctx.show_target.as_ref().is_some_and(|t| {
                t.group_entry_id.as_deref() == Some(group_entry_id)
                    && t.mod_id == group.mods[index].id
            })
        {
            member.response.scroll_to_me(Some(egui::Align::Center));
            ctx.show_target = None;
        }
        if sorting_config.is_none() {
            group_controls::row_target(
                ui,
                &member.response,
                &mut ctx.drag,
                Some(group_name),
                index,
            );
            if external_drag.hovering || external_drag.dropping {
                group_drop_target::render_external_member_target(
                    ui,
                    &member.response,
                    group_name,
                    &group.mods[index].id,
                    &mut ctx.file_group,
                );
            }
        }
    }
}
