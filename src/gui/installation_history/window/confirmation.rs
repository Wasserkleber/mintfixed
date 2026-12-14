use super::*;

type CacheCounts = Result<(usize, usize), String>;

pub(super) enum SnapshotCacheCheck {
    Checking(std::sync::mpsc::Receiver<CacheCounts>),
    Finished(CacheCounts),
}

// No installation request is emitted unless an exact restore actually
// committed the configuration. Cancel never invokes the restore operation.
fn apply_snapshot_choice(
    confirm: bool,
    exact: bool,
    restore: impl FnOnce(bool) -> Result<(), String>,
) -> Result<Option<bool>, String> {
    if !confirm && !exact {
        return Ok(None);
    }
    restore(exact)?;
    Ok(Some(exact))
}

fn configuration_summary(counts: [usize; 4], reordered: bool) -> String {
    let mut parts = Vec::new();
    for (count, label) in counts
        .into_iter()
        .zip(["added", "removed", "changed", "groups copied"])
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
    fn check_snapshot_cache(&mut self, ctx: &egui::Context, state: &State, entry: &Entry) {
        if !entry.has_recorded_files() {
            return;
        }
        if self.snapshot_cache_check.is_none() {
            let store = state.store.clone();
            let mut data = (**state.mod_data).clone();
            let entry = entry.clone();
            let repaint = ctx.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            self.snapshot_cache_check = Some(
                match std::thread::Builder::new()
                    .name("mintfixed-history-cache-check".into())
                    .spawn(move || {
                        let _ = sender.send(entry.historical_file_counts(&store, &mut data));
                        repaint.request_repaint();
                    }) {
                    Ok(_) => SnapshotCacheCheck::Checking(receiver),
                    Err(error) => SnapshotCacheCheck::Finished(Err(error.to_string())),
                },
            );
        }
        if let Some(SnapshotCacheCheck::Checking(receiver)) = &self.snapshot_cache_check {
            match receiver.try_recv() {
                Ok(result) => {
                    self.snapshot_cache_check = Some(SnapshotCacheCheck::Finished(result));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.snapshot_cache_check = Some(SnapshotCacheCheck::Finished(Err(
                        "Recorded file verification stopped unexpectedly".into(),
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
            self.snapshot_cache_check = None;
            self.snapshot_restore_error = None;
            return false;
        };
        self.check_snapshot_cache(ctx, state, &entry);
        let preview = entry.restore_preview(state);
        let cache = match &self.snapshot_cache_check {
            Some(SnapshotCacheCheck::Finished(result)) => Some(result),
            _ => None,
        };
        let missing = matches!(cache, Some(Ok((_, missing))) if *missing > 0);
        let can_restore = !busy && self.loading.is_none() && preview.is_ok();
        let can_exact = can_restore
            && state.config.drg_pak_path.is_some()
            && matches!(cache, Some(Ok((_, 0))));
        let modal = egui::Modal::new(egui::Id::new("mintfixed-history-snapshot-confirm"))
            .show(ctx, |ui| {
                let width = (ctx.screen_rect().width() - 48.0).clamp(120.0, 440.0);
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.heading(
                    egui::RichText::new("Restore snapshot?")
                        .color(crate::gui::widget_style::heading_color(ui.visuals())),
                );
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Replaces the active profile. A backup is created automatically.",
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
                                        preview.groups_to_copy.len(),
                                    ],
                                    preview.reordered,
                                ),
                                "Changed or deleted shared groups are restored as independent copies when their historical definitions are available.",
                            );
                            if let Some(count) = preview.recorded_files {
                                snapshot_summary_row(
                                    ui,
                                    "Recorded files",
                                    &count.to_string(),
                                    "Historical file selection. Local files must still match their recorded contents.",
                                );
                                match cache {
                                    Some(Ok((total, missing))) => {
                                        ui.horizontal(|ui| {
                                            ui.weak("mod.io cache").on_hover_text(
                                                "Historical downloads are verified against their recorded SHA-256.",
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if *missing > 0 {
                                                        ui.colored_label(
                                                            ui.visuals().warn_fg_color,
                                                            format!("{missing} missing or damaged"),
                                                        );
                                                    } else {
                                                        ui.label(format!("{total} / {total} verified"));
                                                    }
                                                },
                                            );
                                        });
                                    }
                                    Some(Err(error)) => {
                                        ui.colored_label(ui.visuals().warn_fg_color, error);
                                    }
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.weak("mod.io cache");
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label("Checking…");
                                                    ui.spinner();
                                                },
                                            );
                                        });
                                    }
                                }
                            }
                        });
                        if !preview.added.is_empty()
                            || !preview.removed.is_empty()
                            || !preview.changed.is_empty()
                            || !preview.groups_to_copy.is_empty()
                            || preview.reordered
                        {
                            ui.collapsing("View changes", |ui| {
                                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                                    for (label, rows) in [
                                        ("Add", &preview.added),
                                        ("Remove", &preview.removed),
                                        ("Change", &preview.changed),
                                        ("Copy group", &preview.groups_to_copy),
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
                let recover = missing
                    && ui
                        .add_enabled(can_restore, crate::gui::mint_text_button("Recover files"))
                        .on_hover_text("Download missing or damaged historical mod.io files and verify their recorded SHA-256. Some versions may no longer be available.")
                        .clicked();
                if let Some(error) = &self.snapshot_restore_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if entry.has_recorded_files() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "Older recorded versions may be incompatible with the game.",
                    );
                }
                ui.separator();
                ui.weak("Configuration applies on the next Install; recorded versions start Install immediately.");
                let buttons = ui.horizontal_wrapped(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let actions = |ui: &mut egui::Ui| {
                        let confirm = ui
                            .add_enabled(can_restore, crate::gui::mint_text_button("Restore configuration"))
                            .on_hover_text("Restore the profile without pinning floating versions. Global settings and DLL trust are unchanged.")
                            .clicked();
                        let exact = ui
                            .add_enabled(
                                can_exact,
                                crate::gui::widget_style::selection_button(
                                    ui,
                                    can_exact,
                                    "Restore & install recorded files",
                                ),
                            )
                            .on_hover_text("Restore the exact historical file selection and start Install mods. Installation is recorded separately after verification.")
                            .on_disabled_hover_text("Requires a configured DRG installation and verification of all recorded files.")
                            .clicked();
                        (confirm, exact)
                    };
                    let (confirm, exact) = if width >= 380.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), actions).inner
                        }).inner
                    } else {
                        actions(ui)
                    };
                    (cancel, confirm, exact)
                }).inner;
                (buttons, recover)
            });
        let ((cancel, confirm, exact), recover) = modal.inner;
        if recover {
            match entry.recovery_requests() {
                Ok(requests) => self.start_recovery(ctx, state, requests),
                Err(error) => self.feedback = Some(error),
            }
            self.pending_snapshot = None;
        } else {
            match apply_snapshot_choice(confirm, exact, |exact| {
                installation_history::restore_snapshot(state, index, &entry, exact)
            }) {
                Ok(Some(install)) => {
                    self.feedback = None;
                    self.pending_snapshot = None;
                    self.refresh(&state.dirs.data_dir);
                    ctx.request_repaint();
                    return install;
                }
                Ok(None) => {
                    if cancel || modal.should_close() {
                        self.pending_snapshot = None;
                    }
                }
                Err(error) => {
                    self.snapshot_restore_error = Some(error);
                    if exact {
                        // Files may have changed since the initial verification.
                        self.snapshot_cache_check = None;
                    }
                    ctx.request_repaint();
                }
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
                if action.copies_group() {
                    ui.colored_label(ui.visuals().warn_fg_color, "This creates an independent copy of the group for the active profile. Other profiles are unchanged.");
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
    fn exact_restore_requests_install_only_after_success() {
        assert_eq!(
            apply_snapshot_choice(false, true, |exact| {
                assert!(exact);
                Ok(())
            }),
            Ok(Some(true))
        );
        assert_eq!(
            apply_snapshot_choice(true, false, |exact| {
                assert!(!exact);
                Ok(())
            }),
            Ok(Some(false))
        );
        assert_eq!(
            apply_snapshot_choice(false, true, |_| Err("restore failed".into())),
            Err("restore failed".into())
        );
        assert_eq!(
            apply_snapshot_choice(false, false, |_| panic!("cancel must not restore")),
            Ok(None)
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
