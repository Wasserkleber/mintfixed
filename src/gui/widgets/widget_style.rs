//! Shared colour and geometry primitives for compact GUI widgets.
use eframe::egui::{self, Color32, Ui};

/// Width of one line of text.
pub(in crate::gui) fn text_width(ui: &egui::Ui, text: &str, font: egui::FontId) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER);
    galley.size().x
}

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

/// Shared Mintfixed green accent for local selection controls.
pub(in crate::gui) fn selection_accent(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(49, 126, 89)
    } else {
        Color32::from_rgb(45, 119, 82)
    }
}

// Match the Diagnostics section selector, without changing global text selection.
pub(in crate::gui) fn selection_button_fill(visuals: &egui::Visuals) -> Color32 {
    blend(
        visuals.widgets.inactive.weak_bg_fill,
        selection_accent(visuals),
        32,
    )
}

/// Restrained, theme-aware background for the active selection toolbar.
pub(in crate::gui) fn selection_toolbar_fill(visuals: &egui::Visuals) -> Color32 {
    blend(visuals.panel_fill, selection_accent(visuals), 14)
}

/// Native checkbox geometry and interaction, with a selection-only green outline.
/// The scope prevents changing regular checkboxes, toggles, or other row controls.
pub(in crate::gui) fn selection_checkbox(ui: &mut Ui, checked: &mut bool) -> egui::Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        let accent = selection_accent(visuals);
        let outline = blend(accent, visuals.text_color(), 30);
        let hover = blend(accent, visuals.text_color(), 48);
        visuals.widgets.inactive.bg_stroke.color = outline;
        visuals.widgets.inactive.bg_stroke.width = 1.0;
        visuals.widgets.hovered.bg_stroke.color = hover;
        visuals.widgets.hovered.bg_stroke.width = 1.0;
        visuals.widgets.active.bg_stroke.color = hover;
        visuals.widgets.active.bg_stroke.width = 1.0;
        ui.add(egui::Checkbox::without_text(checked))
    })
    .inner
}

/// Apply the same accent to native selectable widgets in a popup or local row.
/// Call only inside a menu or scoped UI, leaving text selection elsewhere alone.
pub(in crate::gui) fn apply_menu_selection(ui: &mut Ui) {
    let fill = selection_button_fill(ui.visuals());
    let foreground = ui.visuals().text_color();
    ui.visuals_mut().selection.bg_fill = fill;
    ui.visuals_mut().selection.stroke.color = foreground;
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

/// Severity colours shared by the Diagnostics overview and the Crash Reporter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gui) enum RowTone {
    Neutral,
    Healthy,
    Info,
    Warning,
    Error,
}

impl RowTone {
    pub(in crate::gui) fn color(self, visuals: &egui::Visuals) -> Color32 {
        match self {
            Self::Neutral => secondary_text_color(visuals),
            Self::Healthy => {
                if visuals.dark_mode {
                    Color32::from_rgb(145, 183, 157)
                } else {
                    Color32::from_rgb(40, 105, 66)
                }
            }
            Self::Info => {
                if visuals.dark_mode {
                    Color32::from_rgb(140, 172, 199)
                } else {
                    Color32::from_rgb(49, 91, 126)
                }
            }
            Self::Warning => visuals.warn_fg_color,
            Self::Error => visuals.error_fg_color,
        }
    }
}

/// A status colour softened toward the neutral text so saturated theme colours
/// do not glare. Used only for accent bars, icons and faint fill tints.
pub(in crate::gui) fn soft_accent(visuals: &egui::Visuals, color: Color32) -> Color32 {
    blend(color, section_heading_color(visuals), 25)
}

/// Faint accent wash over a row or section fill.
pub(in crate::gui) fn accent_tint(fill: Color32, accent: Color32) -> Color32 {
    blend(fill, accent, 5)
}

/// Thin accent bar on a row's left edge, matching its 4 px corner radius.
pub(in crate::gui) fn paint_accent_bar(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    painter.rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        egui::CornerRadius {
            nw: 4,
            sw: 4,
            ne: 0,
            se: 0,
        },
        color,
    );
}

/// Compact pane header shared by the History and Crash Reporter panes.
pub(in crate::gui) fn pane_toolbar(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(blend(
            ui.visuals().panel_fill,
            ui.visuals().text_color(),
            10,
        ))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 4))
}

/// Pane header row height: the text height, so both panes line up.
pub(in crate::gui) fn pane_row_height(ui: &Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Button)
        .max(ui.text_style_height(&egui::TextStyle::Body))
        + 2.0
}

// Shared History and Crash Reporter row styling.
// Call from a row-local layout so selection colors do not leak to other widgets.
pub(in crate::gui) fn history_list_row(
    ui: &mut Ui,
    visual_index: usize,
    selected: bool,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    // Use precisely the standalone Mods/Bitfix row palette, including light mode.
    let stripe =
        crate::gui::mod_list_style::row_frame(ui, visual_index, false, None, false, false).fill;
    apply_menu_selection(ui);

    // Reserve a paint slot behind the native selectable label. Use its actual
    // response rectangle so striping never adds padding or changes row height.
    // Hover, focus, selection, text, and click handling remain native egui.
    let background =
        (!selected && stripe != Color32::TRANSPARENT).then(|| ui.painter().add(egui::Shape::Noop));
    let response = ui.selectable_label(selected, label);
    if let Some(background) = background {
        ui.painter().set(
            background,
            egui::Shape::rect_filled(response.rect, 0.0, stripe),
        );
    }
    response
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

/// Source labels are distinct from blue actions and diagnostic status colors.
pub(in crate::gui) fn mod_source_label_color(visuals: &egui::Visuals, local: bool) -> Color32 {
    match (visuals.dark_mode, local) {
        (true, true) => Color32::from_rgb(194, 169, 223),
        (true, false) => Color32::from_rgb(115, 196, 186),
        (false, true) => Color32::from_rgb(106, 72, 151),
        (false, false) => Color32::from_rgb(28, 116, 111),
    }
}

/// Supporting text such as versions, descriptions and evidence caveats.
pub(in crate::gui) fn secondary_text_color(visuals: &egui::Visuals) -> Color32 {
    blend(
        visuals.widgets.noninteractive.text_color(),
        visuals.panel_fill,
        9,
    )
}

// Small icon primitives: use physical pixels, not fractional logical points.
// Keep the allocated widget rectangle unchanged so layout never shifts with DPI.
pub(in crate::gui) fn pixel_icon_rect(rect: egui::Rect, scale: f32) -> egui::Rect {
    let snap = |value: f32| (value * scale).round() / scale;
    egui::Rect::from_min_max(
        egui::pos2(snap(rect.left()), snap(rect.top())),
        egui::pos2(snap(rect.right()), snap(rect.bottom())),
    )
}

/// A small outline glyph in a 16-by-16 logical design grid. Paint directly
/// instead of resampling a small SVG texture. Odd-pixel strokes are centered
/// on half-pixel coordinates; even-pixel strokes on integer coordinates.
pub(in crate::gui) struct PixelIcon<'a> {
    painter: &'a egui::Painter,
    rect: egui::Rect,
    scale: f32,
    physical_width: f32,
    stroke: egui::Stroke,
}

impl<'a> PixelIcon<'a> {
    pub(in crate::gui) fn new(ui: &'a Ui, rect: egui::Rect, color: Color32) -> Self {
        let scale = ui.ctx().pixels_per_point();
        let rect = pixel_icon_rect(rect, scale);
        let physical_width = (rect.width().min(rect.height()) * scale / 10.5)
            .round()
            .max(1.0);
        Self {
            painter: ui.painter(),
            rect,
            scale,
            physical_width,
            stroke: egui::Stroke::new(physical_width / scale, color),
        }
    }

    /// The 1.25-point list-glyph weight used by the Bitfix, DLL and Crash Reporter
    /// glyphs, painted in `rect` as given (16 design units across).
    pub(in crate::gui) fn list_glyph(ui: &'a Ui, rect: egui::Rect, color: Color32) -> Self {
        let scale = ui.ctx().pixels_per_point();
        let physical_width = (1.25 * scale).round().max(1.0);
        Self {
            painter: ui.painter(),
            rect,
            scale,
            physical_width,
            stroke: egui::Stroke::new(physical_width / scale, color),
        }
    }

    fn point(&self, x: f32, y: f32) -> egui::Pos2 {
        let offset = (self.physical_width % 2.0) * 0.5;
        let snap = |value: f32| ((value * self.scale - offset).round() + offset) / self.scale;
        egui::pos2(
            snap(self.rect.left() + self.rect.width() * x / 16.0),
            snap(self.rect.top() + self.rect.height() * y / 16.0),
        )
    }

    pub(in crate::gui) fn line(&self, points: &[(f32, f32)]) {
        let points = points
            .iter()
            .map(|&(x, y)| self.point(x, y))
            .collect::<Vec<_>>();
        self.painter.add(egui::Shape::line(points, self.stroke));
    }

    pub(in crate::gui) fn dot(&self, x: f32, y: f32) {
        self.dot_sized(x, y, 0.75);
    }

    /// A filled dot whose radius is `factor` stroke widths.
    pub(in crate::gui) fn dot_sized(&self, x: f32, y: f32, factor: f32) {
        self.painter.circle_filled(
            self.point(x, y),
            self.stroke.width * factor,
            self.stroke.color,
        );
    }

    pub(in crate::gui) fn segment(&self, from: (f32, f32), to: (f32, f32)) {
        self.painter.line_segment(
            [self.point(from.0, from.1), self.point(to.0, to.1)],
            self.stroke,
        );
    }

    /// An outlined rectangle between two design-grid corners.
    pub(in crate::gui) fn outline(&self, min: (f32, f32), max: (f32, f32), radius: u8) {
        self.painter.rect_stroke(
            egui::Rect::from_min_max(self.point(min.0, min.1), self.point(max.0, max.1)),
            egui::CornerRadius::same(radius),
            self.stroke,
            egui::StrokeKind::Middle,
        );
    }
}

/// Colour of the small source glyph in the Bitfix and DLL rows.
pub(in crate::gui) fn list_glyph_color(ui: &Ui, enabled: bool) -> Color32 {
    if !enabled {
        ui.visuals().weak_text_color()
    } else if ui.visuals().dark_mode {
        Color32::from_rgb(178, 155, 203)
    } else {
        Color32::from_rgb(121, 89, 156)
    }
}

/// Shared small History glyph, drawn directly rather than resampling an SVG.
pub(in crate::gui) fn paint_history_mark(ui: &Ui, rect: egui::Rect, color: Color32) {
    if ui.is_rect_visible(rect) {
        let glyph = PixelIcon::new(ui, rect, color);
        // Clock face with a counterclockwise return arrow. Use the same
        // physical-pixel stroke snapping as the Help mark.
        glyph.line(&[
            (2.5, 6.0),
            (3.5, 3.8),
            (5.7, 2.2),
            (8.5, 1.8),
            (11.2, 2.6),
            (13.2, 4.7),
            (14.0, 7.5),
            (13.5, 10.4),
            (11.6, 12.7),
            (8.8, 14.0),
            (5.8, 13.6),
            (3.5, 12.0),
        ]);
        glyph.line(&[(2.0, 2.5), (2.0, 6.5), (6.0, 6.5)]);
        glyph.line(&[(8.0, 4.5), (8.0, 8.0), (10.5, 9.5)]);
    }
}

pub(in crate::gui) fn paint_help_mark(ui: &Ui, rect: egui::Rect, color: Color32) {
    if ui.is_rect_visible(rect) {
        let glyph = PixelIcon::new(ui, rect, color);
        glyph.line(&[
            (4.0, 5.0),
            (4.5, 3.0),
            (6.0, 2.0),
            (9.0, 2.0),
            (11.0, 3.0),
            (12.0, 5.0),
            (11.0, 7.0),
            (8.0, 9.0),
            (8.0, 10.5),
        ]);
        glyph.dot(8.0, 14.0);
    }
}

#[cfg(test)]
mod pixel_icon_tests {
    use super::*;

    #[test]
    fn pixel_icon_rect_aligns_edges_at_fractional_dpi() {
        let original = egui::Rect::from_min_size(egui::pos2(11.37, 22.63), egui::vec2(14.0, 14.0));
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5] {
            let snapped = pixel_icon_rect(original, scale);
            for edge in [
                snapped.left(),
                snapped.right(),
                snapped.top(),
                snapped.bottom(),
            ] {
                let pixels = edge * scale;
                assert!((pixels - pixels.round()).abs() < 0.001);
            }
            assert!((snapped.center() - original.center()).length() <= 1.0 / scale);
            assert!((snapped.width() - original.width()).abs() <= 1.0 / scale);
            assert!((snapped.height() - original.height()).abs() <= 1.0 / scale);
        }
    }
}

/// Font-independent right arrow used for version transitions throughout Mintfixed.
pub(in crate::gui) fn paint_version_arrow(
    painter: &egui::Painter,
    rect: egui::Rect,
    stroke: egui::Stroke,
) {
    let center = rect.center();
    let half = (rect.width() / 3.0).clamp(0.0, 5.0);
    let head = half.min(3.0);
    let tip = center + egui::vec2(half, 0.0);
    painter.line_segment([center - egui::vec2(half, 0.0), tip], stroke);
    painter.line_segment([tip - egui::vec2(head, head), tip], stroke);
    painter.line_segment([tip - egui::vec2(head, -head), tip], stroke);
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
    fn mod_source_labels_are_distinct_from_action_colors() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let local = mod_source_label_color(&visuals, true);
            let remote = mod_source_label_color(&visuals, false);
            assert_ne!(local, remote);
            assert_ne!(local, visuals.hyperlink_color);
            assert_ne!(remote, visuals.hyperlink_color);
        }
    }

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
    fn menu_selection_matches_mintfixed_accent_and_stays_local() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = egui::Context::default();
            let original = visuals.selection;
            let expected = selection_button_fill(&visuals);
            ctx.set_visuals(visuals);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let foreground = ui.visuals().text_color();
                    ui.scope(|ui| {
                        apply_menu_selection(ui);
                        assert_eq!(ui.visuals().selection.bg_fill, expected);
                        assert_eq!(ui.visuals().selection.stroke.color, foreground);
                        assert_ne!(ui.visuals().selection.bg_fill, original.bg_fill);
                    });
                    assert_eq!(ui.visuals().selection.bg_fill, original.bg_fill);
                    assert_eq!(ui.visuals().selection.stroke, original.stroke);
                });
            });
        }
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

/// Standard height for single-line Diagnostics findings. Use the same native
/// control height as Mod errors; allow the font or accessibility scaling to
/// grow the row instead of clipping the contents.
pub(in crate::gui) fn diagnostic_row_height(ui: &Ui) -> f32 {
    ui.spacing()
        .interact_size
        .y
        .max(18.0)
        .max(ui.text_style_height(&egui::TextStyle::Body))
}

/// What a collapsible section header shows, shared by the Diagnostics
/// overview and Help.
pub(in crate::gui) struct OverviewHeaderStyle<'a> {
    pub(in crate::gui) title: &'a str,
    /// Short right-aligned text, drawn in `color` like the icon.
    pub(in crate::gui) status: &'a str,
    pub(in crate::gui) color: Color32,
    /// Adds the Crash Reporter finding treatment: tint and left-edge bar.
    pub(in crate::gui) accent: Option<Color32>,
    /// Alternates the header shade between neighbouring sections.
    pub(in crate::gui) stripe: usize,
    /// Space reserved on the right for header actions that the caller paints
    /// with separate hit targets.
    pub(in crate::gui) trailing: f32,
}

/// Where the header was drawn and whether this frame's click toggled it.
pub(in crate::gui) struct OverviewHeader {
    pub(in crate::gui) rect: egui::Rect,
    pub(in crate::gui) click_rect: egui::Rect,
    pub(in crate::gui) toggled: bool,
}

/// Full-width collapsible section header row.
pub(in crate::gui) fn overview_header(
    ui: &mut Ui,
    id: egui::Id,
    style: OverviewHeaderStyle<'_>,
    open: &mut bool,
    icon: impl FnOnce(&Ui, &egui::Painter, egui::Pos2, Color32),
) -> OverviewHeader {
    let OverviewHeaderStyle {
        title,
        status,
        color,
        accent,
        stripe,
        trailing,
    } = style;
    // Allocate one full-width interactive response; the body is a separate scope.
    let width = ui.available_width().max(0.0);
    let height = ui.spacing().interact_size.y.max(25.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let mut click_rect = rect;
    click_rect.max.x -= trailing.min(rect.width());
    let response = ui
        .interact(click_rect, id.with("header"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let toggled = response.clicked();
    if toggled {
        *open = !*open;
    }
    let visuals = ui.visuals();
    let fill = blend(
        visuals.panel_fill,
        visuals.text_color(),
        if response.hovered() {
            17
        } else if (stripe & 1) == 0 {
            10
        } else {
            13
        },
    );
    let fill = accent.map_or(fill, |accent| accent_tint(fill, accent));
    let painter = &ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4_u8, fill);
    if let Some(accent) = accent {
        paint_accent_bar(painter, rect, accent);
    }
    let y = rect.center().y;
    let x = rect.left() + 10.0;
    let chevron = if *open {
        [
            egui::pos2(x - 3., y - 2.),
            egui::pos2(x, y + 1.),
            egui::pos2(x + 3., y - 2.),
        ]
    } else {
        [
            egui::pos2(x - 2., y - 3.),
            egui::pos2(x + 1., y),
            egui::pos2(x - 2., y + 3.),
        ]
    };
    painter.add(egui::Shape::line(
        chevron.to_vec(),
        egui::Stroke::new(1.2_f32, secondary_text_color(visuals)),
    ));
    icon(ui, painter, egui::pos2(rect.left() + 27., y), color);
    let status_font = egui::TextStyle::Small.resolve(ui.style());
    let status_galley = painter.layout_no_wrap(status.to_owned(), status_font, color);
    let title_left = (rect.left() + 40.).min(click_rect.right());
    let right = (click_rect.right() - 8.).max(title_left);
    let status_width = status_galley
        .size()
        .x
        .min((right - title_left).max(0.) * 0.46);
    let status_left = right - status_width;
    let title_right = (status_left - 8.).max(title_left);
    let title_clip = egui::Rect::from_min_max(
        egui::pos2(title_left, rect.top()),
        egui::pos2(title_right, rect.bottom()),
    );
    let status_clip = egui::Rect::from_min_max(
        egui::pos2(status_left, rect.top()),
        egui::pos2(right, rect.bottom()),
    );
    painter.with_clip_rect(title_clip).text(
        egui::pos2(title_left, y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::TextStyle::Body.resolve(ui.style()),
        section_heading_color(visuals),
    );
    painter.with_clip_rect(status_clip).galley(
        egui::pos2(status_left, y - status_galley.size().y * 0.5),
        status_galley,
        color,
    );
    OverviewHeader {
        rect,
        click_rect,
        toggled,
    }
}

/// Indented body of an open overview section. An accent carries the header's
/// faint tint into the body.
pub(in crate::gui) fn overview_body<R>(
    ui: &mut Ui,
    id: egui::Id,
    top_margin: i8,
    accent: Option<Color32>,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let fill = blend(ui.visuals().panel_fill, ui.visuals().text_color(), 3);
    egui::Frame::new()
        .fill(accent.map_or(fill, |accent| accent_tint(fill, accent)))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin {
            left: 18,
            right: 6,
            top: top_margin,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.push_id(id, body).inner
        })
        .inner
}

/// Shared compact spacing, without changing global widget styling.
pub(in crate::gui) fn diagnostic_row_spacing(ui: &mut Ui) {
    let height = diagnostic_row_height(ui);
    ui.spacing_mut().interact_size.y = height;
    ui.spacing_mut().button_padding.y = 0.0;
    ui.spacing_mut().item_spacing.y = 2.0;
}

#[cfg(test)]
mod diagnostic_row_geometry_tests {
    use super::*;

    #[test]
    fn diagnostics_uniform_row_geometry_respects_native_controls_and_text() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for native in [10.0_f32, 18.0, 24.0, 32.0] {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.y = native;
                        let expected = native
                            .max(18.0)
                            .max(ui.text_style_height(&egui::TextStyle::Body));
                        diagnostic_row_spacing(ui);
                        assert_eq!(diagnostic_row_height(ui), expected);
                        assert_eq!(ui.spacing().interact_size.y, expected);
                        assert_eq!(ui.spacing().button_padding.y, 0.0);
                        assert_eq!(ui.spacing().item_spacing.y, 2.0);
                    });
                }
            });
        });
    }
}

#[cfg(test)]
mod selection_mode_style_tests {
    use super::*;

    #[test]
    fn selection_mode_uses_green_in_both_themes() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let accent = selection_accent(&visuals);
            assert!(accent.g() > accent.r() && accent.g() > accent.b());
            assert_eq!(
                selection_button_fill(&visuals),
                blend(visuals.widgets.inactive.weak_bg_fill, accent, 32),
            );
            assert_eq!(
                selection_toolbar_fill(&visuals),
                blend(visuals.panel_fill, accent, 14),
            );
        }
    }

    #[test]
    fn selection_checkbox_does_not_leak_widget_styles() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let before = ui.visuals().widgets.inactive.bg_stroke;
                let mut checked = false;
                let _ = selection_checkbox(ui, &mut checked);
                assert_eq!(ui.visuals().widgets.inactive.bg_stroke, before);
            });
        });
    }
}
