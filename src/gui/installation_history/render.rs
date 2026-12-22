use super::*;

pub(super) fn change_count(count: usize) -> String {
    format!("{count} {}", if count == 1 { "change" } else { "changes" })
}

pub(super) fn summary_display(summary: &str) -> (&str, String) {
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
            // A group's member list changing is an edit, not a mod update.
            let kind = if kind == "Updated" && detail.starts_with("Folder: ") {
                "Edited"
            } else {
                kind
            };
            (kind, detail.replace(" → ", " to "))
        }
        _ => ("Configuration change", summary.replace(" → ", " to ")),
    }
}

pub(super) fn change_display(change: &Change) -> (&str, String) {
    match change {
        Change::Added(name) => ("Selected", name.clone()),
        Change::Removed(name) => ("Unselected", name.clone()),
        Change::Enabled(name) => ("Enabled", name.clone()),
        Change::Disabled(name) => ("Disabled", name.clone()),
        Change::AddedToList(name) => ("Added", name.clone()),
        Change::RemovedFromList(name) => ("Removed", name.clone()),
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

// Draw a real chevron rather than using a font-dependent arrow character.
// A single click/focus target covers both the chevron and its label.
pub(super) fn group_disclosure(ui: &mut egui::Ui, count: String, expanded: bool) -> egui::Response {
    group_disclosure_with_style(ui, count, expanded, egui::TextStyle::Small)
}

pub(super) fn group_disclosure_with_style(
    ui: &mut egui::Ui,
    count: String,
    expanded: bool,
    text_style: egui::TextStyle,
) -> egui::Response {
    let color = ui.visuals().weak_text_color();
    let galley = ui
        .painter()
        .layout_no_wrap(count.clone(), text_style.resolve(ui.style()), color);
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
        let stroke = egui::Stroke::new(1.4_f32, color);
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

pub(super) fn group_affected_mods(change: &Change) -> Option<&[String]> {
    match change {
        Change::GroupReport { affected_mods, .. } => Some(affected_mods),
        Change::Reversible(action) => action.affected_mods.as_deref(),
        _ => None,
    }
}

pub(super) fn change_color(ui: &egui::Ui, kind: &str) -> egui::Color32 {
    let dark = ui.visuals().dark_mode;
    match kind {
        "Current configuration" => {
            if dark {
                egui::Color32::from_rgb(89, 213, 206)
            } else {
                egui::Color32::from_rgb(0, 112, 110)
            }
        }
        "Initial configuration" => {
            if dark {
                egui::Color32::from_rgb(219, 205, 132)
            } else {
                egui::Color32::from_rgb(124, 101, 24)
            }
        }
        "Pre-restore snapshot" => {
            if dark {
                egui::Color32::from_rgb(197, 171, 219)
            } else {
                egui::Color32::from_rgb(112, 73, 151)
            }
        }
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
        "Updated" | "Source/version" | "Moved" | "Reordered" | "Priority" | "Snapshot restored"
        | "Edited" => {
            if dark {
                egui::Color32::from_rgb(130, 178, 232)
            } else {
                egui::Color32::from_rgb(37, 89, 154)
            }
        }
        _ => ui.visuals().text_color(),
    }
}

/// The recorded time in the user's local time zone, e.g. "18 Dec 2026, 21:14".
pub(super) fn local_time_label(unix_seconds: u64) -> Option<String> {
    use chrono::TimeZone;
    let seconds = i64::try_from(unix_seconds).ok()?;
    let time = chrono::Local.timestamp_opt(seconds, 0).single()?;
    Some(time.format("%-d %b %Y, %H:%M").to_string())
}

/// When a point was recorded: local date and time, then the age.
pub(super) fn when_label(unix_seconds: u64) -> String {
    let age = age_label(unix_seconds);
    local_time_label(unix_seconds).map_or_else(|| age.clone(), |time| format!("{time} · {age}"))
}

pub(super) fn age_label(unix_seconds: u64) -> String {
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

// Derive a readable label from a stored mod.io slug; never require a network
// lookup or substitute a guessed current mod name for the historical source.
pub(super) fn modio_display_parts(source: &str) -> Option<(String, Option<String>)> {
    if !source.starts_with("https://mod.io/")
        && !source.starts_with("https://www.mod.io/")
        && !source.starts_with("http://mod.io/")
        && !source.starts_with("http://www.mod.io/")
    {
        return None;
    }
    let url = url::Url::parse(source).ok()?;
    let mut path = url.path_segments()?;
    if path.next()? != "g" || path.next()? != "drg" || path.next()? != "m" {
        return None;
    }
    let slug = path.next()?;
    if slug.is_empty()
        || path.any(|part| !part.is_empty())
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let words = slug
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            if matches!(word, "ui" | "hud" | "drg" | "pak" | "sfx" | "vfx" | "fps") {
                return word.to_ascii_uppercase();
            }
            let mut chars = word.chars();
            let Some(first) = chars.next() else {
                return String::new();
            };
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() {
        return None;
    }
    let file = url.fragment().and_then(|fragment| {
        let (mod_id, file_id) = fragment.split_once('/')?;
        mod_id.parse::<u32>().ok()?;
        file_id.parse::<u32>().ok()?;
        Some(file_id.to_owned())
    });
    Some((words, file))
}

pub(super) fn compact_history_detail(detail: &str) -> String {
    // Do not display two identical names for a version-pin transition.
    if let Some((before, after)) = detail.split_once(" to ")
        && let (Some((old_name, Some(old_file))), Some((new_name, Some(new_file)))) =
            (modio_display_parts(before), modio_display_parts(after))
        && old_name == new_name
        && old_file != new_file
        && before.rsplit_once('/').map(|(prefix, _)| prefix)
            == after.rsplit_once('/').map(|(prefix, _)| prefix)
    {
        return format!("{new_name} (file {old_file} to {new_file})");
    }
    // Retain suffixes (disabled, relative order), Lua/group prefixes and spacing.
    let mut result = String::new();
    for chunk in detail.split_inclusive(char::is_whitespace) {
        let token = chunk.trim_end_matches(char::is_whitespace);
        if let Some((name, _)) = modio_display_parts(token) {
            result.push_str(&name);
            result.push_str(&chunk[token.len()..]);
        } else {
            result.push_str(chunk);
        }
    }
    result
}

#[cfg(test)]
mod compact_history_detail_tests {
    use super::*;

    #[test]
    fn history_compact_label_preserves_local_names_and_group_details() {
        assert_eq!(compact_history_detail("DRGLibFix_P.pak"), "DRGLibFix_P.pak");
        assert_eq!(
            compact_history_detail("Folder: important mods"),
            "Folder: important mods"
        );
        assert_eq!(
            compact_history_detail("A: B (folder visual (hud))"),
            "A: B (folder visual (hud))"
        );
        assert_eq!(
            compact_history_detail("https://mod.io/g/drg/m/unified-ui#3813360/5688789"),
            "Unified UI"
        );
        assert_eq!(
            compact_history_detail(
                "Added: https://mod.io/g/drg/m/shout-framework#2751974/7545490 (disabled)"
            ),
            "Added: Shout Framework (disabled)"
        );
        assert_eq!(
            compact_history_detail("https://example.com/g/drg/m/unified-ui"),
            "https://example.com/g/drg/m/unified-ui"
        );
    }

    #[test]
    fn history_compact_label_keeps_file_transition_and_order() {
        assert_eq!(
            compact_history_detail(
                "https://mod.io/g/drg/m/unified-ui#1/20 to https://mod.io/g/drg/m/unified-ui#1/30"
            ),
            "Unified UI (file 20 to 30)"
        );
        assert_eq!(
            compact_history_detail(
                "https://mod.io/g/drg/m/unified-ui#1/20 (2 to 3, relative to retained mods)"
            ),
            "Unified UI (2 to 3, relative to retained mods)"
        );
    }
}
