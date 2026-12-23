//! Crash Reporter tab UI; report scanning and retention remain in the parent module.
use super::super::crash_notice;
use super::*;
use crate::gui::{App, LastAction, mint_text_button, toggle_switch};

// Same compact pane header as the History Timeline and Changes panes.
fn crash_reporter_mini_toolbar(ui: &egui::Ui) -> egui::Frame {
    crate::gui::widget_style::pane_toolbar(ui).inner_margin(egui::Margin::symmetric(8, 1))
}

impl CrashHistory {
    fn tick(&mut self, ctx: &egui::Context, state: &State) {
        self.sync_directory(state);
        self.poll_refresh();
        if self.directory.is_some()
            && self
                .last_scan
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(5))
        {
            self.refresh_requested = true;
        }
        if self.refresh_requested && self.pending.is_none() {
            self.refresh(ctx);
        }
        self.poll_detail(ctx);
        if self.pending.is_some() || self.detail_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if self.directory.is_some() {
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }

    pub(super) fn key_for(&self, path: &Path) -> ReportKey {
        ReportKey {
            path: path.to_owned(),
            stamp: self.cache.get(path).map(|entry| entry.stamp),
        }
    }

    fn poll_detail(&mut self, ctx: &egui::Context) {
        if let Some((key, receiver)) = &self.detail_pending {
            let current = self
                .selected
                .as_deref()
                .is_some_and(|path| self.key_for(path) == *key);
            let key = key.clone();
            match receiver.try_recv() {
                Ok(result) => {
                    self.detail_pending = None;
                    if current {
                        match result {
                            Ok(report) => {
                                self.detail = Some((key, report));
                                self.detail_error = None;
                            }
                            Err(error) => self.detail_error = Some(error),
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.detail_pending = None;
                    if current {
                        self.detail_error =
                            Some("Could not load crash report. Refresh to retry.".into());
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
        }
        let Some(report) = self
            .reports
            .iter()
            .find(|report| Some(&report.path) == self.selected.as_ref())
        else {
            return;
        };
        let key = self.key_for(&report.path);
        if self.detail_error.is_some()
            || self
                .detail
                .as_ref()
                .is_some_and(|(previous, _)| *previous == key)
        {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let path = report.path.clone();
        let timestamp = report.timestamp.clone();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("mintfixed-crash-detail".into())
            .spawn(move || {
                // Refuse to read a path replaced with a symlink after scanning.
                let result = if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
                {
                    let report = crash_notice::read_history_report(path, timestamp);
                    Ok(LoadedReport { report })
                } else {
                    Err(
                        "Report no longer exists or is not a regular file. Refresh to retry."
                            .into(),
                    )
                };
                let _ = sender.send(result);
                repaint.request_repaint();
            }) {
            Ok(_) => self.detail_pending = Some((key, receiver)),
            Err(error) => {
                self.detail_error = Some(format!("Could not start report reader: {error}"))
            }
        }
    }

    fn list_ui(&mut self, ui: &mut egui::Ui, height: f32) {
        let top = ui.cursor().top();
        crash_reporter_mini_toolbar(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width().max(0.0));
            let row_height = crate::gui::widget_style::pane_row_height(ui);
            ui.spacing_mut().interact_size.y = row_height;
            ui.horizontal(|ui| {
                ui.set_min_height(row_height);
                ui.colored_label(
                    crate::gui::widget_style::section_heading_color(ui.visuals()),
                    "Crash history",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            self.pending.is_none() && self.directory.is_some(),
                            mint_text_button("Refresh"),
                        )
                        .on_hover_text("Refresh crash reports")
                        .clicked()
                    {
                        self.detail_error = None;
                        self.detail = None;
                        self.refresh_requested = true;
                        ui.ctx().request_repaint();
                    }
                    if self.pending.is_some() {
                        ui.spinner();
                    }
                });
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search reports…")
                .desired_width(f32::INFINITY),
        );
        let search = self.search.trim().to_lowercase();
        let mut select = None;
        let remaining = (height - (ui.cursor().top() - top))
            .min(ui.available_height())
            .max(0.0);
        // Non-floating bar, as in the mod lists, so it never covers the rows.
        crate::gui::mod_list::mod_list_style::show_mod_list_scroll(
            ui,
            egui::ScrollArea::vertical()
                .id_salt("crash-history-list")
                .max_height(remaining)
                .auto_shrink([false, false]),
            |ui| {
                let mut count = 0;
                for report in &self.reports {
                    if !search.is_empty()
                        && ![&report.name, &report.timestamp, &report.reason]
                            .iter()
                            .any(|text| text.to_lowercase().contains(&search))
                        && !report
                            .summary
                            .as_ref()
                            .is_some_and(|summary| summary.matches(&search))
                    {
                        continue;
                    }
                    let visual_index = count;
                    count += 1;
                    let selected = self.selected.as_ref() == Some(&report.path);
                    ui.push_id(&report.path, |ui| {
                        // Same order as the History timeline: what happened on the
                        // first line, secondary metadata underneath.
                        let visuals = ui.visuals();
                        let secondary = if selected {
                            visuals.text_color()
                        } else {
                            crate::gui::widget_style::secondary_text_color(visuals)
                        };
                        let mut summary_color = report.summary.as_ref().map_or_else(
                            || crate::gui::widget_style::heading_color(visuals),
                            |summary| summary.color(visuals),
                        );
                        // Preserve legibility on the muted green selection background.
                        if selected {
                            summary_color =
                                crate::gui::widget_style::blend(summary_color, secondary, 65);
                        }
                        let summary = report
                            .summary
                            .as_ref()
                            .map_or("Unknown exception", |summary| summary.label());
                        // Minutes are enough in the list.
                        let when = report.timestamp.get(..16).unwrap_or(&report.timestamp);
                        let font_id = egui::TextStyle::Button.resolve(ui.style());
                        let mut label = egui::text::LayoutJob::default();
                        label.wrap.max_rows = 2;
                        label.append(
                            &format!("{summary}\n"),
                            0.0,
                            egui::TextFormat {
                                font_id: font_id.clone(),
                                color: summary_color,
                                ..Default::default()
                            },
                        );
                        label.append(
                            when,
                            0.0,
                            egui::TextFormat {
                                font_id,
                                color: secondary,
                                ..Default::default()
                            },
                        );
                        if ui
                            .with_layout(
                                egui::Layout::top_down(egui::Align::Min)
                                    .with_main_justify(false)
                                    .with_cross_justify(true),
                                |ui| {
                                    crate::gui::widget_style::history_list_row(
                                        ui,
                                        visual_index,
                                        selected,
                                        label,
                                    )
                                },
                            )
                            .inner
                            .clicked()
                        {
                            select = Some(report.path.clone());
                        }
                    });
                }
                if count == 0 {
                    ui.weak(if self.pending.is_some() {
                        "Loading crash reports…"
                    } else if self.reports.is_empty() {
                        "No crash reports found."
                    } else {
                        "No matching reports."
                    });
                }
            },
        );
        if let Some(path) = select {
            self.set_selection(Some(path));
            self.poll_detail(ui.ctx());
        }
    }

    fn details_ui(&mut self, ui: &mut egui::Ui, height: f32) {
        let top = ui.cursor().top();
        let Some(path) = self.selected.clone() else {
            ui.weak("Select a crash report to view its analysis.");
            return;
        };
        let key = self.key_for(&path);
        let exists = self.reports.iter().any(|report| report.path == path);
        let can_delete = exists
            && key.stamp.is_some()
            && self.pending.is_none()
            && !self.refresh_requested
            && !self.scan_failed;
        let timestamp = self
            .reports
            .iter()
            .find(|report| report.path == path)
            .map(|report| report.timestamp.clone());
        let version = self
            .detail
            .as_ref()
            .filter(|(loaded, _)| loaded.path == path)
            .and_then(|(_, report)| report.report.reporter_version().map(str::to_owned));
        // History's Changes pane layout: label and context left, actions right.
        crash_reporter_mini_toolbar(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width().max(0.0));
            let row_height = crate::gui::widget_style::pane_row_height(ui);
            ui.spacing_mut().interact_size.y = row_height;
            ui.spacing_mut().button_padding.y = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), row_height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .add_enabled_ui(can_delete, |ui| {
                            crate::gui::icon_buttons::compact_delete_button(ui)
                                .on_hover_text("Delete report…")
                        })
                        .inner
                        .clicked()
                    {
                        self.delete_confirmation = Some(key.clone());
                    }
                    if ui
                        .add_enabled_ui(exists, |ui| {
                            crate::gui::icon_buttons::compact_copy_url_button(ui)
                                .on_hover_text("Copy report path")
                        })
                        .inner
                        .clicked()
                    {
                        ui.ctx().copy_text(path.display().to_string());
                        LastAction::queue_success(
                            ui.ctx(),
                            "Crash report path copied to clipboard".into(),
                        );
                    }
                    if ui
                        .add_enabled(exists, mint_text_button("Open full report"))
                        .on_hover_text("Open the full report in the default text editor")
                        .clicked()
                        && let Err(error) = opener::open(&path)
                    {
                        LastAction::queue_failure(
                            ui.ctx(),
                            format!("Could not open report: {error}"),
                        );
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.colored_label(
                            crate::gui::widget_style::section_heading_color(ui.visuals()),
                            "Report",
                        );
                        let context = [
                            timestamp,
                            version.map(|version| format!("BP-Crash-Reporter {version}")),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ");
                        if !context.is_empty() {
                            ui.add(
                                egui::Label::new(egui::RichText::new(context).color(
                                    crate::gui::widget_style::secondary_text_color(ui.visuals()),
                                ))
                                .truncate(),
                            );
                        }
                    });
                },
            );
        });
        if let Some(confirmed) = self.delete_confirmation.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "Permanently delete this report?",
                );
                if ui
                    .add_enabled(
                        !self.scan_failed
                            && self.pending.is_none()
                            && !self.refresh_requested
                            && key == confirmed
                            && exists,
                        mint_text_button("Delete report"),
                    )
                    .on_disabled_hover_text("Wait for the report list to finish refreshing.")
                    .clicked()
                {
                    self.delete_confirmation = None;
                    match prune_report(&confirmed.path, confirmed.stamp) {
                        Ok(true) => {
                            self.reports.retain(|report| report.path != confirmed.path);
                            self.cache.remove(&confirmed.path);
                            self.set_selection(
                                self.reports.first().map(|report| report.path.clone()),
                            );
                            self.refresh_requested = true;
                        }
                        Ok(false) => LastAction::queue_failure(
                            ui.ctx(),
                            "Report is recent or has changed; refresh and try again later.".into(),
                        ),
                        Err(error) => LastAction::queue_failure(
                            ui.ctx(),
                            format!("Could not delete report: {error}"),
                        ),
                    }
                }
                if ui.add(mint_text_button("Cancel")).clicked() {
                    self.delete_confirmation = None;
                }
            });
        }
        if let Some((loaded, report)) = &self.detail
            && loaded.path == path
        {
            if let Some(error) = &self.detail_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
                ui.weak("Showing the last loaded analysis.");
            } else if self.detail_pending.is_some() || loaded != &key {
                ui.weak("Updating report analysis…");
            }
            let remaining = (height - (ui.cursor().top() - top))
                .min(ui.available_height())
                .max(0.0);
            let session_id = ui.make_persistent_id(("crash-detail-session", &path));
            let first_show = ui.ctx().data_mut(|data| {
                let first = data.get_temp::<bool>(session_id).is_none();
                data.insert_temp(session_id, true);
                first
            });
            let scroll = egui::ScrollArea::vertical().id_salt(("crash-history-detail", &path));
            let scroll = if first_show {
                scroll.vertical_scroll_offset(0.0)
            } else {
                scroll
            };
            let mut disable = None;
            // Non-floating bar (as in the mod lists and Logs) so it never
            // overlaps the Disable mod buttons on the right.
            crate::gui::mod_list::mod_list_style::show_mod_list_scroll(
                ui,
                scroll.max_height(remaining).auto_shrink([false, false]),
                |ui| {
                    disable = crash_notice::history_details(ui, &report.report);
                },
            );
            if disable.is_some() {
                self.disable_request = disable;
            }
        } else if let Some(error) = &self.detail_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        } else if exists || self.pending.is_some() || self.refresh_requested {
            ui.weak("Loading report analysis…");
        } else {
            ui.weak("The requested report is no longer available.");
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let height = ui.available_height().max(0.0);
        if ui.available_width() >= 700.0 {
            let width = (ui.available_width() * 0.26).clamp(180.0, 260.0);
            ui.horizontal_top(|ui| {
                let original_spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(width, ui.available_height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = original_spacing;
                        ui.set_max_width(width);
                        self.list_ui(ui, height);
                    },
                );
                ui.add(egui::Separator::default().spacing(1.0));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = original_spacing;
                    self.details_ui(ui, height);
                });
            });
        } else {
            self.list_ui(ui, (height * 0.30).max(50.0));
            ui.separator();
            self.details_ui(ui, ui.available_height().max(0.0));
        }
    }
}

impl App {
    fn crash_reporter_busy(&self) -> bool {
        self.diagnostics_busy()
    }

    pub(in crate::gui) fn crash_reporter_enable_control(&mut self, ui: &mut egui::Ui, busy: bool) {
        let config = &mut self.state.config;
        let previous = config.bundled_crash_reporter;
        if ui.add_enabled_ui(!busy, |ui| {
            ui.add(toggle_switch(&mut config.bundled_crash_reporter))
                .on_hover_text("Install and autolaunch the bundled reporter on the next Install Mods. Disable to use your own reporter.").changed()
        }).inner {
            match config.save() {
                Ok(()) => self.status_state.last_action = Some(LastAction::success(if config.bundled_crash_reporter {
    "Crash Reporter enabled - applies on next installation".into()
} else {
    "Crash Reporter disabled - applies on next installation".into()
})),
                Err(error) => {
                    config.bundled_crash_reporter = previous;
                    self.status_state.last_action = Some(LastAction::failure(format!("Could not save Crash Reporter setting: {error}")));
                }
            }
        }
    }

    fn crash_reporter_controls(&mut self, ui: &mut egui::Ui) {
        let busy = self.crash_reporter_busy();
        let height = ui
            .text_style_height(&egui::TextStyle::Heading)
            .max(ui.spacing().interact_size.y)
            .max(22.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                self.crash_reporter_enable_control(ui, busy);
                let enabled = self.state.config.bundled_crash_reporter;
                let color = if !enabled {
                    ui.visuals().text_color()
                } else if ui.visuals().dark_mode {
                    egui::Color32::from_rgb(145, 200, 173)
                } else {
                    egui::Color32::from_rgb(36, 100, 66)
                };
                let font = egui::TextStyle::Body.resolve(ui.style());
                let label_width = ["Enabled", "Disabled"]
                    .into_iter()
                    .map(|label| {
                        ui.painter()
                            .layout_no_wrap(label.to_owned(), font.clone(), color)
                            .size()
                            .x
                    })
                    .fold(0.0_f32, f32::max)
                    .ceil();
                ui.add_sized(
                    egui::vec2(label_width, ui.spacing().interact_size.y),
                    egui::Label::new(
                        egui::RichText::new(if enabled { "Enabled" } else { "Disabled" })
                            .color(color),
                    )
                    .halign(egui::Align::Max),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    // Paint the small crash glyph at the current DPI, as in Bitfix.
                    let (icon_rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    if ui.is_rect_visible(icon_rect) {
                        let icon = crate::gui::widget_style::PixelIcon::list_glyph(
                            ui,
                            icon_rect,
                            ui.visuals().text_color(),
                        );
                        // Monitor outline, fracture and stand, simplified for 16 px.
                        icon.line(&[
                            (2.5, 2.0),
                            (13.5, 2.0),
                            (14.5, 3.0),
                            (14.5, 11.0),
                            (13.5, 12.0),
                            (2.5, 12.0),
                            (1.5, 11.0),
                            (1.5, 3.0),
                            (2.5, 2.0),
                        ]);
                        icon.line(&[(8.0, 2.0), (6.5, 5.5), (9.0, 6.5), (7.0, 9.0), (8.5, 12.0)]);
                        icon.segment((8.0, 12.0), (8.0, 14.5));
                        icon.segment((5.0, 14.5), (11.0, 14.5));
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), height),
                        egui::Layout::left_to_right(egui::Align::Max),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let title_color = crate::gui::widget_style::heading_color(ui.visuals());
                            ui.heading(egui::RichText::new("Crash Reporter").color(title_color));
                            let version_color =
                                crate::gui::widget_style::secondary_text_color(ui.visuals());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "v{}",
                                        crate::crash_reporter::version()
                                    ))
                                    .color(version_color),
                                )
                                .truncate(),
                            );
                        },
                    );
                });
            },
        );
    }

    pub(in crate::gui) fn crash_reporter_static_analysis_control(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
    ) {
        self.reporter_config_control(
            ui,
            busy,
            "Static Blueprint analysis",
            "Analyzes Blueprint evidence after a crash. Does not prove causation. Updates bpcrash.cfg immediately.",
            |status| &mut status.static_analysis,
            crate::crash_reporter::set_static_analysis,
        );
    }

    pub(in crate::gui) fn crash_reporter_selftest_logs_control(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
    ) {
        self.reporter_config_control(
            ui,
            busy,
            "Self-test logs",
            "Writes self-test reports at every game start. When off, only a failed self-test is reported. Updates bpcrash.cfg immediately.",
            |status| &mut status.selftest_logs,
            crate::crash_reporter::set_selftest_logs,
        );
    }

    /// One on/off switch kept in the reporter's own bpcrash.cfg.
    fn reporter_config_control(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        name: &str,
        hover: &str,
        field: fn(&mut ReporterStatus) -> &mut Result<bool, String>,
        set: fn(&Path, bool) -> anyhow::Result<()>,
    ) {
        let setting = if self.crash_history.scan_failed {
            None
        } else {
            self.crash_history
                .reporter_status
                .as_mut()
                .map(|status| field(status).clone())
        };
        match setting {
            Some(Ok(mut enabled)) => {
                if ui
                    .add_enabled_ui(!busy && self.crash_history.pending.is_none(), |ui| {
                        ui.add(toggle_switch(&mut enabled))
                            .on_hover_text(hover)
                            .changed()
                    })
                    .inner
                {
                    let result = report_dir(&self.state).and_then(|directory| {
                        let bin = directory
                            .parent()
                            .ok_or_else(|| "Missing binaries directory".to_owned())?;
                        set(bin, enabled).map_err(|error| format!("{error:#}"))
                    });
                    self.status_state.last_action = Some(match result {
                        Ok(()) => {
                            if let Some(status) = &mut self.crash_history.reporter_status {
                                *field(status) = Ok(enabled);
                            }
                            self.crash_history.refresh_requested = true;
                            LastAction::success(format!(
                                "{name} {}",
                                if enabled { "enabled" } else { "disabled" }
                            ))
                        }
                        Err(error) => {
                            LastAction::failure(format!("Could not update bpcrash.cfg: {error}"))
                        }
                    });
                }
            }
            Some(Err(error)) => {
                ui.weak("Config unavailable").on_hover_text(error);
            }
            None => {
                ui.weak("Unavailable");
            }
        }
    }

    pub(in crate::gui) fn frame_crash_reporter_page(&mut self, ctx: &egui::Context) {
        if !self.crash_reporter_busy() {
            self.crash_history.tick(ctx, &self.state);
        }
        Self::navigation_page_panel(ctx).show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            let fill = crate::gui::widget_style::blend(
                ui.visuals().panel_fill,
                ui.visuals().text_color(),
                10,
            );
            egui::Frame::new()
                .fill(fill)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    self.crash_reporter_controls(ui);
                });
            ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
            ui.add_enabled_ui(!self.crash_reporter_busy(), |ui| {
                self.crash_history.body(ui)
            });
        });
        if let Some(name) = self.crash_history.disable_request.take()
            && !self.crash_reporter_busy()
            && self.consolidation.is_none()
        {
            self.disable_crashed_mod(&name);
        }
    }

    /// Disable a mod named in a crash report in every profile. Matches the
    /// name Mintfixed exports to the reporter: the cached mod name, which for
    /// local files is the file name.
    fn disable_crashed_mod(&mut self, name: &str) {
        use std::ops::DerefMut;
        let before = self.state.mod_data.snapshot();
        let store = &self.state.store;
        let changed =
            super::disable_mod_everywhere(self.state.mod_data.deref_mut().deref_mut(), |mc| {
                store
                    .get_mod_info(&mc.spec)
                    .is_some_and(|info| info.name == name)
            });
        if changed == 0 {
            self.status_state.last_action = Some(LastAction::info(format!(
                "{name} is not enabled in any profile"
            )));
            return;
        }
        match self.state.mod_data.save_or_restore(before) {
            Ok(()) => {
                self.profile_issues.clear();
                self.install_state
                    .installation_tracker
                    .recheck_preserving_record();
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Disabled {name}; press Apply changes"
                )));
            }
            Err(error) => {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not disable {name}: {error}"
                )));
            }
        }
    }

    pub(in crate::gui) fn frame_crash_reporter_toolbar(
        &mut self,
        ctx: &egui::Context,
        pending_installation: bool,
    ) {
        let busy = self.crash_reporter_busy();
        let mut install = false;
        let mut uninstall_requested = false;
        crate::gui::app::toolbar::show_bottom_toolbar(
            ctx,
            "mintfixed_crash_reporter_toolbar",
            |ui| {
                if self.consolidation.is_some() {
                    ui.disable();
                }
                ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.state.config.drg_pak_path.is_some(),
                        mint_text_button("Open report folder"),
                    )
                    .clicked()
                {
                    let result = report_dir(&self.state).and_then(|path| {
                        if !path.is_dir() {
                            return Err("Crash report folder does not exist yet.".to_owned());
                        }
                        opener::open(path).map_err(|error| error.to_string())
                    });
                    self.status_state.last_action = Some(match result {
                        Ok(()) => LastAction::info("Opened crash report folder".into()),
                        Err(error) => LastAction::failure(error),
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let install_label = if self.state.config.bundled_crash_reporter {
                        "Install mods and Crash Reporter"
                    } else {
                        "Install mods"
                    };
                    let install_label = self.install_toolbar_label(pending_installation, install_label);
                    let button = if pending_installation {
                        mint_text_button(
                            egui::RichText::new(install_label).color(ui.visuals().warn_fg_color),
                        )
                        .stroke(egui::Stroke::new(1.0_f32, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button(install_label)
                    };
                    let tooltip = if pending_installation {
                        self.install_state.installation_tracker.tooltip()
                    } else {
                        "Install the active profile and apply the bundled crash reporter setting."
                            .to_owned()
                    };
                    install = ui
                        .add_enabled(!busy && self.state.config.drg_pak_path.is_some(), button)
                        .on_hover_text(tooltip)
                        .clicked();
                    let uninstall_label = if self.state.config.bundled_crash_reporter {
                        "Uninstall mods and Crash Reporter"
                    } else {
                        "Uninstall mods"
                    };
                    uninstall_requested = ui.add_enabled(
                        !busy && self.state.config.drg_pak_path.is_some(),
                        mint_text_button(uninstall_label),
                    ).on_hover_text("Uninstall the active mod integration and remove its game hook; keep saved profiles and crash reports.").clicked();
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    self.page_settings_button(ui);
                    self.frame_toolbar_status(ui, false);
                });
            });
            },
        );
        if uninstall_requested {
            self.uninstall_active_mods();
        } else if install {
            self.start_install_for_active(ctx);
        }
    }
}
