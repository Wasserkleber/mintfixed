//! Compact mod-list rows and optional user-selected group colors.
//! Tint selection is stored with each ModGroup; no automatic per-name colors.
use eframe::egui::{self, Color32, Ui};

pub(in crate::gui) use crate::state::group_palette::COLOR_OPTIONS;

pub(in crate::gui) const COLOR_MENU_ROW_WIDTH: f32 = 112.0;
pub(in crate::gui) const COLOR_MENU_ROW_HEIGHT: f32 = 18.0;

// A floating scrollbar expands over the right-aligned row controls. Use a
// compact solid scrollbar for the Mods, Bitfix and DLL lists only, preserving
// each list's original UI ID.
pub(in crate::gui) fn with_mod_list_scroll_style<R>(
    ui: &mut Ui,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let previous = ui.spacing().scroll;
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating = false;
    scroll.bar_width = 6.0;
    scroll.bar_inner_margin = 4.0;
    scroll.bar_outer_margin = 0.0;
    let result = contents(ui);
    ui.spacing_mut().scroll = previous;
    result
}

/// Use the same non-overlay scrollbar across the three main mod lists.
pub(in crate::gui) fn show_mod_list_scroll<R>(
    ui: &mut Ui,
    scroll: egui::ScrollArea,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::containers::scroll_area::ScrollAreaOutput<R> {
    with_mod_list_scroll_style(ui, |ui| scroll.show(ui, contents))
}

fn accent(color: &str) -> Option<Color32> {
    Some(match color {
        "red" => Color32::from_rgb(217, 94, 95),
        "orange" => Color32::from_rgb(213, 139, 70),
        "yellow" => Color32::from_rgb(189, 169, 76),
        "green" => Color32::from_rgb(93, 178, 120),
        "teal" => Color32::from_rgb(83, 171, 179),
        "blue" => Color32::from_rgb(92, 142, 216),
        "purple" => Color32::from_rgb(155, 121, 211),
        "pink" => Color32::from_rgb(201, 112, 160),
        "burgundy" => Color32::from_rgb(138, 62, 88),
        "coral" => Color32::from_rgb(242, 116, 100),
        "gold" => Color32::from_rgb(233, 182, 55),
        "lime" => Color32::from_rgb(156, 196, 73),
        "mint" => Color32::from_rgb(91, 201, 159),
        "cyan" => Color32::from_rgb(73, 192, 216),
        "indigo" => Color32::from_rgb(102, 108, 204),
        "lavender" => Color32::from_rgb(189, 145, 228),
        _ => return None,
    })
}

pub(in crate::gui) fn swatch_color(color: Option<&str>, dark: bool) -> Color32 {
    color.and_then(accent).unwrap_or(if dark {
        Color32::from_gray(120)
    } else {
        Color32::from_gray(130)
    })
}

use crate::gui::widget_style::blend as mix;

/// Readable group-header text and arrow accent, blended with the active theme.
/// Uncolored groups use a quieter neutral gray instead of the bright theme foreground.
pub(in crate::gui) fn group_header_text_color(ui: &Ui, selected: Option<&str>) -> Option<Color32> {
    Some(match selected.and_then(accent) {
        Some(accent) => mix(
            ui.visuals().text_color(),
            accent,
            if ui.visuals().dark_mode { 58 } else { 38 },
        ),
        None if ui.visuals().dark_mode => Color32::from_rgb(170, 173, 180),
        None => Color32::from_rgb(93, 98, 108),
    })
}

/// Only matching selected colors can be striped; other colors remain uniform.
pub(in crate::gui) fn same_selected_color(previous: Option<&str>, current: Option<&str>) -> bool {
    matches!((previous, current), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod matching_color_stripe_tests {
    use super::same_selected_color;

    #[test]
    fn stripes_allowed_only_for_identical_selected_colors() {
        assert!(same_selected_color(Some("red"), Some("red")));
        assert!(!same_selected_color(Some("red"), Some("blue")));
        assert!(!same_selected_color(Some("red"), None));
        assert!(!same_selected_color(None, Some("red")));
        assert!(!same_selected_color(None, None));
    }
}

// mintfixed-removal-hover-v2
// Each frame records its own real trash-button response. An expanded group's
// paint range includes its children, while a child's range excludes siblings.
#[derive(Default)]
pub(in crate::gui) struct RemovalHover {
    hovered: std::cell::Cell<bool>,
}

impl RemovalHover {
    pub(in crate::gui) fn record(&self, response: &egui::Response) {
        self.hovered
            .set(response.enabled() && response.hovered() && response.contains_pointer());
    }
}

fn removal_hover_fill(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(103, 42, 48)
    } else {
        Color32::from_rgb(246, 184, 190)
    }
}

fn removal_hover_accent(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(228, 70, 82)
    } else {
        Color32::from_rgb(205, 48, 62)
    }
}

// Reuse the same color blend as group-member controls. Unlike changing only
// their widget visuals, this also reaches already-painted drag handles, custom
// switches, icons, explicit text colors, and disabled ComboBox foregrounds.
fn tint_removal_color(color: &mut Color32, dark: bool) {
    if *color == Color32::PLACEHOLDER || color.a() == 0 {
        return;
    }
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let tinted = mix(
        Color32::from_rgb(r, g, b),
        removal_hover_accent(dark),
        if dark { 40 } else { 34 },
    );
    *color = Color32::from_rgba_unmultiplied(tinted.r(), tinted.g(), tinted.b(), a);
}

fn tint_removal_shapes(
    ctx: &egui::Context,
    layer: egui::LayerId,
    start: egui::layers::ShapeIdx,
    dark: bool,
) {
    ctx.graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(layer) else {
            return;
        };
        let end = list.next_idx().0;
        for index in start.0..end {
            list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                egui::epaint::shape_transform::adjust_colors(&mut clipped.shape, move |color| {
                    tint_removal_color(color, dark);
                });
            });
        }
    });
}

pub(in crate::gui) fn show_removal_hover_row<R>(
    ui: &mut Ui,
    frame: egui::Frame,
    render: impl FnOnce(&mut Ui, &RemovalHover) -> R,
) -> egui::InnerResponse<R> {
    show_removal_hover_row_with_style(ui, frame, render, |_, _| {})
}

pub(in crate::gui) fn show_removal_hover_row_with_style<R>(
    ui: &mut Ui,
    frame: egui::Frame,
    render: impl FnOnce(&mut Ui, &RemovalHover) -> R,
    finish_style: impl FnOnce(&Ui, &mut egui::Frame),
) -> egui::InnerResponse<R> {
    let mut prepared = frame.begin(ui);
    // Capture only this row's paint range, after the frame's background slot.
    // A group range naturally includes the child frames rendered in its body.
    // Popups, menus and tooltips on other layers are deliberately untouched.
    let layer = prepared.content_ui.layer_id();
    let start = ui
        .ctx()
        .graphics_mut(|graphics| graphics.entry(layer).next_idx());
    let hover = RemovalHover::default();
    let inner = render(&mut prepared.content_ui, &hover);
    finish_style(ui, &mut prepared.frame);
    if hover.hovered.get() {
        let dark = ui.visuals().dark_mode;
        // Destructive intent takes precedence over selection/diagnostic tint.
        prepared.frame.fill = removal_hover_fill(dark);
        tint_removal_shapes(ui.ctx(), layer, start, dark);
    }
    let response = prepared.end(ui);
    egui::InnerResponse { inner, response }
}

#[cfg(test)]
mod removal_hover_tests {
    use super::*;

    #[test]
    fn removal_hover_is_row_local_and_not_sticky() {
        let hover = RemovalHover::default();
        assert!(!hover.hovered.get());
        hover.hovered.set(true);
        assert!(!RemovalHover::default().hovered.get());
    }

    #[test]
    fn removal_hover_tracks_real_pointer_and_ignores_disabled_button() {
        fn frame(
            ctx: &egui::Context,
            events: Vec<egui::Event>,
            enabled: bool,
        ) -> (egui::Rect, bool) {
            let mut result = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        show_removal_hover_row(ui, egui::Frame::default(), |ui, hover| {
                            let button = ui.add_enabled(enabled, egui::Button::new("Trash"));
                            hover.record(&button);
                            result = Some((button.rect, hover.hovered.get()));
                        });
                    });
                },
            );
            result.unwrap()
        }
        let ctx = egui::Context::default();
        let (button, _) = frame(&ctx, vec![], true);
        assert!(frame(&ctx, vec![egui::Event::PointerMoved(button.center())], true).1);
        assert!(
            !frame(
                &ctx,
                vec![egui::Event::PointerMoved(egui::pos2(300.0, 180.0))],
                true
            )
            .1
        );
        assert!(
            !frame(
                &ctx,
                vec![egui::Event::PointerMoved(button.center())],
                false
            )
            .1
        );
    }

    #[test]
    fn removal_hover_preserves_alpha_and_transparent_placeholders() {
        let mut transparent = Color32::TRANSPARENT;
        let mut placeholder = Color32::PLACEHOLDER;
        let mut translucent = Color32::from_rgba_unmultiplied(90, 90, 90, 80);
        let original = translucent;
        tint_removal_color(&mut transparent, true);
        tint_removal_color(&mut placeholder, true);
        tint_removal_color(&mut translucent, true);
        assert_eq!(transparent, Color32::TRANSPARENT);
        assert_eq!(placeholder, Color32::PLACEHOLDER);
        assert_eq!(translucent.a(), original.a());
        assert_ne!(translucent, original);
    }

    #[test]
    fn removal_hover_tints_controls_and_group_children_but_not_siblings() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("test-removal-row"));
            let menu = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("test-menu"));
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0));
            let gray = Color32::from_gray(80);
            let add = |list: &mut egui::layers::PaintList| {
                list.add(rect, egui::Shape::rect_filled(rect, 0_u8, gray))
            };
            let start = ctx.graphics_mut(|graphics| {
                let list = graphics.entry(layer);
                add(list); // preceding unrelated row
                let start = list.next_idx();
                add(list); // group header control
                add(list); // expanded member background
                add(list); // expanded member dropdown
                add(graphics.entry(menu)); // popup on another layer
                start
            });
            tint_removal_shapes(ctx, layer, start, true);
            ctx.graphics_mut(|graphics| {
                add(graphics.entry(layer));
            }); // next sibling
            let fills = |list: &egui::layers::PaintList| {
                list.all_entries()
                    .map(|clipped| match &clipped.shape {
                        egui::Shape::Rect(rect) => rect.fill,
                        _ => panic!("expected a rectangle"),
                    })
                    .collect::<Vec<_>>()
            };
            ctx.graphics(|graphics| {
                let colors = fills(graphics.get(layer).unwrap());
                assert_eq!(colors[0], gray);
                assert!(colors[1..4].iter().all(|color| color.r() > color.g()));
                assert_eq!(colors[4], gray);
                assert_eq!(fills(graphics.get(menu).unwrap()), vec![gray]);
            });
        });
    }

    #[test]
    fn removal_hover_is_stronger_than_diagnostic_tints() {
        for dark in [true, false] {
            let base = if dark {
                Color32::from_gray(30)
            } else {
                Color32::from_gray(240)
            };
            let mut foreground = base;
            tint_removal_color(&mut foreground, dark);
            assert!(foreground.r() > foreground.g());
            let diagnostic = mix(
                base,
                if dark {
                    Color32::from_rgb(146, 49, 56)
                } else {
                    Color32::from_rgb(211, 85, 92)
                },
                if dark { 24 } else { 14 },
            );
            let red = removal_hover_fill(dark);
            assert!(
                red.r().saturating_sub(red.g()) > diagnostic.r().saturating_sub(diagnostic.g())
            );
        }
    }
}

pub(in crate::gui) fn row_frame(
    ui: &Ui,
    visual_index: usize,
    is_group: bool,
    selected_color: Option<&str>,
    is_group_child: bool,
    same_color_as_previous: bool,
) -> egui::Frame {
    let dark = ui.visuals().dark_mode;
    let alternate = visual_index % 2 == 1;
    // Light mode zebra stripes for uncolored rows; selected tints stay uniform.
    // Keep dark mode's original compact shades unchanged. In light mode,
    // derive both stripes from the active theme's panel background rather than
    // using near-identical hard-coded whites (previously only 3 RGB apart).
    let plain = if dark {
        if alternate {
            Color32::from_rgb(31, 32, 34)
        } else {
            Color32::from_rgb(29, 30, 32)
        }
    } else {
        let panel = ui.visuals().panel_fill;
        if alternate {
            mix(panel, Color32::from_rgb(80, 100, 125), 9)
        } else {
            panel
        }
    };
    let group_base = if dark {
        if alternate {
            Color32::from_rgb(36, 38, 42)
        } else {
            Color32::from_rgb(34, 36, 40)
        }
    } else {
        // Slightly differentiated headers without introducing outlines or
        // vertical padding; color-selected headers still blend over this base.
        let base = mix(ui.visuals().panel_fill, Color32::from_rgb(93, 111, 132), 9);
        if alternate {
            mix(base, Color32::from_rgb(80, 100, 125), 7)
        } else {
            base
        }
    };
    let tint = selected_color.and_then(accent);
    // Uniform colored group backgrounds (v6.6): no zebra striping except
    // where adjacent groups share the SAME user-selected tint.
    // Children of colored groups receive a uniform faint tint.
    let fill = if is_group {
        Some(tint.map_or(group_base, |color| {
            let unstriped = if dark {
                Color32::from_rgb(34, 36, 40)
            } else {
                mix(ui.visuals().panel_fill, Color32::from_rgb(93, 111, 132), 9)
            };
            let base = mix(unstriped, color, if dark { 18 } else { 20 });
            if same_color_as_previous {
                // Normal, subtle alternation within a same-color group run.
                mix(base, if dark { Color32::WHITE } else { Color32::BLACK }, 2)
            } else {
                base
            }
        }))
    } else if is_group_child {
        Some(tint.map_or(plain, |color| {
            // Group member tint v6.9: one shade per colored group. Members
            // use the same hue as their header, at about 70% of its tint
            // strength. No child-row alternation for selected colors.
            let unstriped = if dark {
                Color32::from_rgb(29, 30, 32)
            } else {
                ui.visuals().panel_fill
            };
            mix(unstriped, color, if dark { 15 } else { 17 })
        }))
    } else if alternate || !dark {
        // Light mode paints both shades (including the even row) so the
        // selected theme background and tinted child rows align consistently.
        Some(plain)
    } else {
        None
    };

    // Horizontal inset only. Preserve the exact compact row height from v4.
    let mut frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(2, 0));
    if let Some(fill) = fill {
        frame = frame.fill(fill);
    }
    frame
}

// mintfixed-selection-boundaries-v1: selection is a muted fill, not a box.
// Use the existing row color as the base so group tints remain visible.
pub(in crate::gui) fn selected_row_frame(ui: &Ui, frame: egui::Frame) -> egui::Frame {
    let base = if frame.fill == Color32::TRANSPARENT {
        ui.visuals().panel_fill
    } else {
        frame.fill
    };
    let accent = crate::gui::widget_style::selection_accent(ui.visuals());
    frame
        .fill(mix(
            base,
            accent,
            if ui.visuals().dark_mode { 27 } else { 14 },
        ))
        .stroke(egui::Stroke::NONE)
        .corner_radius(4)
}

/// Softly tint only the version selector and load-priority control of a
/// mod inside a manually colored group. Call from a `ui.scope` so other
/// widgets (toggles, icons, popup controls, standalone mods) are unaffected.
pub(in crate::gui) fn tint_group_member_controls(ui: &mut Ui, selected: Option<Color32>) {
    let Some(accent) = selected else {
        return;
    };
    let dark = ui.visuals().dark_mode;
    let (strength, edit_strength) = if dark { (18, 12) } else { (17, 11) };
    let visuals = ui.visuals_mut();

    // Inactive/open handles the visible ComboBox field. Hovered and active
    // provide matching transitions; DragValue uses those widget visuals too.
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.weak_bg_fill = mix(widget.weak_bg_fill, accent, strength);
        widget.bg_fill = mix(widget.bg_fill, accent, strength);
        // Covers the ComboBox chevron and DragValue foreground.
        widget.fg_stroke.color = mix(widget.fg_stroke.color, accent, if dark { 26 } else { 22 });
    }
    // DragValue becomes an editable text field when clicked. Match its
    // background without tinting its priority-specific red/green text.
    // The version label and zero-priority dash use a matching soft tint.
    // Existing red/green priority overrides are set later and stay intact.
    let text = visuals.text_color();
    visuals.override_text_color = Some(mix(text, accent, if dark { 26 } else { 22 }));
    visuals.extreme_bg_color = mix(visuals.extreme_bg_color, accent, edit_strength);
}

// Draw an entire palette entry as one click target. The filled swatch and
// colored text use the existing group accent; selection is shown on the right.
// No group settings or save behavior are changed here.
pub(in crate::gui) fn color_menu_option(
    ui: &mut Ui,
    color_key: Option<&str>,
    label: &str,
    selected: bool,
) -> bool {
    let dark = ui.visuals().dark_mode;
    let foreground = color_key
        .map(|key| swatch_color(Some(key), dark))
        .unwrap_or_else(|| ui.visuals().text_color());
    let size = egui::vec2(COLOR_MENU_ROW_WIDTH, COLOR_MENU_ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());

    if ui.is_rect_visible(rect) {
        let background = if selected {
            crate::gui::widget_style::selection_button_fill(ui.visuals())
        } else if response.hovered() {
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        if background != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 3.0, background);
        }

        let center_y = rect.center().y;
        if color_key.is_some() {
            // Solid, small rectangular swatch (rather than an outlined glyph).
            let swatch = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 12.0, center_y),
                egui::vec2(14.0, 10.0),
            );
            ui.painter().rect_filled(swatch, 2.0, foreground);
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(
            egui::pos2(rect.left() + 26.0, center_y),
            egui::Align2::LEFT_CENTER,
            label,
            font.clone(),
            foreground,
        );
        if selected {
            // Draw the check mark ourselves: the UI font may not contain U+2713.
            let color = ui.visuals().text_color();
            let center = egui::pos2(rect.right() - 9.0, center_y);
            let stroke = egui::Stroke::new(1.5_f32, color);
            ui.painter().line_segment(
                [
                    center + egui::vec2(-4.0, 0.0),
                    center + egui::vec2(-1.0, 3.0),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    center + egui::vec2(-1.0, 3.0),
                    center + egui::vec2(4.0, -3.0),
                ],
                stroke,
            );
        }
    }
    response.clicked()
}

#[cfg(test)]
mod group_palette_tests {
    use super::COLOR_OPTIONS;
    use super::accent;

    #[test]
    fn extra_group_colours_are_available() {
        for key in [
            "burgundy", "coral", "gold", "lime", "mint", "cyan", "indigo", "lavender",
        ] {
            assert!(accent(key).is_some(), "missing group accent: {key}");
        }
        assert_eq!(COLOR_OPTIONS.len(), 16);
    }
}

#[cfg(test)]
mod main_list_scroll_tests {
    use super::*;

    #[test]
    fn list_scroll_style_preserves_ids_and_does_not_leak() {
        for salt in [
            "scroll_area",
            "mintfixed_bitfix_scripts_page",
            "mintfixed_native_mods_page",
        ] {
            let ctx = egui::Context::default();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let original = ui.spacing().scroll;
                    let expected_id = ui.make_persistent_id(egui::Id::new(salt));
                    let output = show_mod_list_scroll(
                        ui,
                        egui::ScrollArea::vertical().id_salt(salt),
                        |ui| {
                            let style = ui.spacing().scroll;
                            assert!(!style.floating);
                            assert_eq!(style.bar_width, 6.0);
                            assert_eq!(style.bar_inner_margin, 4.0);
                            assert_eq!(style.allocated_width(), 10.0);
                        },
                    );
                    assert_eq!(output.id, expected_id);
                    assert_eq!(ui.spacing().scroll, original);
                });
            });
        }
    }
}
