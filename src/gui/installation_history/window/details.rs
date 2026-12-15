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
        // Compact pane header; leave the main page heading and filters alone.
        crate::gui::installation_history::page::mini_toolbar(ui)
            .inner_margin(egui::Margin::symmetric(8, 1))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width().max(0.0));
                // Match both panes to the text height, including the Refresh button.
                let row_height = ui
                    .text_style_height(&egui::TextStyle::Button)
                    .max(ui.text_style_height(&egui::TextStyle::Body))
                    + 2.0;
                ui.spacing_mut().interact_size.y = row_height;
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), row_height),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if let Some((index, entry)) = entry
                            && self.selected_snapshot
                            && entry.has_snapshot()
                            && ui
                                .add_enabled(
                                    !busy
                                        && self.pending.is_none()
                                        && self.pending_snapshot.is_none()
                                        && self.pending_batch.is_none()
                                        && self.loading.is_none(),
                                    crate::gui::mint_text_button("Restore state"),
                                )
                                .on_hover_text("Restore the entire saved state after this event and install mods")
                                .clicked()
                        {
                            self.pending_snapshot = Some((index, entry.clone()));
                            self.snapshot_preview = None;
                            self.snapshot_changes_expanded = false;
                            self.snapshot_versions_expanded = false;
                            self.snapshot_opened_at = Some(ui.input(|input| input.time));
                            self.snapshot_version_check = None;
                            self.snapshot_restore_error = None;
                        }
                        if let Some((index, entry)) = entry
                            && !self.selected_snapshot
                        {
                            let undoable = entry.changes.iter().filter(|change| {
                                matches!(change, Change::Reversible(action) if action.reverted_at.is_none())
                            }).count();
                            if undoable > 1 && ui.add_enabled(
                                !busy && self.pending.is_none() && self.pending_snapshot.is_none()
                                    && self.pending_batch.is_none() && self.loading.is_none(),
                                crate::gui::mint_text_button("Undo changes"),
                            ).on_hover_text("Undo all remaining reversible changes in this event, not the whole profile").clicked() {
                                self.pending_batch = Some((index, entry.clone()));
                                self.snapshot_opened_at = Some(ui.input(|input| input.time));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.colored_label(
                                crate::gui::widget_style::section_heading_color(ui.visuals()),
                                if self.selected_snapshot { "Snapshot" } else { "Changes" },
                            );
                            if let Some((_, entry)) = entry {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(if self.selected_snapshot {
                                            age_label(entry.unix_seconds)
                                        } else {
                                            format!("{} · {}", age_label(entry.unix_seconds), change_count(entry.changes.len()))
                                        })
                                        .weak(),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                    },
                );
            });
        let Some((index, entry)) = entry else {
            ui.weak(if self.entries.is_empty() {
                "The first verified installation establishes the comparison baseline."
            } else {
                "Select an event or a saved configuration."
            });
            return;
        };
        if self.selected_snapshot {
            let (title, kind) =
                super::list::timeline_snapshot_title(entry, current_snapshot == Some(index));
            let color = kind.map_or_else(
                || crate::gui::widget_style::heading_color(ui.visuals()),
                |kind| change_color(ui, kind),
            );
            ui.colored_label(color, title);
            return;
        }
        let remaining = (height - (ui.cursor().top() - top))
            .min(ui.available_height())
            .max(0.0);
        let change_query = super::list::snapshot_query(entry, query, false);
        let mut requested = None;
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
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut visible = 0;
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
                            let font_size = egui::TextStyle::Body.resolve(ui.style()).size.max(13.0) + 1.0;
                            let row_height = (ui.text_style_height(&egui::TextStyle::Body)
                                .max(ui.text_style_height(&egui::TextStyle::Button)) + 6.0)
                                .max(font_size + 7.0);
                            ui.spacing_mut().interact_size.y = row_height;
                            let group_inline = width >= 420.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, row_height),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Reserve the action cell first so long names never push it offscreen.
                                    let action_width = ui.painter().layout_no_wrap(
                                        "Reverted".to_owned(),
                                        egui::TextStyle::Button.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                    ).size().x + 2.0 * ui.spacing().button_padding.x + 8.0;
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(action_width.min(ui.available_width().max(0.0)), row_height),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            // The action sits centered inside the row, but must
                                            // not inherit its full height as a button minimum.
                                            let button_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0;
                                            ui.spacing_mut().interact_size = egui::vec2(0.0, button_height);
                                            ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
                                            match change {
                                                Change::Reversible(action) if action.reverted_at.is_some() => {
                                                    ui.label(egui::RichText::new("Reverted").small().strong())
                                                        .on_hover_text("This configuration change was already reverted.");
                                                }
                                                Change::Reversible(action) => {
                                                    if ui.add_enabled(
                                                        !busy && self.pending.is_none() && self.pending_snapshot.is_none() && self.pending_batch.is_none() && self.loading.is_none(),
                                                        crate::gui::mint_text_button("Undo"),
                                                    ).on_hover_text("Reverse this configuration change only").clicked() {
                                                        requested = Some(((index, change_index, entry.unix_seconds), (**action).clone()));
                                                    }
                                                }
                                                _ => read_only_mark(ui, row_height),
                                            }
                                        },
                                    );
                                    if group_inline && let Some(mods) = affected {
                                        group_count(ui, kind, mods, &mut expanded, search_expands, affected_id);
                                    }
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
                                                    let preferred = ui.painter().layout_no_wrap(
                                                        "Unselected".to_owned(),
                                                        kind_font,
                                                        ui.visuals().text_color(),
                                                    ).size().x + 6.0;
                                                    // Reserve room for the name and divider on narrow panes.
                                                    preferred.min((rest - 29.0).max(0.0))
                                                };
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(kind_width, row_height),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        // Reserve the column width, but do not center a Label in a sized cell.
                                                        ui.set_min_width(kind_width);
                                                        let text = egui::RichText::new(kind)
                                                            .size(font_size).color(change_color(ui, kind));
                                                        ui.add(egui::Label::new(text).truncate()).on_hover_text(kind);
                                                    },
                                                );
                                                if !detail.is_empty() && ui.available_width() > 0.0 {
                                                    if ui.available_width() >= 16.0 {
                                                        // The existing 4 px item gap plus this small cell
                                                        // gives the divider about 6 px of clearance per side.
                                                        let (rect, _) = ui.allocate_exact_size(
                                                            egui::vec2(5.0, row_height),
                                                            egui::Sense::hover(),
                                                        );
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
                                                    let text = egui::RichText::new(compact_history_detail(&detail))
                                                        .size(font_size)
                                                        .color(crate::gui::widget_style::subheading_color(ui.visuals()));
                                                    ui.add(egui::Label::new(text).truncate()).on_hover_text(&detail);
                                                }
                                            },
                                        );
                                    }
                                },
                            );
                            if !group_inline && let Some(mods) = affected {
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
                                    group_count(ui, kind, mods, &mut expanded, search_expands, affected_id);
                                });
                            }
                            if expanded && let Some(mods) = affected {
                                ui.indent("affected-mod-list", |ui| {
                                    for name in mods {
                                        let text = egui::RichText::new(compact_history_detail(name)).size(font_size - 1.0);
                                        let text = if name.ends_with(" (disabled)") { text.weak() } else { text };
                                        ui.add(egui::Label::new(text).truncate()).on_hover_text(name);
                                    }
                                });
                            }
                        });
                    });
                }
                if visible == 0 {
                    ui.weak(if entry.changes.is_empty() {
                        "No changes recorded."
                    } else {
                        "No changes match your filters."
                    });
                }
            });
        ui.spacing_mut().scroll = previous_scroll_style;
        if let Some(action) = requested {
            self.pending = Some(action);
        }
    }
}

// Use a pixel-aligned vector glyph rather than a font-dependent lock symbol.
fn read_only_mark(ui: &mut egui::Ui, row_height: f32) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(16.0, row_height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Read-only locks use the muted theme warning accent.
    let warning = ui.visuals().warn_fg_color;
    let color = if response.hovered() {
        warning
    } else {
        crate::gui::widget_style::blend(ui.visuals().weak_text_color(), warning, 65)
    };
    let glyph = crate::gui::widget_style::PixelIcon::new(
        ui,
        egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
        color,
    );
    glyph.line(&[
        (3.0, 7.0),
        (13.0, 7.0),
        (13.0, 14.0),
        (3.0, 14.0),
        (3.0, 7.0),
    ]);
    glyph.line(&[
        (5.0, 7.0),
        (5.0, 4.0),
        (6.0, 2.5),
        (10.0, 2.5),
        (11.0, 4.0),
        (11.0, 7.0),
    ]);
    glyph.dot(8.0, 10.5);
    response.on_hover_text("Read-only: this change can't be reverted.");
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
        "Deleted" => ("member", "members", "Former group members"),
        "Updated" => ("change", "changes", "Recorded membership changes"),
        "Added" | "Removed" => ("member", "members", "Recorded group members"),
        _ => ("mod", "mods", "Affected group mods"),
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
