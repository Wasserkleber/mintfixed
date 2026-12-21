//! Compact SVG controls shared by the mod-list row renderers.
//! Warning controls retain fixed colors; delete controls use neutral idle styling.
use eframe::egui::{self, Color32, Ui};

use super::widget_style::{blend, paint_version_arrow};
use crate::gui::mod_updates::UpdateTooltip;

/// Returns the usual egui response so existing click/confirmation code stays unchanged.
/// Neutral at rest; destructive feedback is reserved for hover, focus and press.
pub(in crate::gui) fn delete_button(ui: &mut Ui) -> egui::Response {
    delete_button_sized(ui, 18.0, 14.0)
}

// The caller sets a text-height interaction row and zero vertical button padding.
pub(in crate::gui) fn compact_delete_button(ui: &mut Ui) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    with_stable_compact_geometry(ui, |ui| delete_button_sized(ui, height, height.min(14.0)))
}

// Change only paint expansion; preserve the allocated hitbox, colors, and
// surrounding UI style. No extra layout scope is introduced.
fn with_stable_compact_geometry(
    ui: &mut Ui,
    draw: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let previous = ui.visuals().widgets.clone();
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.noninteractive.expansion = 0.0;
    widgets.inactive.expansion = 0.0;
    widgets.hovered.expansion = 0.0;
    widgets.active.expansion = 0.0;
    widgets.open.expansion = 0.0;
    let response = draw(ui);
    ui.visuals_mut().widgets = previous;
    response
}

/// Detach a group from the profile: the group and its mods are kept, unlike a delete.
pub(in crate::gui) fn detach_button(ui: &mut Ui) -> egui::Response {
    removal_button(
        ui,
        egui::include_image!("../../../assets/icons/detach.svg"),
        18.0,
        14.0,
    )
}

fn delete_button_sized(ui: &mut Ui, height: f32, icon_size: f32) -> egui::Response {
    removal_button(
        ui,
        egui::include_image!("../../../assets/icons/delete.svg"),
        height,
        icon_size,
    )
}

fn removal_button(
    ui: &mut Ui,
    source: egui::ImageSource<'static>,
    height: f32,
    icon_size: f32,
) -> egui::Response {
    let (icon_color, hovered_icon, hovered_background, active_background) =
        if ui.visuals().dark_mode {
            (
                Color32::from_rgb(156, 156, 156),
                Color32::from_rgb(240, 100, 106),
                Color32::from_rgba_unmultiplied(220, 48, 58, 30),
                Color32::from_rgba_unmultiplied(220, 48, 58, 65),
            )
        } else {
            (
                Color32::from_rgb(101, 101, 101),
                Color32::from_rgb(190, 43, 55),
                Color32::from_rgba_unmultiplied(210, 42, 54, 25),
                Color32::from_rgba_unmultiplied(210, 42, 54, 54),
            )
        };

    ui.scope(|ui| {
        // Preserve the native button's sizing, focus and click handling. The
        // translucent fills composite over the actual row/group background.
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.weak_bg_fill = hovered_background;
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.active.weak_bg_fill = active_background;
        widgets.active.bg_stroke = egui::Stroke::NONE;

        let image =
            || egui::Image::new(source.clone()).fit_to_exact_size(egui::vec2(icon_size, icon_size));
        let response = ui.add(
            egui::Button::image(image().tint(Color32::TRANSPARENT))
                .min_size(egui::vec2(20.0, height)),
        );
        // Use the actual widget response, not an estimated pointer rectangle.
        // Painting in place keeps the original layout and interaction target.
        let highlighted = ui.is_enabled()
            && (response.hovered() || response.is_pointer_button_down_on() || response.has_focus());
        image()
            .tint(if highlighted {
                hovered_icon
            } else {
                icon_color
            })
            .paint_at(
                ui,
                egui::Rect::from_center_size(
                    response.rect.center(),
                    egui::vec2(icon_size, icon_size),
                ),
            );
        // Opt-in UI-test capture of the real hitbox, independent of styling.
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            let id = egui::Id::new("mintfixed-test-delete-button-rects");
            if let Some(mut rects) = data.get_temp::<Vec<egui::Rect>>(id) {
                rects.push(response.rect);
                data.insert_temp(id, rects);
            }
        });
        response
    })
    .inner
}
/// Resting fill shared by compact icon buttons (copy URL, open folder, header
/// actions), so they read as buttons before the pointer reaches them.
pub(in crate::gui) fn idle_fill(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(46, 47, 50)
    } else {
        Color32::from_rgb(231, 233, 237)
    }
}

/// Copy a single mod URL. Shares the delete button's compact dimensions and
/// tinting, without changing the existing clipboard handler or tooltip.
pub(in crate::gui) fn copy_url_button(ui: &mut Ui, group_color: Option<Color32>) -> egui::Response {
    copy_url_button_sized(ui, group_color, 18.0, 14.0)
}

pub(in crate::gui) fn compact_copy_url_button(ui: &mut Ui) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    with_stable_compact_geometry(ui, |ui| {
        copy_url_button_sized(ui, None, height, height.min(14.0))
    })
}

/// Open a folder; same compact geometry and fill as the copy button.
pub(in crate::gui) fn compact_open_folder_button(ui: &mut Ui) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    with_stable_compact_geometry(ui, |ui| {
        let fill = idle_fill(ui.visuals());
        let icon_size = height.min(14.0);
        let image = egui::Image::new(egui::include_image!("../../../assets/icons/folder.svg"))
            .fit_to_exact_size(egui::vec2(icon_size, icon_size))
            .tint(ui.visuals().text_color());
        ui.add(
            egui::Button::image(image)
                .fill(fill)
                .min_size(egui::vec2(20.0, height)),
        )
    })
}

fn copy_url_button_sized(
    ui: &mut Ui,
    group_color: Option<Color32>,
    height: f32,
    icon_size: f32,
) -> egui::Response {
    let base_bg = idle_fill(ui.visuals());
    let base_icon = ui.visuals().text_color();
    let bg = group_color.map_or(base_bg, |accent| blend(base_bg, accent, 14));
    let glyph = group_color.map_or(base_icon, |accent| blend(base_icon, accent, 30));
    let image = egui::Image::new(egui::include_image!("../../../assets/icons/copy_url.svg"))
        .fit_to_exact_size(egui::vec2(icon_size, icon_size))
        .tint(glyph);
    ui.add(
        egui::Button::image(image)
            .fill(bg)
            .min_size(egui::vec2(20.0, height)),
    )
}
/// Warning indicator for duplicate mods and missing dependencies.
/// Keep its glyph a fixed, vivid orange even inside colored or disabled groups.
/// Always-orange warning indicator, even inside tinted groups.
pub(in crate::gui) fn warning_button(ui: &mut Ui) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let (background, hovered_background, active_background) = if dark {
        (
            Color32::from_rgb(65, 49, 29),
            Color32::from_rgb(90, 64, 32),
            Color32::from_rgb(111, 77, 34),
        )
    } else {
        (
            Color32::from_rgb(251, 240, 217),
            Color32::from_rgb(253, 226, 180),
            Color32::from_rgb(248, 213, 159),
        )
    };

    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = background;
        widgets.hovered.weak_bg_fill = hovered_background;
        widgets.active.weak_bg_fill = active_background;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.active.bg_stroke = egui::Stroke::NONE;

        let image = egui::Image::new(egui::include_image!("../../../assets/icons/warning.svg"))
            .fit_to_exact_size(egui::vec2(14.0, 14.0))
            .tint(Color32::from_rgb(255, 159, 39));
        ui.add(egui::Button::image(image).min_size(egui::vec2(20.0, 18.0)))
    })
    .inner
}

/// Compact, clickable status badge for individual mod rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IssueBadge {
    Error,
    Unavailable,
    FixOverridden,
}

pub(in crate::gui) fn mod_row_error_badge(ui: &mut Ui) -> egui::Response {
    mod_row_issue_badge(ui, IssueBadge::Error)
}

pub(in crate::gui) fn mod_row_unavailable_badge(ui: &mut Ui) -> egui::Response {
    mod_row_issue_badge(ui, IssueBadge::Unavailable)
}

/// A PAK fix that loses to the mod it patches, so it currently does nothing.
pub(in crate::gui) fn mod_row_fix_overridden_badge(ui: &mut Ui) -> egui::Response {
    mod_row_issue_badge(ui, IssueBadge::FixOverridden)
}

pub(in crate::gui) fn mod_row_update_badge(ui: &mut Ui, reason: &UpdateTooltip) -> egui::Response {
    let (fill, hover, border, foreground) = if ui.visuals().dark_mode {
        (
            Color32::from_rgb(35, 57, 44),
            Color32::from_rgb(44, 75, 55),
            Color32::from_rgb(62, 102, 75),
            Color32::from_rgb(151, 201, 164),
        )
    } else {
        (
            Color32::from_rgb(228, 243, 232),
            Color32::from_rgb(211, 235, 219),
            Color32::from_rgb(129, 177, 143),
            Color32::from_rgb(40, 105, 66),
        )
    };
    let text = ui.painter().layout_no_wrap(
        "Update available".into(),
        egui::FontId::proportional(11.0),
        foreground,
    );
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(24.0 + text.size().x, 16.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter()
        .rect_filled(rect, 4.0, if response.hovered() { hover } else { fill });
    ui.painter().rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.left() + 10.5, rect.center().y);
    let stroke = egui::Stroke::new(1.1_f32, foreground);
    let p = |x, y| center + egui::vec2(x, y);
    ui.painter()
        .line_segment([p(0.0, 4.0), p(0.0, -4.0)], stroke);
    ui.painter()
        .line_segment([p(-3.0, -1.0), p(0.0, -4.0)], stroke);
    ui.painter()
        .line_segment([p(0.0, -4.0), p(3.0, -1.0)], stroke);
    let text_pos = egui::pos2(
        rect.left() + 19.0,
        rect.center().y - text.mesh_bounds.center().y,
    );
    ui.painter().galley(text_pos, text, foreground);
    mod_row_badge_tooltip_with_reason(
        response,
        |ui| match reason {
            UpdateTooltip::Summary(summary) => {
                ui.colored_label(foreground, summary);
            }
            UpdateTooltip::VersionChange { installed, latest } => {
                ui.colored_label(foreground, installed);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                let stroke = egui::Stroke::new(1.2_f32, foreground);
                paint_version_arrow(ui.painter(), rect, stroke);
                ui.colored_label(foreground, latest);
            }
        },
        "Open Diagnostics",
    )
}

fn mod_row_issue_badge(ui: &mut Ui, kind: IssueBadge) -> egui::Response {
    let error = kind == IssueBadge::Error;
    let (fill, hover_fill, border, foreground) = if !error {
        if ui.visuals().dark_mode {
            (
                Color32::from_rgb(65, 49, 29),
                Color32::from_rgb(90, 64, 32),
                Color32::from_rgb(112, 80, 43),
                Color32::from_rgb(221, 164, 81),
            )
        } else {
            (
                Color32::from_rgb(251, 240, 217),
                Color32::from_rgb(253, 226, 180),
                Color32::from_rgb(207, 165, 94),
                Color32::from_rgb(132, 82, 16),
            )
        }
    } else if ui.visuals().dark_mode {
        (
            Color32::from_rgb(64, 36, 40),
            Color32::from_rgb(83, 43, 48),
            Color32::from_rgb(117, 62, 67),
            Color32::from_rgb(234, 151, 155),
        )
    } else {
        (
            Color32::from_rgb(249, 232, 234),
            Color32::from_rgb(246, 216, 220),
            Color32::from_rgb(201, 140, 146),
            Color32::from_rgb(155, 44, 53),
        )
    };
    let font = egui::FontId::proportional(11.0);
    let text = ui.painter().layout_no_wrap(
        match kind {
            IssueBadge::Error => "Error",
            IssueBadge::Unavailable => "Unavailable",
            IssueBadge::FixOverridden => "Fix overridden",
        }
        .to_owned(),
        font,
        foreground,
    );
    let width = 5.0 + 11.0 + 3.0 + text.size().x + 5.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 16.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(
        rect,
        4.0,
        if response.hovered() { hover_fill } else { fill },
    );
    ui.painter().rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.5, rect.center().y),
        egui::vec2(11.0, 11.0),
    );
    if error {
        egui::Image::new(egui::include_image!("../../../assets/icons/mod_error.svg"))
            .fit_to_exact_size(icon_rect.size())
            .tint(foreground)
            .paint_at(ui, icon_rect);
    } else if kind == IssueBadge::FixOverridden {
        // Two stacked layers: the fix (outline) hidden under its mod (filled).
        let center = icon_rect.center();
        let stroke = egui::Stroke::new(1.0_f32, foreground);
        let back =
            egui::Rect::from_center_size(center + egui::vec2(1.5, 1.5), egui::vec2(7.0, 7.0));
        let front =
            egui::Rect::from_center_size(center + egui::vec2(-1.5, -1.5), egui::vec2(7.0, 7.0));
        ui.painter()
            .rect_stroke(back, 1.0, stroke, egui::StrokeKind::Inside);
        ui.painter().rect_filled(front, 1.0, foreground);
    } else {
        // Same ban glyph as the Diagnostics unavailable-mods section, drawn crisply.
        let center = icon_rect.center();
        let stroke = egui::Stroke::new(1.0_f32, foreground);
        ui.painter().circle_stroke(center, 4.5, stroke);
        ui.painter().line_segment(
            [
                center + egui::vec2(-3.1, 3.1),
                center + egui::vec2(3.1, -3.1),
            ],
            stroke,
        );
    }
    // Center the visible glyphs, not the font line box.
    let text_pos = egui::pos2(
        icon_rect.right() + 3.0,
        rect.center().y - text.mesh_bounds.center().y,
    );
    ui.painter().galley(text_pos, text, foreground);
    response
}

/// Keep the reason and action hint on one compact tooltip row, wrapping
/// only when the available width requires it.
pub(in crate::gui) fn mod_row_badge_tooltip(
    badge: egui::Response,
    reason: &str,
    reason_color: impl FnOnce(&egui::Visuals) -> Color32,
    action: &str,
) -> egui::Response {
    mod_row_badge_tooltip_with_reason(
        badge,
        |ui| {
            let color = reason_color(ui.visuals());
            ui.colored_label(color, reason);
        },
        action,
    )
}

fn mod_row_badge_tooltip_with_reason(
    badge: egui::Response,
    reason: impl FnOnce(&mut Ui),
    action: &str,
) -> egui::Response {
    badge.on_hover_ui(|ui| mod_row_tooltip_contents(ui, reason, Some(action)))
}

/// Shared compact layout for badge and name tooltips. File checks can remain
/// inside the hover callback; no I/O is needed for unhovered rows.
pub(in crate::gui) fn mod_row_tooltip_contents(
    ui: &mut Ui,
    reason: impl FnOnce(&mut Ui),
    action: Option<&str>,
) {
    let action_color = ui.visuals().hyperlink_color;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        reason(ui);
        if let Some(action) = action {
            ui.weak("|");
            ui.colored_label(action_color, action);
        }
    });
}

pub(in crate::gui) fn mod_row_issue_tooltip(
    badge: egui::Response,
    reason: &str,
    error: bool,
) -> egui::Response {
    mod_row_badge_tooltip(
        badge,
        reason,
        |visuals| {
            if error {
                visuals.error_fg_color
            } else {
                visuals.warn_fg_color
            }
        },
        "Open Diagnostics",
    )
}

/// Non-interactive provider icon for local-file mods.
/// Matches the compact mod-row controls without adding borders or row padding.
/// Passive file-type marker: not a clickable control and no button-style fill.
pub(in crate::gui) fn folder_badge(ui: &mut Ui, group_color: Option<Color32>) {
    let base_icon = ui.visuals().text_color();
    let glyph = group_color.map_or(base_icon, |accent| blend(base_icon, accent, 35));

    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());

    ui.put(
        rect.shrink(2.0),
        egui::Image::new(egui::include_image!("../../../assets/icons/folder.svg"))
            .fit_to_exact_size(egui::vec2(14.0, 14.0))
            .tint(glyph),
    );
}
