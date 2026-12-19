use super::*;

/// One visible timeline row, with the text that does not change per frame.
pub(in crate::gui::installation_history) struct TimelineRow {
    pub(super) index: usize,
    title: String,
    kind: Option<String>,
    summary: Option<String>,
}

#[derive(PartialEq)]
struct TimelineKey {
    generation: u64,
    query: String,
    category: Category,
    reversible_only: bool,
    scope: HistoryScope,
    profile: Option<String>,
    current: Option<usize>,
}

/// The filtered timeline. Filtering lower-cases and matches every change of
/// every point, so it is rebuilt only when its inputs change.
pub(in crate::gui::installation_history) struct TimelineCache {
    key: TimelineKey,
    pub(super) rows: Vec<TimelineRow>,
}

impl HistoryWindow {
    pub(super) fn update_timeline(&mut self, query: &str, current_snapshot: Option<usize>) {
        let key = TimelineKey {
            generation: self.entries_generation,
            query: query.to_owned(),
            category: self.category,
            reversible_only: self.reversible_only,
            scope: self.scope,
            profile: self.active_profile_id.clone(),
            current: current_snapshot,
        };
        if self
            .timeline
            .as_ref()
            .is_some_and(|timeline| timeline.key == key)
        {
            return;
        }
        let rows = (0..self.entries.len())
            .rev()
            .filter(|&index| self.timeline_entry_visible(index, query, current_snapshot))
            .map(|index| {
                let entry = &self.entries[index];
                let (title, kind) = point_title(entry);
                let summary = if entry.changes.is_empty() {
                    None
                } else {
                    let change_query = snapshot_query(entry, query, false);
                    let matches = entry
                        .changes
                        .iter()
                        .filter(|change| self.matching(change, change_query))
                        .count();
                    snapshot_change_summary(entry.changes.len(), matches, kind)
                };
                TimelineRow {
                    index,
                    title,
                    kind: kind.map(str::to_owned),
                    summary,
                }
            })
            .collect();
        self.timeline = Some(TimelineCache { key, rows });
    }
}

impl HistoryWindow {
    pub(super) fn list_ui(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        current_snapshot: Option<usize>,
    ) {
        let top = ui.cursor().top();
        // Compact pane header; leave the main page heading and filters alone.
        crate::gui::installation_history::page::mini_toolbar(ui)
            .inner_margin(egui::Margin::symmetric(8, 1))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width().max(0.0));
                // Match both panes to the text height, including the Refresh button.
                let row_height = crate::gui::widget_style::pane_row_height(ui);
                ui.spacing_mut().interact_size.y = row_height;
                ui.horizontal(|ui| {
                    ui.set_min_height(row_height);
                    ui.colored_label(
                        crate::gui::widget_style::section_heading_color(ui.visuals()),
                        "Timeline",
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
        let rows = self
            .timeline
            .as_ref()
            .map(|timeline| timeline.rows.as_slice())
            .unwrap_or_default();
        let font_id = egui::TextStyle::Button.resolve(ui.style());
        // Every row is two text lines, so only the rows on screen are laid out.
        let row_height = (2.0 * ui.fonts(|fonts| fonts.row_height(&font_id))
            + 2.0 * ui.spacing().button_padding.y)
            .max(ui.spacing().interact_size.y);
        let scroll = egui::ScrollArea::vertical()
            .id_salt("history-installation-list")
            .max_height(remaining)
            .auto_shrink([false, false]);
        if rows.is_empty() {
            scroll.show(ui, |ui| {
                ui.weak(if self.loading.is_some() {
                    "Loading installation history…"
                } else if self.entries.is_empty() {
                    "No recorded installations yet."
                } else {
                    "Nothing in the history matches your filters."
                });
            });
        } else {
            scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
                for position in range {
                    let row = &rows[position];
                    let index = row.index;
                    let Some(entry) = self.entries.get(index) else {
                        continue;
                    };
                    let current = current_snapshot == Some(index);
                    let active = self.selected == Some(index);
                    let kind = row.kind.as_deref();
                    let visuals = ui.visuals();
                    let title_color = kind.map_or_else(
                        || crate::gui::widget_style::heading_color(visuals),
                        |kind| change_color(ui, kind),
                    );
                    let secondary = crate::gui::widget_style::secondary_text_color(visuals);
                    let current_color = change_color(ui, "Current configuration");
                    let age = age_label(entry.unix_seconds);
                    let mut label = egui::text::LayoutJob::default();
                    label.wrap.max_rows = 2;
                    let title = &row.title;
                    let visible = fit_snapshot_title(ui, title, &font_id, title_color, 0.0);
                    let parts = kind.is_none().then(|| summary_parts(title)).flatten();
                    let format = |color| egui::TextFormat {
                        font_id: font_id.clone(),
                        color,
                        ..Default::default()
                    };
                    if let Some(parts) = parts {
                        // "1 disabled, 1 enabled": each part in its change colour,
                        // also when the title is cut off with "…".
                        for (text, part_kind) in visible_parts(&parts, &visible) {
                            let color = match part_kind {
                                Some(Some(kind)) => change_color(ui, kind),
                                Some(None) => title_color,
                                None => secondary,
                            };
                            label.append(&text, 0.0, format(color));
                        }
                        label.append("\n", 0.0, format(title_color));
                    } else {
                        label.append(&format!("{visible}\n"), 0.0, format(title_color));
                    }
                    let subtitle = row
                        .summary
                        .as_ref()
                        .map_or_else(|| age.clone(), |summary| format!("{age} · {summary}"));
                    label.append(&subtitle, 0.0, format(secondary));
                    if current {
                        label.append(" · Current", 0.0, format(current_color));
                    }
                    let response = ui
                        .push_id(index, |ui| {
                            ui.with_layout(
                                egui::Layout::top_down(egui::Align::Min)
                                    .with_main_justify(false)
                                    .with_cross_justify(true),
                                |ui| {
                                    crate::gui::widget_style::history_list_row(
                                        ui, position, active, label,
                                    )
                                },
                            )
                            .inner
                        })
                        .inner;
                    if response.clicked() {
                        selected = Some(index);
                    }
                }
            });
        }
        if let Some(index) = selected {
            self.click_timeline_row(index);
        }
    }
}

pub(super) fn timeline_snapshot_title(entry: &Entry, current: bool) -> (String, Option<&str>) {
    if current {
        return (
            "Current configuration".into(),
            Some("Current configuration"),
        );
    }
    if let Some(note) = entry.snapshot_note.as_deref() {
        let (title, kind) = snapshot_note_title(note);
        if matches!(kind, Some("Initial configuration" | "Pre-restore snapshot")) {
            return (title.to_owned(), kind);
        }
    }
    ("Snapshot after changes".into(), None)
}

// Event titles describe recorded changes, not filtered subsets.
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
        "Edited" => "group edited",
        "Deleted" => "deleted",
        "Reordered" | "Moved" => "reordered",
        "Priority" => "priority changed",
        "Source/version" => "source/version changed",
        "Bitfix enabled" => "Bitfix enabled",
        "Bitfix disabled" => "Bitfix disabled",
        _ => "other",
    }
}

/// Split the visible (possibly cut-off) title back into its coloured parts.
/// Separators come back as `None`; a cut-off part keeps its colour and "…".
fn visible_parts(
    parts: &[(&str, Option<&'static str>)],
    visible: &str,
) -> Vec<(String, Option<Option<&'static str>>)> {
    let (body, cut) = match visible.strip_suffix('…') {
        Some(body) => (body, true),
        None => (visible, false),
    };
    let mut remaining = body;
    let mut out = Vec::new();
    for (index, (part, kind)) in parts.iter().enumerate() {
        if index > 0 {
            let separator = ", ";
            let taken = separator.len().min(remaining.len());
            if taken == 0 {
                break;
            }
            out.push((remaining[..taken].to_owned(), None));
            remaining = &remaining[taken..];
        }
        let taken = part.len().min(remaining.len());
        if taken == 0 {
            break;
        }
        out.push((remaining[..taken].to_owned(), Some(*kind)));
        remaining = &remaining[taken..];
    }
    if cut {
        let kind = out.last().and_then(|(_, kind)| *kind).unwrap_or(None);
        out.push(("…".to_owned(), Some(kind)));
    }
    out
}

/// "1 group edited" / "2 groups edited"; other categories read the same either way.
fn count_label(count: usize, category: &str) -> String {
    match category {
        "group edited" if count != 1 => format!("{count} groups edited"),
        _ => format!("{count} {category}"),
    }
}

/// Split a mixed summary title ("2 disabled, 1 enabled, 3 more") into parts
/// with the change kind that colours each one. `None` if it isn't a summary.
fn summary_parts(title: &str) -> Option<Vec<(&str, Option<&'static str>)>> {
    let parts = title
        .split(", ")
        .map(|part| {
            let (count, category) = part.split_once(' ')?;
            count.parse::<usize>().ok()?;
            let kind = match category {
                "added" => Some("Added"),
                "removed" => Some("Removed"),
                "selected" => Some("Selected"),
                "unselected" => Some("Unselected"),
                "enabled" => Some("Enabled"),
                "disabled" => Some("Disabled"),
                "updated" => Some("Updated"),
                "group edited" | "groups edited" => Some("Edited"),
                "deleted" => Some("Deleted"),
                "reordered" => Some("Reordered"),
                "priority changed" => Some("Priority"),
                "source/version changed" => Some("Source/version"),
                "Bitfix enabled" => Some("Bitfix enabled"),
                "Bitfix disabled" => Some("Bitfix disabled"),
                _ => None,
            };
            Some((part, kind))
        })
        .collect::<Option<Vec<_>>>()?;
    (parts.len() > 1).then_some(parts)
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
        "Cache updated" => (note, Some("Updated")),
        "Installed cached updates" => (note, Some("Updated")),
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

/// The title of one timeline point: the change that produced it, or for a
/// point without changes, what kind of saved configuration it is.
pub(super) fn point_title(entry: &Entry) -> (String, Option<&str>) {
    if entry.changes.is_empty() && entry.snapshot_note.is_none() && entry.has_snapshot() {
        return ("Saved configuration".into(), None);
    }
    entry_snapshot_title(entry)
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
            (count_label(count, category), Some(kind))
        };
    }
    let mut categories: Vec<_> = counts.into_iter().collect();
    // The title is deterministic even when changes are reordered or filtered.
    categories.sort_by(|(a, ac), (b, bc)| bc.cmp(ac).then_with(|| a.cmp(b)));
    let mut parts = categories
        .iter()
        .take(3)
        .map(|(category, count)| count_label(*count, category))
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
    inset: f32,
) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let width = (ui.available_width() - inset - 2.0 * ui.spacing().button_padding.x - 4.0).max(0.0);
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
        assert_eq!(
            snapshot_note_title("Cache updated"),
            ("Cache updated", Some("Updated"))
        );
        assert_eq!(
            snapshot_note_title("Installed cached updates"),
            ("Installed cached updates", Some("Updated"))
        );
    }

    #[test]
    fn mixed_summaries_colour_each_part() {
        assert_eq!(
            summary_parts("1 disabled, 1 enabled"),
            Some(vec![
                ("1 disabled", Some("Disabled")),
                ("1 enabled", Some("Enabled"))
            ])
        );
        assert_eq!(
            summary_parts("2 selected, 1 unselected, 4 more"),
            Some(vec![
                ("2 selected", Some("Selected")),
                ("1 unselected", Some("Unselected")),
                ("4 more", None),
            ])
        );
        assert_eq!(summary_parts("Enabled Veteran Depositor Range"), None);
        assert_eq!(summary_parts("Initial configuration"), None);
    }

    #[test]
    fn cut_off_titles_keep_their_colours() {
        let parts = summary_parts("1 group edited, 1 removed, 1 reordered").unwrap();
        let shown = visible_parts(&parts, "1 group edited, 1 removed, 1 reorde…");
        assert_eq!(
            shown,
            [
                ("1 group edited".to_owned(), Some(Some("Edited"))),
                (", ".to_owned(), None),
                ("1 removed".to_owned(), Some(Some("Removed"))),
                (", ".to_owned(), None),
                ("1 reorde".to_owned(), Some(Some("Reordered"))),
                ("…".to_owned(), Some(Some("Reordered"))),
            ]
        );
        let whole = visible_parts(&parts, "1 group edited, 1 removed, 1 reordered");
        assert_eq!(whole.len(), 5);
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
}
