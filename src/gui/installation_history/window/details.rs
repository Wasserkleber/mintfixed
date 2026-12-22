use super::*;

impl HistoryWindow {
    pub(super) fn details_ui(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        busy: bool,
        query: &str,
        current_snapshot: Option<usize>,
    ) {
        let top = ui.cursor().top();
        let entry = self
            .selected
            .and_then(|index| self.entries.get(index).map(|entry| (index, entry)));
        let idle = !busy
            && self.pending.is_none()
            && self.pending_snapshot.is_none()
            && self.pending_batch.is_none()
            && self.loading.is_none();
        // The pane header names the selected point and when it was recorded:
        // "Changed <time>", "Saved <time>" for points without changes, or the
        // point's own name ("Cache updated") in its colour.
        let header = entry.map(|(index, entry)| {
            let (title, kind) = super::list::point_title(entry);
            // The heading takes the point's colour, as in the timeline. Mixed
            // changes use their first change's colour; points without changes
            // use the colour of their description row.
            let (heading, accent) = if entry.changes.is_empty() {
                let colour = match point_description(entry).1 {
                    "" => "Updated",
                    colour => colour,
                };
                ("Saved".to_owned(), Some(colour))
            } else {
                let colour = kind.or_else(|| entry.changes.first().map(|change| change_display(change).0));
                if entry.snapshot_note.is_some() {
                    (title, colour)
                } else {
                    ("Changed".to_owned(), colour)
                }
            };
            let undoable = entry
                .changes
                .iter()
                .filter(|change| matches!(change, Change::Reversible(action) if action.reverted_at.is_none()))
                .count();
            (heading, accent, when_label(entry.unix_seconds), current_snapshot == Some(index), undoable)
        });
        let mut undo_all = false;
        crate::gui::installation_history::page::mini_toolbar(ui)
            .inner_margin(egui::Margin::symmetric(8, 1))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width().max(0.0));
                // Match both panes to the text height, including the Refresh button.
                let row_height = crate::gui::widget_style::pane_row_height(ui);
                ui.spacing_mut().interact_size.y = row_height;
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), row_height),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if let Some((_, _, _, _, undoable)) = &header
                            && *undoable > 1
                        {
                            undo_all = ui
                                .add_enabled(idle, crate::gui::mint_text_button("Revert all"))
                                .on_hover_text("Revert every remaining change at this point. Changes recorded later stay.")
                                .on_disabled_hover_text("Wait for the current action to finish.")
                                .clicked();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let heading_color = crate::gui::widget_style::section_heading_color(ui.visuals());
                            let Some((heading, accent, when, current, _)) = &header else {
                                ui.colored_label(heading_color, "Details");
                                return;
                            };
                            let color = accent.map_or(heading_color, |kind| change_color(ui, kind));
                            ui.colored_label(color, heading);
                            ui.add(egui::Label::new(egui::RichText::new(when).weak()).truncate());
                            if *current {
                                ui.colored_label(change_color(ui, "Current configuration"), "· Current");
                            }
                        });
                    },
                );
            });
        let Some((index, entry)) = entry else {
            ui.add_space(2.0);
            message_row(
                ui,
                if self.entries.is_empty() {
                    "The first verified installation establishes the comparison baseline."
                } else {
                    "Select a point in the timeline."
                },
            );
            return;
        };
        let current = current_snapshot == Some(index);
        // Going back to the point you are already at is a no-op; the badge says so.
        let shows_restore = entry.has_snapshot() && !entry.global && !current;
        let remaining = (height - (ui.cursor().top() - top))
            .min(ui.available_height())
            .max(0.0);
        let change_query = super::list::snapshot_query(entry, query, false);
        let mut requested = None;
        let mut go_back = false;
        // Keep the scrollbar outside the History row action hit targets.
        let previous_scroll_style = ui.spacing().scroll;
        {
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating = true;
            scroll.bar_inner_margin = scroll.bar_inner_margin.max(6.0);
            // Reserve the expanded floating scrollbar width, even when it fades out.
            scroll.floating_allocated_width = scroll
                .floating_allocated_width
                .max(scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin);
            scroll.dormant_background_opacity = 0.0;
            scroll.dormant_handle_opacity = 0.0;
        }
        egui::ScrollArea::vertical()
            .id_salt(("history-change-details", self.selection_generation))
            .max_height(remaining)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Compact History change rows: shared Mod/Bitfix stripe palette.
                let item_spacing = ui.spacing().item_spacing.y;
                // Rows start right under the pane header.
                ui.add_space(2.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut visible = 0;
                let moves = find_moves(&entry.changes);
                for (change_index, change) in entry.changes.iter().enumerate() {
                    if !self.matching(change, change_query) {
                        continue;
                    }
                    let frame = crate::gui::mod_list_style::row_frame(
                        ui, visible, false, None, false, false,
                    );
                    visible += 1;
                    ui.push_id(change_index, |ui| {
                        let (kind, detail) = change_display(change);
                        // A mod taken out of the list and added to a group in
                        // the same step (or the reverse) reads as a move.
                        let moved = moves.row(change_index);
                        let (label, colour_kind, detail) = match &moved {
                            Some((group, true)) => ("Moved", "Moved", format!("{} (into folder {group})", compact_history_detail(&detail))),
                            Some((group, false)) => ("Moved", "Moved", format!("{} (out of folder {group})", compact_history_detail(&detail))),
                            None => (kind, kind, detail),
                        };
                        let affected = group_affected_mods(change);
                        let affected_id = ui.make_persistent_id("group-affected-mods");
                        let search_expands = !query.is_empty()
                            && affected.is_some_and(|mods| affected_matches(mods, query));
                        let mut expanded = search_expands
                            || ui.data(|data| data.get_temp::<bool>(affected_id).unwrap_or(false));
                        frame.show(ui, |ui| {
                            let width = ui.available_width().max(0.0);
                            ui.set_min_width(width);
                            ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                            ui.spacing_mut().button_padding.y = 1.0;
                            // Left-aligned History cells, using the normal compact text scale.
                            let (font_size, row_height) = row_metrics(ui);
                            ui.spacing_mut().interact_size.y = row_height;
                            let group_inline = width >= 420.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, row_height),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Reserve the action cell first so long names never push it offscreen.
                                    // Fixed width so the tag column lines up.
                                    let action_width = action_cell_width(ui).min(ui.available_width().max(0.0));
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(action_width, row_height),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.set_min_width(action_width);
                                            // The action sits centered inside the row, but must
                                            // not inherit its full height as a button minimum.
                                            let button_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0;
                                            ui.spacing_mut().interact_size = egui::vec2(0.0, button_height);
                                            ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
                                            match change {
                                                Change::Reversible(action) if action.reverted_at.is_some() => {
                                                    status_label(ui, "Reverted");
                                                }
                                                // Some members were reverted one by one; the rest
                                                // are reverted from their own rows.
                                                Change::Reversible(action)
                                                    if action.member_actions.iter().any(|m| m.reverted_at.is_some()) =>
                                                {
                                                    status_label(ui, "Partly");
                                                }
                                                Change::Reversible(action) => {
                                                    if ui.add_enabled(
                                                        idle,
                                                        crate::gui::mint_text_button("Revert"),
                                                    ).on_hover_text("Revert this change only").clicked() {
                                                        requested = Some(((entry.id, change_index, None), (**action).clone()));
                                                    }
                                                }
                                                _ => status_label(ui, "Locked"),
                                            }
                                        },
                                    );
                                    // The mod type tag sits just left of Revert, in a fixed-width column.
                                    type_tag_cell(ui, type_tag(kind, &detail), row_height);
                                    if group_inline && let Some(mods) = affected {
                                        group_count(ui, kind, mods, &mut expanded, search_expands, affected_id);
                                    }
                                    // The row is laid out right to left (action first), so
                                    // give the text its own left-to-right cell for the inset.
                                    let rest = ui.available_width().max(0.0);
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(rest, row_height),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| kind_and_detail(ui, label, colour_kind, &detail, font_size, row_height),
                                    );
                                },
                            );
                            if !group_inline && let Some(mods) = affected {
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
                                    group_count(ui, kind, mods, &mut expanded, search_expands, affected_id);
                                });
                            }
                            if expanded && let Some(mods) = affected {
                                // One revert per member, when the edit recorded them.
                                let member_actions = match change {
                                    Change::Reversible(action)
                                        if action.member_actions.len() == mods.len() =>
                                    {
                                        Some(&action.member_actions)
                                    }
                                    _ => None,
                                };
                                for (member, name) in mods.iter().enumerate() {
                                    let action = member_actions.map(|actions| &actions[member]);
                                    let clicked = ui
                                        .push_id(("member", member), |ui| {
                                            member_row(
                                                ui,
                                                name,
                                                moves.member(change_index, name),
                                                action,
                                                idle,
                                                font_size,
                                                row_height,
                                            )
                                        })
                                        .inner;
                                    if clicked && let Some(action) = action {
                                        requested = Some((
                                            (entry.id, change_index, Some(member)),
                                            action.clone(),
                                        ));
                                    }
                                }
                            }
                        });
                    });
                }
                if entry.changes.is_empty() {
                    let (label, color_kind, detail) = point_description(entry);
                    let frame = crate::gui::mod_list_style::row_frame(ui, 0, false, None, false, false);
                    frame.show(ui, |ui| {
                        let width = ui.available_width().max(0.0);
                        ui.set_min_width(width);
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                        let (font_size, row_height) = row_metrics(ui);
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| kind_and_detail(ui, label, color_kind, &detail, font_size, row_height),
                        );
                    });
                } else if visible == 0 {
                    message_row(ui, "No changes match your filters.");
                }
                ui.spacing_mut().item_spacing.y = item_spacing;
                if shows_restore {
                    let preview = self.inline_preview.as_ref().map(|(_, preview)| preview);
                    let count = match preview {
                        Some(Ok(preview)) if !preview.changes.is_empty() => {
                            Some(change_count(preview.changes.len()))
                        }
                        _ => None,
                    };
                    go_back = section_band(
                        ui,
                        SECTION_GAP,
                        "Going back to this point would",
                        None,
                        count.as_deref(),
                        Some(BandButton {
                            label: "Go back",
                            enabled: idle,
                            hover: "Restore the configuration saved at this point, then install mods. You confirm first.",
                        }),
                    );
                    match preview {
                        Some(Ok(preview)) if preview.changes.is_empty() => {
                            message_row(ui, "No mod changes compared with your current configuration.");
                        }
                        Some(Ok(preview)) => preview_rows(ui, preview),
                        Some(Err(error)) => message_row(ui, &format!("Preview unavailable: {error}")),
                        None => message_row(ui, "Preparing preview…"),
                    }
                }
            });
        ui.spacing_mut().scroll = previous_scroll_style;
        if let Some(action) = requested {
            self.pending = Some(action);
        }
        if undo_all {
            self.pending_batch = Some((index, entry.clone()));
            self.snapshot_opened_at = Some(ui.input(|input| input.time));
        }
        if go_back {
            self.pending_snapshot = Some(entry.clone());
            self.snapshot_preview = None;
            self.snapshot_versions_expanded = false;
            self.snapshot_opened_at = Some(ui.input(|input| input.time));
            self.snapshot_version_check = None;
            self.snapshot_restore_error = None;
        }
    }
}

/// The type cell, divider and name cell shared by change rows and preview rows.
fn kind_and_detail(
    ui: &mut egui::Ui,
    label: &str,
    kind: &str,
    detail: &str,
    font_size: f32,
    row_height: f32,
) {
    // Line the type column up with the section band titles.
    ui.add_space(ROW_INSET);
    let rest = ui.available_width().max(0.0);
    if rest > 0.0 {
        ui.allocate_ui_with_layout(
            egui::vec2(rest, row_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                // All kinds share one column; profile/Bitfix changes
                // without a separate name can use the whole text area.
                let kind_width = if detail.is_empty() {
                    rest
                } else {
                    // History columns: compact type cell and a subtle vertical divider.
                    // Measure a common long label at the actual row text size.
                    let mut kind_font = egui::TextStyle::Body.resolve(ui.style());
                    kind_font.size = font_size;
                    let preferred = ui
                        .painter()
                        .layout_no_wrap(
                            "Unselected".to_owned(),
                            kind_font,
                            ui.visuals().text_color(),
                        )
                        .size()
                        .x
                        + 6.0;
                    // Reserve room for the name and divider on narrow panes.
                    preferred.min((rest - 29.0).max(0.0))
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(kind_width, row_height),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Reserve the column width, but do not center a Label in a sized cell.
                        ui.set_min_width(kind_width);
                        let text = egui::RichText::new(label)
                            .size(font_size)
                            .color(change_color(ui, kind));
                        ui.add(egui::Label::new(text).truncate());
                    },
                );
                if !detail.is_empty() && ui.available_width() > 0.0 {
                    if ui.available_width() >= 16.0 {
                        // The existing 4 px item gap plus this small cell
                        // gives the divider about 6 px of clearance per side.
                        let (rect, _) = ui
                            .allocate_exact_size(egui::vec2(5.0, row_height), egui::Sense::hover());
                        if ui.is_rect_visible(rect) {
                            let scale = ui.ctx().pixels_per_point();
                            let x = ((rect.center().x * scale).floor() + 0.5) / scale;
                            let color = ui.visuals().widgets.noninteractive.bg_stroke.color;
                            ui.painter().line_segment(
                                [
                                    egui::pos2(x, rect.top() + 2.0),
                                    egui::pos2(x, rect.bottom() - 2.0),
                                ],
                                egui::Stroke::new(1.0 / scale, color),
                            );
                        }
                    }
                    let (shown, versions) = split_versions(detail);
                    let shown = shown
                        .strip_prefix("Folder: ")
                        .map_or(shown.clone(), str::to_owned);
                    let text = egui::RichText::new(compact_history_detail(&shown))
                        .size(font_size)
                        .color(crate::gui::widget_style::subheading_color(ui.visuals()));
                    let response = ui.add(egui::Label::new(text).truncate());
                    if let Some(versions) = versions {
                        version_tooltip(response, &versions);
                    }
                }
            },
        );
    }
}

/// Left inset of all text in the details pane, inside the 2 px row frame.
const ROW_INSET: f32 = 6.0;
/// Vertical space above each section heading.
const SECTION_GAP: f32 = 3.0;

/// Compact row metrics matching the History change list.
fn row_metrics(ui: &egui::Ui) -> (f32, f32) {
    let font_size = egui::TextStyle::Body.resolve(ui.style()).size.max(13.0) + 1.0;
    let row_height = (ui
        .text_style_height(&egui::TextStyle::Body)
        .max(ui.text_style_height(&egui::TextStyle::Button))
        + 6.0)
        .max(font_size + 7.0);
    (font_size, row_height)
}

/// What going back would do, as instructions ("Disable X"), so it never reads
/// like the past-tense changes above it. Folders use the same "(folder …)"
/// suffix as the change list instead of tinted header rows.
fn preview_rows(ui: &mut egui::Ui, preview: &installation_history::RestorePreview) {
    for (index, change) in preview.changes.iter().enumerate() {
        let frame = crate::gui::mod_list_style::row_frame(ui, index, false, None, false, false);
        let detail = preview_detail(&change.detail, change.group.as_deref());
        ui.push_id(("restore-preview", index), |ui| {
            frame.show(ui, |ui| {
                let width = ui.available_width().max(0.0);
                ui.set_min_width(width);
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                let (font_size, row_height) = row_metrics(ui);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, row_height),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        type_tag_cell(ui, type_tag(change.kind, &detail), row_height);
                        let rest = ui.available_width().max(0.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(rest, row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                kind_and_detail(
                                    ui,
                                    preview_label(change.kind, &change.detail),
                                    change.kind,
                                    &detail,
                                    font_size,
                                    row_height,
                                );
                            },
                        );
                    },
                );
            });
        });
    }
}

/// What a point without changes is: a short label (coloured like its
/// timeline title) and a plain description.
fn point_description(entry: &Entry) -> (&'static str, &'static str, String) {
    match entry.snapshot_note.as_deref() {
        Some("Initial configuration") => (
            "Initial",
            "Initial configuration",
            "First recorded configuration of this profile".into(),
        ),
        Some("Backup before restore") => (
            "Backup",
            "Pre-restore snapshot",
            "Configuration saved just before a restore".into(),
        ),
        Some("Backup before restore (completion not recorded)") => (
            "Backup",
            "Pre-restore snapshot",
            "Saved before a restore that may not have finished".into(),
        ),
        // An install whose only changes were the versions already listed under
        // "Cache updated"; they are not repeated here.
        Some("Installed cached updates") => (
            "Installed",
            "Updated",
            "Installed the new versions from the previous Cache updated".into(),
        ),
        Some(note) => ("Note", "", note.to_owned()),
        None if entry.has_snapshot() => (
            "Saved",
            "",
            "Configuration saved after an installation".into(),
        ),
        None => ("Note", "", "No changes recorded".into()),
    }
}

/// The versions an update moved between, shown on hover instead of in the name.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Versions {
    pub(super) before: String,
    pub(super) after: String,
}

/// Split a version change out of a row's text: the name to show, and the
/// versions for the tooltip. Handles recorded updates ("<old> to <new>",
/// optionally "(folder X)") and restore previews ("Name (version: A to B)").
pub(super) fn split_versions(detail: &str) -> (String, Option<Versions>) {
    let file = |file: Option<String>| {
        file.map_or_else(|| "Latest".to_owned(), |file| format!("file {file}"))
    };
    // Restore preview: "Name (version: Latest to Pinned (file 3))"
    if let Some(start) = detail.find(" (version: ")
        && detail.ends_with(')')
    {
        let inner = &detail[start + " (version: ".len()..detail.len() - 1];
        if let Some((before, after)) = inner.split_once(" to ") {
            let rest = &detail[..start];
            return (
                rest.to_owned(),
                Some(Versions {
                    before: before.to_owned(),
                    after: after.to_owned(),
                }),
            );
        }
    }
    // Recorded update: "<old source> to <new source>", maybe "(folder X)".
    let (body, suffix) = match detail.rfind(" (folder ") {
        Some(start) if detail.ends_with(')') => (&detail[..start], &detail[start..]),
        _ => (detail, ""),
    };
    if let Some((before, after)) = body.split_once(" to ")
        && let (Some((old_name, old_file)), Some((new_name, new_file))) = (
            super::super::modio_display_parts(before),
            super::super::modio_display_parts(after),
        )
        && old_name == new_name
        && old_file != new_file
    {
        return (
            format!("{new_name}{suffix}"),
            Some(Versions {
                before: file(old_file),
                after: file(new_file),
            }),
        );
    }
    (detail.to_owned(), None)
}

/// The same compact tooltip as the mod list's update badge: old, arrow, new.
pub(super) fn version_tooltip(response: egui::Response, versions: &Versions) {
    response.on_hover_ui(|ui| {
        crate::gui::icon_buttons::mod_row_tooltip_contents(
            ui,
            |ui| {
                let color = ui.visuals().text_color();
                ui.colored_label(color, &versions.before);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                crate::gui::widget_style::paint_version_arrow(
                    ui.painter(),
                    rect,
                    egui::Stroke::new(1.2_f32, color),
                );
                ui.colored_label(color, &versions.after);
            },
            None,
        );
    });
}

/// What kind of mod a row is about: "DLL", "PAK", "LUA" (Bitfix) or "FOLDER".
/// Rows with no mod at all get no tag. mod.io mods are PAKs.
fn type_tag(kind: &str, detail: &str) -> Option<&'static str> {
    if kind.starts_with("Bitfix") || kind == "Lua" {
        return Some("LUA");
    }
    let lower = detail.to_ascii_lowercase();
    if lower.starts_with("lua: ") {
        return Some("LUA");
    }
    let name = lower.split(" (").next().unwrap_or(&lower).trim();
    if name.is_empty() {
        return None;
    }
    if ["whole folder", "folder contents", "folder:"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return Some("FOLDER");
    }
    // "A to B" names the same mod twice; the last one decides.
    let name = name.rsplit(" to ").next().unwrap_or(name);
    let path = if name.contains("://") {
        name.split(['?', '#']).next().unwrap_or(name)
    } else {
        name
    };
    Some(if path.ends_with(".lua") {
        "LUA"
    } else if path.ends_with(".dll") {
        "DLL"
    } else {
        "PAK"
    })
}

/// Width of the action column (fits the compact "Revert" button).
fn action_cell_width(ui: &egui::Ui) -> f32 {
    ui.painter()
        .layout_no_wrap(
            "Revert".to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 2.0 * 4.0
        + 2.0
}

/// Indent of a group's member rows under the group change.
const MEMBER_INDENT: f32 = 16.0;

/// One member under an expanded group change, laid out like a change row:
/// "Added"/"Removed" in its colour, the mod name, its type tag, and its own
/// Revert when the edit recorded one. Returns whether Revert was clicked.
fn member_row(
    ui: &mut egui::Ui,
    entry: &str,
    moved: bool,
    action: Option<&RevertAction>,
    idle: bool,
    font_size: f32,
    row_height: f32,
) -> bool {
    let mut clicked = false;
    let (kind, name) = match entry.split_once(": ") {
        Some((kind @ ("Added" | "Removed"), name)) => (kind, name),
        _ => ("", entry),
    };
    let (label, colour_kind) = match (kind, moved) {
        ("Added", true) => ("Moved in", "Moved"),
        ("Removed", true) => ("Moved out", "Moved"),
        _ => (kind, kind),
    };
    let name = compact_history_detail(name);
    let width = ui.available_width().max(0.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, row_height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let width = action_cell_width(ui).min(ui.available_width());
            ui.allocate_ui_with_layout(
                egui::vec2(width, row_height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    let button_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0;
                    ui.spacing_mut().interact_size = egui::vec2(0.0, button_height);
                    ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
                    match action {
                        Some(action) if action.reverted_at.is_some() => {
                            status_label(ui, "Reverted");
                        }
                        Some(_) => {
                            clicked = ui
                                .add_enabled(idle, crate::gui::mint_text_button("Revert"))
                                .on_hover_text("Revert this member only")
                                .clicked();
                        }
                        None => {}
                    }
                },
            );
            type_tag_cell(ui, type_tag(kind, &name), row_height);
            let rest = ui.available_width().max(0.0);
            ui.allocate_ui_with_layout(
                egui::vec2(rest, row_height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_space(MEMBER_INDENT);
                    kind_and_detail(ui, label, colour_kind, &name, font_size, row_height);
                },
            );
        },
    );
    clicked
}

/// Mods that moved between the profile's own list and a group within one
/// point: a "Removed"/"Unselected" profile row paired with an "Added" group
/// member of the same name (into the group), or the reverse (out of it).
#[derive(Default)]
struct Moves {
    // profile row index -> (folder name, into the group)
    rows: std::collections::BTreeMap<usize, (String, bool)>,
    // (folder change index, member name) that are the other half of a move
    members: std::collections::BTreeSet<(usize, String)>,
}

impl Moves {
    fn row(&self, index: usize) -> Option<(String, bool)> {
        self.rows.get(&index).cloned()
    }

    fn member(&self, group_change: usize, entry: &str) -> bool {
        let name = entry.split_once(": ").map_or(entry, |(_, name)| name);
        self.members
            .contains(&(group_change, compact_history_detail(name)))
    }
}

fn find_moves(changes: &[Change]) -> Moves {
    use std::collections::BTreeMap;
    // name -> (folder change index, group name), for members added / removed
    let mut added = BTreeMap::<String, (usize, String)>::new();
    let mut removed = BTreeMap::<String, (usize, String)>::new();
    for (index, change) in changes.iter().enumerate() {
        let Some(mods) = group_affected_mods(change) else {
            continue;
        };
        let (_, detail) = change_display(change);
        let Some(group) = detail.strip_prefix("Folder: ") else {
            continue;
        };
        for entry in mods {
            match entry.split_once(": ") {
                Some(("Added", name)) => {
                    added.insert(compact_history_detail(name), (index, group.to_owned()));
                }
                Some(("Removed", name)) => {
                    removed.insert(compact_history_detail(name), (index, group.to_owned()));
                }
                _ => {}
            }
        }
    }
    let mut moves = Moves::default();
    for (index, change) in changes.iter().enumerate() {
        if group_affected_mods(change).is_some() {
            continue;
        }
        let (kind, detail) = change_display(change);
        let name = compact_history_detail(&detail);
        let (into, side) = match kind {
            "Removed" | "Unselected" => (true, &added),
            "Added" | "Selected" => (false, &removed),
            _ => continue,
        };
        if let Some((group_change, group)) = side.get(&name) {
            moves.rows.insert(index, (group.clone(), into));
            moves.members.insert((*group_change, name));
        }
    }
    moves
}

/// Badge colours per mod type, in the style of the mod list's status badges:
/// (fill, border, text) for dark and light themes.
fn tag_colors(tag: &str, dark: bool) -> (egui::Color32, egui::Color32, egui::Color32) {
    use egui::Color32 as C;
    match (tag, dark) {
        // PAK: blue
        ("PAK", true) => (
            C::from_rgb(31, 46, 66),
            C::from_rgb(55, 82, 117),
            C::from_rgb(143, 183, 232),
        ),
        ("PAK", false) => (
            C::from_rgb(227, 237, 250),
            C::from_rgb(132, 163, 207),
            C::from_rgb(37, 80, 140),
        ),
        // DLL: purple
        ("DLL", true) => (
            C::from_rgb(49, 38, 64),
            C::from_rgb(88, 67, 114),
            C::from_rgb(192, 163, 226),
        ),
        ("DLL", false) => (
            C::from_rgb(239, 231, 248),
            C::from_rgb(171, 141, 206),
            C::from_rgb(96, 56, 141),
        ),
        // GROUP: gold
        ("FOLDER", true) => (
            C::from_rgb(57, 51, 28),
            C::from_rgb(104, 93, 50),
            C::from_rgb(222, 206, 136),
        ),
        ("FOLDER", false) => (
            C::from_rgb(249, 244, 222),
            C::from_rgb(196, 180, 110),
            C::from_rgb(112, 92, 20),
        ),
        // LUA (Bitfix): teal
        (_, true) => (
            C::from_rgb(27, 53, 55),
            C::from_rgb(49, 94, 97),
            C::from_rgb(132, 205, 205),
        ),
        (_, false) => (
            C::from_rgb(224, 244, 244),
            C::from_rgb(110, 175, 178),
            C::from_rgb(20, 100, 104),
        ),
    }
}

/// A fixed-width cell with a small coloured type badge, so tags line up
/// whether or not a row has one.
fn type_tag_cell(ui: &mut egui::Ui, tag: Option<&str>, row_height: f32) {
    // Same font and shape as the mod list's "Update available" badge.
    let font = egui::FontId::proportional(11.0);
    let widest = ["PAK", "DLL", "LUA", "FOLDER"]
        .iter()
        .map(|text| {
            ui.painter()
                .layout_no_wrap((*text).to_owned(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(widest + 12.0, row_height), egui::Sense::hover());
    let Some(tag) = tag else {
        return;
    };
    if !ui.is_rect_visible(rect) {
        return;
    }
    let (fill, border, text) = tag_colors(tag, ui.visuals().dark_mode);
    let galley = ui.painter().layout_no_wrap(tag.to_owned(), font, text);
    // 16 px high, 4 px corners, 1 px border; centred in the column.
    let pill = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.center().y),
        egui::vec2(widest + 10.0, 16.0),
    );
    let painter = ui.painter();
    painter.rect_filled(pill, 4.0, fill);
    painter.rect_stroke(
        pill,
        4.0,
        egui::Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            pill.center().x - galley.size().x / 2.0,
            pill.center().y - galley.mesh_bounds.center().y,
        ),
        galley,
        text,
    );
}

/// The preview verb for a row; a version pin going back adds reads "Lock".
pub(super) fn preview_label<'a>(kind: &'a str, detail: &str) -> &'a str {
    match split_versions(detail).1 {
        Some(versions) if kind == "Updated" && versions.after.starts_with("Pinned") => "Lock",
        _ => preview_verb(kind),
    }
}

/// The action going back would take, phrased as an instruction.
fn preview_verb(kind: &str) -> &str {
    match kind {
        "Enabled" => "Enable",
        "Disabled" => "Disable",
        "Added" => "Add",
        "Removed" => "Remove",
        "Reordered" | "Moved" => "Move",
        "Priority" => "Reprioritize",
        "Updated" => "Change",
        other => other,
    }
}

/// Plain-language preview detail: the group as a suffix, without the
/// internal "profile override: A to B" wording.
pub(super) fn preview_detail(detail: &str, group: Option<&str>) -> String {
    if detail == "Whole folder"
        && let Some(group) = group
    {
        return format!("whole folder {group}");
    }
    let name = match detail.find(" (profile override: ") {
        Some(start) if detail.ends_with(')') => &detail[..start],
        _ => detail,
    };
    match group {
        Some(group) => format!("{name} (folder {group})"),
        None => name.to_owned(),
    }
}

struct BandButton<'a> {
    label: &'a str,
    enabled: bool,
    hover: &'a str,
}

/// A plain section heading, with an
/// optional action for that section on the right. Returns whether it was clicked.
fn section_band(
    ui: &mut egui::Ui,
    gap: f32,
    title: &str,
    accent: Option<egui::Color32>,
    trailing: Option<&str>,
    button: Option<BandButton<'_>>,
) -> bool {
    let mut clicked = false;
    ui.add_space(gap);
    // Drawn as a header box in the same style as the pane header above it.
    crate::gui::installation_history::page::mini_toolbar(ui)
        .inner_margin(egui::Margin::symmetric(8, 1))
        .show(ui, |ui| {
            let width = ui.available_width().max(0.0);
            ui.set_min_width(width);
            let row_height = crate::gui::widget_style::pane_row_height(ui);
            ui.spacing_mut().interact_size.y = row_height;
            ui.allocate_ui_with_layout(
                egui::vec2(width, row_height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if let Some(button) = button {
                        clicked = ui
                            .add_enabled(button.enabled, crate::gui::mint_text_button(button.label))
                            .on_hover_text(button.hover)
                            .on_disabled_hover_text("Wait for the current action to finish.")
                            .clicked();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let color = accent.unwrap_or_else(|| {
                            crate::gui::widget_style::section_heading_color(ui.visuals())
                        });
                        ui.colored_label(color, title);
                        if let Some(trailing) = trailing {
                            ui.add(
                                egui::Label::new(egui::RichText::new(trailing).weak()).truncate(),
                            );
                        }
                    });
                },
            );
        });
    clicked
}

/// One line of secondary text, aligned and sized like a change row.
fn message_row(ui: &mut egui::Ui, text: &str) {
    row_line(ui, |ui, font_size, row_height| {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width().max(0.0), row_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add_space(ROW_INSET);
                let color = crate::gui::widget_style::secondary_text_color(ui.visuals());
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(font_size).color(color))
                        .truncate(),
                );
            },
        );
    });
}

/// The frame every line in the details pane shares (headings, messages and
/// rows), so all text starts at the same x and uses the same size.
fn row_line(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, f32, f32)) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(2, 0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width().max(0.0));
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
            let (font_size, row_height) = row_metrics(ui);
            ui.spacing_mut().interact_size.y = row_height;
            add(ui, font_size, row_height);
        });
}

/// The action column when there is no Revert button: a greyed-out "Locked"
/// button (can't be reverted), or "Reverted" / "Partly" (some group members
/// reverted) in their colours.
fn status_label(ui: &mut egui::Ui, status: &str) {
    // "Locked" is a greyed-out button in the same place as "Revert".
    if status == "Locked" {
        ui.add_enabled(false, crate::gui::mint_text_button("Locked"))
            .on_disabled_hover_text("This change can't be reverted.");
        return;
    }
    let (color, hover) = match status {
        "Reverted" => (
            change_color(ui, "Enabled"),
            "This change was already reverted.",
        ),
        _ => (
            change_color(ui, "Updated"),
            "Some members were reverted; revert the rest from their rows.",
        ),
    };
    ui.label(egui::RichText::new(status).small().strong().color(color))
        .on_hover_text(hover);
}

fn group_count(
    ui: &mut egui::Ui,
    kind: &str,
    mods: &[String],
    expanded: &mut bool,
    search_expands: bool,
    affected_id: egui::Id,
) {
    let (singular, plural, explanation) = match kind {
        "Deleted" => ("mod", "mods", "Mods that were in the folder"),
        "Updated" | "Edited" => ("change", "changes", "Recorded membership changes"),
        "Added" | "Removed" => ("mod", "mods", "Mods in the folder"),
        _ => ("mod", "mods", "Affected mods in the folder"),
    };
    let count = format!(
        "{} {}",
        mods.len(),
        if mods.len() == 1 { singular } else { plural }
    );
    if mods.is_empty() {
        ui.weak(count)
            .on_hover_text("No members recorded; older entries may have incomplete details.");
    } else if group_disclosure(ui, count, *expanded)
        .on_hover_text(format!(
            "{explanation}. Independent installation changes may also appear separately."
        ))
        .clicked()
        && !search_expands
    {
        *expanded = !*expanded;
        ui.data_mut(|data| data.insert_temp(affected_id, *expanded));
    }
}

#[cfg(test)]
mod preview_wording_tests {
    use super::*;

    #[test]
    fn updates_show_the_name_and_keep_versions_for_the_tooltip() {
        let (name, versions) = split_versions(
            "https://mod.io/g/drg/m/color-spectrum#1/8621703 to https://mod.io/g/drg/m/color-spectrum#1/8624640",
        );
        assert_eq!(name, "Color Spectrum");
        assert_eq!(
            versions,
            Some(Versions {
                before: "file 8621703".into(),
                after: "file 8624640".into()
            })
        );
        let (name, versions) = split_versions(
            "https://mod.io/g/drg/m/rebindable-perks#2/10 to https://mod.io/g/drg/m/rebindable-perks#2/11 (folder misc)",
        );
        assert_eq!(name, "Rebindable Perks (folder misc)");
        assert!(versions.is_some());
        let (name, versions) = split_versions("A (version: Latest to Pinned (file 3))");
        assert_eq!(name, "A");
        assert_eq!(
            versions,
            Some(Versions {
                before: "Latest".into(),
                after: "Pinned (file 3)".into()
            })
        );
        assert_eq!(split_versions("Veteran Depositor Range").1, None);
    }

    #[test]
    fn a_mod_moved_into_a_group_reads_as_a_move() {
        let changes = vec![
            Change::RemovedFromList("https://mod.io/g/drg/m/color-spectrum#1/2".into()),
            Change::GroupReport {
                summary: "Updated: Folder: visual (color)".into(),
                affected_mods: vec![
                    "Removed: whitegoo.pak".into(),
                    "Added: https://mod.io/g/drg/m/color-spectrum#1/2".into(),
                ],
                affected_keys: Vec::new(),
            },
        ];
        let moves = find_moves(&changes);
        assert_eq!(moves.row(0), Some(("visual (color)".into(), true)));
        assert!(moves.member(1, "Added: https://mod.io/g/drg/m/color-spectrum#1/2"));
        assert!(!moves.member(1, "Removed: whitegoo.pak"));
    }

    #[test]
    fn type_tags_tell_dll_pak_and_bitfix_apart() {
        assert_eq!(type_tag("Add", "UI_Test_14_HitMarker.dll"), Some("DLL"));
        assert_eq!(
            type_tag("Add", "PerkUnlocker_P.pak (folder cheats)"),
            Some("PAK")
        );
        assert_eq!(type_tag("Remove", "Veteran Depositor Range"), Some("PAK"));
        assert_eq!(
            type_tag(
                "Updated",
                "https://mod.io/g/drg/m/a#1/2 to https://mod.io/g/drg/m/a#1/3"
            ),
            Some("PAK")
        );
        assert_eq!(type_tag("Bitfix enabled", ""), Some("LUA"));
        assert_eq!(type_tag("Lua", "fix_scanner.lua"), Some("LUA"));
        assert_eq!(
            type_tag("Configuration change", "Lua: Scanner fix"),
            Some("LUA")
        );
        assert_eq!(type_tag("Added", "my_patch.lua"), Some("LUA"));
        assert_eq!(type_tag("Disable", "whole folder cheats"), Some("FOLDER"));
        assert_eq!(
            type_tag("Deleted", "Folder: Important mods"),
            Some("FOLDER")
        );
        assert_eq!(type_tag("", ""), None);
    }

    #[test]
    fn version_pins_read_as_lock() {
        assert_eq!(
            preview_label(
                "Updated",
                "Color Spectrum (version: Latest to Pinned (file 8621703))"
            ),
            "Lock"
        );
        assert_eq!(
            preview_label("Updated", "A (required: false to true)"),
            "Change"
        );
        assert_eq!(preview_label("Disabled", "A"), "Disable");
    }

    #[test]
    fn preview_uses_instructions_not_past_tense() {
        assert_eq!(preview_verb("Disabled"), "Disable");
        assert_eq!(preview_verb("Enabled"), "Enable");
        assert_eq!(preview_verb("Removed"), "Remove");
    }

    #[test]
    fn preview_detail_names_group_and_profile_only_settings_plainly() {
        assert_eq!(
            preview_detail("Veteran Depositor Range", None),
            "Veteran Depositor Range"
        );
        assert_eq!(
            preview_detail("Whole folder", Some("Mod Management")),
            "whole folder Mod Management"
        );
        assert_eq!(
            preview_detail(
                "Elytras Mod Manager (profile override: Group default to Disabled)",
                Some("important mods"),
            ),
            "Elytras Mod Manager (folder important mods)"
        );
        assert_eq!(
            preview_detail("A (version: Latest to Pinned (file 3))", Some("g")),
            "A (version: Latest to Pinned (file 3)) (folder g)"
        );
    }
}
