//! Installation history window with checked, individual reversions.
use std::{path::Path, time::SystemTime};

use eframe::egui;

use crate::state::{
    State,
    installation_history::{self, Change, Entry, RevertAction},
};

#[derive(Default)]
pub(super) struct HistoryWindow {
    open: bool,
    entries: Vec<Entry>,
    error: Option<String>,
    feedback: Option<(bool, String)>,
    pending: Option<((usize, usize, u64), RevertAction)>,
    search: String,
    reversible_only: bool,
}

impl HistoryWindow {
    pub(super) fn open(&mut self, data_dir: &Path) {
        self.open = true;
        self.refresh(data_dir);
    }

    /// Reload after a completed install, but only while the window is visible.
    pub(super) fn refresh_if_open(&mut self, data_dir: &Path) {
        if self.open {
            self.refresh(data_dir);
        }
    }

    fn refresh(&mut self, data_dir: &Path) {
        match installation_history::load(data_dir) {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if !self.open {
            self.pending = None;
            return;
        }
        let mut open = self.open;
        let mut requested = None;
        // A new ID resets the undersized window saved by earlier versions.
        // Keep the content within the current viewport, including small displays.
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).max(120.0);
        let height = (screen.height() - 64.0).max(100.0);
        let list_height = (height - 150.0).clamp(64.0, 620.0);
        egui::Window::new("Installation history")
            .id(egui::Id::new("mintfixed-installation-history-layout-v3"))
            .open(&mut open)
            .default_size(egui::vec2(width.min(640.0), height.min(380.0)))
            .min_size(egui::vec2(width.min(400.0), height.min(200.0)))
            .max_size(egui::vec2(width, height))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(super::mint_text_button("Refresh")).clicked() {
                            self.refresh(&state.dirs.data_dir);
                        }
                        ui.menu_button("Help", |ui| {
                            ui.set_max_width(320.0);
                            ui.label("Only changes between verified installations are recorded.");
                            ui.label("Revert changes the configuration only. Install mods to apply it to DRG.");
                            ui.label("Open the original profile for profile-specific reversions. Later conflicting edits are checked before saving.");
                            ui.label("Older records and changes without safe restoration data are read-only. Use Settings for the global Bitfix switch.");
                            ui.label("Previous local file contents are not backed up.");
                        });
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let search_width = (ui.available_width() - 145.0).clamp(100.0, 360.0);
                    ui.add_sized([search_width, ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(&mut self.search).hint_text("Search changes…"));
                    ui.checkbox(&mut self.reversible_only, "Revertible only");
                    if (!self.search.is_empty() || self.reversible_only)
                        && ui.small_button("Clear filters").clicked()
                    {
                        self.search.clear();
                        self.reversible_only = false;
                    }
                });
                if !state.config.installation_history_enabled {
                    ui.colored_label(ui.visuals().warn_fg_color, "Recording is disabled in Settings.");
                }
                if let Some((success, message)) = &self.feedback {
                    ui.horizontal_wrapped(|ui| {
                        if *success {
                            ui.label(message);
                        } else {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                        }
                    });
                }
                if self.feedback.is_some() && ui.small_button("Dismiss message").clicked() {
                    self.feedback = None;
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return;
                }
                ui.weak("Install mods to apply reverted changes.");
                ui.separator();
                if self.entries.is_empty() {
                    ui.weak("No recorded changes yet. The first verified installation establishes the baseline.");
                    return;
                }
                let query = self.search.trim().to_lowercase();
                let filtered = !query.is_empty() || self.reversible_only;
                let mut visible = 0;
                let mut first_visible = true;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(ui.available_height().min(list_height).max(64.0))
                    .show(ui, |ui| {
                        for (index, entry) in self.entries.iter().enumerate().rev() {
                            let count = entry.changes.iter()
                                .filter(|change| matches_filter(change, &query, self.reversible_only))
                                .count();
                            if count == 0 {
                                continue;
                            }
                            visible += count;
                            let title = if count == entry.changes.len() {
                                format!("{} · {}", age_label(entry.unix_seconds), change_count(count))
                            } else {
                                format!("{} · {count} of {} changes", age_label(entry.unix_seconds), entry.changes.len())
                            };
                            ui.push_id((entry.unix_seconds, index), |ui| {
                                let header = egui::CollapsingHeader::new(title)
                                    .id_salt("entry")
                                    .default_open(first_visible);
                                // Search results should not remain hidden in collapsed records.
                                let header = if filtered { header.open(Some(true)) } else { header };
                                header.show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for (change_index, change) in entry.changes.iter().enumerate() {
                                        if !matches_filter(change, &query, self.reversible_only) {
                                            continue;
                                        }
                                        ui.push_id(change_index, |ui| {
                                            let (kind, detail) = change_display(change);
                                            // Keep the action beside its description instead of
                                            // reserving the entire row width for an action column.
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.label(egui::RichText::new(if detail.is_empty() {
                                                    kind.to_owned()
                                                } else {
                                                    format!("{kind}:")
                                                }).strong().color(change_color(ui, kind)));
                                                if !detail.is_empty() {
                                                    ui.add(egui::Label::new(detail).wrap());
                                                }
                                                if matches!(change, Change::Reversible(action) if action.reverted_at.is_some()) {
                                                    ui.label(egui::RichText::new("Reverted").small().strong())
                                                        .on_hover_text("This change was already reverted in the configuration");
                                                } else if let Change::Reversible(action) = change {
                                                    if ui.add_enabled(!busy && self.pending.is_none(), egui::Button::new("Revert").small())
                                                        .on_hover_text("Reverse this change only")
                                                        .on_disabled_hover_text("Finish the active operation first")
                                                        .clicked()
                                                    {
                                                        requested = Some(((index, change_index, entry.unix_seconds), (**action).clone()));
                                                    }
                                                } else {
                                                    ui.label(egui::RichText::new("Read-only").small().weak())
                                                        .on_hover_text("No safe reversal data is available for this change");
                                                }
                                            });
                                        });
                                    }
                                }).header_response.on_hover_text(&entry.mintfixed_version);
                            });
                            first_visible = false;
                            ui.add_space(1.0);
                        }
                        if visible == 0 {
                            ui.weak("No changes match your filters.");
                        }
                    });
            });
        self.open = open;
        if !open {
            self.pending = None;
            return;
        }
        if let Some(action) = requested {
            self.pending = Some(action);
        }
        if let Some((location, action)) = self.pending.clone() {
            let modal = egui::Modal::new(egui::Id::new("mintfixed-history-revert-confirm")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading("Revert this change?");
                ui.label(&action.summary);
                ui.label("Only this configuration change will be reversed. Install mods to apply it to DRG. Previous local file contents are not backed up.");
                ui.horizontal(|ui| {
                    let cancel = ui.add(super::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy, super::mint_text_button("Revert change")).clicked();
                    (cancel, confirm)
                }).inner
            });
            let (cancel, confirm) = modal.inner;
            if confirm {
                self.feedback = Some(
                    match installation_history::revert_change(state, location, &action) {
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
                            if let Some(warning) = warning {
                                (false, warning)
                            } else {
                                self.refresh(&state.dirs.data_dir);
                                (
                                    true,
                                    "Change reverted in configuration. Install mods to apply."
                                        .into(),
                                )
                            }
                        }
                        Err(error) => (false, format!("Could not revert: {error}")),
                    },
                );
                self.pending = None;
            } else if cancel || modal.should_close() {
                self.pending = None;
            }
        }
    }
}

fn change_count(count: usize) -> String {
    format!("{count} {}", if count == 1 { "change" } else { "changes" })
}

fn summary_display(summary: &str) -> (&str, String) {
    match summary.split_once(": ") {
        Some((kind, detail))
            if matches!(
                kind,
                "Enabled"
                    | "Disabled"
                    | "Added"
                    | "Removed"
                    | "Updated"
                    | "Source/version"
                    | "Priority"
                    | "Moved"
            ) =>
        {
            (kind, detail.to_owned())
        }
        _ => ("Configuration change", summary.to_owned()),
    }
}

fn change_display(change: &Change) -> (&str, String) {
    match change {
        Change::Added(name) => ("Selected", name.clone()),
        Change::Removed(name) => ("Unselected", name.clone()),
        Change::Enabled(name) => ("Enabled", name.clone()),
        Change::Disabled(name) => ("Disabled", name.clone()),
        Change::AddedToList(name) => ("Added", name.clone()),
        Change::RemovedFromList(name) => ("Removed", name.clone()),
        Change::ProfileSwitched => ("Profile switched", String::new()),
        Change::BitfixChanged(enabled) => (
            if *enabled {
                "Bitfix enabled"
            } else {
                "Bitfix disabled"
            },
            String::new(),
        ),
        Change::Updated { before, after } if before == after => (
            "Updated",
            format!("{after} (contents or resolved version changed)"),
        ),
        Change::Updated { before, after } => ("Updated", format!("{before} → {after}")),
        Change::Reordered { name, from, to } => (
            "Reordered",
            format!("{name} ({from} → {to}, relative to retained mods)"),
        ),
        Change::Reversible(action) => summary_display(&action.summary),
    }
}

fn matches_filter(change: &Change, query: &str, reversible_only: bool) -> bool {
    if reversible_only
        && !matches!(change, Change::Reversible(action) if action.reverted_at.is_none())
    {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let (kind, detail) = change_display(change);
    format!("{kind}: {detail}").to_lowercase().contains(query)
}

fn change_color(ui: &egui::Ui, kind: &str) -> egui::Color32 {
    let dark = ui.visuals().dark_mode;
    match kind {
        "Enabled" | "Added" | "Selected" | "Bitfix enabled" => {
            if dark {
                egui::Color32::from_rgb(125, 196, 146)
            } else {
                egui::Color32::from_rgb(27, 105, 50)
            }
        }
        "Removed" | "Unselected" | "Disabled" | "Bitfix disabled" => ui.visuals().warn_fg_color,
        "Updated" | "Source/version" | "Moved" | "Reordered" | "Priority" => {
            if dark {
                egui::Color32::from_rgb(130, 178, 232)
            } else {
                egui::Color32::from_rgb(37, 89, 154)
            }
        }
        _ => ui.visuals().text_color(),
    }
}

fn age_label(unix_seconds: u64) -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let age = now.saturating_sub(unix_seconds);
    match age {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", age / 60),
        3600..=86399 => format!("{} h ago", age / 3600),
        _ => format!("{} d ago", age / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_display_preserves_classification_and_colons() {
        assert_eq!(
            summary_display("Disabled: A: B (group test)"),
            ("Disabled", "A: B (group test)".to_owned())
        );
        assert_eq!(
            summary_display("Source/version: old → new"),
            ("Source/version", "old → new".to_owned())
        );
        assert_eq!(
            change_display(&Change::Removed("old.pak".into())),
            ("Unselected", "old.pak".to_owned())
        );
        assert_eq!(
            change_display(&Change::RemovedFromList("old.pak".into())),
            ("Removed", "old.pak".to_owned())
        );
    }

    #[test]
    fn history_filter_matches_type_and_name_and_hides_read_only_changes() {
        let change = Change::Disabled("RainbowNitra.pak".into());
        assert!(matches_filter(&change, "rainbownitra", false));
        assert!(matches_filter(&change, "disabled", false));
        assert!(!matches_filter(&change, "enabled", false));
        assert!(!matches_filter(&change, "", true));
        assert_eq!(change_count(1), "1 change");
        assert_eq!(change_count(2), "2 changes");
    }
}
