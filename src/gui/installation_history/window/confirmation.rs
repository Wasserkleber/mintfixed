use super::*;

impl HistoryWindow {
    pub(super) fn confirm_pending(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if let Some((location, action)) = self.pending.clone() {
            let modal = egui::Modal::new(egui::Id::new("mintfixed-history-revert-confirm")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading("Revert this change?");
                ui.label(action.summary.replace(" → ", " to "));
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
