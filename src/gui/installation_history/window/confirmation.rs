use super::*;

type VersionCheck = Result<crate::state::installation_history::SnapshotVersionNotice, String>;

pub(super) enum SnapshotVersionCheck {
    Checking(std::sync::mpsc::Receiver<VersionCheck>),
    Finished(VersionCheck),
}

// Start installation only after a successful configuration restore.
fn apply_snapshot_choice(
    confirm: bool,
    restore: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    if !confirm {
        return Ok(false);
    }
    restore()?;
    Ok(true)
}

fn configuration_summary(counts: [usize; 4], reordered: bool) -> String {
    let mut parts = Vec::new();
    for (count, label) in counts
        .into_iter()
        .zip(["added", "removed", "changed", "groups restored"])
    {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }
    if reordered {
        parts.push("Reordered".into());
    }
    if parts.is_empty() {
        "No changes".into()
    } else {
        parts.join(", ")
    }
}

fn snapshot_summary_row(ui: &mut egui::Ui, label: &str, value: &str, help: &str) {
    ui.horizontal(|ui| {
        ui.weak(label).on_hover_text(help);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(value).on_hover_text(help);
        });
    });
}

impl HistoryWindow {
    fn check_snapshot_versions(&mut self, ctx: &egui::Context, state: &State, entry: &Entry) {
        if !entry.has_recorded_files() {
            return;
        }
        if self.snapshot_version_check.is_none() {
            let store = state.store.clone();
            let mut data = (**state.mod_data).clone();
            let entry = entry.clone();
            let repaint = ctx.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            self.snapshot_version_check = Some(
                match std::thread::Builder::new()
                    .name("mintfixed-history-version-check".into())
                    .spawn(move || {
                        let _ = sender.send(entry.snapshot_version_notice(&store, &mut data));
                        repaint.request_repaint();
                    }) {
                    Ok(_) => SnapshotVersionCheck::Checking(receiver),
                    Err(error) => SnapshotVersionCheck::Finished(Err(error.to_string())),
                },
            );
        }
        if let Some(SnapshotVersionCheck::Checking(receiver)) = &self.snapshot_version_check {
            match receiver.try_recv() {
                Ok(result) => {
                    self.snapshot_version_check = Some(SnapshotVersionCheck::Finished(result));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.snapshot_version_check = Some(SnapshotVersionCheck::Finished(Err(
                        "Version comparison stopped unexpectedly".into(),
                    )));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    pub(super) fn confirm_snapshot(
        &mut self,
        ctx: &egui::Context,
        state: &mut State,
        busy: bool,
    ) -> bool {
        let Some((index, entry)) = self.pending_snapshot.clone() else {
            self.snapshot_version_check = None;
            self.snapshot_restore_error = None;
            return false;
        };
        self.check_snapshot_versions(ctx, state, &entry);
        let preview = entry.restore_preview(state);
        let cache = match &self.snapshot_version_check {
            Some(SnapshotVersionCheck::Finished(result)) => Some(result),
            _ => None,
        };
        let can_restore = !busy && self.loading.is_none() && preview.is_ok();
        let can_install = can_restore
            && state.config.drg_pak_path.is_some()
            && (!entry.has_recorded_files() || cache.is_some());
        let modal = egui::Modal::new(egui::Id::new("mintfixed-history-snapshot-confirm"))
            .show(ctx, |ui| {
                let width = (ctx.screen_rect().width() - 48.0).clamp(120.0, 440.0);
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.heading(
                    egui::RichText::new("Restore snapshot?")
                        .color(crate::gui::widget_style::heading_color(ui.visuals())),
                );
                ui.add_space(4.0);
                match &preview {
                    Ok(preview) => {
                        crate::gui::installation_history::page::mini_toolbar(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            snapshot_summary_row(
                                ui,
                                "Configuration",
                                &configuration_summary(
                                    [
                                        preview.added.len(),
                                        preview.removed.len(),
                                        preview.changed.len(),
                                        preview.groups_to_restore.len(),
                                    ],
                                    preview.reordered,
                                ),
                                "Shared group changes also apply to other profiles using those groups.",
                            );
                            if entry.has_recorded_files() {
                                match cache {
                                    Some(Ok(notice)) => {
                                        if !notice.changed.is_empty() {
                                            ui.colored_label(
                                                ui.visuals().warn_fg_color,
                                                format!("{} mods differ from the snapshot", notice.changed.len()),
                                            );
                                            ui.collapsing("View version changes", |ui| {
                                                egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                                                    for change in &notice.changed {
                                                        ui.label(change);
                                                    }
                                                });
                                            });
                                        }
                                        if notice.unknown > 0 {
                                            ui.weak(format!(
                                                "Could not compare {} mod versions.",
                                                notice.unknown
                                            ));
                                        }
                                    }
                                    Some(Err(error)) => {
                                        ui.colored_label(ui.visuals().warn_fg_color, error);
                                    }
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.weak("Checking mod versions…");
                                        });
                                    }
                                }
                            }
                        });
                        if !preview.added.is_empty()
                            || !preview.removed.is_empty()
                            || !preview.changed.is_empty()
                            || !preview.groups_to_restore.is_empty()
                            || preview.reordered
                        {
                            ui.collapsing("View changes", |ui| {
                                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                                    for (label, rows) in [
                                        ("Add", &preview.added),
                                        ("Remove", &preview.removed),
                                        ("Change", &preview.changed),
                                        ("Restore group", &preview.groups_to_restore),
                                    ] {
                                        for row in rows {
                                            ui.label(format!("{label}: {row}"));
                                        }
                                    }
                                    if preview.reordered {
                                        ui.label("Existing entries will be reordered.");
                                    }
                                });
                            });
                        }
                    }
                    Err(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
                if let Some(error) = &self.snapshot_restore_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.separator();
                let buttons = ui.horizontal_wrapped(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let action = |ui: &mut egui::Ui| {
                        let label = "Restore & install";
                        ui.add_enabled(
                            can_install,
                            crate::gui::widget_style::selection_button(ui, can_install, label),
                        )
                        .on_disabled_hover_text("Requires a configured DRG installation and a completed version comparison.")
                        .clicked()
                    };
                    let confirm = if width >= 380.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), action).inner
                    } else {
                        action(ui)
                    };
                    (cancel, confirm)
                }).inner;
                buttons
            });
        let (cancel, confirm) = modal.inner;
        match apply_snapshot_choice(confirm, || {
            installation_history::restore_snapshot(state, index, &entry)
        }) {
            Ok(true) => {
                self.feedback = None;
                self.pending_snapshot = None;
                self.refresh(&state.dirs.data_dir);
                ctx.request_repaint();
                return true;
            }
            Ok(false) => {
                if cancel || modal.should_close() {
                    self.pending_snapshot = None;
                }
            }
            Err(error) => {
                self.snapshot_restore_error = Some(error);
                self.snapshot_version_check = None;
                ctx.request_repaint();
            }
        }
        false
    }

    pub(super) fn confirm_pending(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if let Some((location, action)) = self.pending.clone() {
            let modal = egui::Modal::new(egui::Id::new("mintfixed-history-revert-confirm")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading("Revert this change?");
                ui.label(action.summary.replace(" → ", " to "));
                if action.edits_shared_group() {
                    ui.colored_label(ui.visuals().warn_fg_color, "This also updates other profiles using the shared group.");
                }
                ui.label("Only this configuration change will be reversed. Install mods to apply it to DRG. Previous local file contents are not backed up.");
                let recover = action.recovery_request().is_some() && ui.add_enabled(
                    !busy && self.loading.is_none(),
                    crate::gui::mint_text_button("Recover file"),
                ).on_hover_text("Download and verify the exact historical file if missing.").clicked();
                let buttons = ui.horizontal(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy && self.loading.is_none(), crate::gui::mint_text_button("Revert change")).clicked();
                    (cancel, confirm)
                }).inner;
                (buttons, recover)
            });
            let ((cancel, confirm), recover) = modal.inner;
            if recover {
                if let Some(request) = action.recovery_request() {
                    self.start_recovery(ctx, state, vec![request]);
                }
                self.pending = None;
            } else if confirm {
                self.feedback = match installation_history::revert_change(state, location, &action)
                {
                    Ok(warning) => {
                        // Mark the current row immediately, even when disk persistence fails.
                        let (entry_index, change_index, unix_seconds) = location;
                        if let Some(entry) = self
                            .entries
                            .get_mut(entry_index)
                            .filter(|entry| entry.unix_seconds == unix_seconds)
                            && let Some(Change::Reversible(current)) =
                                entry.changes.get_mut(change_index)
                            && current.as_ref() == &action
                        {
                            current.reverted_at = Some(
                                SystemTime::now()
                                    .duration_since(SystemTime::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs(),
                            );
                        }
                        if warning.is_none() {
                            self.refresh(&state.dirs.data_dir);
                            ctx.request_repaint();
                        }
                        warning
                    }
                    Err(error) => Some(format!("Could not revert: {error}")),
                };
                self.pending = None;
            } else if cancel || modal.should_close() {
                self.pending = None;
            }
        }
    }
}

#[cfg(test)]
mod snapshot_dialog_tests {
    use super::*;

    #[test]
    fn snapshot_restore_requests_install_only_after_success() {
        assert_eq!(apply_snapshot_choice(true, || Ok(())), Ok(true));
        assert_eq!(
            apply_snapshot_choice(true, || Err("restore failed".into())),
            Err("restore failed".into())
        );
        assert_eq!(
            apply_snapshot_choice(false, || panic!("cancel must not restore")),
            Ok(false)
        );
    }

    #[test]
    fn configuration_summary_hides_zero_counts() {
        assert_eq!(configuration_summary([0, 0, 1, 0], false), "1 changed");
        assert_eq!(
            configuration_summary([2, 0, 1, 0], true),
            "2 added, 1 changed, Reordered"
        );
        assert_eq!(configuration_summary([0; 4], false), "No changes");
    }
}
