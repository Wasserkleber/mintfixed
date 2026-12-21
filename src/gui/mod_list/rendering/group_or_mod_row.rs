//! One profile entry of the manual Mods list: a loose mod, or a group header with its members.
use super::*;

pub(super) fn group_or_mod_row(
    env: &mut RowEnv,
    groups: &mut BTreeMap<String, crate::state::ModGroup>,
    ctx: &mut Ctx,
    ui: &mut Ui,
    mc: &mut ModOrGroup,
    row_index: usize,
    removal_hover: &mod_list_style::RemovalHover,
) {
    let RowEnv {
        profile_name,
        sorting_config,
        row_tint,
        ..
    } = *env;
    ui.scope(|ui| {
        ui.visuals_mut().widgets.hovered.weak_bg_fill = colors::DARK_RED;
        ui.visuals_mut().widgets.active.weak_bg_fill = colors::DARKER_RED;
        let response = match &*mc {
            ModOrGroup::Group { group_name, .. } => icon_buttons::detach_button(ui)
                .on_hover_text_at_pointer(format!(
                    "Detach group \"{group_name}\" from this profile. The group and its mods are \
                     kept and stay in other profiles; you can attach it again."
                )),
            ModOrGroup::Individual(_) => icon_buttons::delete_button(ui)
                .on_hover_text_at_pointer("Remove mod from this profile"),
        };
        removal_hover.record(&response);
        if response.clicked() {
            ctx.btn_remove = Some((None, row_index, GroupRemovalMode::Confirm));
        };
    });

    match mc {
        ModOrGroup::Individual(mc) => {
            let row = ui.push_id(("mod", row_index), |ui| {
                mod_row::mod_row(env, ctx, ui, None, None, true, row_index, mc, None);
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
        ModOrGroup::Group {
            id: group_entry_id,
            group_name,
            enabled,
            member_overrides,
            ..
        } => {
            if ui
                .add(toggle_switch(enabled))
                .on_hover_text_at_pointer(if *enabled {
                    "Enabled?"
                } else {
                    "Enabled? While the group is off, its mods are not installed, so their \
                     warnings and update badges are hidden."
                })
                .changed()
            {
                ctx.needs_save = true;
            }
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
            let group_member_count = groups.get(group_name).map_or(0, |group| group.mods.len());
            let GroupSummary {
                has_error: group_has_error,
                diagnostic: group_diagnostic,
                issue_tooltip: group_issue_tooltip,
                has_error_or_unavailable: group_has_error_or_unavailable,
                has_fix_overridden: group_has_fix_overridden,
                update_count: group_update_count,
                matching_search: matching_mod_in_group,
            } = group_summary(env, groups.get(group_name), *enabled, member_overrides);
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
                        if sorting_config.is_none()
                            && Drag::selection_mode(ui.ctx(), profile_name)
                            && let Some(group) = groups.get(group_name)
                        {
                            let ids: Vec<_> = group
                                .mods
                                .iter()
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
                        match group_context_menu(&title_response, *enabled) {
                            Some(ContextEntryAction::Toggle) => {
                                *enabled = !*enabled;
                                ctx.needs_save = true;
                                ui.ctx().request_repaint();
                            }
                            Some(ContextEntryAction::Remove) => {
                                ctx.btn_remove = Some((None, row_index, GroupRemovalMode::Confirm));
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
                        group_members(
                            env,
                            ctx,
                            ui,
                            groups.get_mut(group_name).unwrap(),
                            group_name,
                            group_entry_id,
                            *enabled,
                            member_overrides,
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
                row_index,
                sorting_config.is_none(),
                env.groups_to_open,
                &mut ctx.file_group,
                &mut ctx.drag,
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
    group: Option<&crate::state::ModGroup>,
    enabled: bool,
    overrides: &MemberOverrides,
) -> GroupSummary {
    let (search_text, updates) = (env.search, env.updates);
    // Check effectively enabled members even when the group is collapsed.
    let mut group_has_error = false;
    let mut group_has_error_or_unavailable = false;
    let mut group_has_fix_overridden = false;
    let mut group_diagnostic = None;
    let group_issue_tooltip = group.and_then(|group| {
        let mut errors = 0;
        let mut unavailable = 0;
        let mut overridden = 0;
        for mc in &group.mods {
            if crate::gui::native_mods::not_in_mods_list(&mc.spec) {
                continue;
            }
            let issues = visible_mod_row_issues(enabled, overrides.enabled(mc), || {
                let info = env.row_info(&mc.spec);
                env.row_issues(mc, &info)
            });
            group_diagnostic = group_diagnostic.max(issues.diagnostic());
            if issues.has_error() {
                errors += 1;
            } else if issues.unavailable.is_some() {
                unavailable += 1;
            } else if enabled
                && overrides.enabled(mc)
                && env.issues.overridden_pak_fix(&mc.id).is_some()
            {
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
                if overridden == 1 { "its mod" } else { "their mods" }
            )
        });
        match (base, fixes) {
            (Some(base), Some(fixes)) => Some(format!("{base}; {fixes}")),
            (base, fixes) => base.or(fixes),
        }
    });
    if group_has_fix_overridden {
        // Lowest priority: any real error or unavailable mod keeps its own target.
        group_diagnostic =
            group_diagnostic.max(Some(crate::gui::diagnostics::BadgeDiagnostic::PakFixes));
    }
    let group_update_count = if enabled && group_issue_tooltip.is_none() {
        group.map_or(0, |group| {
            group
                .mods
                .iter()
                .filter(|mc| overrides.enabled(mc) && updates.contains_key(&mc.spec.url))
                .count()
        })
    } else {
        0
    };
    // Match children even when the collapsing group does not render their rows.
    let search_needle = search_text.to_lowercase();
    let matching_mod_in_group = !search_needle.trim().is_empty()
        && group.is_some_and(|group| {
            group.mods.iter().any(|mc| {
                let display_name = env
                    .row_info(&mc.spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| mc.spec.url.clone());
                display_name.to_lowercase().contains(&search_needle)
            })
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
    member_overrides: &mut MemberOverrides,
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
            Some(member_overrides),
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
                                    .on_hover_text_at_pointer(member_delete_tooltip(
                                        group_name,
                                        env.group_users.get(group_name).copied().unwrap_or(0),
                                    ));
                                removal_hover.record(&response);
                                if response.clicked() {
                                    let mode = GroupRemovalMode::from_delete_button(
                                        ui.input(|input| input.modifiers),
                                    );
                                    ctx.btn_remove =
                                        Some((Some(group_name.to_owned()), index, mode));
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
                                Some(member_overrides),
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
