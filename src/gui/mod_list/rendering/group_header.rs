// Shared group-header presentation for the profile mod list.
// Keep data changes in profile_ui.rs; these helpers only render the header.
use crate::gui::*;

pub(in crate::gui) fn title(
    ui: &Ui,
    group_name: &str,
    group_header_color: Option<Color32>,
    uncolored: bool,
    collapsed_match: bool,
) -> RichText {
    // Highlight matching members when their containing group is collapsed.
    let group_title = if collapsed_match {
        RichText::new(group_name)
            .strong()
            .background_color(Color32::YELLOW)
            .color(Color32::BLACK)
    } else {
        let mut title = RichText::new(group_name).strong();
        if let Some(color) = group_header_color {
            title = title.color(color);
        }
        title
    };

    // Neutral group titles are deliberately softer than the default white.
    if uncolored && !collapsed_match {
        group_title.color(if ui.visuals().dark_mode {
            Color32::from_gray(164)
        } else {
            Color32::from_gray(92)
        })
    } else {
        group_title
    }
}

// Render the existing menu entries without using egui's hover-driven menu bar
// state. A selection of None is different from not selecting anything.
fn palette_options(ui: &mut Ui, selected_color: Option<&str>) -> Option<Option<String>> {
    let mut requested_color = None;
    if mod_list_style::color_menu_option(ui, None, "None", selected_color.is_none()) {
        requested_color = Some(None);
    }
    for &(key, label) in mod_list_style::COLOR_OPTIONS {
        if mod_list_style::color_menu_option(ui, Some(key), label, selected_color == Some(key)) {
            requested_color = Some(Some(key.to_owned()));
        }
    }
    requested_color
}

fn palette_button(
    ui: &mut Ui,
    popup_id: egui::Id,
    selected_color: Option<&str>,
) -> (egui::Response, Option<Option<String>>) {
    ui.spacing_mut().button_padding = egui::vec2(2.0, 0.0);
    ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;

    let response = ui
        .push_id(popup_id.with("button"), |ui| {
            ui.add(egui::Button::image(
                egui::Image::new(egui::include_image!(
                    "../../../../assets/icons/group_palette.svg"
                ))
                .fit_to_exact_size(egui::vec2(15.0, 15.0))
                .tint(mod_list_style::swatch_color(
                    selected_color,
                    ui.visuals().dark_mode,
                )),
            ))
        })
        .inner;

    // Toggle exactly once, on release. No hover interaction can open the popup.
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }

    if !ui.memory(|memory| memory.is_popup_open(popup_id)) {
        return (response.on_hover_text("Folder color"), None);
    }
    if !ui.is_rect_visible(response.rect) {
        ui.memory_mut(|memory| memory.close_popup());
        return (response, None);
    }

    // Keep the popup clear of its own trigger, even near the bottom of the
    // window. Only add an internal scrollbar when the full palette cannot fit.
    let row_count = (mod_list_style::COLOR_OPTIONS.len() + 1) as f32;
    let content_height = row_count * mod_list_style::COLOR_MENU_ROW_HEIGHT
        + (row_count - 1.0) * ui.spacing().item_spacing.y;
    let frame_height = egui::Frame::popup(ui.style()).total_margin().sum().y;
    let screen = ui.ctx().screen_rect();
    let below = screen.bottom() - response.rect.bottom();
    let above = response.rect.top() - screen.top();
    let (direction, available_height) = if below >= content_height + frame_height || below >= above
    {
        (egui::AboveOrBelow::Below, below)
    } else {
        (egui::AboveOrBelow::Above, above)
    };
    let max_content_height =
        (available_height - frame_height - 2.0).max(mod_list_style::COLOR_MENU_ROW_HEIGHT);

    let requested_color = egui::popup::popup_above_or_below_widget(
        ui,
        popup_id,
        &response,
        direction,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            if content_height > max_content_height {
                mod_list_style::with_mod_list_scroll_style(ui, |ui| {
                    ui.set_min_width(
                        mod_list_style::COLOR_MENU_ROW_WIDTH
                            + ui.spacing().scroll.allocated_width(),
                    );
                    egui::ScrollArea::vertical()
                        .max_height(max_content_height)
                        .min_scrolled_height(0.0)
                        .show(ui, |ui| palette_options(ui, selected_color))
                        .inner
                })
            } else {
                palette_options(ui, selected_color)
            }
        },
    )
    .flatten();

    if requested_color.is_some() && ui.memory(|memory| memory.is_popup_open(popup_id)) {
        ui.memory_mut(|memory| memory.close_popup());
    }
    (response, requested_color)
}

// A double Option distinguishes "no selection" from the "None" color option.
#[allow(clippy::too_many_arguments)]
pub(in crate::gui) fn render_contents(
    ui: &mut Ui,
    palette_popup_id: egui::Id,
    group_title: RichText,
    group_member_count: usize,
    unavailable_group_tooltip: Option<&str>,
    group_has_error: bool,
    group_has_error_or_unavailable: bool,
    group_update_count: usize,
    selected_color: Option<&str>,
    group_description: Option<&str>,
) -> (egui::Response, Option<Option<String>>, bool, bool) {
    let title_response = ui
        .add(egui::Label::new(group_title).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.label(
        RichText::new(format!(
            "{} mod{}",
            group_member_count,
            if group_member_count == 1 { "" } else { "s" }
        ))
        .small()
        .weak(),
    );
    let mut error_clicked = unavailable_group_tooltip.is_some_and(|tooltip| {
        let badge = if group_has_error {
            icon_buttons::mod_row_error_badge(ui)
        } else if group_has_error_or_unavailable {
            icon_buttons::mod_row_unavailable_badge(ui)
        } else {
            icon_buttons::mod_row_fix_overridden_badge(ui)
        };
        icon_buttons::mod_row_issue_tooltip(badge, tooltip, group_has_error).clicked()
    });

    if unavailable_group_tooltip.is_none() && group_update_count > 0 {
        error_clicked = icon_buttons::mod_row_update_badge(
            ui,
            &crate::gui::mod_updates::UpdateTooltip::Summary(format!(
                "{group_update_count} mod update{} available",
                if group_update_count == 1 { "" } else { "s" }
            )),
        )
        .clicked();
    }

    let mut requested_color: Option<Option<String>> = None;
    let mut remove_description = false;
    // Right-aligned palette and help icon, preserving the original order.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        requested_color = ui
            .scope(|ui| palette_button(ui, palette_popup_id, selected_color).1)
            .inner;
        if let Some(description) = group_description {
            let group_tint = selected_color
                .map(|color| mod_list_style::swatch_color(Some(color), ui.visuals().dark_mode));
            remove_description = description_help_button(ui, description, group_tint);
        }
    });
    (
        title_response,
        requested_color,
        remove_description,
        error_clicked,
    )
}

#[cfg(test)]
mod group_palette_interaction_tests {
    use super::*;

    fn popup_id(index: usize) -> egui::Id {
        egui::Id::new(("mintfixed-group-color-popup-test", index))
    }

    struct Frame {
        buttons: [egui::Rect; 2],
        selected: [Option<Option<String>>; 2],
        list_right: f32,
        viewport: egui::Rect,
    }

    fn frame(ctx: &egui::Context, overflow: bool, events: Vec<egui::Event>) -> Frame {
        let mut result = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let original = ui.spacing().scroll;
                    let list_right = ui.available_rect_before_wrap().right();
                    let output = mod_list_style::with_mod_list_scroll_style(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(100.0)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let rows = std::array::from_fn(|index| {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("Folder {index}"));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.scope(|ui| {
                                                    palette_button(ui, popup_id(index), Some("red"))
                                                })
                                                .inner
                                            },
                                        )
                                        .inner
                                    })
                                    .inner
                                });
                                if overflow {
                                    ui.allocate_space(egui::vec2(1.0, 180.0));
                                }
                                rows
                            })
                    });
                    assert_eq!(ui.spacing().scroll, original);
                    let [(first, first_color), (second, second_color)] = output.inner;
                    result = Some(Frame {
                        buttons: [first.rect, second.rect],
                        selected: [first_color, second_color],
                        list_right,
                        viewport: output.inner_rect,
                    });
                });
            },
        );
        result.expect("rendered folder palettes")
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.0);
        egui_extras::install_image_loaders(&ctx);
        ctx
    }

    fn open(ctx: &egui::Context, index: usize) -> bool {
        ctx.memory(|memory| memory.is_popup_open(popup_id(index)))
    }

    fn click(ctx: &egui::Context, overflow: bool, pos: egui::Pos2) -> Frame {
        frame(ctx, overflow, vec![egui::Event::PointerMoved(pos)]);
        frame(
            ctx,
            overflow,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let release = frame(
            ctx,
            overflow,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(ctx, overflow, vec![]);
        release
    }

    #[test]
    fn group_color_button_stays_outside_scrollbar_gutter() {
        let ctx = context();
        frame(&ctx, true, vec![]);
        let view = frame(&ctx, true, vec![]);
        assert!(view.list_right - view.viewport.right() >= 9.5);
        let bar_left = view.list_right - 6.0;
        for button in view.buttons {
            assert!(button.right() <= view.viewport.right() + 0.5);
            assert!(bar_left - button.right() >= 3.5);
        }
    }

    #[test]
    fn group_color_popup_toggles_with_and_without_scrollbar() {
        for overflow in [false, true] {
            let ctx = context();
            frame(&ctx, overflow, vec![]);
            let view = frame(&ctx, overflow, vec![]);
            let button = view.buttons[0].center();

            click(&ctx, overflow, button);
            assert!(open(&ctx, 0));
            if overflow {
                let scrollbar = egui::pos2(view.list_right - 2.0, button.y);
                frame(&ctx, overflow, vec![egui::Event::PointerMoved(scrollbar)]);
                assert!(
                    open(&ctx, 0),
                    "hovering the scrollbar must not toggle the popup"
                );
            }
            click(&ctx, overflow, button);
            assert!(!open(&ctx, 0), "second click must close, not reopen");
            frame(&ctx, overflow, vec![egui::Event::PointerMoved(button)]);
            assert!(!open(&ctx, 0), "hover must not reopen a closed popup");
            click(&ctx, overflow, button);
            assert!(open(&ctx, 0), "button must still be usable");

            click(&ctx, overflow, egui::pos2(20.0, 550.0));
            assert!(!open(&ctx, 0), "outside click must close");
            click(&ctx, overflow, button);
            assert!(open(&ctx, 0));
            frame(
                &ctx,
                overflow,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!open(&ctx, 0), "Escape must close");
        }
    }

    #[test]
    fn group_color_popup_switches_groups_and_closes_after_selection() {
        let ctx = context();
        frame(&ctx, true, vec![]);
        let view = frame(&ctx, true, vec![]);
        click(&ctx, true, view.buttons[1].center());
        assert!(open(&ctx, 1));
        click(&ctx, true, view.buttons[0].center());
        assert!(open(&ctx, 0));
        assert!(!open(&ctx, 1));

        // Click the actual "None" row in the rendered popup.
        let popup = ctx
            .memory(|memory| memory.area_rect(popup_id(0)))
            .expect("visible palette popup");
        let margin = egui::Frame::popup(&ctx.style()).total_margin();
        let none_row = popup.min
            + egui::vec2(
                margin.left + mod_list_style::COLOR_MENU_ROW_WIDTH / 2.0,
                margin.top + mod_list_style::COLOR_MENU_ROW_HEIGHT / 2.0,
            );
        let release = click(&ctx, true, none_row);
        assert_eq!(release.selected[0], Some(None));
        assert_eq!(release.selected[1], None);
        assert!(!open(&ctx, 0), "selection must close");
    }
}
