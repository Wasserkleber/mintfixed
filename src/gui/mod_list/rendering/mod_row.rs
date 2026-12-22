//! One row of the Mods list: toggle, version, priority, badges, name and tags.
use super::*;
use crate::state::config::ModTagDisplay;

#[allow(clippy::too_many_arguments)]
pub(super) fn mod_row(
    env: &mut RowEnv,
    ctx: &mut Ctx,
    ui: &mut Ui,
    group: Option<&str>,
    group_entry_id: Option<&str>,
    parent_enabled: bool,
    row_index: usize,
    mc: &mut ModConfig,
) {
    let RowEnv {
        profile_name,
        sorting_config,
        store,
        search: search_text,
        integrate_rid,
        issues,
        updates,
        group_tints: group_tint_snapshot,
        group_profile_indices,
        row_tint,
        ..
    } = *env;
    if sorting_config.is_none() {
        Drag::selection_checkbox(ui, profile_name, &mc.id);
    }
    let mut enabled = mc.enabled;
    let group_control_tint = group
        .filter(|_| sorting_config.is_none())
        .and_then(|name| group_tint_snapshot.get(name))
        .and_then(|color| color.as_deref())
        .map(|color| mod_list_style::swatch_color(Some(color), ui.visuals().dark_mode));
    // No member of a disabled group loads: dim every one of them alike, so the whole
    // group reads as off and only the toggle tells enabled members from disabled
    // ones. Lowering the opacity of the row covers the toggle, version selector,
    // priority, name, tags and icons at once.
    let dimmed = !parent_enabled;
    if !enabled || dimmed {
        let vis = ui.visuals_mut();
        vis.override_text_color = Some(vis.text_color());
        vis.hyperlink_color = vis.text_color();
    }
    if dimmed {
        ui.set_opacity(0.55);
    }

    if ui
        .add(toggle_switch(&mut enabled))
        .on_hover_text_at_pointer(if parent_enabled {
            "Enabled?"
        } else {
            "Member enabled? The parent folder is disabled in this profile."
        })
        .changed()
    {
        mc.enabled = enabled;
        ctx.needs_save = true;
    }

    if issues.duplicate(group, row_index)
        && icon_buttons::warning_button(ui)
            .on_hover_text("Remove this duplicate entry")
            .clicked()
    {
        ctx.btn_remove = Some((group.map(str::to_owned), row_index));
    }

    let info = env.row_info(&mc.spec);

    let mod_row_errors =
        visible_mod_row_issues(parent_enabled, enabled, || env.row_issues(mc, &info));
    // Use the same issue priority and accent for row controls as for the background.
    let issue_tint = ModRowTint::from_issues(
        mod_row_errors.has_error(),
        mod_row_errors.unavailable.is_some(),
    )
    .with_fix_overridden(parent_enabled && enabled && issues.overridden_pak_fix(&mc.id).is_some());
    let issue_control_tint = issue_tint
        .accent(ui.visuals().dark_mode)
        .or(group_control_tint);
    if enabled
        && parent_enabled
        && let Some(req) = integrate_rid
    {
        install_progress(ui, req.state.get(&mc.spec));
    }

    let mut toggle_from_menu = false;
    // Shared by rows with and without metadata: they differ only in the shown
    // name, the provider badge before it and the tags after it.
    macro_rules! copy_source_button {
        () => {
            if icon_buttons::copy_url_button(ui, issue_control_tint)
                .on_hover_text_at_pointer(if Drag::is_local_mod_path(&mc.spec.url) {
                    "Copy file path"
                } else {
                    "Copy URL"
                })
                .clicked()
            {
                ui.ctx().copy_text(mc.spec.url.to_string());
                crate::gui::LastAction::queue_success(
                    ui.ctx(),
                    if Drag::is_local_mod_path(&mc.spec.url) {
                        "File path copied to clipboard".into()
                    } else {
                        "Mod URL copied to clipboard".into()
                    },
                );
            }
        };
    }
    macro_rules! name_and_badges {
        ($name:expr) => {
            let search = searchable_text($name, search_text, {
                TextFormat {
                    color: ui.visuals().hyperlink_color,
                    ..Default::default()
                }
            });

            // A name must not run into what follows it: a row wider than the list would
            // also push the tags of every row below it out of view.
            let has_badge = mod_row_errors.has_error()
                || mod_row_errors.unavailable.is_some()
                || (parent_enabled
                    && enabled
                    && (issues.overridden_pak_fix(&mc.id).is_some()
                        || updates.contains_key(&mc.spec.url)));
            let after_name = space_after_name(
                ui,
                has_badge,
                group.filter(|_| sorting_config.is_some()),
                mc.description
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty()),
                info.as_ref().map(|info| (info, env.mod_tags)),
            );
            let name_width = (ui.available_width() - after_name).max(MIN_NAME_WIDTH);
            let shortened =
                widget_style::text_width(ui, $name, egui::FontId::default()) > name_width;
            let mut res = ui
                .scope(|ui| {
                    ui.set_max_width(name_width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    Drag::select_name(
                        ui,
                        profile_name,
                        &mc.id,
                        search.job,
                        &mc.spec.url,
                        sorting_config.is_none(),
                    )
                })
                .inner;
            if shortened {
                res = res.on_hover_text($name);
            }
            row_tint.set(issue_tint);
            if mod_row_errors.has_error() || mod_row_errors.unavailable.is_some() {
                let tooltip = mod_row_errors.tooltip();
                let badge = if mod_row_errors.has_error() {
                    icon_buttons::mod_row_error_badge(ui)
                } else {
                    icon_buttons::mod_row_unavailable_badge(ui)
                };
                if icon_buttons::mod_row_issue_tooltip(badge, &tooltip, mod_row_errors.has_error())
                    .clicked()
                {
                    ctx.open_badge_diagnostics = mod_row_errors.diagnostic();
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(
                            egui::Id::new("mintfixed-mod-error-focus"),
                            (mc.spec.clone(), Instant::now()),
                        )
                    });
                    ui.ctx().request_repaint();
                }
            } else if parent_enabled
                && enabled
                && let Some(fix) = issues.overridden_pak_fix(&mc.id)
            {
                let reason = format!(
                    "{} wins (priority {} vs {}); this fix does nothing.",
                    fix.mod_name, fix.mod_priority, fix.fix_priority
                );
                let badge = icon_buttons::mod_row_fix_overridden_badge(ui);
                if icon_buttons::mod_row_issue_tooltip(badge, &reason, false).clicked() {
                    ctx.open_badge_diagnostics =
                        Some(crate::gui::diagnostics::BadgeDiagnostic::PakFixes);
                }
            } else if parent_enabled
                && enabled
                && let Some(tooltip) = updates.get(&mc.spec.url)
                && icon_buttons::mod_row_update_badge(ui, tooltip).clicked()
            {
                ctx.open_updates = true;
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        egui::Id::new("mintfixed-mod-update-focus"),
                        mc.spec.url.clone(),
                    )
                });
                ui.ctx().request_repaint();
            }
            // Draw membership next to the name, before the trailing metadata tags.
            if sorting_config.is_some()
                && let Some(group) = group
            {
                let tint = group_tint_snapshot
                    .get(group)
                    .and_then(|tint| tint.as_deref());
                match sorted_group_label(ui, group, parent_enabled, tint) {
                    Some(ContextEntryAction::Toggle) => ctx.toggle_sorted_group = true,
                    Some(ContextEntryAction::Remove) => {
                        if let Some(index) =
                            group_entry_id.and_then(|id| group_profile_indices.get(id))
                        {
                            ctx.btn_remove = Some((None, *index));
                        }
                    }
                    None => {}
                }
            }
            if search.is_match && ctx.scroll_to_match {
                res.scroll_to_me(None);
                ctx.scroll_to_match = false;
            }
            toggle_from_menu |= env.move_menu(
                ctx,
                &res,
                (group, group_entry_id),
                row_index,
                &mc.id,
                &mc.spec.url,
                enabled,
            );
            if let Some(ignore) = ctx.ignore_dependencies.take() {
                if ignore {
                    let missing = issues.missing_dependencies(group_entry_id, &mc.id);
                    mc.ignored_dependencies.extend_from_slice(missing);
                } else {
                    mc.ignored_dependencies.clear();
                }
                ctx.needs_save = true;
                ui.ctx().request_repaint();
            }
        };
    }
    if let Some(info) = &info {
        version_and_priority(ui, ctx, store, mc, info, row_index, issue_control_tint);
        copy_source_button!();

        if enabled && parent_enabled {
            let missing = issues.missing_dependencies(group_entry_id, &mc.id);
            if let Some(warning) = missing_dependencies_button(ui, ctx, missing) {
                // The same menu as on the name.
                toggle_from_menu |= env.move_menu(
                    ctx,
                    &warning,
                    (group, group_entry_id),
                    row_index,
                    &mc.id,
                    &mc.spec.url,
                    enabled,
                );
            }
        }

        provider_badge(
            ui,
            env.modio_texture,
            info.provider,
            !enabled || dimmed,
            issue_control_tint,
        );

        name_and_badges!(&info.name);

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(description) = mc
                .description
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                && description_help_button(ui, description, issue_control_tint)
            {
                mc.description = None;
                ctx.needs_save = true;
                ui.ctx().request_repaint();
            }
            mod_tags::render_mod_tags(
                ui,
                info,
                env.mod_tags,
                search_text,
                &mut ctx.scroll_to_match,
            );
        });
    } else {
        copy_source_button!();

        name_and_badges!(&mc.spec.url);
        if let Some(description) = mc
            .description
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            && description_help_button(ui, description, issue_control_tint)
        {
            mc.description = None;
            ctx.needs_save = true;
            ui.ctx().request_repaint();
        }
    }
    if toggle_from_menu {
        mc.enabled = !enabled;
        ctx.needs_save = true;
        ui.ctx().request_repaint();
    }
}

/// Names are not shortened further than this, however narrow the window is.
const MIN_NAME_WIDTH: f32 = 60.0;

/// Width of everything that comes after a mod's name in its row.
fn space_after_name(
    ui: &Ui,
    has_badge: bool,
    folder_label: Option<&str>,
    has_description: bool,
    tags: Option<(&ModInfo, ModTagDisplay)>,
) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    // The tag area follows even when it is empty.
    let mut width = gap;
    if has_badge {
        // The longest badge text, so the name does not change length with the badge.
        let text =
            widget_style::text_width(ui, "Update available", egui::FontId::proportional(11.0));
        width += text + 24.0 + gap;
    }
    if let Some(folder) = folder_label {
        let text = widget_style::text_width(ui, folder, egui::TextStyle::Body.resolve(ui.style()));
        width += text.min(180.0) + 10.0 + gap;
    }
    if has_description {
        width += 18.0 + gap;
    }
    width
        + tags.map_or(0.0, |(info, display)| {
            mod_tags::mod_tags_width(ui, info, display)
        })
}

/// Download progress of this mod during an installation.
fn install_progress(ui: &mut Ui, progress: Option<&SpecFetchProgress>) {
    let (accent, track) = if ui.visuals().dark_mode {
        (
            egui::Color32::from_rgb(49, 126, 89),
            egui::Color32::from_rgb(65, 68, 72),
        )
    } else {
        (
            egui::Color32::from_rgb(45, 119, 82),
            egui::Color32::from_rgb(220, 223, 225),
        )
    };
    ui.scope(|ui| {
        ui.visuals_mut().extreme_bg_color = track;
        let bar = |fraction| {
            egui::ProgressBar::new(fraction)
                .desired_width(100.0)
                .fill(accent)
                .corner_radius(4_u8)
        };
        match progress {
            Some(SpecFetchProgress::Progress { progress, size }) => {
                let fraction = if *size == 0 {
                    0.0
                } else {
                    *progress as f32 / *size as f32
                };
                ui.add(bar(fraction).show_percentage());
            }
            Some(SpecFetchProgress::Complete) => {
                ui.add(bar(1.0));
            }
            None => {
                ui.add(egui::Spinner::new().color(accent));
            }
        }
    });
}

/// The version selector (pinned or latest) and the load priority of a mod with metadata.
fn version_and_priority(
    ui: &mut Ui,
    ctx: &mut Ctx,
    store: &crate::providers::ModStore,
    mc: &mut ModConfig,
    info: &ModInfo,
    row_index: usize,
    issue_control_tint: Option<Color32>,
) {
    if info.provider == "file" {
        ui.scope(|ui| {
            mod_list_style::tint_group_member_controls(ui, issue_control_tint);
            ui.add_enabled_ui(false, |ui| {
                egui::ComboBox::from_id_salt(row_index)
                    .selected_text("latest")
                    .show_ui(ui, |_| {})
                    .response
                    .on_disabled_hover_text("Local files do not support version selection.");
            });
        });
    } else {
        let previous_spec = mc.spec.clone();
        let pinned = crate::providers::modio::pinned_file(&mc.spec.url).is_some();
        ui.scope(|ui| {
            mod_list_style::tint_group_member_controls(ui, issue_control_tint);
            egui::ComboBox::from_id_salt(row_index)
                .selected_text(if pinned {
                    format!(
                        "Pinned: {}",
                        store.get_version_name(&mc.spec).unwrap_or_else(|| mc
                            .spec
                            .url
                            .rsplit('/')
                            .next()
                            .unwrap_or_default()
                            .to_owned())
                    )
                } else {
                    store.get_version_name(&mc.spec).unwrap_or_default()
                })
                .show_ui(ui, |ui| {
                    crate::gui::widget_style::apply_menu_selection(ui);
                    ui.selectable_value(
                        &mut mc.spec.url,
                        info.spec.url.to_string(),
                        if pinned {
                            "Return to latest".to_owned()
                        } else {
                            store.get_version_name(&info.spec).unwrap_or_default()
                        },
                    );
                    for version in info.versions.iter().rev() {
                        ui.selectable_value(
                            &mut mc.spec.url,
                            version.url.to_string(),
                            store.get_version_name(version).unwrap_or_default(),
                        );
                    }
                });
        });

        ctx.needs_save |= mc.spec != previous_spec;
    }

    ui.scope(|ui| {
        mod_list_style::tint_group_member_controls(ui, issue_control_tint);
    ui.style_mut().spacing.interact_size.x = 30.;
    let dark = ui.visuals().dark_mode;
    match priority_preview_value(ui, mc.priority).cmp(&0) {
        std::cmp::Ordering::Less => {
            ui.visuals_mut().override_text_color = Some(if dark {
                Color32::LIGHT_RED
            } else {
                Color32::DARK_RED
            });
        }
        std::cmp::Ordering::Greater => {
            ui.visuals_mut().override_text_color = Some(if dark {
                Color32::LIGHT_GREEN
            } else {
                Color32::DARK_GREEN
            });
        }
        _ => {}
    }
    let previous_priority = mc.priority;
    priority_drag_value(ui, &mut mc.priority)
        .on_hover_text_at_pointer("Load Priority\nIn case of asset conflict, mods with higher priority take precedent.\nCan have duplicate values.",);
    if mc.priority != previous_priority {
        ctx.needs_save = true;
    }
});
}

/// A warning button that adds the dependencies this mod is missing.
fn missing_dependencies_button(
    ui: &mut Ui,
    ctx: &mut Ctx,
    // ModHub requirements can be fulfilled by one enabled alternative.
    missing_deps: &[ModSpecification],
) -> Option<egui::Response> {
    if missing_deps.is_empty() {
        return None;
    }
    let mut msg = "Add missing dependencies:".to_string();
    for dep in missing_deps {
        msg.push('\n');
        if let Some(rule) = dep.replacement_rule() {
            if rule.dependency_warning.is_empty() {
                msg.push_str(&format!(
                    "{} (recommended: {})",
                    rule.original_name, rule.replacement_name
                ));
            } else {
                msg.push_str(&rule.dependency_warning);
            }
        } else {
            msg.push_str(&dep.url);
        }
    }
    let response = icon_buttons::warning_button(ui).on_hover_text(msg);
    if response.clicked() {
        ctx.add_deps = Some(
            missing_deps
                .iter()
                .map(|dep| {
                    if let Some(rule) = dep.replacement_rule() {
                        ModSpecification::new(rule.replacement.clone())
                    } else {
                        dep.clone()
                    }
                })
                .collect(),
        );
    }
    Some(response)
}

/// The mod.io logo, globe or folder before the name, by provider.
fn provider_badge(
    ui: &mut Ui,
    modio_texture: &mut Option<egui::TextureHandle>,
    provider: &str,
    faded: bool,
    issue_control_tint: Option<Color32>,
) {
    match provider {
        "modio" => {
            let texture: &egui::TextureHandle = modio_texture.get_or_insert_with(|| {
                let image = image::load_from_memory(MODIO_LOGO_PNG).unwrap();
                let size = [image.width() as _, image.height() as _];
                let image_buffer = image.to_rgba8();
                let pixels = image_buffer.as_flat_samples();
                let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());

                ui.ctx()
                    .load_texture("modio-logo", image, Default::default())
            });
            let mut img = egui::Image::new(texture).fit_to_exact_size([16.0, 16.0].into());
            if faded {
                img = img.tint(Color32::LIGHT_RED);
            }
            ui.add(img);
        }
        "http" => {
            ui.label("🌐");
        }
        "file" => {
            icon_buttons::folder_badge(ui, issue_control_tint);
        }
        _ => unimplemented!("unimplemented provider kind"),
    }
}
