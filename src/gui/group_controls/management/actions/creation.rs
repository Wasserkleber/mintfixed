use super::*;

pub(super) fn show_creation(
    ui: &mut Ui,
    data: &mut Data,
    name: &mut String,
    changed: &mut bool,
    success_message: &mut Option<String>,
) {
    let profile = data.get_active_profile_mut();
    ui.label("New folder");
    ui.text_edit_singleline(name);
    let trimmed = name.trim();
    if ui
        .add_enabled(
            !trimmed.is_empty() && !profile.groups.contains_key(trimmed),
            crate::gui::mint_text_button("Create folder"),
        )
        .clicked()
    {
        let created = trimmed.to_owned();
        attach(profile, &created, Default::default());
        name.clear();
        *changed = true;
        *success_message = Some(format!("Created folder \"{created}\"."));
        ui.memory_mut(|mem| mem.close_popup());
    }
}
