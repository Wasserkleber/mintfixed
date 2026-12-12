//! Compact SVG controls shared by the mod-list row renderers.
//! Warning controls retain fixed colors; delete controls use neutral idle styling.
use eframe::egui::{self, Color32, Ui};

use super::widget_style::blend;

/// Returns the usual egui response so existing click/confirmation code stays unchanged.
/// Neutral at rest; destructive feedback is reserved for hover, focus and press.
pub(in crate::gui) fn delete_button(ui: &mut Ui) -> egui::Response {
    delete_button_sized(ui, 18.0, 14.0)
}

// mintfixed-mod-error-compact-height-v1
// The caller sets a text-height interaction row and zero vertical button padding.
pub(in crate::gui) fn compact_delete_button(ui: &mut Ui) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    delete_button_sized(ui, height, height.min(14.0))
}

fn delete_button_sized(ui: &mut Ui, height: f32, icon_size: f32) -> egui::Response {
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

        let image = || {
            egui::Image::new(egui::include_image!("../../../assets/icons/delete.svg"))
                .fit_to_exact_size(egui::vec2(icon_size, icon_size))
        };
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
/// Copy a single mod URL. Shares the delete button's compact dimensions and
/// tinting, without changing the existing clipboard handler or tooltip.
pub(in crate::gui) fn copy_url_button(ui: &mut Ui, group_color: Option<Color32>) -> egui::Response {
    copy_url_button_sized(ui, group_color, 18.0, 14.0)
}

pub(in crate::gui) fn compact_copy_url_button(ui: &mut Ui) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    copy_url_button_sized(ui, None, height, height.min(14.0))
}

fn copy_url_button_sized(
    ui: &mut Ui,
    group_color: Option<Color32>,
    height: f32,
    icon_size: f32,
) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let base_bg = if dark {
        Color32::from_rgb(46, 47, 50)
    } else {
        Color32::from_rgb(231, 233, 237)
    };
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

/// Non-clickable error marker for unavailable or otherwise problematic mods.
/// Styled like other 20x18 mod-row SVG controls, without a click action.
fn mod_error_indicator(ui: &mut Ui, sense: egui::Sense) -> egui::Response {
    // Shared passive/clickable red error indicator with a persistent red
    // background and hover palette in dark and light modes.
    let (background, hovered_background, glyph, hovered_glyph) = if ui.visuals().dark_mode {
        (
            Color32::from_rgb(58, 41, 44),
            Color32::from_rgb(84, 44, 49),
            Color32::from_rgb(217, 107, 112),
            Color32::from_rgb(240, 90, 96),
        )
    } else {
        (
            Color32::from_rgb(247, 231, 233),
            Color32::from_rgb(243, 206, 210),
            Color32::from_rgb(184, 65, 73),
            Color32::from_rgb(215, 51, 63),
        )
    };

    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 18.0), sense);
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        2.0,
        if hovered {
            hovered_background
        } else {
            background
        },
    );

    // Painting the image separately avoids a second interactable widget.
    egui::Image::new(egui::include_image!("../../../assets/icons/mod_error.svg"))
        .fit_to_exact_size(egui::vec2(14.0, 14.0))
        .tint(if hovered { hovered_glyph } else { glyph })
        .paint_at(
            ui,
            egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
        );

    response
}

/// Compact, clickable status badge for individual mod rows.
pub(in crate::gui) fn mod_row_error_badge(ui: &mut Ui) -> egui::Response {
    let (fill, hover_fill, border, foreground) = if ui.visuals().dark_mode {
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
    let text = ui
        .painter()
        .layout_no_wrap("Error".to_owned(), font, foreground);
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
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.5, rect.center().y),
        egui::vec2(11.0, 11.0),
    );
    egui::Image::new(egui::include_image!("../../../assets/icons/mod_error.svg"))
        .fit_to_exact_size(icon_rect.size())
        .tint(foreground)
        .paint_at(ui, icon_rect);
    let text_pos = egui::pos2(
        icon_rect.right() + 3.0,
        rect.center().y - text.size().y * 0.5,
    );
    ui.painter().galley(text_pos, text, foreground);
    response
}

/// Clickable error marker used to open the global unavailable-mod overview.
pub(in crate::gui) fn mod_error_button(ui: &mut Ui) -> egui::Response {
    mod_error_indicator(ui, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand)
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
