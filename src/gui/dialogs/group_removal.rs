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
        let users = group_controls::profiles_using_group(&self.state.mod_data, &pending.group_name);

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
                match users.len() {
                    0 | 1 => ui.label("This removes the mod from the group itself."),
                    n => ui.label(format!(
                        "This removes the mod from all {n} profiles using this group: {}.",
                        users.join(", ")
                    )),
                };
                ui.label("Other mods in the group will not be affected.");
                ui.add_space(4.0);
                ui.weak("To drop it from this profile only, turn its toggle off instead.");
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
        let before = self.state.mod_data.snapshot();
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
        match self.state.mod_data.save_or_restore(before) {
            Ok(()) => {
                self.profile_issues.clear();

                self.prune_mod_errors();
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Removed '{}' from shared group '{}'",
                    pending.mod_name, pending.group_name,
                )));
            }
            Err(error) => {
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
