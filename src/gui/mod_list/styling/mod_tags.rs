// mod.io approval, requirement, and category badges displayed on mod rows.
use crate::gui::*;
use crate::state::config::ModTagDisplay;

// egui 0.31's disabled-hover tooltip checks the full Response::rect,
// not the clipped interaction rectangle. An off-screen tag can therefore
// display its tooltip over the bottom toolbar (on the same egui layer).
fn tag_tooltip_target(response: &egui::Response) -> bool {
    response.ctx.input(|input| input.pointer.has_pointer())
        && response
            .ctx
            .rect_contains_pointer(response.layer_id, response.interact_rect)
}

struct Tag {
    name: &'static str,
    /// What is drawn: the name, or letters for it.
    text: &'static str,
    color: Option<Color32>,
    hint: Option<&'static str>,
}

/// A mod's tags, from right to left.
fn tags(info: &ModInfo, display: ModTagDisplay) -> Vec<Tag> {
    let Some(tags) = info.modio_tags.as_ref() else {
        return Vec::new();
    };
    let short = match display {
        ModTagDisplay::Full => false,
        ModTagDisplay::Short => true,
        ModTagDisplay::Off => return Vec::new(),
    };
    let colored = |name, letters, color, hint| Tag {
        name,
        text: if short { letters } else { name },
        color: Some(color),
        hint: Some(hint),
    };
    let approval = match tags.approval_status {
        ApprovalStatus::Verified => colored(
            "Verified",
            "V",
            Color32::LIGHT_GREEN,
            "No gameplay-affecting changes.",
        ),
        ApprovalStatus::Approved => colored(
            "Approved",
            "A",
            Color32::LIGHT_BLUE,
            "Contains gameplay-affecting changes.",
        ),
        ApprovalStatus::Sandbox => colored(
            "Sandbox",
            "S",
            Color32::LIGHT_YELLOW,
            "Significant gameplay changes; may break progression.",
        ),
    };
    let required = match tags.required_status {
        RequiredStatus::RequiredByAll => colored(
            "RequiredByAll",
            "RBA",
            Color32::LIGHT_RED,
            "All lobby members must use this mod for it to work.",
        ),
        RequiredStatus::Optional => Tag {
            name: "Optional",
            text: "Optional",
            color: None,
            hint: Some("Clients do not need to install this mod."),
        },
    };
    let categories = [
        (tags.qol, "QoL"),
        (tags.gameplay, "Gameplay"),
        (tags.audio, "Audio"),
        (tags.visual, "Visual"),
        (tags.framework, "Framework"),
    ];
    let categories = categories
        .into_iter()
        .filter(|(set, _)| *set)
        .map(|(_, name)| Tag {
            name,
            text: name,
            color: None,
            hint: None,
        });
    [approval, required]
        .into_iter()
        .chain(categories)
        .filter(|tag| !short || tag.color.is_some())
        .collect()
}

/// Single letters share the width of the widest one, so they line up below each other.
fn tag_width(ui: &Ui, tag: &Tag) -> f32 {
    let width = |text| crate::gui::widget_style::text_width(ui, text, egui::FontId::default());
    let text = if tag.text.len() == 1 {
        ["V", "A", "S"].map(width).into_iter().fold(0.0, f32::max)
    } else {
        width(tag.text)
    };
    (text + 2.0 * ui.spacing().button_padding.x).ceil()
}

/// The space all tags of a mod take up, with the gap before each one.
pub(in crate::gui) fn mod_tags_width(ui: &Ui, info: &ModInfo, display: ModTagDisplay) -> f32 {
    tags(info, display)
        .iter()
        .map(|tag| tag_width(ui, tag) + ui.spacing().item_spacing.x)
        .sum()
}

pub(in crate::gui) fn render_mod_tags(
    ui: &mut Ui,
    info: &ModInfo,
    display: ModTagDisplay,
    search_string: &str,
    scroll_to_match: &mut bool,
) {
    for tag in tags(info, display) {
        // Letters are found by the tag's name, not by the letters themselves.
        let search_string = if tag.text == tag.name {
            search_string
        } else if !search_string.is_empty()
            && tag
                .name
                .to_lowercase()
                .contains(&search_string.to_lowercase())
        {
            tag.text
        } else {
            ""
        };
        let format = TextFormat {
            color: if tag.color.is_some() {
                Color32::BLACK
            } else {
                Color32::GRAY
            },
            ..Default::default()
        };
        let search = searchable_text(tag.text, search_string, format);
        let mut button = egui::Button::new(search.job)
            .small()
            .stroke(egui::Stroke::NONE);
        if let Some(color) = tag.color {
            button = button.fill(color);
        }
        let mut res = if tag.text.len() == 1 {
            let height = ui.fonts(|fonts| fonts.row_height(&egui::FontId::default()));
            let size = egui::vec2(tag_width(ui, &tag), height);
            let centered = Layout::top_down(Align::Center).with_cross_justify(true);
            ui.allocate_ui_with_layout(size, centered, |ui| ui.add_enabled(false, button))
                .inner
        } else {
            ui.add_enabled(false, button)
        };
        if let Some(hint) = tag.hint
            && tag_tooltip_target(&res)
        {
            res = if tag.text == tag.name {
                res.on_disabled_hover_text(hint)
            } else {
                res.on_disabled_hover_text(format!("{}: {hint}", tag.name))
            };
        }
        if search.is_match && *scroll_to_match {
            res.scroll_to_me(None);
            *scroll_to_match = false;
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

#[cfg(test)]
mod tag_display_tests {
    use super::*;
    use crate::providers::{ModResolution, ModSpecification};

    #[test]
    fn short_tags_are_letters_for_the_coloured_ones_only() {
        let info = |approval_status, required_status| ModInfo {
            provider: "modio",
            name: "Mod".into(),
            spec: ModSpecification::new("mod".into()),
            versions: vec![],
            resolution: ModResolution::resolvable("mod".into()),
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_tags: Some(mint_lib::mod_info::ModioTags {
                qol: false,
                gameplay: true,
                audio: false,
                visual: false,
                framework: false,
                versions: Default::default(),
                required_status,
                approval_status,
            }),
            modio_id: None,
        };
        let shown = |info: &ModInfo, display| -> Vec<&'static str> {
            tags(info, display).iter().map(|tag| tag.text).collect()
        };
        let all = info(ApprovalStatus::Sandbox, RequiredStatus::RequiredByAll);
        assert_eq!(
            shown(&all, ModTagDisplay::Full),
            ["Sandbox", "RequiredByAll", "Gameplay"]
        );
        assert_eq!(shown(&all, ModTagDisplay::Short), ["S", "RBA"]);
        assert!(shown(&all, ModTagDisplay::Off).is_empty());
        for (approval, letter) in [
            (ApprovalStatus::Verified, "V"),
            (ApprovalStatus::Approved, "A"),
        ] {
            let info = info(approval, RequiredStatus::Optional);
            assert_eq!(shown(&info, ModTagDisplay::Short), [letter]);
        }
    }
}
