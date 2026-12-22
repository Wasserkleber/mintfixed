// Rename a folder from its right-click menu, or name a folder that was just created.
use crate::gui::*;

pub(in crate::gui) struct FolderRename {
    profile: String,
    row_id: String,
    name: String,
    /// The list remembers open folders by name, so an open one is opened again.
    was_open: bool,
    /// Select the whole name on the first frame, ready to be typed over.
    select_name: bool,
}

impl FolderRename {
    pub(in crate::gui) fn new(profile: &str, row_id: &str, name: &str, was_open: bool) -> Self {
        Self {
            profile: profile.to_owned(),
            row_id: row_id.to_owned(),
            name: name.to_owned(),
            was_open,
            select_name: true,
        }
    }
}

impl App {
    pub(in crate::gui) fn show_folder_rename(&mut self, ctx: &egui::Context) {
        if self.install_operation_busy() {
            return;
        }
        let Some(mut pending) = self.pending_folder_rename.take() else {
            return;
        };
        let Some(profile) = self.state.mod_data.profiles.get(&pending.profile) else {
            return;
        };
        // Resolve the row again every frame: the folder may be gone or renamed by an undo.
        let Some(current) = profile.mods.iter().find_map(|row| match row {
            ModOrGroup::Group { id, group_name, .. } if *id == pending.row_id => {
                Some(group_name.clone())
            }
            _ => None,
        }) else {
            return;
        };

        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new("Rename folder")
            .id(egui::Id::new("rename_folder"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let mut edit = egui::TextEdit::singleline(&mut pending.name)
                    .id(egui::Id::new("rename_folder_name"))
                    .desired_width(260.0)
                    .show(ui);
                if pending.select_name {
                    pending.select_name = false;
                    edit.response.request_focus();
                    let end = egui::text::CCursor::new(pending.name.chars().count());
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
                    edit.state.cursor.set_char_range(Some(all));
                    edit.state.store(ui.ctx(), edit.response.id);
                }
                let name = pending.name.trim();
                let taken = name != current && profile.groups.contains_key(name);
                if taken {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "A folder with that name already exists in this profile.",
                    );
                }
                let valid = !name.is_empty() && !taken;
                let enter = edit.response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if enter && !valid {
                    edit.response.request_focus();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(crate::gui::mint_text_button("Cancel")).clicked() {
                        cancelled = true;
                    }
                    let rename = crate::gui::mint_text_button("Rename");
                    confirmed = ui.add_enabled(valid, rename).clicked() || (enter && valid);
                });
            });

        if confirmed {
            self.rename_folder(&pending, &current);
            ctx.request_repaint();
        } else if open && !cancelled && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_folder_rename = Some(pending);
        }
    }

    fn rename_folder(&mut self, pending: &FolderRename, current: &str) {
        let before = self.state.mod_data.snapshot();
        let result = group_controls::rename_group(
            self.state.mod_data.deref_mut().deref_mut(),
            &pending.profile,
            current,
            &pending.name,
        );
        let name = pending.name.trim();
        self.status_state.last_action = match result {
            Ok(false) => return,
            Ok(true) => Some(match self.state.mod_data.save_or_restore(before) {
                Ok(()) => {
                    if pending.was_open {
                        self.groups_to_open
                            .insert((pending.profile.clone(), name.to_owned()));
                    }
                    LastAction::success(format!("Renamed folder \"{current}\" to \"{name}\""))
                }
                Err(error) => LastAction::failure(format!("Could not save the new name: {error}")),
            }),
            Err(error) => Some(LastAction::failure(error.into())),
        };
    }
}
