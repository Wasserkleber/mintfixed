//! Top-level navigation shared by all pages.
use crate::gui::App;
use eframe::egui;

const MIN_TAB_HEIGHT: f32 = 26.0;
const HEADER_MARGIN_X: i8 = 5;
const HEADER_MARGIN_TOP: i8 = 2;
const TAB_TOP_ACCENT_HEIGHT: f32 = 2.0;
const TAB_ICON_SIZE: f32 = 16.0;
const TAB_ICON_GAP: f32 = 6.0;
const TAB_GAP: f32 = 2.0;
const TAB_HORIZONTAL_PADDING: f32 = 11.0;
const TAB_HOVER_SECONDS: f32 = 0.15;

// Center content in the full tab, independent of the selected accent strip.
fn tab_content_rects(rect: egui::Rect, text_size: egui::Vec2) -> (egui::Rect, egui::Pos2) {
    let content_width = TAB_ICON_SIZE + TAB_ICON_GAP + text_size.x;
    let x = rect.center().x - content_width * 0.5;
    let y = rect.center().y;
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(x, y - TAB_ICON_SIZE * 0.5),
        egui::Vec2::splat(TAB_ICON_SIZE),
    );
    let text_pos = egui::pos2(icon_rect.right() + TAB_ICON_GAP, y - text_size.y * 0.5);
    (icon_rect, text_pos)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::gui) enum MainTab {
    #[default]
    Mods,
    Settings,
    History,
    Diagnostics,
    Bitfix,
    CrashReporter,
    NativeMods,
    Help,
}

impl MainTab {
    pub(in crate::gui) fn shows_mods_toolbar(self) -> bool {
        matches!(self, Self::Mods)
    }
}

// Match Mintfixed's existing toggle-switch palette.
fn navigation_accent(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(49, 126, 89)
    } else {
        egui::Color32::from_rgb(45, 119, 82)
    }
}

fn navigation_strip_fill(visuals: &egui::Visuals) -> egui::Color32 {
    crate::gui::widget_style::blend(visuals.panel_fill, visuals.text_color(), 8)
}

// Match enabled toolbar controls, without making inactive tabs look disabled.
fn navigation_foreground(visuals: &egui::Visuals, selected: bool, enabled: bool) -> egui::Color32 {
    let contrast = if visuals.dark_mode {
        egui::Color32::WHITE
    } else {
        egui::Color32::BLACK
    };
    if enabled {
        crate::gui::widget_style::blend(
            visuals.text_color(),
            contrast,
            if selected { 72 } else { 45 },
        )
    } else {
        crate::gui::widget_style::blend(visuals.text_color(), navigation_strip_fill(visuals), 55)
    }
}

fn navigation_background(visuals: &egui::Visuals, selected: bool, hover: f32) -> egui::Color32 {
    let strip = navigation_strip_fill(visuals);
    let contrast = if visuals.dark_mode {
        egui::Color32::WHITE
    } else {
        egui::Color32::BLACK
    };
    let (base, strength) = if selected {
        (
            crate::gui::widget_style::blend(strip, navigation_accent(visuals.dark_mode), 35),
            5,
        )
    } else {
        (crate::gui::widget_style::blend(strip, contrast, 12), 20)
    };
    crate::gui::widget_style::blend(
        base,
        contrast,
        (hover.clamp(0.0, 1.0) * strength as f32).round() as u16,
    )
}

fn navigation_tab(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    icon: egui::Image<'_>,
    alert: bool,
) -> egui::Response {
    let enabled = ui.is_enabled();
    // An unread alert tints the tab itself, so it needs no extra width.
    let alert = alert && enabled && !selected;
    let mut foreground = navigation_foreground(ui.visuals(), selected, enabled);
    if alert {
        foreground = crate::gui::widget_style::blend(foreground, ui.visuals().error_fg_color, 70);
    }
    let accent = navigation_accent(ui.visuals().dark_mode);
    let icon_color = if selected && enabled {
        crate::gui::widget_style::blend(foreground, accent, 22)
    } else {
        foreground
    };
    let mut font = egui::TextStyle::Button.resolve(ui.style());
    font.size = font.size.max(13.5);
    // Use the same capital-height reference for all labels. This preserves a
    // common baseline while aligning the visible glyphs with the SVG centers.
    let reference = ui
        .painter()
        .layout_no_wrap("H".to_owned(), font.clone(), foreground);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, foreground);
    let text_size = galley.size();
    let width = TAB_ICON_SIZE + TAB_ICON_GAP + text_size.x + 2.0 * TAB_HORIZONTAL_PADDING;
    let height = ui.spacing().interact_size.y.max(MIN_TAB_HEIGHT);
    // Use one clickable, focusable tab rectangle and paint its contents separately.
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("navigation-hover"),
        enabled && response.hovered(),
        if ui.style().animation_time > 0.0 {
            TAB_HOVER_SECONDS
        } else {
            0.0
        },
    );
    let rounding = egui::CornerRadius {
        nw: 4,
        ne: 4,
        sw: 0,
        se: 0,
    };
    let mut fill = navigation_background(ui.visuals(), selected, if enabled { hover } else { 0.0 });
    if alert {
        fill = crate::gui::widget_style::blend(fill, ui.visuals().error_fg_color, 14);
    }
    ui.painter().rect_filled(rect, rounding, fill);
    if selected {
        // A subtle theme-relative fill and green accent identify the selected tab.
        // Do not outline its sides: the selection should merge into the panel.
        let accent_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.right(), rect.top() + TAB_TOP_ACCENT_HEIGHT),
        );
        // Match the tab edges, with a lightly rounded top accent.
        ui.painter().rect_filled(
            accent_rect,
            egui::CornerRadius {
                nw: 2,
                ne: 2,
                sw: 0,
                se: 0,
            },
            accent,
        );
    }
    // Align the actual SVG and capital-height center, not the font line box.
    // Keep a shared baseline and avoid shifting geometry on selection or hover.
    let (icon_rect, mut text_pos) = tab_content_rects(rect, text_size);
    let rect_for_icon =
        crate::gui::widget_style::pixel_icon_rect(icon_rect, ui.ctx().pixels_per_point());
    text_pos.y = rect_for_icon.center().y - reference.mesh_bounds.center().y;
    if ui.is_rect_visible(rect) {
        icon.fit_to_exact_size(rect_for_icon.size())
            .tint(icon_color)
            .paint_at(ui, rect_for_icon);
        ui.painter().galley(text_pos, galley, foreground);
    }
    if response.has_focus() && ui.is_enabled() && !selected {
        ui.painter().rect_stroke(
            rect.shrink(2.0),
            3.0,
            egui::Stroke::new(1.0_f32, accent),
            egui::StrokeKind::Inside,
        );
    }
    response
}

fn navigation_header(
    ctx: &egui::Context,
    active: &mut MainTab,
    enabled: bool,
    unread_crash: bool,
    updates: Option<&crate::gui::UpdateUiState>,
) -> [egui::Rect; 8] {
    let style = ctx.style();
    let tab_height = style.spacing.interact_size.y.max(MIN_TAB_HEIGHT);
    let header_height = tab_height + f32::from(HEADER_MARGIN_TOP);
    let strip = navigation_strip_fill(&style.visuals);
    egui::TopBottomPanel::top("mintfixed_navigation_header")
        .resizable(false)
        .exact_height(header_height)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(strip).inner_margin(egui::Margin {
            left: HEADER_MARGIN_X,
            right: HEADER_MARGIN_X,
            top: HEADER_MARGIN_TOP,
            bottom: 0,
        }))
        .show(ctx, |ui| {
            if !enabled {
                ui.disable();
            }
            let bounds = ui.max_rect();
            let divider =
                egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color);
            let previous = *active;
            let mut next = previous;
            let rects = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = TAB_GAP;
                    // Keep selection visuals consistent during the entire row draw.
                    let mut draw_tab = |ui: &mut egui::Ui,
                                        tab: MainTab,
                                        label: &str,
                                        icon: egui::Image<'_>,
                                        alert: bool| {
                        let response = navigation_tab(ui, previous == tab, label, icon, alert);
                        if response.clicked() {
                            next = tab;
                            ui.ctx().request_repaint();
                        }
                        response.rect
                    };
                    let mods = draw_tab(
                        ui,
                        MainTab::Mods,
                        "Mods",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/navigation_mods.svg"
                        )),
                        false,
                    );
                    let history = draw_tab(
                        ui,
                        MainTab::History,
                        "History",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/navigation_history.svg"
                        )),
                        false,
                    );
                    let bitfix = draw_tab(
                        ui,
                        MainTab::Bitfix,
                        "Bitfix",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/navigation_bitfix.svg"
                        )),
                        false,
                    );
                    let native_mods = draw_tab(
                        ui,
                        MainTab::NativeMods,
                        "DLLs",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/native_mods.svg"
                        )),
                        false,
                    );
                    let diagnostics = draw_tab(
                        ui,
                        MainTab::Diagnostics,
                        "Diagnostics",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/navigation_diagnostics.svg"
                        )),
                        false,
                    );
                    let crash_reporter = draw_tab(
                        ui,
                        MainTab::CrashReporter,
                        "Crash Reporter",
                        egui::Image::new(egui::include_image!("../../../assets/icons/crash.svg")),
                        unread_crash,
                    );
                    let settings = draw_tab(
                        ui,
                        MainTab::Settings,
                        "Settings",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/settings.svg"
                        )),
                        false,
                    );
                    let help = draw_tab(
                        ui,
                        MainTab::Help,
                        "Help",
                        egui::Image::new(egui::include_image!(
                            "../../../assets/icons/navigation_help.svg"
                        )),
                        false,
                    );
                    [
                        mods,
                        history,
                        bitfix,
                        native_mods,
                        diagnostics,
                        crash_reporter,
                        settings,
                        help,
                    ]
                })
                .inner;
            if let Some(updates) = updates {
                crate::gui::dialogs::update::indicator(ui, updates, rects[7].right(), bounds);
            }
            let selected_index = match previous {
                MainTab::Mods => 0,
                MainTab::History => 1,
                MainTab::Bitfix => 2,
                MainTab::NativeMods => 3,
                MainTab::Diagnostics => 4,
                MainTab::CrashReporter => 5,
                MainTab::Settings => 6,
                MainTab::Help => 7,
            };
            let selected = rects[selected_index];
            let divider = egui::Stroke::new(
                1.0_f32,
                crate::gui::widget_style::blend(divider.color, strip, 25),
            );
            let y = selected.bottom() - 0.5;
            // Paint after the tab fills, so inactive backgrounds cannot obscure the divider.
            ui.painter().line_segment(
                [
                    egui::pos2(bounds.left() - f32::from(HEADER_MARGIN_X), y),
                    egui::pos2(selected.left(), y),
                ],
                divider,
            );
            ui.painter().line_segment(
                [
                    egui::pos2(selected.right(), y),
                    egui::pos2(
                        (bounds.right() + f32::from(HEADER_MARGIN_X)).max(selected.right()),
                        y,
                    ),
                ],
                divider,
            );
            *active = next;
            rects
        })
        .inner
}

impl App {
    pub(in crate::gui) const PAGE_HEADER_GAP: f32 = 3.0;

    // Keep the gap below the shared navigation compact on every page.
    pub(in crate::gui) fn navigation_page_panel(ctx: &egui::Context) -> egui::CentralPanel {
        let mut frame = egui::Frame::central_panel(&ctx.style());
        frame.inner_margin.top = 3;
        egui::CentralPanel::default().frame(frame)
    }

    pub(in crate::gui) fn frame_navigation(&mut self, ctx: &egui::Context) {
        let shortcut = egui::Id::new("mintfixed_open_crash_reporter_tab");
        let requested = ctx.data_mut(|data| {
            let requested = data.get_temp::<bool>(shortcut).unwrap_or(false);
            data.remove::<bool>(shortcut);
            requested
        });
        if requested && self.consolidation.is_none() {
            self.main_tab = MainTab::CrashReporter;
        }
        let _ = navigation_header(
            ctx,
            &mut self.main_tab,
            self.consolidation.is_none(),
            self.recent_crash.is_some(),
            Some(&self.update_state),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> egui::Context {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx
    }

    fn draw(
        ctx: &egui::Context,
        active: &mut MainTab,
        enabled: bool,
        events: Vec<egui::Event>,
    ) -> [egui::Rect; 8] {
        let mut rects = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 500.0), // DEFAULT_WINDOW_SIZE
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                rects = Some(navigation_header(ctx, active, enabled, false, None));
            },
        );
        rects.unwrap()
    }

    fn click(ctx: &egui::Context, active: &mut MainTab, enabled: bool, pos: egui::Pos2) {
        for pressed in [true, false] {
            draw(
                ctx,
                active,
                enabled,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn navigation_enabled_tabs_have_clearer_contrast_and_hover_feedback() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let strip = navigation_strip_fill(&visuals);
            let distance = |color: egui::Color32| {
                u16::from(color.r().abs_diff(strip.r()))
                    + u16::from(color.g().abs_diff(strip.g()))
                    + u16::from(color.b().abs_diff(strip.b()))
            };
            assert!(
                distance(navigation_foreground(&visuals, false, true))
                    > distance(navigation_foreground(&visuals, false, false))
            );
            assert!(
                distance(navigation_foreground(&visuals, true, true))
                    >= distance(navigation_foreground(&visuals, false, true))
            );
            assert_ne!(navigation_background(&visuals, false, 0.0), strip);
            assert_ne!(
                navigation_background(&visuals, false, 0.0),
                navigation_background(&visuals, false, 1.0)
            );
            assert_ne!(
                navigation_background(&visuals, true, 0.0),
                navigation_background(&visuals, false, 0.0)
            );
        }
    }

    #[test]
    fn navigation_icons_fit_below_the_accent() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80.0, MIN_TAB_HEIGHT));
        let (icon, _) = tab_content_rects(rect, egui::vec2(30.0, 15.0));
        assert_eq!(icon.size(), egui::Vec2::splat(16.0));
        assert!(icon.top() >= rect.top() + TAB_TOP_ACCENT_HEIGHT);
        assert!(icon.bottom() <= rect.bottom());
        assert_eq!(icon.center().y, rect.center().y);
    }

    #[test]
    fn navigation_content_is_centered_in_the_full_tab() {
        for text_width in [25.0, 70.0, 110.0] {
            let text_size = egui::vec2(text_width, 13.0);
            let width = TAB_ICON_SIZE + TAB_ICON_GAP + text_width + 2.0 * TAB_HORIZONTAL_PADDING;
            let rect =
                egui::Rect::from_min_size(egui::pos2(20.0, 3.0), egui::vec2(width, MIN_TAB_HEIGHT));
            let (icon, text) = tab_content_rects(rect, text_size);
            let y = rect.center().y;
            assert_eq!(icon.left() - rect.left(), TAB_HORIZONTAL_PADDING);
            assert_eq!(rect.right() - (text.x + text_width), TAB_HORIZONTAL_PADDING);
            assert_eq!(text.x - icon.right(), TAB_ICON_GAP);
            assert_eq!(icon.center().y, y);
            assert_eq!(text.y + text_size.y * 0.5, y);
        }
    }

    #[test]
    fn navigation_uses_distinct_content_sized_tabs() {
        let ctx = test_context();
        let mut active = MainTab::Mods;
        let rects = draw(&ctx, &mut active, true, vec![]);
        assert!(rects.iter().all(|rect| rect.height() >= MIN_TAB_HEIGHT));
        assert!(rects[0].width() < rects[4].width());
        assert!(rects[2].width() < rects[5].width());
        for pair in rects.windows(2) {
            let gap = pair[1].left() - pair[0].right();
            assert!((gap - TAB_GAP).abs() <= 0.5);
        }
    }

    #[test]
    fn navigation_toolbar_is_visible_only_on_mods() {
        assert!(MainTab::Mods.shows_mods_toolbar());
        for tab in [
            MainTab::Settings,
            MainTab::History,
            MainTab::Diagnostics,
            MainTab::Bitfix,
            MainTab::CrashReporter,
            MainTab::NativeMods,
            MainTab::Help,
        ] {
            assert!(!tab.shows_mods_toolbar());
        }
    }

    #[test]
    fn navigation_defaults_to_mods_and_switches_all_tabs() {
        let ctx = test_context();
        let mut active = MainTab::default();
        assert_eq!(active, MainTab::Mods);
        let [
            mods,
            history,
            bitfix,
            native_mods,
            diagnostics,
            crash_reporter,
            settings,
            help,
        ] = draw(&ctx, &mut active, true, vec![]);
        for pair in [
            mods,
            history,
            bitfix,
            native_mods,
            diagnostics,
            crash_reporter,
            settings,
            help,
        ]
        .windows(2)
        {
            assert!((pair[1].left() - pair[0].right() - TAB_GAP).abs() <= 0.5);
        }
        click(&ctx, &mut active, true, settings.center());
        assert_eq!(active, MainTab::Settings);
        click(&ctx, &mut active, true, history.center());
        assert_eq!(active, MainTab::History);
        click(&ctx, &mut active, true, diagnostics.center());
        assert_eq!(active, MainTab::Diagnostics);
        click(&ctx, &mut active, true, bitfix.center());
        assert_eq!(active, MainTab::Bitfix);
        click(&ctx, &mut active, true, crash_reporter.center());
        assert_eq!(active, MainTab::CrashReporter);
        click(&ctx, &mut active, true, native_mods.center());
        assert_eq!(active, MainTab::NativeMods);
        // Settings sits immediately left of Help.
        assert!((help.left() - settings.right() - TAB_GAP).abs() <= 0.5);
        click(&ctx, &mut active, true, help.center());
        assert_eq!(active, MainTab::Help);
        click(&ctx, &mut active, true, mods.center());
        assert_eq!(active, MainTab::Mods);
    }

    #[test]
    fn navigation_is_disabled_during_consolidation() {
        let ctx = test_context();
        let mut active = MainTab::Mods;
        let [
            _,
            history,
            bitfix,
            native_mods,
            diagnostics,
            crash_reporter,
            settings,
            help,
        ] = draw(&ctx, &mut active, false, vec![]);
        click(&ctx, &mut active, false, settings.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, history.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, diagnostics.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, bitfix.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, crash_reporter.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, native_mods.center());
        assert_eq!(active, MainTab::Mods);
        click(&ctx, &mut active, false, help.center());
        assert_eq!(active, MainTab::Mods);
    }

    #[test]
    fn navigation_tab_geometry_is_stable_across_selection_and_themes() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = test_context();
            ctx.set_visuals(visuals);
            let mut active = MainTab::Mods;
            let before = draw(&ctx, &mut active, true, vec![]);
            assert!(before.iter().all(|rect| rect.height() >= MIN_TAB_HEIGHT));
            for tab in [
                MainTab::Settings,
                MainTab::History,
                MainTab::Diagnostics,
                MainTab::Bitfix,
                MainTab::CrashReporter,
                MainTab::NativeMods,
                MainTab::Help,
                MainTab::Mods,
            ] {
                active = tab;
                let after = draw(&ctx, &mut active, true, vec![]);
                assert_eq!(before, after);
            }
        }
    }

    #[test]
    fn check_updates_indicator_preserves_navigation_geometry() {
        use crate::gui::{UpdateUiState, message::ReleaseStatus};
        let mut active = MainTab::Mods;
        for width in [600.0, 900.0, 1300.0] {
            let ctx = test_context();
            let mut draw = |updates: Option<&UpdateUiState>| {
                let mut rects = None;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 480.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        rects = Some(navigation_header(ctx, &mut active, true, false, updates));
                    },
                );
                rects.unwrap()
            };
            let baseline = draw(None);
            let state = UpdateUiState::default();
            assert_eq!(baseline, draw(Some(&state)));
            let state = UpdateUiState {
                error: Some("offline".into()),
                ..Default::default()
            };
            assert_eq!(baseline, draw(Some(&state)));
            let state = UpdateUiState {
                status: Some(ReleaseStatus {
                    stable: Some(mint_lib::update::GitHubRelease {
                        tag_name: "mintfixed_123.456.789".into(),
                        prerelease: false,
                        draft: false,
                    }),
                    stable_new: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            assert_eq!(baseline, draw(Some(&state)));
        }
    }

    #[test]
    fn navigation_unread_crash_does_not_change_tab_geometry() {
        let ctx = test_context();
        let mut active = MainTab::Mods;
        let before = draw(&ctx, &mut active, true, vec![]);
        let mut after = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 500.0), // DEFAULT_WINDOW_SIZE: seven tabs
                )),
                ..Default::default()
            },
            |ctx| {
                after = Some(navigation_header(ctx, &mut active, true, true, None));
            },
        );
        assert_eq!(before, after.unwrap());
    }
}
