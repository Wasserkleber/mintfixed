//! Shared colour and geometry primitives for compact GUI widgets.
use eframe::egui::{self, Color32, Ui};

/// Blend RGB channels using the same integer rounding as existing group tints.
pub(in crate::gui) fn blend(base: Color32, tint: Color32, percent: u16) -> Color32 {
    let percent = percent.min(100);
    let rest = 100 - percent;
    Color32::from_rgb(
        ((base.r() as u16 * rest + tint.r() as u16 * percent) / 100) as u8,
        ((base.g() as u16 * rest + tint.g() as u16 * percent) / 100) as u8,
        ((base.b() as u16 * rest + tint.b() as u16 * percent) / 100) as u8,
    )
}

// Match the Diagnostics section selector, without changing global text selection.
fn selection_button_fill(visuals: &egui::Visuals) -> Color32 {
    let accent = if visuals.dark_mode {
        Color32::from_rgb(49, 126, 89)
    } else {
        Color32::from_rgb(45, 119, 82)
    };
    blend(visuals.widgets.inactive.weak_bg_fill, accent, 32)
}

/// Compact mutually exclusive choices with the Mintfixed green selection accent.
pub(in crate::gui) fn selection_button(
    ui: &Ui,
    selected: bool,
    label: impl Into<egui::WidgetText>,
) -> egui::Button<'static> {
    let button = crate::gui::mint_text_button(label);
    if selected {
        button.fill(selection_button_fill(ui.visuals()))
    } else {
        button
    }
}

// Derive the neutral text hierarchy from the active theme's normal and strong
// foreground colors. Use the base widget palette, not a local text override,
// so nested report sections do not repeatedly brighten their text.
fn neutral_emphasis(visuals: &egui::Visuals, percent: u16) -> Color32 {
    blend(
        visuals.widgets.noninteractive.text_color(),
        visuals.strong_text_color(),
        percent,
    )
}

/// Page titles: restrained emphasis rather than the full strong foreground.
pub(in crate::gui) fn heading_color(visuals: &egui::Visuals) -> Color32 {
    neutral_emphasis(visuals, 49)
}

/// Panel and section labels, below the page title in the visual hierarchy.
pub(in crate::gui) fn section_heading_color(visuals: &egui::Visuals) -> Color32 {
    neutral_emphasis(visuals, 33)
}

/// Evidence category labels and mod names that need modest emphasis.
pub(in crate::gui) fn subheading_color(visuals: &egui::Visuals) -> Color32 {
    neutral_emphasis(visuals, 22)
}

/// Readable neutral report content without the bright strong foreground.
pub(in crate::gui) fn body_text_color(visuals: &egui::Visuals) -> Color32 {
    neutral_emphasis(visuals, 12)
}

/// Supporting text such as versions, descriptions and evidence caveats.
pub(in crate::gui) fn secondary_text_color(visuals: &egui::Visuals) -> Color32 {
    blend(
        visuals.widgets.noninteractive.text_color(),
        visuals.panel_fill,
        9,
    )
}

/// Draw the original inline picker arrow without allocating another widget.
pub(in crate::gui) fn paint_picker_arrow(ui: &Ui, rect: egui::Rect, open: bool, color: Color32) {
    let x = rect.right() - 12.0;
    let y = rect.center().y;
    let arrow = if open {
        vec![
            egui::pos2(x - 4.0, y + 2.0),
            egui::pos2(x + 4.0, y + 2.0),
            egui::pos2(x, y - 2.0),
        ]
    } else {
        vec![
            egui::pos2(x - 4.0, y - 2.0),
            egui::pos2(x + 4.0, y - 2.0),
            egui::pos2(x, y + 2.0),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        arrow,
        color,
        egui::Stroke::NONE,
    ));
}

pub(in crate::gui) fn picker_scroll() -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .max_height(140.0)
        .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_text_hierarchy_is_ordered_in_both_themes() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let distance = |color: Color32| {
                u16::from(color.r().abs_diff(visuals.panel_fill.r()))
                    + u16::from(color.g().abs_diff(visuals.panel_fill.g()))
                    + u16::from(color.b().abs_diff(visuals.panel_fill.b()))
            };
            let colors = [
                secondary_text_color(&visuals),
                body_text_color(&visuals),
                subheading_color(&visuals),
                section_heading_color(&visuals),
                heading_color(&visuals),
                visuals.strong_text_color(),
            ];
            assert!(
                colors
                    .windows(2)
                    .all(|pair| distance(pair[0]) < distance(pair[1]))
            );
            let mut scoped = visuals.clone();
            scoped.override_text_color = Some(body_text_color(&visuals));
            assert_eq!(subheading_color(&scoped), subheading_color(&visuals));
            assert_eq!(body_text_color(&scoped), body_text_color(&visuals));
        }
        let dark = egui::Visuals::dark();
        assert_eq!(heading_color(&dark), Color32::from_gray(196));
        assert_eq!(section_heading_color(&dark), Color32::from_gray(177));
        assert_eq!(subheading_color(&dark), Color32::from_gray(165));
        assert_eq!(body_text_color(&dark), Color32::from_gray(153));
    }

    #[test]
    fn selection_buttons_match_diagnostics_accent_in_both_themes() {
        for (visuals, accent) in [
            (egui::Visuals::dark(), Color32::from_rgb(49, 126, 89)),
            (egui::Visuals::light(), Color32::from_rgb(45, 119, 82)),
        ] {
            let base = visuals.widgets.inactive.weak_bg_fill;
            let fill = selection_button_fill(&visuals);
            assert_eq!(fill, blend(base, accent, 32));
            assert_ne!(fill, base);
            assert_ne!(fill, visuals.selection.bg_fill);
        }
    }

    #[test]
    fn blend_preserves_rgb_rounding_and_bounds() {
        let base = Color32::from_rgb(10, 21, 30);
        let tint = Color32::from_rgb(101, 122, 240);
        assert_eq!(blend(base, tint, 0), base);
        assert_eq!(blend(base, tint, 100), tint);
        assert_eq!(blend(base, tint, 50), Color32::from_rgb(55, 71, 135));
        assert_eq!(blend(base, tint, 150), tint);
    }
}
