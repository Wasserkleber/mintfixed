// Main frame concern extracted from app/frame.rs; original statements and ordering preserved.
use crate::gui::*;

// All main tabs use the same bottom-toolbar geometry. Keep the existing
// horizontal layout and widget IDs, with a small optical downward correction.
const BOTTOM_TOOLBAR_MARGIN: egui::Margin = egui::Margin {
    left: 8,
    right: 8,
    top: 2,
    bottom: 1,
};
const BOTTOM_TOOLBAR_GAP: f32 = 4.0;

pub(in crate::gui) fn show_bottom_toolbar<R>(
    ctx: &egui::Context,
    id: &'static str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let style = ctx.style();
    // Compact vertical padding with a half-point downward optical correction.
    let height = style.spacing.interact_size.y + BOTTOM_TOOLBAR_MARGIN.sum().y;
    let frame = egui::Frame::side_top_panel(&style).inner_margin(BOTTOM_TOOLBAR_MARGIN);
    let response = egui::TopBottomPanel::bottom(id)
        .frame(frame)
        .default_height(height)
        .min_height(height)
        .show_separator_line(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.x = BOTTOM_TOOLBAR_GAP;
            add_contents(ui)
        });

    // A restrained, one-physical-pixel divider inside the upper edge.
    // Do not add a frame stroke: it would change the panel's geometry.
    let rect = response.response.rect;
    let pixel = 1.0 / ctx.pixels_per_point();
    if rect.height() >= pixel {
        let color = crate::gui::widget_style::blend(
            style.visuals.panel_fill,
            style.visuals.widgets.noninteractive.bg_stroke.color,
            65,
        );
        ctx.layer_painter(egui::LayerId::background()).line_segment(
            [
                egui::pos2(rect.left(), rect.top() + pixel * 0.5),
                egui::pos2(rect.right(), rect.top() + pixel * 0.5),
            ],
            egui::Stroke::new(pixel, color),
        );
    }
    response
}

impl App {
    pub(in crate::gui) fn frame_toolbar(&mut self, ctx: &egui::Context) {
        // The record is invalidated before installation starts. Do not treat
        // that temporary state as pending changes or verify files being written.
        // Once the job finishes or is cancelled, normal verification resumes.
        let pending_installation = self.install_state.integrate_rid.is_none()
            && self
                .install_state
                .installation_tracker
                .refresh(&self.state, ctx);
        let launch_dialog_id = egui::Id::new("mintfixed_pending_installation_launch");
        if !self.main_tab.shows_mods_toolbar() {
            ctx.data_mut(|data| data.remove::<bool>(launch_dialog_id));
            if self.main_tab == MainTab::Bitfix {
                self.frame_bitfix_toolbar(ctx, pending_installation);
            } else if self.main_tab == MainTab::History {
                self.frame_history_toolbar(ctx, pending_installation);
            } else if self.main_tab == MainTab::Diagnostics {
                self.frame_diagnostics_toolbar(ctx, pending_installation);
            } else if self.main_tab == MainTab::CrashReporter {
                self.frame_crash_reporter_toolbar(ctx, pending_installation);
            } else if self.main_tab == MainTab::NativeMods {
                self.frame_native_mods_toolbar(ctx, pending_installation);
            } else if self.main_tab == MainTab::Help {
                self.frame_help_toolbar(ctx);
            }
            return;
        }
        let installation_tooltip = self.install_state.installation_tracker.tooltip();
        let mut confirm_launch = ctx
            .data(|data| data.get_temp::<bool>(launch_dialog_id))
            .unwrap_or(false);
        let mut launch_requested = false;
        crate::gui::app::toolbar::show_bottom_toolbar(ctx, "bottom_panel", |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                // Keep launching DRG next to the Crash Logger on the left.
                ui.add_enabled_ui(
                    !self.diagnostics_busy() && self.state.config.drg_pak_path.is_some(),
                    |ui| {
                        if ui
                            .add(crate::gui::mint_text_button("Start DRG"))
                            .on_hover_text(if self.args.is_some() {
                                "Launch using Mintfixed's custom launch command"
                            } else {
                                "Launch Deep Rock Galactic through Steam"
                            })
                            .clicked()
                        {
                            if pending_installation {
                                confirm_launch = true;
                            } else {
                                launch_requested = true;
                            }
                        }
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(
                        !self.diagnostics_busy() && self.state.config.drg_pak_path.is_some(),
                        |ui| {
                            ui.add_enabled_ui(self.state.config.drg_pak_path.is_some(), |ui| {
                                let install_button = if pending_installation {
                                    crate::gui::mint_text_button(
                                        RichText::new("Install mods")
                                            .color(ui.visuals().warn_fg_color),
                                    )
                                    .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                                } else {
                                    crate::gui::mint_text_button("Install mods")
                                };
                                let mut button =
                                    ui.add(install_button)
                                        .on_hover_text(if pending_installation {
                                            installation_tooltip.as_str()
                                        } else {
                                            "Install all enabled mods in the active profile"
                                        });
                                if self.state.config.drg_pak_path.is_none() {
                                    button = button.on_disabled_hover_text(
                                        "DRG install not found. Configure it in the settings menu.",
                                    );
                                }

                                if button.clicked() {
                                    if !self.preflight_unavailable_mods(false) {
                                        return;
                                    }
                                    if !self.preflight_bitfix_proxy() {
                                        return;
                                    }
                                    let data = &self.state.mod_data;
                                    let mods = match data
                                        .try_ordered_install_entries(&data.active_profile)
                                    {
                                        Ok(mods) => mods,
                                        Err(error) => {
                                            self.status_state.last_action =
                                                Some(LastAction::failure(error.to_string()));
                                            return;
                                        }
                                    };
                                    self.status_state.last_action = None;
                                    self.install_state.cache_install_rid = None;
                                    self.install_state.cache_install_notice = None;
                                    self.install_state.cache_install_details = None;
                                    self.install_state.cache_install_locations.clear();
                                    self.install_state.install_phase =
                                        message::InstallPhase::Resolving;
                                    let fsd_pak =
                                        self.state.config.drg_pak_path.as_ref().unwrap().clone();
                                    self.install_state.history_capture =
                                        crate::state::installation_state::HistoryCapture::capture(
                                            &self.state,
                                        );
                                    self.start_integrate_job(ctx, mods, fsd_pak);
                                }
                            });

                            ui.add_enabled_ui(self.state.config.drg_pak_path.is_some(), |ui| {
                                let mut button = ui
                                    .add(crate::gui::mint_text_button("Uninstall mods"))
                                    .on_hover_text("Remove installed mods from the game");
                                if self.state.config.drg_pak_path.is_none() {
                                    button = button.on_disabled_hover_text(
                                        "DRG install not found. Configure it in the settings menu.",
                                    );
                                }
                                if button.clicked() {
                                    self.uninstall_active_mods();
                                }
                            });

                            self.frame_update_cache_button(ui, ctx, pending_installation);
                        },
                    );
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    let settings_icon = egui::Image::new(egui::include_image!(
                        "../../../assets/icons/settings.svg"
                    ))
                    .fit_to_exact_size(egui::vec2(14.0, 14.0))
                    .tint(ui.visuals().text_color());
                    if ui
                        .add(egui::Button::image(settings_icon))
                        .on_hover_text("Open settings")
                        .clicked()
                    {
                        self.settings_window = Some(WindowSettings::new(&self.state));
                    }
                    self.frame_toolbar_status(ui, false);
                });
            });
        });

        // Show only on an explicit launch request; never interrupt normal edits.
        if confirm_launch {
            let can_launch = !self.diagnostics_busy() && self.state.config.drg_pak_path.is_some();
            let modal = egui::Modal::new(launch_dialog_id).show(ctx, |ui| {
                ui.set_max_width(300.0);
                ui.heading(
                    RichText::new("Installation required").color(ui.visuals().warn_fg_color),
                );
                ui.label("Install mods to apply pending changes.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let cancel = ui.add(mint_text_button("Cancel")).clicked();
                    let start = ui
                        .add_enabled(can_launch, mint_text_button("Start anyway"))
                        .clicked();
                    (cancel, start)
                })
                .inner
            });
            let (cancel, start) = modal.inner;
            if cancel || start || modal.should_close() {
                confirm_launch = false;
            }
            if start {
                launch_requested = true;
            }
        }
        ctx.data_mut(|data| {
            if confirm_launch {
                data.insert_temp(launch_dialog_id, true);
            } else {
                data.remove::<bool>(launch_dialog_id);
            }
        });
        if launch_requested {
            self.launch_drg();
        }
    }

    // mintfixed-shared-update-cache-v1
    pub(in crate::gui) fn frame_update_cache_button(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pending: bool,
    ) {
        let update_cache_tooltip = if pending {
            self.install_state
                .installation_tracker
                .update_cache_tooltip()
        } else {
            "Check cached mods for updates, then install the active profile".to_owned()
        };
        if ui
            .add_enabled(
                !self.diagnostics_busy() && self.state.config.drg_pak_path.is_some(),
                crate::gui::mint_text_button("Update cache"),
            )
            .on_hover_text(update_cache_tooltip.as_str())
            .on_disabled_hover_text(
                "Wait for the current operation to finish or configure the DRG path in Settings.",
            )
            .clicked()
        {
            // By default mods no profile uses stay cached, so adding one back needs no
            // download; a failure to refresh one is only a warning
            // (ModProvider::update_cache). Archiving them first is the opt-in setting.
            let mut archived = Ok(0);
            if self.state.config.archive_unused_on_update {
                let referenced = crate::mod_identity::all_specs(&self.state.mod_data);
                archived = self.state.store.archive_unreferenced(&referenced);
            }
            match archived {
                Ok(archived) => {
                    message::UpdateCache::send(self, ctx);
                    if archived > 0 {
                        self.status_state.last_action = Some(LastAction::success(format!(
                            "Archived {archived} unused cached mods; updating cache"
                        )));
                    }
                }
                Err(error) => {
                    self.status_state.last_action = Some(LastAction::failure(format!(
                        "Cache cleanup failed: {error}"
                    )));
                }
            }
        }
    }

    pub(in crate::gui) fn frame_install_cancel_controls(&mut self, ui: &mut Ui) {
        if self.install_state.integrate_rid.is_some() {
            let cancellable = self.install_state.install_gate.cancellable();
            if ui
                .add_enabled(cancellable, crate::gui::mint_text_button("Cancel"))
                .on_disabled_hover_text("Installation is writing game files; wait for it to finish")
                .clicked()
                && self.install_state.install_gate.cancel()
            {
                self.install_state
                    .integrate_rid
                    .take()
                    .unwrap()
                    .handle
                    .abort();
                let profile_id = self.install_state.install_profile_id.take();
                self.install_state.history_capture = None;
                self.install_state.install_phase = message::InstallPhase::Resolving;
                if self.install_state.cache_install_rid.take().is_some() {
                    let notice = self
                        .install_state
                        .cache_install_notice
                        .take()
                        .unwrap_or_else(|| "Cache updated".to_string());
                    let mut action = LastAction::info(format!("{notice}; installation cancelled"));
                    action.details = self
                        .install_state
                        .cache_install_details
                        .take()
                        .map(|details| format!("{details}\n\nInstallation cancelled"));
                    action.unavailable_locations =
                        std::mem::take(&mut self.install_state.cache_install_locations);
                    self.status_state.last_action = Some(action);
                } else {
                    self.status_state.last_action =
                        Some(LastAction::info("Installation cancelled".into()));
                }
                if let Some(action) = &mut self.status_state.last_action {
                    action.profile_id = profile_id;
                }
            }
            ui.spinner();
        }
        if self.install_state.update_rid.is_some() {
            if ui.add(crate::gui::mint_text_button("Cancel")).clicked() {
                self.install_state.update_rid.take().unwrap().handle.abort();
                self.install_state.cache_recovery_progress = None;
                self.install_state.cache_recovery_last_advance = None;
                self.status_state.last_action =
                    Some(LastAction::info("Cache update cancelled".to_string()));
            }
            ui.spinner();
        }
    }

    pub(in crate::gui) fn frame_toolbar_status(&mut self, ui: &mut Ui, show_pak_status: bool) {
        // Clear obsolete actual install failures before selecting a status.
        clear_stale_version_conflict_action(
            &mut self.status_state.last_action,
            (
                self.state.mod_data.revision(),
                self.state.store.metadata_revision(),
            ),
        );
        // Render fixed action buttons first (right-to-left), then confine
        // status text to the actual remainder of the toolbar row.
        let status_width = ui.available_width().max(0.0);
        if status_width >= 24.0 {
            ui.allocate_ui_with_layout(
                egui::vec2(status_width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(Align::Center),
                |ui| {
                    if self.install_state.update_rid.is_some() {
                        let progress = if let Some((completed, total)) =
                            self.install_state.cache_recovery_progress
                        {
                            // Repaint when the inactivity threshold expires, even if
                            // mod.io hasn't sent another progress event.
                            let waiting = completed < total
                                && self.install_state.cache_recovery_last_advance.is_some_and(
                                    |last| {
                                        let elapsed = last.elapsed();
                                        let threshold = Duration::from_secs(10);
                                        if elapsed < threshold {
                                            ui.ctx().request_repaint_after(threshold - elapsed);
                                            false
                                        } else {
                                            true
                                        }
                                    },
                                );
                            format!(
                                "Recovering mod.io metadata: ({completed}/{total}){}",
                                if waiting { " (waiting for mod.io)" } else { "" }
                            )
                        } else {
                            "Updating provider caches...".to_owned()
                        };
                        if status_message(ui, &progress) {
                            self.status_state.status_details = Some(progress);
                            self.status_state.status_locations.clear();
                            self.status_state.live_unavailable_details = false;
                        }
                    } else if self.install_state.integrate_rid.is_some() {
                        let progress = match self.install_state.install_phase {
                            message::InstallPhase::Resolving => {
                                "mod.io rate limits may slow version / dependency checks..."
                            }
                            message::InstallPhase::Downloading => {
                                "mod.io rate limits may slow downloads / cache checks..."
                            }
                            message::InstallPhase::Integrating => "Writing mods_P.pak...",
                        };
                        if status_message(ui, progress) {
                            self.status_state.status_details = Some(progress.to_owned());
                            self.status_state.status_locations.clear();
                            self.status_state.live_unavailable_details = false;
                        }
                    } else if self.resolve_state.resolve_mod_rid.is_some()
                        || self.lint_state.lint_rid.is_some()
                    {
                        let progress = if self.resolve_state.resolve_mod_rid.is_some() {
                            "Resolving mods and dependencies..."
                        } else {
                            "Running lint checks..."
                        };
                        if status_message(ui, progress) {
                            self.status_state.status_details = Some(progress.to_owned());
                            self.status_state.status_locations.clear();
                            self.status_state.live_unavailable_details = false;
                        }
                    } else if show_pak_status && self.show_pak_fix_status(ui) {
                        // Background PAK checking uses the existing status area.
                    } else if let Some(last_action) = &self.status_state.last_action {
                        // Hide the badge as well if no room remains for it.
                        if ui.available_width() >= 64.0 {
                            let (color, message, outcome) = match &last_action.status {
                                LastActionStatus::Success(message) => {
                                    (Color32::LIGHT_GREEN, message, "Success")
                                }
                                LastActionStatus::Failure(message) => {
                                    (Color32::LIGHT_RED, message, "Error")
                                }
                                LastActionStatus::Info(message) => {
                                    (Color32::LIGHT_BLUE, message, "Info")
                                }
                                LastActionStatus::Warning(message) => {
                                    (Color32::from_rgb(223, 186, 97), message, "Warning")
                                }
                            };
                            ui.label(
                                egui::RichText::new(outcome.to_ascii_uppercase())
                                    .color(Color32::BLACK)
                                    .background_color(color),
                            );
                            ui.ctx().request_repaint_after(Duration::from_secs(1));
                            let summary = format!("({}): {}", last_action.timeago(), message);
                            if status_message(ui, &summary) {
                                if last_action.version_conflict_revision.is_some() {
                                    self.open_version_warning_diagnostics(ui.ctx());
                                    return;
                                }
                                // mintfixed-modio-not-found-diagnostics-v1
                                if last_action.open_unavailable_diagnostics {
                                    self.status_state.status_details = None;
                                    self.status_state.status_locations.clear();
                                    self.status_state.live_unavailable_details = false;
                                    self.open_mod_error_diagnostics(
                                        ui.ctx(),
                                        crate::gui::diagnostics::BadgeDiagnostic::Unavailable,
                                    );
                                    return;
                                }
                                if last_action.open_mod_diagnostics {
                                    self.status_state.status_details = None;
                                    self.status_state.status_locations.clear();
                                    self.status_state.live_unavailable_details = false;
                                    self.open_mod_error_diagnostics(
                                        ui.ctx(),
                                        crate::gui::diagnostics::BadgeDiagnostic::ModErrors,
                                    );
                                    return;
                                }
                                self.status_state.live_unavailable_details = false;
                                self.status_state.status_locations =
                                    last_action.unavailable_locations.clone();
                                self.status_state.status_details = Some(
                                    last_action
                                        .details
                                        .clone()
                                        .unwrap_or_else(|| format!("{outcome} {summary}")),
                                );
                            }
                        }
                    }
                },
            );
        }
    }

    pub(in crate::gui) fn uninstall_active_mods(&mut self) {
        if !self.preflight_bitfix_sources() {
            return;
        }
        self.status_state.last_action = None;
        if let Some(pak_path) = &self.state.config.drg_pak_path {
            let had_dll_authorization = mint_lib::DRGInstallation::from_pak_path(pak_path)
                .ok()
                .is_some_and(|installation| {
                    let bin = installation.binaries_directory();
                    bin.join(mint_lib::native_manifest::BOOTSTRAP).exists()
                        || bin
                            .join(mint_lib::native_manifest::LEGACY_DIR)
                            .join(mint_lib::native_manifest::MANIFEST)
                            .exists()
                });
            let mut mods = HashSet::default();
            let active_profile = self.state.mod_data.active_profile.clone();
            self.state
                .mod_data
                .for_each_enabled_mod(&active_profile, |mc| {
                    if let Some(modio_id) = self
                        .state
                        .store
                        .get_mod_info(&mc.spec)
                        .and_then(|i| i.modio_id)
                    {
                        mods.insert(modio_id);
                    }
                });

            self.install_state
                .installation_tracker
                .invalidate(&self.state);
            self.diagnostics.invalidate_conflict_report();
            debug!("uninstalling mods: pak_path = {}", pak_path.display());
            self.status_state.last_action =
                Some(match uninstall(pak_path, mods, &self.state.dirs.data_dir) {
                    Ok(()) => LastAction::success(if had_dll_authorization {
                        "Uninstalled mods and disabled DLL loading".into()
                    } else {
                        "Successfully uninstalled mods".into()
                    }),
                    Err(e) => LastAction::failure(format!("Failed to uninstall mods: {e}")),
                });
        }
    }

    fn launch_drg(&mut self) {
        let result = if let Some(args) = &self.args {
            match args.split_first() {
                Some((program, command_args)) => std::process::Command::new(program)
                    .args(command_args)
                    .spawn()
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                None => Err("No launch command was provided".to_owned()),
            }
        } else {
            opener::open("steam://rungameid/548430").map_err(|err| err.to_string())
        };
        self.status_state.last_action = Some(match result {
            Ok(()) => LastAction::info(if self.args.is_some() {
                "Requested DRG launch using custom command".into()
            } else {
                "Requested DRG launch through Steam".into()
            }),
            Err(err) => LastAction::failure(format!("Failed to launch DRG: {err}")),
        });
    }
}

#[cfg(test)]
mod bottom_toolbar_tests {
    use super::*;

    #[test]
    fn bottom_toolbar_alignment_is_shared_by_all_main_tabs() {
        let ctx = egui::Context::default();
        let ids = [
            "bottom_panel",
            "mintfixed_diagnostics_toolbar",
            "mintfixed_bitfix_toolbar",
            "mintfixed_crash_reporter_toolbar",
            "mintfixed_native_mods_toolbar",
            "mintfixed_help_toolbar",
            "mintfixed_history_toolbar",
        ];
        for id in ids {
            // Compare normal and pending styling while exercising remembered height.
            let mut normal_rects = None;
            for pending in [false, true] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 600.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        let result = show_bottom_toolbar(ctx, id, |ui| {
                            ui.horizontal(|ui| {
                                assert_eq!(ui.spacing().item_spacing.x, BOTTOM_TOOLBAR_GAP);
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let button = if pending {
                                        mint_text_button(
                                            RichText::new("Install mods")
                                                .color(ui.visuals().warn_fg_color),
                                        )
                                        .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                                    } else {
                                        mint_text_button("Install mods")
                                    };
                                    let install = ui.add(button).rect;
                                    let refresh = ui.add(mint_text_button("Refresh")).rect;
                                    (install, refresh)
                                })
                                .inner
                            })
                            .inner
                        });
                        let panel = result.response.rect;
                        let (install, refresh) = result.inner;
                        let expected_height =
                            ctx.style().spacing.interact_size.y + BOTTOM_TOOLBAR_MARGIN.sum().y;
                        assert!(
                            (panel.height() - expected_height).abs() <= 1.0,
                            "{id}: {panel:?}"
                        );
                        assert!((panel.bottom() - 600.0).abs() <= 1.0, "{id}: {panel:?}");
                        let expected_center = panel.center().y
                            + (f32::from(BOTTOM_TOOLBAR_MARGIN.top)
                                - f32::from(BOTTOM_TOOLBAR_MARGIN.bottom))
                                * 0.5;
                        for rect in [install, refresh] {
                            assert!(
                                (rect.center().y - expected_center).abs() <= 1.0,
                                "{id}: control {rect:?}, panel {panel:?}"
                            );
                        }
                        assert!((install.center().y - refresh.center().y).abs() <= 1.0);
                        assert!(
                            (install.left() - refresh.right() - BOTTOM_TOOLBAR_GAP).abs() <= 1.0
                        );
                        if let Some((normal_install, normal_refresh)) = normal_rects {
                            let normal_install: egui::Rect = normal_install;
                            let normal_refresh: egui::Rect = normal_refresh;
                            assert!((install.left() - normal_install.left()).abs() <= 1.0);
                            assert!((install.right() - normal_install.right()).abs() <= 1.0);
                            assert!((refresh.left() - normal_refresh.left()).abs() <= 1.0);
                            assert!((refresh.right() - normal_refresh.right()).abs() <= 1.0);
                        } else {
                            normal_rects = Some((install, refresh));
                        }
                    },
                );
            }
        }
    }
}

// mintfixed-version-errors-on-install-only-v1
// Version findings are live in Diagnostics, not synthetic LastAction errors.
// A real install failure describes a specific profile/cache revision; discard
// it once that snapshot changes, without creating a new toolbar error.
fn clear_stale_version_conflict_action(
    last_action: &mut Option<LastAction>,
    revision: (u64, (u64, u64)),
) {
    if last_action.as_ref().is_some_and(|action| {
        action
            .version_conflict_revision
            .is_some_and(|previous| previous != revision)
    }) {
        *last_action = None;
    }
}

#[cfg(test)]
mod version_conflict_toolbar_tests {
    use super::*;

    #[test]
    fn version_conflict_toolbar_does_not_create_live_error() {
        let mut action = None;
        clear_stale_version_conflict_action(&mut action, (1, (2, 3)));
        assert!(action.is_none());
        let mut success = Some(LastAction::success("Installed".into()));
        clear_stale_version_conflict_action(&mut success, (4, (5, 6)));
        assert!(matches!(
            success.unwrap().status,
            LastActionStatus::Success(_)
        ));
    }

    #[test]
    fn version_conflict_toolbar_preserves_real_failure_until_revision_changes() {
        let revision = (1, (2, 3));
        let mut failure = LastAction::failure(
            "Installation blocked: 1 version conflict. See Diagnostics.".into(),
        );
        failure.version_conflict_revision = Some(revision);
        let mut action = Some(failure);
        clear_stale_version_conflict_action(&mut action, revision);
        assert!(matches!(
            action.as_ref().map(|action| &action.status),
            Some(LastActionStatus::Failure(_))
        ));
        assert_eq!(
            action.as_ref().unwrap().version_conflict_revision,
            Some(revision)
        );
        clear_stale_version_conflict_action(&mut action, (2, (2, 3)));
        assert!(action.is_none());
    }

    #[test]
    fn version_conflict_toolbar_preserves_other_errors() {
        let mut action = Some(LastAction::failure("Other installation error".into()));
        clear_stale_version_conflict_action(&mut action, (1, (2, 3)));
        assert!(matches!(
            action.unwrap().status,
            LastActionStatus::Failure(_)
        ));
    }
}
