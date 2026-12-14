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
                ui.label("Restore configuration keeps floating versions. Restore recorded files pins the exact cached mod.io files, verifies local files, and creates independent copies of shared groups if necessary. Missing or corrupted files block recorded-file restoration.");
                ui.colored_label(ui.visuals().warn_fg_color, "Older mod versions may be incompatible with the current game. Historical downloads cannot always be recovered.");
                ui.label("This does not install mods. Review the restored configuration before installing.");
                ui.horizontal(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy && self.loading.is_none(), crate::gui::mint_text_button("Restore configuration")).clicked();
                    let exact = ui.add_enabled(
                        !busy && self.loading.is_none() && entry.has_recorded_files(),
                        crate::gui::mint_text_button("Restore recorded files"),
                    ).on_disabled_hover_text("No historical file selection recorded").clicked();
                    (cancel, confirm, exact)
                }).inner
            });
        let (cancel, confirm, exact) = modal.inner;
        if confirm || exact {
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
                ui.horizontal(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy && self.loading.is_none(), crate::gui::mint_text_button("Revert change")).clicked();
                    (cancel, confirm)
                }).inner
            });
            let (cancel, confirm) = modal.inner;
            if confirm {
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
