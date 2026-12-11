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

// Draw a real chevron rather than using a font-dependent arrow character.
// A single click/focus target covers both the chevron and its label.
pub(super) fn group_disclosure(ui: &mut egui::Ui, count: String, expanded: bool) -> egui::Response {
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
