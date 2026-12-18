//! Diagnostics lint page: layout, configuration panel and scan submission.
use super::super::*;

impl App {
    pub(in crate::gui) fn enabled_lint_specs(&self) -> Vec<ModSpecification> {
        let mut seen = BTreeSet::new();
        let mut specs = Vec::new();
        self.state
            .mod_data
            .for_each_enabled_mod(&self.state.mod_data.active_profile, |mc| {
                if crate::mod_lints::is_lintable_spec(&mc.spec) && seen.insert(mc.spec.clone()) {
                    specs.push(mc.spec.clone());
                }
            });
        specs
    }

    /// Width at which the config and results sit side by side.
    const LINT_WIDE_BREAKPOINT: f32 = 680.0;
    const LINT_CONFIG_WIDTH: f32 = 330.0;

    pub(in crate::gui) fn show_diagnostics_lint(&mut self, ui: &mut egui::Ui) {
        let available_mods = self.enabled_lint_specs();
        let ctx = ui.ctx().clone();
        let busy = self.diagnostics_busy();
        if ui.available_width() >= Self::LINT_WIDE_BREAKPOINT {
            // Wide: fixed config column on the left, results use the rest.
            let height = ui.available_height().min(4000.0);
            let gap = ui.spacing().item_spacing.x;
            let results_width = (ui.available_width() - Self::LINT_CONFIG_WIDTH - gap).max(0.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(Self::LINT_CONFIG_WIDTH, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(Self::LINT_CONFIG_WIDTH);
                        egui::ScrollArea::vertical()
                            .id_salt("diagnostics-lint-config")
                            .show(ui, |ui| {
                                self.show_lint_config_panel(ui, &ctx, &available_mods, busy, false);
                            });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(results_width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(results_width);
                        egui::ScrollArea::vertical()
                            .id_salt("diagnostics-lint-results")
                            .show(ui, |ui| {
                                self.render_diagnostics_lint_report(ui);
                            });
                    },
                );
            });
        } else {
            // Narrow: one column. After a scan the config folds into a summary row
            // so the results get the height.
            egui::ScrollArea::vertical()
                .id_salt("diagnostics-lint")
                .show(ui, |ui| {
                    self.show_lint_config_panel(ui, &ctx, &available_mods, busy, true);
                    ui.add_space(ui.spacing().item_spacing.y);
                    self.render_diagnostics_lint_report(ui);
                });
        }
    }

    fn show_lint_config_panel(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        available_mods: &[ModSpecification],
        busy: bool,
        foldable: bool,
    ) {
        let fill =
            crate::gui::widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10);
        let secondary = crate::gui::widget_style::secondary_text_color(ui.visuals());
        egui::Frame::new()
            .fill(fill)
            .corner_radius(4_u8)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let pak_available = self.state.config.drg_pak_path.is_some();
                let fold_id = ui.make_persistent_id("diagnostics-lint-config-open");
                let has_run = foldable && self.lint_state.lint_run.is_some();
                let mut open = !has_run
                    || ui
                        .ctx()
                        .data(|d| d.get_temp::<bool>(fold_id))
                        .unwrap_or(false);
                if has_run {
                    let (enabled, total) =
                        self.lint_state.lint_options.enabled_count(pak_available);
                    let scope = match self.lint_state.lint_scope {
                        super::LintScope::All => {
                            format!("All {} enabled mods", available_mods.len())
                        }
                        super::LintScope::Selected => format!(
                            "{} selected mods",
                            available_mods
                                .iter()
                                .filter(|s| self.lint_state.lint_selected_mods.contains(*s))
                                .count()
                        ),
                        super::LintScope::Focus => "Compare one mod".to_owned(),
                    };
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{scope} - {enabled} of {total} checks"))
                                    .color(secondary),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if open { "Hide options" } else { "Edit scan" };
                            if ui.add(crate::gui::mint_text_button(label)).clicked() {
                                open = !open;
                                ui.ctx().data_mut(|d| d.insert_temp(fold_id, open));
                            }
                        });
                    });
                }
                if open {
                    ui.add_enabled_ui(!busy, |ui| {
                        self.show_lint_scope(ui, available_mods);
                        ui.add_space(2.0);
                        let (enabled, total) =
                            self.lint_state.lint_options.enabled_count(pak_available);
                        super::session_header_keyed(
                            ui,
                            "Configure lint checks",
                            format!("Lint checks: {enabled} of {total} enabled"),
                        )
                        .id_salt("diagnostics-lint-checks")
                        .show(ui, |ui| {
                            self.show_lint_checks(ui);
                        });
                    });
                }
                ui.add_space(4.0);
                self.show_lint_actions(ui, ctx, available_mods);
            });
    }

    fn show_lint_actions(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        available_mods: &[ModSpecification],
    ) {
        ui.vertical(|ui| {
            let valid_scope = super::choose_mods(
                available_mods,
                self.lint_state.lint_scope,
                &self.lint_state.lint_selected_mods,
                self.lint_state.lint_focus.as_ref(),
            );
            let any_checks = self
                .lint_state
                .lint_options
                .enabled_count(self.state.config.drg_pak_path.is_some())
                .0
                > 0;
            let can_run = any_checks
                && !self.diagnostics_busy()
                && self.update_state.check_updates_rid.is_none()
                && self.install_state.integrate_rid.is_none()
                && self.lint_state.lint_rid.is_none()
                && valid_scope.is_ok();
            if !any_checks {
                ui.small("Select at least one available check.");
            }
            if let Err(reason) = &valid_scope {
                ui.small(*reason);
            }
            // The scan is the page's primary action: full width, green tinted, and it
            // names what it will scan. Hover and press keep their normal feedback.
            let label = match &valid_scope {
                Ok((mods, _)) => format!("Scan {} mods", mods.len()),
                Err(_) => "Scan mods".to_owned(),
            };
            let button =
                crate::gui::mint_text_button(RichText::new(label).strong().color(Color32::WHITE))
                    .min_size(egui::vec2(ui.available_width(), 28.0));
            let clicked = ui
                .scope(|ui| {
                    let accent = crate::gui::widget_style::selection_accent(ui.visuals());
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.weak_bg_fill =
                        crate::gui::widget_style::blend(widgets.inactive.weak_bg_fill, accent, 45);
                    widgets.hovered.weak_bg_fill =
                        crate::gui::widget_style::blend(widgets.hovered.weak_bg_fill, accent, 85);
                    widgets.active.weak_bg_fill = accent;
                    ui.add_enabled(can_run, button).clicked()
                })
                .inner;
            if clicked {
                let lint_options = BTreeMap::from([
                    (
                        LintId::ARCHIVE_WITH_MULTIPLE_PAKS,
                        self.lint_state.lint_options.archive_with_multiple_paks,
                    ),
                    (
                        LintId::ARCHIVE_WITH_ONLY_NON_PAK_FILES,
                        self.lint_state.lint_options.archive_with_only_non_pak_files,
                    ),
                    (
                        LintId::ASSET_REGISTRY_BIN,
                        self.lint_state.lint_options.asset_register_bin,
                    ),
                    (
                        LintId::CONFLICTING,
                        self.lint_state.lint_options.conflicting,
                    ),
                    (
                        LintId::EMPTY_ARCHIVE,
                        self.lint_state.lint_options.empty_archive,
                    ),
                    (
                        LintId::OUTDATED_PAK_VERSION,
                        self.lint_state.lint_options.outdated_pak_version,
                    ),
                    (
                        LintId::SHADER_FILES,
                        self.lint_state.lint_options.shader_files,
                    ),
                    (
                        LintId::NON_ASSET_FILES,
                        self.lint_state.lint_options.non_asset_files,
                    ),
                    (
                        LintId::SPLIT_ASSET_PAIRS,
                        self.lint_state.lint_options.split_asset_pairs,
                    ),
                    (
                        LintId::UNMODIFIED_GAME_ASSETS,
                        self.lint_state.lint_options.unmodified_game_assets
                            && self.state.config.drg_pak_path.is_some(),
                    ),
                ]);

                trace!(?lint_options);

                let (mods, focus) = valid_scope.expect("disabled button prevents an invalid scope");
                let enabled_lints: BTreeSet<_> = lint_options
                    .into_iter()
                    .filter_map(|(lint, enabled)| enabled.then_some(lint))
                    .collect();
                self.lint_state.lint_run = Some(super::LintRun {
                    profile: self.state.mod_data.active_profile.clone(),
                    scope: self.lint_state.lint_scope,
                    mods: mods.clone(),
                    focus,
                    checks: enabled_lints.iter().map(|id| id.to_name_lower()).collect(),
                });
                self.lint_state.lint_report = None;
                self.lint_state.lint_report_path = None;
                self.lint_state.lint_report_error = None;
                self.lint_state.lint_rid = Some(message::LintMods::send(
                    &mut self.request_counter,
                    self.state.store.clone(),
                    mods,
                    enabled_lints,
                    self.state.config.drg_pak_path.clone(),
                    self.tx.clone(),
                    ctx.clone(),
                ));
            }
        });
    }
}
