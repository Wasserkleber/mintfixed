// Shared-group removal confirmation and explicit Shift-click shortcut.
use crate::gui::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::gui) enum GroupRemovalMode {
    Confirm,
    Immediate,
}

impl GroupRemovalMode {
    pub(in crate::gui) fn from_delete_button(modifiers: egui::Modifiers) -> Self {
        if modifiers.shift {
            Self::Immediate
        } else {
            Self::Confirm
        }
    }
}

impl App {
    pub(in crate::gui) fn show_group_mod_removal_confirmation(&mut self, ctx: &egui::Context) {
        if self.install_operation_busy() {
            return;
        }
        let Some(pending) = &self.pending_group_mod_removal else {
            return;
        };

        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new("Remove mod from group?")
            .id(egui::Id::new("confirm_group_mod_removal"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Remove '{}' from group '{}'?",
                    pending.mod_name, pending.group_name,
                ));
                ui.add_space(6.0);
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "⚠ Warning: this is a shared group.",
                );
                ui.label("This removes the mod from EVERY profile using this group.");
                ui.label("Other mods in the group will not be affected.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(crate::gui::mint_text_button("Cancel")).clicked() {
                        cancelled = true;
                    }
                    if ui
                        .add(
                            crate::gui::mint_text_button("Remove from group")
                                .fill(colors::DARK_RED),
                        )
                        .clicked()
                    {
                        confirmed = true;
                    }
                });
            });

        if !open || cancelled || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_group_mod_removal = None;
            return;
        }
        if !confirmed {
            return;
        }

        let pending = self.pending_group_mod_removal.take().unwrap();
        self.remove_shared_group_mod(pending, ctx);
    }

    // Both confirmed and explicitly bypassed removals use the same stable-ID
    // mutation, cross-profile override cleanup, save and rollback.
    pub(in crate::gui) fn remove_shared_group_mod(
        &mut self,
        pending: PendingGroupModRemoval,
        ctx: &egui::Context,
    ) {
        let was_problematic =
            self.diagnostic_group_member_is_problematic(&pending.group_name, &pending.mod_id);
        let before = self.state.mod_data.deref().deref().clone();
        let removed = group_controls::remove_group_member(
            self.state.mod_data.deref_mut().deref_mut(),
            &pending.group_name,
            &pending.mod_id,
        );

        if removed.is_err() {
            ctx.request_repaint();
            self.status_state.last_action = Some(LastAction::failure(
                "The mod or group changed before removal. Nothing was deleted.".into(),
            ));
            return;
        }
        match self.state.mod_data.save() {
            Ok(()) => {
                self.profile_issues.clear();
                self.clear_diagnostic_error_after_group_removal(
                    &pending.group_name,
                    &pending.mod_id,
                    was_problematic,
                );
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Removed '{}' from shared group '{}'",
                    pending.mod_name, pending.group_name,
                )));
            }
            Err(error) => {
                *self.state.mod_data.deref_mut().deref_mut() = before;
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save group removal: {error}",
                )));
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_delete_requires_shared_group_confirmation() {
        assert_eq!(
            GroupRemovalMode::from_delete_button(egui::Modifiers::NONE),
            GroupRemovalMode::Confirm,
        );
        assert_eq!(
            GroupRemovalMode::from_delete_button(egui::Modifiers::CTRL),
            GroupRemovalMode::Confirm,
        );
    }

    #[test]
    fn shift_delete_explicitly_bypasses_shared_group_confirmation() {
        assert_eq!(
            GroupRemovalMode::from_delete_button(egui::Modifiers::SHIFT),
            GroupRemovalMode::Immediate,
        );
    }
}
