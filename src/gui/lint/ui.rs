//! Lint configuration window and scan submission.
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

    pub(in crate::gui) fn show_lints_toggle(&mut self, ctx: &egui::Context) {
        if self.lint_state.lints_toggle_window.is_some() {
            let available_mods = self.enabled_lint_specs();
            let operation_busy = self.install_operation_busy();
            let mut open = true;

            egui::Window::new("Lint mods")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.add_enabled_ui(!operation_busy, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            self.show_lint_scope(ui, &available_mods);
                            ui.separator();
                            self.show_lint_checks(ui);
                        });
                    });

                    self.show_lint_actions(ui, ctx, &available_mods, false);
                });

            if !open {
                self.lint_state.lints_toggle_window = None;
            }
        }
    }

    pub(in crate::gui) fn show_diagnostics_lint(&mut self, ui: &mut egui::Ui) {
        let available_mods = self.enabled_lint_specs();
        let ctx = ui.ctx().clone();
        let busy = self.diagnostics_busy();
        egui::ScrollArea::vertical()
            .id_salt("diagnostics-lint")
            .show(ui, |ui| {
                let fill = crate::gui::widget_style::blend(
                    ui.visuals().panel_fill,
                    ui.visuals().text_color(),
                    10,
                );
                egui::Frame::new()
                    .fill(fill)
                    .corner_radius(4_u8)
                    .inner_margin(egui::Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add_enabled_ui(!busy, |ui| {
                            self.show_lint_scope(ui, &available_mods);
                            egui::CollapsingHeader::new("Configure lint checks")
                                .id_salt("diagnostics-lint-checks")
                                .show(ui, |ui| {
                                    self.show_lint_checks(ui);
                                });
                        });
                        self.show_lint_actions(ui, &ctx, &available_mods, true);
                    });
                if let Some(run) = &self.lint_state.lint_run {
                    ui.weak(format!(
                        "Last requested scan: {} · {} · {} mods",
                        run.profile,
                        run.scope.label(),
                        run.mods.len()
                    ));
                    ui.weak("Results are a snapshot of that scan, not live findings.");
                }
                self.render_diagnostics_lint_report(ui);
            });
    }

    fn show_lint_actions(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        available_mods: &[ModSpecification],
        embedded: bool,
    ) {
        ui.horizontal(|ui| {
            if !embedded && ui.button("Cancel").clicked() {
                self.lint_state.lints_toggle_window = None;
            }

            let valid_scope = super::choose_mods(
                available_mods,
                self.lint_state.lint_scope,
                &self.lint_state.lint_selected_mods,
                self.lint_state.lint_focus.as_ref(),
            );
            let options = &self.lint_state.lint_options;
            let any_checks = options.archive_with_multiple_paks
                || options.archive_with_only_non_pak_files
                || options.asset_register_bin
                || options.conflicting
                || options.empty_archive
                || options.outdated_pak_version
                || options.shader_files
                || options.non_asset_files
                || options.split_asset_pairs
                || (options.unmodified_game_assets && self.state.config.drg_pak_path.is_some());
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
            if ui
                .add_enabled(can_run, crate::gui::mint_text_button("Generate report"))
                .clicked()
            {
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
                self.status_state.problematic_mod_id = None;
                self.lint_state.lints_toggle_window = None;
                self.lint_state.lint_report_window = if embedded {
                    None
                } else {
                    Some(WindowLintReport)
                };
            }
        });
    }
}
