|ctx: &mut Ctx,
                 ui: &mut Ui,
                 group: Option<&str>,
                 group_entry_id: Option<&str>,
                 parent_enabled: bool,
                 row_index: usize,
                 mc: &mut ModConfig,
                 overrides: Option<&mut MemberOverrides>| {
                    if sorting_config.is_none() {
                        Drag::selection_checkbox(ui, profile_name, &mc.id);
                    }
                    let mut enabled = overrides.as_ref().map_or(mc.enabled, |o| o.enabled(mc));
                    let group_control_tint = group
                        .filter(|_| sorting_config.is_none())
                        .and_then(|name| group_tint_snapshot.get(name))
                        .and_then(|color| color.as_deref())
                        .map(|color| {
                            mod_list_style::swatch_color(Some(color), ui.visuals().dark_mode)
                        });
                    if !enabled {
                        let vis = ui.visuals_mut();
                        vis.override_text_color = Some(vis.text_color());
                        vis.hyperlink_color = vis.text_color();
                    }

                    if ui
                        .add(toggle_switch(&mut enabled))
                        .on_hover_text_at_pointer(if parent_enabled {
                            "Enabled?"
                        } else {
                            "Member enabled? The parent group is disabled in this profile."
                        })
                        .changed()
                    {
                        if let Some(overrides) = overrides {
                            overrides.set(mc, enabled);
                        } else {
                            mc.enabled = enabled;
                        }
                        ctx.needs_save = true;
                    }

                    /*
                    if ui
                        .add(egui::Checkbox::without_text(&mut mc.required))
                        .changed()
                    {
                        needs_save = true;
                    }
                    */

                    if issues.duplicate(group, row_index)
                        && icon_buttons::warning_button(ui)
                            .on_hover_text("Remove this duplicate entry")
                            .clicked()
                    {
                        // Duplicate-warning removal is not the explicit delete shortcut.
                        ctx.btn_remove = Some((group.map(str::to_owned), row_index, GroupRemovalMode::Confirm));
                    }

                    let info = cached_row_info!(self, &mc.spec);

                    let mod_row_errors = visible_mod_row_issues(parent_enabled, enabled, || {
                        collect_mod_row_errors!(self, mc, info)
                    });
                    // Use the same issue priority and accent for row controls as for the background.
                    let issue_tint = ModRowTint::from_issues(
                        mod_row_errors.has_error(),
                        mod_row_errors.unavailable.is_some(),
                    );
                    let issue_control_tint = issue_tint
                        .accent(ui.visuals().dark_mode)
                        .or(group_control_tint);
                    if enabled && parent_enabled && let Some(req) = &self.install_state.integrate_rid {
                        let (accent, track) = if ui.visuals().dark_mode {
                            (egui::Color32::from_rgb(49, 126, 89), egui::Color32::from_rgb(65, 68, 72))
                        } else {
                            (egui::Color32::from_rgb(45, 119, 82), egui::Color32::from_rgb(220, 223, 225))
                        };
                        ui.scope(|ui| {
                            ui.visuals_mut().extreme_bg_color = track;
                            let bar = |fraction| {
                                egui::ProgressBar::new(fraction)
                                    .desired_width(100.0)
                                    .fill(accent)
                                    .corner_radius(4_u8)
                            };
                            match req.state.get(&mc.spec) {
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

                    if let Some(info) = &info {
                        if info.provider == "file" {
                            ui.scope(|ui| {
                                mod_list_style::tint_group_member_controls(ui, issue_control_tint);
                                ui.add_enabled_ui(false, |ui| {
                                    egui::ComboBox::from_id_salt(row_index)
                                        .selected_text("latest")
                                        .show_ui(ui, |_| {})
                                        .response
                                        .on_disabled_hover_text(
                                            "Local files do not support version selection.",
                                        );
                                });
                            });
                        } else {
                            let previous_spec = mc.spec.clone();
                            let pinned = crate::providers::modio::pinned_file(&mc.spec.url).is_some();
                            ui.scope(|ui| {
                                mod_list_style::tint_group_member_controls(ui, issue_control_tint);
                                egui::ComboBox::from_id_salt(row_index)
                                    .selected_text(
                                        if pinned {
                                            format!("Pinned: {}", self.state.store.get_version_name(&mc.spec).unwrap_or_else(|| mc.spec.url.rsplit('/').next().unwrap_or_default().to_owned()))
                                        } else {
                                            self.state.store.get_version_name(&mc.spec).unwrap_or_default()
                                        },
                                    )
                                    .show_ui(ui, |ui| {
                                        crate::gui::widget_style::apply_menu_selection(ui);
                                        ui.selectable_value(
                                            &mut mc.spec.url,
                                            info.spec.url.to_string(),
                                            if pinned { "Return to latest".to_owned() } else {
                                                self.state.store.get_version_name(&info.spec).unwrap_or_default()
                                            },
                                        );
                                        for version in info.versions.iter().rev() {
                                            ui.selectable_value(
                                                &mut mc.spec.url,
                                                version.url.to_string(),
                                                self.state
                                                    .store
                                                    .get_version_name(version)
                                                    .unwrap_or_default(),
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

                        if icon_buttons::copy_url_button(ui, issue_control_tint)
                            .on_hover_text_at_pointer(if Drag::is_local_mod_path(&mc.spec.url) {
                                "Copy file path"
                            } else {
                                "Copy URL"
                            })
                            .clicked()
                        {
                            ui.ctx().copy_text(mc.spec.url.to_string());
                            crate::gui::LastAction::queue_success(ui.ctx(), if Drag::is_local_mod_path(&mc.spec.url) {
                                "File path copied to clipboard".into()
                            } else {
                                "Mod URL copied to clipboard".into()
                            });
                        }

                        if enabled && parent_enabled {
                            // ModHub requirements can be fulfilled by one enabled alternative.
                            let missing_deps = issues.missing_dependencies(group_entry_id, &mc.id);

                            if !missing_deps.is_empty() {
                                let mut msg = "Add missing dependencies:".to_string();
                                for dep in missing_deps {
                                    msg.push('\n');
                                    if let Some(rule) = dep.replacement_rule() {
                                        if rule.dependency_warning.is_empty() {
                                            msg.push_str(&format!("{} (recommended: {})", rule.original_name, rule.replacement_name));
                                        } else {
                                            msg.push_str(&rule.dependency_warning);
                                        }
                                    } else {
                                        msg.push_str(&dep.url);
                                    }
                                }
                                if icon_buttons::warning_button(ui)
                                    .on_hover_text(msg)
                                    .clicked()
                                {
                                    ctx.add_deps = Some(missing_deps.iter()
                                        .map(|dep| if let Some(rule) = dep.replacement_rule() {
                                            ModSpecification::new(rule.replacement.clone())
                                        } else {
                                            dep.clone()
                                        })
                                        .collect());
                                }
                            }
                        }

                        match info.provider {
                            "modio" => {
                                let texture: &egui::TextureHandle =
                                    self.modio_texture_handle.get_or_insert_with(|| {
                                        let image =
                                            image::load_from_memory(MODIO_LOGO_PNG).unwrap();
                                        let size = [image.width() as _, image.height() as _];
                                        let image_buffer = image.to_rgba8();
                                        let pixels = image_buffer.as_flat_samples();
                                        let image = egui::ColorImage::from_rgba_unmultiplied(
                                            size,
                                            pixels.as_slice(),
                                        );

                                        ui.ctx().load_texture(
                                            "modio-logo",
                                            image,
                                            Default::default(),
                                        )
                                    });
                                let mut img = egui::Image::new(texture)
                                    .fit_to_exact_size([16.0, 16.0].into());
                                if !enabled {
                                    img = img.tint(Color32::LIGHT_RED);
                                }
                                ui.add(img);
                            }
                            "http" => {
                                ui.label("ðŸŒ");
                            }
                            "file" => {
                                icon_buttons::folder_badge(ui, issue_control_tint);
                            }
                            _ => unimplemented!("unimplemented provider kind"),
                        }

                        let search = searchable_text(&info.name, &self.search.search_string, {
                            TextFormat {
                                color: ui.visuals().hyperlink_color,
                                ..Default::default()
                            }
                        });

                        let res = Drag::select_name(ui, profile_name, &mc.id, search.job, &mc.spec.url, sorting_config.is_none());
                        row_tint.set(issue_tint);
                        if mod_row_errors.has_error() || mod_row_errors.unavailable.is_some() {
                            let tooltip = mod_row_errors.tooltip();
                            let badge = if mod_row_errors.has_error() {
                                icon_buttons::mod_row_error_badge(ui)
                            } else {
                                icon_buttons::mod_row_unavailable_badge(ui)
                            };
                            if icon_buttons::mod_row_issue_tooltip(badge, &tooltip, mod_row_errors.has_error()).clicked() {
                                ctx.open_badge_diagnostics = mod_row_errors.diagnostic();
                                ui.ctx().data_mut(|data| data.insert_temp(egui::Id::new("mintfixed-mod-error-focus"), (mc.spec.clone(), Instant::now())));
                                ui.ctx().request_repaint();
                            }
                        } else if parent_enabled && enabled
                            && let Some(tooltip) = updates.get(&mc.spec.url)
                            && icon_buttons::mod_row_update_badge(ui).on_hover_text(tooltip).clicked()
                        {
                            ctx.open_updates = true;
                            ui.ctx().data_mut(|data| data.insert_temp(egui::Id::new("mintfixed-mod-update-focus"), mc.spec.url.clone()));
                            ui.ctx().request_repaint();
                        }
                        // Draw membership next to the name, before the trailing metadata tags.
                        if sorting_config.is_some() && let Some(group) = group {
                            let tint = group_tint_snapshot.get(group).and_then(|tint| tint.as_deref());
                            ctx.toggle_sorted_group |= sorted_group_label(ui, group, parent_enabled, tint);
                        }
                        if search.is_match && ctx.scroll_to_match {
                            res.scroll_to_me(None);
                            ctx.scroll_to_match = false;
                        }
                        if sorting_config.is_some() {
                            res.context_menu(|ui| {
                                ui.weak("Move to group");
                                ui.weak("Shared group changes affect every profile using the group.");
                                if group.is_some() && ui.button("Profile (ungrouped)").on_hover_text("Moving out of a shared group affects every profile using it.").clicked() {
                                    ctx.drag = Some((Drag::for_sorted_move(profile_name, group, row_index, &mc.id), Target { group: None, slot: profile_end }));
                                    ui.close_menu();
                                }
                                for (destination, slot) in &move_destinations {
                                    if group == Some(destination.as_str()) { continue; }
                                    if ui.button(destination.as_str()).on_hover_text("Moves the actual mod entry; shared groups affect every profile using them.").clicked() {
                                        ctx.drag = Some((Drag::for_sorted_move(profile_name, group, row_index, &mc.id), Target { group: Some(destination.clone()), slot: *slot }));
                                        ui.close_menu();
                                    }
                                }
                                if group.is_none() && move_destinations.is_empty() {
                                    ui.weak("No groups in this profile");
                                }
                            });
                        }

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
                                &self.search.search_string,
                                &mut ctx.scroll_to_match,
                            );
                        });
                    } else {
                        if icon_buttons::copy_url_button(ui, issue_control_tint)
                            .on_hover_text_at_pointer(if Drag::is_local_mod_path(&mc.spec.url) {
                                "Copy file path"
                            } else {
                                "Copy URL"
                            })
                            .clicked()
                        {
                            ui.ctx().copy_text(mc.spec.url.to_string());
                            crate::gui::LastAction::queue_success(ui.ctx(), if Drag::is_local_mod_path(&mc.spec.url) {
                                "File path copied to clipboard".into()
                            } else {
                                "Mod URL copied to clipboard".into()
                            });
                        }

                        let search = searchable_text(&mc.spec.url, &self.search.search_string, {
                            TextFormat {
                                color: ui.visuals().hyperlink_color,
                                ..Default::default()
                            }
                        });

                        let res = Drag::select_name(ui, profile_name, &mc.id, search.job, &mc.spec.url, sorting_config.is_none());
                        row_tint.set(issue_tint);
                        if mod_row_errors.has_error() || mod_row_errors.unavailable.is_some() {
                            let tooltip = mod_row_errors.tooltip();
                            let badge = if mod_row_errors.has_error() {
                                icon_buttons::mod_row_error_badge(ui)
                            } else {
                                icon_buttons::mod_row_unavailable_badge(ui)
                            };
                            if icon_buttons::mod_row_issue_tooltip(badge, &tooltip, mod_row_errors.has_error()).clicked() {
                                ctx.open_badge_diagnostics = mod_row_errors.diagnostic();
                                ui.ctx().data_mut(|data| data.insert_temp(egui::Id::new("mintfixed-mod-error-focus"), (mc.spec.clone(), Instant::now())));
                                ui.ctx().request_repaint();
                            }
                        } else if parent_enabled && enabled
                            && let Some(tooltip) = updates.get(&mc.spec.url)
                            && icon_buttons::mod_row_update_badge(ui).on_hover_text(tooltip).clicked()
                        {
                            ctx.open_updates = true;
                            ui.ctx().data_mut(|data| data.insert_temp(egui::Id::new("mintfixed-mod-update-focus"), mc.spec.url.clone()));
                            ui.ctx().request_repaint();
                        }
                        // Draw membership next to the name, before the trailing metadata tags.
                        if sorting_config.is_some() && let Some(group) = group {
                            let tint = group_tint_snapshot.get(group).and_then(|tint| tint.as_deref());
                            ctx.toggle_sorted_group |= sorted_group_label(ui, group, parent_enabled, tint);
                        }
                        if search.is_match && ctx.scroll_to_match {
                            res.scroll_to_me(None);
                            ctx.scroll_to_match = false;
                        }
                        if sorting_config.is_some() {
                            res.context_menu(|ui| {
                                ui.weak("Move to group");
                                ui.weak("Shared group changes affect every profile using the group.");
                                if group.is_some() && ui.button("Profile (ungrouped)").on_hover_text("Moving out of a shared group affects every profile using it.").clicked() {
                                    ctx.drag = Some((Drag::for_sorted_move(profile_name, group, row_index, &mc.id), Target { group: None, slot: profile_end }));
                                    ui.close_menu();
                                }
                                for (destination, slot) in &move_destinations {
                                    if group == Some(destination.as_str()) { continue; }
                                    if ui.button(destination.as_str()).on_hover_text("Moves the actual mod entry; shared groups affect every profile using them.").clicked() {
                                        ctx.drag = Some((Drag::for_sorted_move(profile_name, group, row_index, &mc.id), Target { group: Some(destination.clone()), slot: *slot }));
                                        ui.close_menu();
                                    }
                                }
                                if group.is_none() && move_destinations.is_empty() {
                                    ui.weak("No groups in this profile");
                                }
                            });
                        }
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
                }
