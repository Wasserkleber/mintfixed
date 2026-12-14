use super::*;

impl HistoryWindow {
    pub(super) fn confirm_snapshot(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        let Some((index, entry)) = self.pending_snapshot.clone() else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::new("mintfixed-history-snapshot-confirm"))
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading("Restore this configuration?");
                ui.colored_label(ui.visuals().warn_fg_color, "This replaces the active profile's current mod list, settings, and ordering.");
                ui.label("A backup of the current configuration is mandatory. Changed or deleted groups are restored as independent copies if their historical definitions are available.");
                ui.label("Global Bitfix, DLLs and Crash Reporter are unchanged.");
                match entry.restore_preview(state) {
                    Ok(preview) => {
                        ui.label(format!("{} added, {} removed, {} changed, {} groups copied",
                            preview.added.len(), preview.removed.len(), preview.changed.len(), preview.groups_to_copy.len()));
                        if preview.reordered {
                            ui.label("Existing entries will be reordered.");
                        }
                        if let Some(count) = preview.recorded_files {
                            ui.label(format!("{count} recorded files in this snapshot"));
                            if let Ok((total, missing)) = entry.historical_file_counts(&state.store) {
                                ui.label(format!("{} of {total} mod.io files cached (integrity checked on restore)", total - missing));
                            }
                        }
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
                            });
                        });
                    }
                    Err(error) => { ui.colored_label(ui.visuals().error_fg_color, error); }
                }
                ui.label("Restore configuration keeps floating versions. Restore recorded files pins the exact cached mod.io files, verifies local files, and creates independent copies of shared groups if necessary. Recover files downloads missing or corrupted mod.io versions and checks their recorded SHA-256. Restoration remains blocked until all required files can be verified.");
                ui.colored_label(ui.visuals().warn_fg_color, "Older mod versions may be incompatible with the current game. Historical downloads cannot always be recovered.");
                ui.label("This does not install mods. Review the restored configuration before installing.");
                let recover = ui.add_enabled(
                    !busy && self.loading.is_none() && entry.has_recorded_files(),
                    crate::gui::mint_text_button("Recover files"),
                ).on_hover_text("Verify cached files and download exact historical mod.io versions if needed. Does not change the profile.").clicked();
                let buttons = ui.horizontal(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy && self.loading.is_none(), crate::gui::mint_text_button("Restore configuration")).clicked();
                    let exact = ui.add_enabled(
                        !busy && self.loading.is_none() && entry.has_recorded_files(),
                        crate::gui::mint_text_button("Restore recorded files"),
                    ).on_disabled_hover_text("No historical file selection recorded").clicked();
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
        } else if confirm || exact {
            self.feedback =
                match installation_history::restore_snapshot(state, index, &entry, exact) {
                    Ok(()) => {
                        self.refresh(&state.dirs.data_dir);
                        ctx.request_repaint();
                        None
                    }
                    Err(error) => Some(error),
                };
            self.pending_snapshot = None;
        } else if cancel || modal.should_close() {
            self.pending_snapshot = None;
        }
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
