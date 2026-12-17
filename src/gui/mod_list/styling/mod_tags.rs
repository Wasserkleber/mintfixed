// mod.io approval, requirement, and category badges displayed on mod rows.
use crate::gui::*;

// egui 0.31's disabled-hover tooltip checks the full Response::rect,
// not the clipped interaction rectangle. An off-screen tag can therefore
// display its tooltip over the bottom toolbar (on the same egui layer).
fn tag_tooltip_target(response: &egui::Response) -> bool {
    response.ctx.input(|input| input.pointer.has_pointer())
        && response
            .ctx
            .rect_contains_pointer(response.layer_id, response.interact_rect)
}

pub(in crate::gui) fn render_mod_tags(
    ui: &mut Ui,
    info: &ModInfo,
    search_string: &str,
    scroll_to_match: &mut bool,
) {
    if let Some(ModioTags {
        qol,
        gameplay,
        audio,
        visual,
        framework,
        required_status,
        approval_status,
        versions: _,
    }) = info.modio_tags.as_ref()
    {
        let mut mk_searchable_modio_tag =
            |tag_str: &str, ui: &mut Ui, color: Option<egui::Color32>, hover_str: Option<&str>| {
                let search = searchable_text(tag_str, search_string, {
                    TextFormat {
                        color: if color.is_some() {
                            Color32::BLACK
                        } else {
                            Color32::GRAY
                        },

                        ..Default::default()
                    }
                });

                let button = if let Some(color) = color {
                    egui::Button::new(search.job)
                        .small()
                        .fill(color)
                        .stroke(egui::Stroke::NONE)
                } else {
                    egui::Button::new(search.job)
                        .small()
                        .stroke(egui::Stroke::NONE)
                };

                let res = ui.add_enabled(false, button);
                let res = if let Some(hover_str) = hover_str
                    && tag_tooltip_target(&res)
                {
                    res.on_disabled_hover_text(hover_str)
                } else {
                    res
                };

                if search.is_match && *scroll_to_match {
                    res.scroll_to_me(None);
                    *scroll_to_match = false;
                }
            };

        match approval_status {
            ApprovalStatus::Verified => {
                mk_searchable_modio_tag(
                    "Verified",
                    ui,
                    Some(egui::Color32::LIGHT_GREEN),
                    Some("Does not contain any gameplay affecting features or changes"),
                );
            }
            ApprovalStatus::Approved => {
                mk_searchable_modio_tag(
                    "Approved",
                    ui,
                    Some(egui::Color32::LIGHT_BLUE),
                    Some("Contains gameplay affecting features or changes"),
                );
            }
            ApprovalStatus::Sandbox => {
                mk_searchable_modio_tag(
                    "Sandbox",
                    ui,
                    Some(egui::Color32::LIGHT_YELLOW),
                    Some(
                        "Contains significant, possibly progression breaking, changes to gameplay",
                    ),
                );
            }
        }

        match required_status {
            RequiredStatus::RequiredByAll => {
                mk_searchable_modio_tag(
                    "RequiredByAll",
                    ui,
                    Some(egui::Color32::LIGHT_RED),
                    Some("All lobby members must use this mod for it to work correctly!"),
                );
            }
            RequiredStatus::Optional => {
                mk_searchable_modio_tag(
                    "Optional",
                    ui,
                    None,
                    Some("Clients are not required to install this mod to function"),
                );
            }
        }

        if *qol {
            mk_searchable_modio_tag("QoL", ui, None, None);
        }
        if *gameplay {
            mk_searchable_modio_tag("Gameplay", ui, None, None);
        }
        if *audio {
            mk_searchable_modio_tag("Audio", ui, None, None);
        }
        if *visual {
            mk_searchable_modio_tag("Visual", ui, None, None);
        }
        if *framework {
            mk_searchable_modio_tag("Framework", ui, None, None);
        }
    }
}

#[cfg(test)]
mod tag_tooltip_tests {
    use super::*;

    #[test]
    fn disabled_tag_tooltips_require_a_visible_pointer_target() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let viewport = egui::Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(380.0, 200.0));
        let partly_visible =
            egui::Rect::from_min_max(egui::pos2(100.0, 190.0), egui::pos2(180.0, 220.0));
        let offscreen =
            egui::Rect::from_min_max(egui::pos2(100.0, 240.0), egui::pos2(180.0, 270.0));

        // Prime the background layer before testing its pointer hit area.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |_| {});
            },
        );

        for (event, expected) in [
            (egui::Event::PointerMoved(egui::pos2(120.0, 195.0)), true),
            // Same badge rectangle, but below the scroll area's clipped edge.
            (egui::Event::PointerMoved(egui::pos2(120.0, 215.0)), false),
            // Entirely hidden badge behind the bottom toolbar.
            (egui::Event::PointerMoved(egui::pos2(120.0, 250.0)), false),
            (egui::Event::PointerMoved(egui::pos2(185.0, 195.0)), false),
            (egui::Event::PointerMoved(egui::pos2(120.0, 195.0)), true),
            (egui::Event::PointerGone, false),
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.scope(|ui| {
                            ui.shrink_clip_rect(viewport);
                            ui.disable();
                            let partial = ui.interact(
                                partly_visible,
                                ui.id().with("partial-tag"),
                                egui::Sense::hover(),
                            );
                            let hidden = ui.interact(
                                offscreen,
                                ui.id().with("hidden-tag"),
                                egui::Sense::hover(),
                            );
                            assert!(!partial.enabled());
                            assert!(!hidden.enabled());
                            assert_eq!(tag_tooltip_target(&partial), expected);
                            assert!(!tag_tooltip_target(&hidden));
                        });
                    });
                },
            );
        }
    }
}
