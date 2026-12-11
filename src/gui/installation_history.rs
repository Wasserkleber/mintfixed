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
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    error: Option<String>,
    feedback: Option<String>,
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
        let data_dir = data_dir.to_owned();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.error = None;
        self.loading = None;
        // Replacing the receiver discards results from any earlier refresh.
        match std::thread::Builder::new()
            .name("mintfixed-history-read".into())
            .spawn(move || {
                let _ = sender.send(installation_history::load(&data_dir));
            }) {
            Ok(_) => self.loading = Some(receiver),
            Err(error) => self.error = Some(format!("Could not start history refresh: {error}")),
        }
    }

    fn poll_refresh(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.loading else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(entries)) => {
                self.entries = entries;
                self.error = None;
                self.loading = None;
            }
            Ok(Err(error)) => {
                self.error = Some(error);
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("History refresh stopped unexpectedly".into());
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if !self.open {
            self.pending = None;
            return;
        }
        self.poll_refresh(ctx);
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
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Leave room for the filters and actions; wrap only on narrow windows.
                    let reserved_toolbar_width = if !self.search.is_empty() || self.reversible_only {
                        335.0
                    } else {
                        260.0
                    };
                    let search_width = (ui.available_width() - reserved_toolbar_width).clamp(90.0, 360.0);
                    ui.add_sized([search_width, ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(&mut self.search).hint_text("Search changes…"));
                    ui.checkbox(&mut self.reversible_only, "Revertible only");
                    if (!self.search.is_empty() || self.reversible_only)
                        && ui.small_button("Clear filters").clicked()
                    {
                        self.search.clear();
                        self.reversible_only = false;
                    }
                    if self.loading.is_some() {
                        ui.spinner();
                        ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    }
                    if ui.add_enabled(self.loading.is_none(), super::mint_text_button("Refresh")).clicked() {
                        self.refresh(&state.dirs.data_dir);
                    }
                    ui.menu_button("Help", |ui| {
                        ui.set_max_width(320.0);
                        ui.label("Only changes between verified installations are recorded.");
                        ui.label("Revert changes the configuration only. Install mods to apply it to DRG.");
                        ui.label("Open the original profile for profile-specific reversions. Later conflicting edits are checked before saving.");
                        ui.label("Older records and changes without safe restoration data are read-only. Use Settings for the global Bitfix switch.");
                        ui.label("Group attachments can be reversed if the shared group is unchanged. Shared-group deletions and membership changes are read-only. Expand group entries to inspect their recorded members.");
                        ui.label("Previous local file contents are not backed up.");
                    });
                });
                if !state.config.installation_history_enabled {
                    ui.colored_label(ui.visuals().warn_fg_color, "Recording is disabled in Settings.");
                }
                if let Some(message) = &self.feedback {
                    ui.colored_label(ui.visuals().error_fg_color, message);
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
                    if self.loading.is_some() {
                        ui.weak("Loading installation history…");
                        return;
                    }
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
                                            let affected = group_affected_mods(change);
                                            let affected_id = ui.make_persistent_id("group-affected-mods");
                                            let search_expands = !query.is_empty() && affected.is_some_and(|mods| affected_matches(mods, &query));
                                            let mut expanded = search_expands || ui.data(|data| data.get_temp::<bool>(affected_id).unwrap_or(false));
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
                                                if let Some(mods) = affected {
                                                    let (singular, plural) = match kind {
                                                        "Deleted" => ("former member", "former members"),
                                                        "Updated" => ("membership change", "membership changes"),
                                                        "Added" | "Removed" => ("recorded member", "recorded members"),
                                                        _ => ("affected mod", "affected mods"),
                                                    };
                                                    if mods.is_empty() {
                                                        ui.weak(format!("0 {plural}")).on_hover_text("No affected members were recorded. Older entries may have incomplete details.");
                                                    } else {
                                                        let count = format!("{} {}", mods.len(), if mods.len() == 1 { singular } else { plural });
                                                        if group_disclosure(ui, count, expanded)
                                                            .on_hover_text("Show members recorded for this group change. Independent or ambiguous installation changes may also appear separately.")
                                                            .clicked() && !search_expands
                                                        {
                                                            expanded = !expanded;
                                                            ui.data_mut(|data| data.insert_temp(affected_id, expanded));
                                                        }
                                                    }
                                                }
                                                if matches!(change, Change::Reversible(action) if action.reverted_at.is_some()) {
                                                    ui.label(egui::RichText::new("Reverted").small().strong())
                                                        .on_hover_text("This change was already reverted in the configuration");
                                                } else if let Change::Reversible(action) = change {
                                                    if ui.add_enabled(!busy && self.pending.is_none() && self.loading.is_none(), egui::Button::new("Revert").small())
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
                                            if expanded && let Some(mods) = affected {
                                                ui.indent("affected-mod-list", |ui| {
                                                    for name in mods {
                                                        ui.add(egui::Label::new(egui::RichText::new(name).small()).wrap());
                                                    }
                                                });
                                            }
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
                ui.label(action.summary.replace(" → ", " to "));
                ui.label("Only this configuration change will be reversed. Install mods to apply it to DRG. Previous local file contents are not backed up.");
                ui.horizontal(|ui| {
                    let cancel = ui.add(super::mint_text_button("Cancel")).clicked();
                    let confirm = ui.add_enabled(!busy && self.loading.is_none(), super::mint_text_button("Revert change")).clicked();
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
                    | "Deleted"
            ) =>
        {
            (kind, detail.replace(" → ", " to "))
        }
        _ => ("Configuration change", summary.replace(" → ", " to ")),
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
        Change::Updated { before, after } => ("Updated", format!("{before} to {after}")),
        Change::Reordered { name, from, to } => (
            "Reordered",
            format!("{name} ({from} to {to}, relative to retained mods)"),
        ),
        Change::GroupReport { summary, .. } => summary_display(summary),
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
        || group_affected_mods(change).is_some_and(|mods| affected_matches(mods, query))
}

// Draw a real chevron rather than using a font-dependent arrow character.
// A single click/focus target covers both the chevron and its label.
fn group_disclosure(ui: &mut egui::Ui, count: String, expanded: bool) -> egui::Response {
    let color = ui.visuals().weak_text_color();
    let galley = ui.painter().layout_no_wrap(
        count.clone(),
        egui::TextStyle::Small.resolve(ui.style()),
        color,
    );
    let size = egui::vec2(galley.size().x + 16.0, galley.size().y.max(14.0));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, expanded, &count)
    });
    if ui.is_rect_visible(rect) {
        let active = response.hovered() || response.has_focus();
        let color = if active {
            ui.visuals().text_color()
        } else {
            color
        };
        let center = egui::pos2(rect.left() + 6.0, rect.center().y);
        let offsets = if expanded {
            [
                egui::vec2(-3.0, -1.5),
                egui::vec2(0.0, 1.5),
                egui::vec2(3.0, -1.5),
            ]
        } else {
            [
                egui::vec2(-1.5, -3.0),
                egui::vec2(1.5, 0.0),
                egui::vec2(-1.5, 3.0),
            ]
        };
        let stroke = egui::Stroke::new(1.4, color);
        for pair in offsets.windows(2) {
            ui.painter()
                .line_segment([center + pair[0], center + pair[1]], stroke);
        }
        let text_pos = egui::pos2(rect.left() + 15.0, rect.center().y - galley.size().y / 2.0);
        ui.painter()
            .galley_with_override_text_color(text_pos, galley, color);
        if response.has_focus() {
            ui.painter()
                .line_segment([rect.left_bottom(), rect.right_bottom()], stroke);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn group_affected_mods(change: &Change) -> Option<&[String]> {
    match change {
        Change::GroupReport { affected_mods, .. } => Some(affected_mods),
        Change::Reversible(action) => action.affected_mods.as_deref(),
        _ => None,
    }
}

fn affected_matches(mods: &[String], query: &str) -> bool {
    mods.iter().any(|name| name.to_lowercase().contains(query))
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
        "Removed" | "Deleted" | "Unselected" | "Disabled" | "Bitfix disabled" => {
            ui.visuals().warn_fg_color
        }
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
    fn group_affected_names_are_searchable_case_insensitively() {
        let mods = vec![
            "RainbowNitra.pak".to_owned(),
            "Custom Difficulty 2".to_owned(),
        ];
        assert!(affected_matches(&mods, "rainbownitra"));
        assert!(affected_matches(&mods, "difficulty"));
        assert!(!affected_matches(&mods, "unrelated"));
        assert!(!affected_matches(&[], "rainbow"));
    }

    #[test]
    fn history_transitions_use_plain_text() {
        let change = Change::Reordered {
            name: "example.pak".into(),
            from: 21,
            to: 23,
        };
        assert_eq!(
            change_display(&change).1,
            "example.pak (21 to 23, relative to retained mods)"
        );
        assert!(matches_filter(&change, "21 to 23", false));
        let change = Change::Updated {
            before: "old".into(),
            after: "new".into(),
        };
        assert_eq!(change_display(&change).1, "old to new");
        assert_eq!(
            summary_display("Priority: example (1 → 2)").1,
            "example (1 to 2)"
        );
    }

    #[test]
    fn history_display_preserves_classification_and_colons() {
        assert_eq!(
            summary_display("Disabled: A: B (group test)"),
            ("Disabled", "A: B (group test)".to_owned())
        );
        assert_eq!(
            summary_display("Source/version: old → new"),
            ("Source/version", "old to new".to_owned())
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
