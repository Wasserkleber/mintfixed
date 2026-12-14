use super::*;

impl HistoryWindow {
    pub(super) fn list_ui(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        query: &str,
        current_snapshot: Option<usize>,
    ) {
        let top = ui.cursor().top();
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
                ui.horizontal(|ui| {
                    ui.set_min_height(row_height);
                    ui.colored_label(
                        crate::gui::widget_style::section_heading_color(ui.visuals()),
                        "Snapshots",
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.loading.is_none(),
                                crate::gui::mint_text_button("Refresh"),
                            )
                            .on_hover_text("Reload installation history from disk")
                            .clicked()
                        {
                            self.refresh_requested = true;
                        }
                        if self.loading.is_some() {
                            ui.spinner();
                        }
                    });
                });
            });
        let remaining = (height - (ui.cursor().top() - top))
            .min(ui.available_height())
            .max(0.0);
        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt("history-installation-list")
            .max_height(remaining)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut count = 0;
                for (index, entry) in self.entries.iter().enumerate().rev() {
                    if !self.entry_matches(index, query, current_snapshot) {
                        continue;
                    }
                    let change_query =
                        snapshot_query(entry, query, current_snapshot == Some(index));
                    let matches = entry
                        .changes
                        .iter()
                        .filter(|change| self.matching(change, change_query))
                        .count();
                    let visual_index = count;
                    count += 1;
                    let active = self.selected == Some(index);
                    let visuals = ui.visuals();
                    let foreground = if active {
                        visuals.text_color()
                    } else {
                        visuals.widgets.inactive.text_color()
                    };
                    let secondary = crate::gui::widget_style::secondary_text_color(visuals);
                    let font_id = egui::TextStyle::Button.resolve(ui.style());
                    let mut label = egui::text::LayoutJob::default();
                    label.wrap.max_rows = 2;
                    let (historical_title, historical_kind) = entry_snapshot_title(entry);
                    let current = current_snapshot == Some(index);
                    let (title, title_kind) = if current {
                        (
                            "Current configuration".to_owned(),
                            Some("Current configuration"),
                        )
                    } else {
                        (historical_title.clone(), historical_kind)
                    };
                    let title_color = title_kind.map_or_else(
                        || {
                            if active {
                                foreground
                            } else {
                                crate::gui::widget_style::heading_color(ui.visuals())
                            }
                        },
                        |kind| change_color(ui, kind),
                    );
                    let visible_title = fit_snapshot_title(ui, &title, &font_id, title_color);
                    let mut tooltip_title = title.clone();
                    if current {
                        tooltip_title.push('\n');
                        tooltip_title.push_str(&historical_title);
                    }
                    if let Some(note) = entry.snapshot_note.as_deref()
                        && note != historical_title
                        && !matches!(
                            note,
                            "Restored configuration" | "Restored configuration (recorded versions)"
                        )
                    {
                        tooltip_title.push('\n');
                        tooltip_title.push_str(note);
                    }
                    label.append(
                        &format!("{visible_title}\n"),
                        0.0,
                        egui::TextFormat {
                            font_id: font_id.clone(),
                            color: title_color,
                            ..Default::default()
                        },
                    );
                    let summary =
                        snapshot_change_summary(entry.changes.len(), matches, historical_kind);
                    let age = age_label(entry.unix_seconds);
                    let subtitle = match &summary {
                        Some(summary) => format!("{age} · {summary}"),
                        None => age,
                    };
                    let tooltip_summary = summary
                        .as_ref()
                        .map_or_else(String::new, |summary| format!("\n{summary}"));
                    label.append(
                        &subtitle,
                        0.0,
                        egui::TextFormat {
                            font_id,
                            color: secondary,
                            ..Default::default()
                        },
                    );
                    let response = ui
                        .push_id(index, |ui| {
                            ui.with_layout(
                                egui::Layout::top_down(egui::Align::Min)
                                    .with_main_justify(false)
                                    .with_cross_justify(true),
                                |ui| {
                                    crate::gui::widget_style::history_list_row(
                                        ui,
                                        visual_index,
                                        active,
                                        label,
                                    )
                                    .on_hover_text(format!(
                                        "{}\n{}{tooltip_summary}",
                                        tooltip_title,
                                        snapshot_timestamp(entry.unix_seconds)
                                    ))
                                },
                            )
                            .inner
                        })
                        .inner;
                    if response.clicked() {
                        selected = Some(index);
                    }
                }
                if count == 0 {
                    ui.weak(if self.loading.is_some() {
                        "Loading installation history…"
                    } else if self.entries.is_empty() {
                        "No recorded installations yet."
                    } else {
                        "No changes match your filters."
                    });
                }
            });
        if let Some(index) = selected {
            self.click_snapshot(index);
        }
    }
}

// Snapshot titles describe recorded changes, not filtered subsets.
fn snapshot_kind(change: &Change) -> (&str, String) {
    change_display(change)
}

fn snapshot_category(kind: &str) -> &'static str {
    match kind {
        "Added" => "added",
        "Removed" => "removed",
        "Selected" => "selected",
        "Unselected" => "unselected",
        "Enabled" => "enabled",
        "Disabled" => "disabled",
        "Updated" => "updated",
        "Deleted" => "deleted",
        "Reordered" | "Moved" => "reordered",
        "Priority" => "priority changed",
        "Source/version" => "source/version changed",
        "Bitfix enabled" => "Bitfix enabled",
        "Bitfix disabled" => "Bitfix disabled",
        _ => "other",
    }
}

fn snapshot_change_summary(total: usize, matches: usize, kind: Option<&str>) -> Option<String> {
    if total == 0 && kind == Some("Pre-restore snapshot") {
        None
    } else if matches == total {
        Some(change_count(matches))
    } else {
        Some(format!("{matches} of {total} changes"))
    }
}

fn snapshot_note_title(note: &str) -> (&str, Option<&str>) {
    match note {
        "Restored configuration" | "Restored configuration (recorded versions)" => {
            ("Snapshot restored", Some("Snapshot restored"))
        }
        "Shared groups restored" => (note, Some("Snapshot restored")),
        "Initial configuration" => (note, Some("Initial configuration")),
        "Backup before restore" => ("Pre-restore snapshot", Some("Pre-restore snapshot")),
        "Backup before restore (completion not recorded)" => (
            "Pre-restore snapshot (incomplete)",
            Some("Pre-restore snapshot"),
        ),
        _ => (note, None),
    }
}

// A snapshot-title match selects the event, not an individual change.
// Category and revertible filters still apply to every change in that event.
pub(super) fn snapshot_query<'a>(entry: &Entry, query: &'a str, current: bool) -> &'a str {
    if query.is_empty()
        || (current && "current configuration".contains(query))
        || entry_snapshot_title(entry).0.to_lowercase().contains(query)
        || entry
            .snapshot_note
            .as_ref()
            .is_some_and(|note| note.to_lowercase().contains(query))
    {
        ""
    } else {
        query
    }
}

fn entry_snapshot_title(entry: &Entry) -> (String, Option<&str>) {
    if let Some(note) = &entry.snapshot_note {
        let (title, kind) = snapshot_note_title(note);
        return (title.to_owned(), kind);
    }
    snapshot_title(&entry.changes)
}

fn snapshot_title(changes: &[Change]) -> (String, Option<&str>) {
    let Some(first) = changes.first() else {
        return ("Installation snapshot".into(), None);
    };
    let (kind, detail) = snapshot_kind(first);
    if changes.len() == 1 {
        let title = if detail.is_empty() {
            kind.to_owned()
        } else if let Some(group) = detail.strip_prefix("Group: ") {
            format!("{kind} group: {}", compact_history_detail(group))
        } else {
            format!("{kind} {}", compact_history_detail(&detail))
        };
        return (title, Some(kind));
    }
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for change in changes {
        let (kind, _) = snapshot_kind(change);
        *counts.entry(snapshot_category(kind)).or_default() += 1;
    }
    if counts.len() == 1 {
        let (&category, &count) = counts.iter().next().expect("nonempty changes");
        return if category == "other" {
            ("Multiple configuration changes".into(), None)
        } else {
            (format!("{count} {category}"), Some(kind))
        };
    }
    let mut categories: Vec<_> = counts.into_iter().collect();
    // The title is deterministic even when changes are reordered or filtered.
    categories.sort_by(|(a, ac), (b, bc)| bc.cmp(ac).then_with(|| a.cmp(b)));
    let mut parts = categories
        .iter()
        .take(3)
        .map(|(category, count)| format!("{count} {category}"))
        .collect::<Vec<_>>();
    let rest: usize = categories.iter().skip(3).map(|(_, count)| *count).sum();
    if rest != 0 {
        parts.push(format!("{rest} more"));
    }
    (parts.join(", "), None)
}

// Keep the secondary age/count line visible even for very long group/mod names.
// Fit by measured font width, never by bytes or assumed character widths.
fn fit_snapshot_title(
    ui: &egui::Ui,
    title: &str,
    font: &egui::FontId,
    color: egui::Color32,
) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let width = (ui.available_width() - 2.0 * ui.spacing().button_padding.x - 4.0).max(0.0);
    let fits = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), color)
            .size()
            .x
            <= width
    };
    if fits(&title) {
        return title;
    }
    if !fits("…") {
        return String::new();
    }
    let mut ends = title
        .char_indices()
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    ends.push(title.len());
    let prefix = ends.partition_point(|&end| fits(&format!("{}…", &title[..end])));
    let end = ends[prefix.saturating_sub(1)];
    format!("{}…", title[..end].trim_end())
}

// Format the stored Unix timestamp in UTC without adding a date/time dependency.
fn snapshot_timestamp(unix_seconds: u64) -> String {
    if unix_seconds > 253_402_300_799 {
        return format!("Unix timestamp: {unix_seconds} seconds");
    }
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut days = unix_seconds / 86_400;
    let cycles = days / 146_097;
    let mut year = 1970 + 400 * cycles;
    days %= 146_097;
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let mut month = 1;
    for length in [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let day = days + 1;
    let hour = unix_seconds / 3600 % 24;
    let minute = unix_seconds / 60 % 60;
    let second = unix_seconds % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[cfg(test)]
mod snapshot_title_tests {
    use super::*;

    #[test]
    fn snapshot_titles_identify_single_mods_and_groups() {
        let change =
            Change::AddedToList("https://mod.io/g/drg/m/unified-ui#3813360/5688789".into());
        assert_eq!(snapshot_title(&[change]).0, "Added Unified UI");
        let group = Change::GroupReport {
            summary: "Deleted: Group: Important mods".into(),
            affected_mods: vec!["a.pak".into()],
            affected_keys: Vec::new(),
        };
        assert_eq!(snapshot_title(&[group]).0, "Deleted group: Important mods");
        assert_eq!(snapshot_title(&[]).0, "Installation snapshot");
    }

    #[test]
    fn snapshot_titles_summarize_all_changes() {
        let selected = Change::Added("a.pak".into());
        let removed = Change::Removed("b.pak".into());
        let enabled = Change::Enabled("c.pak".into());
        let disabled = Change::Disabled("d.pak".into());
        assert_eq!(
            snapshot_title(&[selected.clone(), selected.clone()]).0,
            "2 selected"
        );
        let mixed = [selected.clone(), removed.clone(), selected.clone()];
        assert_eq!(snapshot_title(&mixed).0, "2 selected, 1 unselected");
        let mut reordered = mixed.clone();
        reordered.reverse();
        assert_eq!(snapshot_title(&mixed), snapshot_title(&reordered));
        assert_eq!(
            snapshot_title(&[selected.clone(), removed, enabled, disabled]).0,
            "1 disabled, 1 enabled, 1 selected, 1 more"
        );
    }

    #[test]
    fn restoration_notes_use_short_titles_and_distinct_accents() {
        assert_eq!(
            snapshot_note_title("Restored configuration (recorded versions)"),
            ("Snapshot restored", Some("Snapshot restored"))
        );
        assert_eq!(
            snapshot_note_title("Restored configuration"),
            ("Snapshot restored", Some("Snapshot restored"))
        );
        assert_eq!(
            snapshot_note_title("Backup before restore"),
            ("Pre-restore snapshot", Some("Pre-restore snapshot"))
        );
        assert_eq!(
            snapshot_note_title("Backup before restore (completion not recorded)"),
            (
                "Pre-restore snapshot (incomplete)",
                Some("Pre-restore snapshot")
            )
        );
        assert_eq!(
            snapshot_note_title("Initial configuration"),
            ("Initial configuration", Some("Initial configuration"))
        );
    }

    #[test]
    fn backup_subtitle_omits_only_empty_change_counts() {
        assert_eq!(
            snapshot_change_summary(0, 0, Some("Pre-restore snapshot")),
            None
        );
        assert_eq!(
            snapshot_change_summary(0, 0, None),
            Some("0 changes".into())
        );
        assert_eq!(
            snapshot_change_summary(1, 1, Some("Pre-restore snapshot")),
            Some("1 change".into())
        );
        assert_eq!(
            snapshot_change_summary(2, 1, None),
            Some("1 of 2 changes".into())
        );
    }

    #[test]
    fn snapshot_timestamp_preserves_exact_utc_time() {
        assert_eq!(snapshot_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(snapshot_timestamp(951_782_400), "2000-02-29 00:00:00 UTC");
        assert_eq!(snapshot_timestamp(1_709_210_096), "2024-02-29 12:34:56 UTC");
        assert_eq!(
            snapshot_timestamp(253_402_300_799),
            "9999-12-31 23:59:59 UTC"
        );
        assert!(snapshot_timestamp(u64::MAX).starts_with("Unix timestamp:"));
    }
}
