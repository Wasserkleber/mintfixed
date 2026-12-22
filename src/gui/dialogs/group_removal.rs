// Folder removal: confirmation, and removing one mod from a folder.
use crate::gui::*;

impl App {
    pub(in crate::gui) fn show_folder_removal_confirmation(&mut self, ctx: &egui::Context) {
        if self.install_operation_busy() {
            return;
        }
        let Some(pending) = &self.pending_folder_removal else {
            return;
        };
        let found = self
            .state
            .mod_data
            .profiles
            .get(&pending.profile)
            .and_then(|profile| {
                let index = profile
                    .mods
                    .iter()
                    .position(|row| row.id() == pending.row_id)?;
                let ModOrGroup::Group { group_name, .. } = &profile.mods[index] else {
                    return None;
                };
                let (mods, folders) = profile.folder_contents(index);
                Some((index, group_name.clone(), mods, folders))
            });
        let Some((index, name, mods, folders)) = found else {
            self.pending_folder_removal = None;
            return;
        };

        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new("Remove folder?")
            .id(egui::Id::new("confirm_folder_removal"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let count =
                    |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
                ui.label(format!("Remove \"{name}\" and everything inside?"));
                let mut contents = count(mods, "mod");
                if folders > 0 {
                    contents = format!("{contents} and {}", count(folders, "folder"));
                }
                ui.colored_label(ui.visuals().warn_fg_color, format!("Removes {contents}."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(crate::gui::mint_text_button("Cancel")).clicked() {
                        cancelled = true;
                    }
                    if ui
                        .add(crate::gui::mint_text_button("Remove folder").fill(colors::DARK_RED))
                        .clicked()
                    {
                        confirmed = true;
                    }
                });
            });

        if confirmed {
            if let Some(pending) = self.pending_folder_removal.take() {
                self.remove_profile_row(&pending.profile, index);
                ctx.request_repaint();
            }
        } else if !open || cancelled || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_folder_removal = None;
        }
    }

    /// Remove a loose mod, or a folder with everything inside it, from a profile.
    pub(in crate::gui) fn remove_profile_row(&mut self, profile: &str, index: usize) {
        let before = self.state.mod_data.snapshot();
        let Some(removed) = self
            .state
            .mod_data
            .profiles
            .get_mut(profile)
            .filter(|profile| index < profile.mods.len())
            .map(|profile| profile.remove_row(index))
        else {
            return;
        };
        let what = match &removed {
            ModOrGroup::Individual(mc) => {
                let name = self
                    .state
                    .store
                    .get_mod_info(&mc.spec)
                    .map(|info| info.name)
                    .unwrap_or_else(|| mc.spec.url.clone());
                format!("mod \"{name}\"")
            }
            ModOrGroup::Group { group_name, .. } => format!("folder \"{group_name}\""),
        };
        self.status_state.last_action = Some(match self.state.mod_data.save_or_restore(before) {
            Ok(()) => LastAction::success(format!("Removed {what} from profile \"{profile}\"")),
            Err(error) => LastAction::failure(format!("Could not save mod-list changes: {error}")),
        });
    }

    pub(in crate::gui) fn remove_folder_mod(&mut self, removal: FolderModRemoval) {
        let before = self.state.mod_data.snapshot();
        let removed = group_controls::remove_group_member(
            self.state.mod_data.deref_mut().deref_mut(),
            &removal.profile,
            &removal.group_name,
            &removal.mod_id,
        );
        if removed.is_err() {
            self.status_state.last_action = Some(LastAction::failure(
                "The mod or folder changed before removal. Nothing was deleted.".into(),
            ));
            return;
        }
        match self.state.mod_data.save_or_restore(before) {
            Ok(()) => {
                self.profile_issues.clear();
                self.prune_mod_errors();
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Removed \"{}\" from folder \"{}\"",
                    removal.mod_name, removal.group_name,
                )));
            }
            Err(error) => {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save folder removal: {error}",
                )));
            }
        }
    }
}
