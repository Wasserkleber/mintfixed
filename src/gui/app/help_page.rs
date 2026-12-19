//! Help tab: one column of collapsible sections in the Diagnostics overview
//! style, with single-line resource rows and right-aligned actions.
use crate::gui::{App, LastAction, mint_text_button, mod_list_style, widget_style};
use eframe::egui::{self, RichText, Ui};

const GUIDE: &str = "https://mod.io/g/drg/r/mint-installation-usage-guide-mintfixed";
const PDRG: &str = "https://discord.gg/GMJGEpqwYE";
const BUG_REPORT: &str = "https://github.com/Wasserkleber/mintfixed/issues/new?title=%5BBug%5D%20";
const FEATURE_REQUEST: &str =
    "https://github.com/Wasserkleber/mintfixed/issues/new?title=%5BFeature%5D%20";
const GITHUB: &str = "https://github.com/Wasserkleber/mintfixed";
const RELEASES: &str = "https://github.com/Wasserkleber/mintfixed/releases";
const CREDITS: &str = "https://github.com/Wasserkleber/mintfixed/blob/master/README.md#credits";
const LICENSE: &str = "https://github.com/Wasserkleber/mintfixed/blob/beta/LICENSE-MINTFIXED";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Category {
    Documentation,
    Community,
    Troubleshooting,
    Project,
}

impl Category {
    const ALL: [Self; 4] = [
        Self::Documentation,
        Self::Community,
        Self::Troubleshooting,
        Self::Project,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Documentation => "Documentation",
            Self::Community => "Community",
            Self::Troubleshooting => "Troubleshooting",
            Self::Project => "Project",
        }
    }

    /// Where the section's actions lead, shown as the header status.
    fn summary(self) -> &'static str {
        match self {
            Self::Documentation => "mod.io",
            Self::Community => "Discord",
            Self::Troubleshooting => "Mintfixed tabs and GitHub",
            Self::Project => "GitHub",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Documentation => Icon::Book,
            Self::Community => Icon::Messages,
            Self::Troubleshooting => Icon::Diagnostics,
            Self::Project => Icon::Github,
        }
    }

    /// Section accent from existing Mintfixed palettes: status blue for
    /// reading, the local-mod purple for people, warning amber for problems
    /// and healthy green for the project itself.
    fn accent(self, visuals: &egui::Visuals) -> egui::Color32 {
        use widget_style::RowTone;
        let color = match self {
            Self::Documentation => RowTone::Info.color(visuals),
            Self::Community => widget_style::mod_source_label_color(visuals, true),
            Self::Troubleshooting => RowTone::Warning.color(visuals),
            Self::Project => RowTone::Healthy.color(visuals),
        };
        widget_style::soft_accent(visuals, color)
    }

    fn resources(self) -> &'static [Resource] {
        match self {
            Self::Documentation => &DOCUMENTATION,
            Self::Community => &COMMUNITY,
            Self::Troubleshooting => &TROUBLESHOOTING,
            Self::Project => &PROJECT,
        }
    }

    fn id(self) -> egui::Id {
        egui::Id::new(("mintfixed-help-section-v1", self))
    }

    // Help is short, so sections start open; collapsing is remembered per session.
    fn is_open(self, ctx: &egui::Context) -> bool {
        ctx.data(|data| data.get_temp::<bool>(self.id()))
            .unwrap_or(true)
    }

    fn set_open(self, ctx: &egui::Context, open: bool) {
        ctx.data_mut(|data| data.insert_temp(self.id(), open));
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Book,
    Messages,
    Diagnostics,
    Github,
}

impl Icon {
    fn paint(self, ui: &Ui, color: egui::Color32, rect: egui::Rect) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let glyph = widget_style::PixelIcon::new(ui, rect, color);
        match self {
            Self::Book => {
                glyph.line(&[
                    (8., 4.),
                    (6., 3.),
                    (2., 3.),
                    (2., 12.),
                    (6., 12.),
                    (8., 13.),
                    (10., 12.),
                    (14., 12.),
                    (14., 3.),
                    (10., 3.),
                    (8., 4.),
                    (8., 13.),
                ]);
            }
            Self::Messages => {
                glyph.line(&[
                    (2., 3.),
                    (11., 3.),
                    (11., 9.),
                    (5., 9.),
                    (2., 12.),
                    (2., 3.),
                ]);
                glyph.line(&[
                    (11., 6.),
                    (14., 6.),
                    (14., 14.),
                    (11., 12.),
                    (7., 12.),
                    (7., 9.),
                ]);
            }
            Self::Diagnostics => {
                glyph.line(&[(4., 2.), (12., 2.), (12., 14.), (4., 14.), (4., 2.)]);
                glyph.line(&[(6., 5.), (10., 5.)]);
                glyph.line(&[(6., 8.), (10., 8.)]);
                glyph.line(&[(6., 11.), (9., 11.)]);
            }
            Self::Github => {
                glyph.line(&[
                    (5., 14.),
                    (5., 12.),
                    (3., 11.),
                    (2., 8.),
                    (3., 5.),
                    (3., 2.),
                    (6., 4.),
                    (10., 4.),
                    (13., 2.),
                    (13., 5.),
                    (14., 8.),
                    (13., 11.),
                    (11., 12.),
                    (11., 14.),
                ]);
                glyph.line(&[(5., 13.), (3., 13.), (2., 11.5)]);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Url(&'static str),
    Copy(&'static str),
    Logs,
    CrashReporter,
}

struct Resource {
    title: &'static str,
    description: &'static str,
    button: &'static str,
    /// Button tooltip: says where the action leads instead of a link glyph.
    hint: &'static str,
    action: Action,
}

const DOCUMENTATION: [Resource; 1] = [Resource {
    title: "Installation guide",
    description: "Download, install and configure Mintfixed.",
    button: "Open guide",
    hint: "Opens the guide on mod.io in your browser.",
    action: Action::Url(GUIDE),
}];
const COMMUNITY: [Resource; 3] = [
    Resource {
        title: "PDRG Discord community",
        description: "Community discussions and support.",
        button: "Open Discord",
        hint: "Opens the Discord invite in your browser.",
        action: Action::Url(PDRG),
    },
    Resource {
        title: "Wasserkleber",
        description: "Direct Discord contact.",
        button: "Copy username",
        hint: "Copies the Discord username to the clipboard.",
        action: Action::Copy("Wasserkleber"),
    },
    Resource {
        title: "math.h",
        description: "Direct Discord contact.",
        button: "Copy username",
        hint: "Copies the Discord username to the clipboard.",
        action: Action::Copy("math.h"),
    },
];
const TROUBLESHOOTING: [Resource; 3] = [
    Resource {
        title: "Logs & diagnostics",
        description: "Open or copy paths to logs and diagnostic files.",
        button: "Open tab",
        hint: "Opens Logs & files in the Diagnostics tab.",
        action: Action::Logs,
    },
    Resource {
        title: "Crash Reporter",
        description: "Inspect crash reports and mod attribution.",
        button: "Open tab",
        hint: "Opens the Crash Reporter tab.",
        action: Action::CrashReporter,
    },
    Resource {
        title: "Report a bug / issue",
        description: "Report unexpected behaviour on GitHub.",
        button: "Report issue",
        hint: "Opens a new GitHub issue in your browser.",
        action: Action::Url(BUG_REPORT),
    },
];
const PROJECT: [Resource; 5] = [
    Resource {
        title: "GitHub repository",
        description: "Browse the source code and follow development.",
        button: "Open GitHub",
        hint: "Opens the repository on GitHub in your browser.",
        action: Action::Url(GITHUB),
    },
    Resource {
        title: "Release notes",
        description: "View releases and changes to Mintfixed.",
        button: "Open releases",
        hint: "Opens the releases on GitHub in your browser.",
        action: Action::Url(RELEASES),
    },
    Resource {
        title: "Request a feature",
        description: "Suggest new features and improvements.",
        button: "Open GitHub",
        hint: "Opens a new GitHub feature request in your browser.",
        action: Action::Url(FEATURE_REQUEST),
    },
    Resource {
        title: "Credits & contributors",
        description: "Projects and contributors behind Mintfixed.",
        button: "View credits",
        hint: "Opens the credits on GitHub in your browser.",
        action: Action::Url(CREDITS),
    },
    Resource {
        title: "Licensing",
        description: "Read the Mintfixed license and scope notice.",
        button: "View license",
        hint: "Opens the license on GitHub in your browser.",
        action: Action::Url(LICENSE),
    },
];

fn panel_fill(ui: &Ui) -> egui::Color32 {
    widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10)
}

fn header(ui: &mut Ui) {
    egui::Frame::new()
        .fill(panel_fill(ui))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let height = ui
                .text_style_height(&egui::TextStyle::Heading)
                .max(ui.spacing().interact_size.y)
                .max(22.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let color = ui.visuals().text_color();
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    widget_style::paint_help_mark(ui, rect, color);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Max), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.heading(
                            RichText::new("Help").color(widget_style::heading_color(ui.visuals())),
                        );
                        let description = "Documentation, support and project information.";
                        ui.add(
                            egui::Label::new(
                                RichText::new(description)
                                    .color(widget_style::secondary_text_color(ui.visuals())),
                            )
                            .truncate(),
                        )
                        .on_hover_text(description);
                    });
                },
            );
        });
}

fn action_width(ui: &Ui, label: &str) -> f32 {
    (ui.painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().button_padding.x * 2.0)
        .ceil()
}

// Same geometry as the Diagnostics finding rows: striped, one line, text on the
// left and a full-height action flush right.
fn resource_row(ui: &mut Ui, index: usize, resource: &Resource, accent: egui::Color32) -> bool {
    let height = widget_style::diagnostic_row_height(ui);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().max(0.0), height));
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let fill = mod_list_style::row_frame(ui, index, false, None, true, false).fill;
    // Transparent stripes let the tinted section body show through.
    if fill != egui::Color32::TRANSPARENT {
        let fill = widget_style::accent_tint(fill, accent);
        painter.rect_filled(rect, 0_u8, fill);
    }

    let left = (rect.left() + 5.0).min(rect.right());
    let button_right = (rect.right() - 3.0).max(left);
    let button_width = action_width(ui, resource.button).min((rect.width() * 0.48 - 4.0).max(0.0));
    let button_left = (button_right - button_width).max(left);
    let button_rect = egui::Rect::from_min_max(
        egui::pos2(button_left, rect.top()),
        egui::pos2(button_right, rect.bottom()),
    );
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2((button_left - 8.0).max(left), rect.bottom()),
    );

    let visuals = ui.visuals();
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(text_rect.width()),
        ..Default::default()
    };
    job.append(
        resource.title,
        0.0,
        egui::TextFormat {
            font_id: font_id.clone(),
            color: widget_style::subheading_color(visuals),
            ..Default::default()
        },
    );
    job.append(
        resource.description,
        8.0,
        egui::TextFormat {
            font_id,
            color: widget_style::secondary_text_color(visuals),
            ..Default::default()
        },
    );
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    let elided = galley.elided;
    painter.with_clip_rect(text_rect).galley(
        egui::pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5),
        galley,
        visuals.text_color(),
    );
    let id = ui.make_persistent_id(("help-resource", resource.title));
    if elided {
        ui.interact(text_rect, id.with("text"), egui::Sense::hover())
            .on_hover_text(resource.description);
    }

    if button_rect.width() <= 0.0 {
        return false;
    }
    let mut action = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("action"))
            .max_rect(button_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    action.set_clip_rect(action.clip_rect().intersect(button_rect));
    action.spacing_mut().item_spacing = egui::Vec2::ZERO;
    action.spacing_mut().interact_size = egui::vec2(0.0, height);
    action.spacing_mut().button_padding.y = 0.0;
    action.visuals_mut().widgets.hovered.expansion = 0.0;
    action.visuals_mut().widgets.active.expansion = 0.0;
    action
        .add(
            mint_text_button(resource.button)
                .truncate()
                .min_size(egui::vec2(button_rect.width(), height)),
        )
        .on_hover_text(resource.hint)
        .clicked()
}

fn section(ui: &mut Ui, category: Category) -> Option<Action> {
    let id = category.id();
    let mut open = category.is_open(ui.ctx());
    let accent = category.accent(ui.visuals());
    let header = widget_style::overview_header(
        ui,
        id,
        widget_style::OverviewHeaderStyle {
            title: category.label(),
            status: category.summary(),
            color: accent,
            accent: Some(accent),
            stripe: category as usize,
            trailing: 0.0,
        },
        &mut open,
        |ui, _, center, color| {
            let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(16.0));
            category.icon().paint(ui, color, rect);
        },
    );
    if header.toggled {
        category.set_open(ui.ctx(), open);
    }
    if !open {
        return None;
    }
    widget_style::overview_body(ui, id, 4, Some(accent), |ui| {
        widget_style::diagnostic_row_spacing(ui);
        let mut action = None;
        for (index, resource) in category.resources().iter().enumerate() {
            if resource_row(ui, index, resource, accent) {
                action = Some(resource.action);
            }
        }
        action
    })
}

fn body(ui: &mut Ui) -> Option<Action> {
    mod_list_style::show_mod_list_scroll(
        ui,
        egui::ScrollArea::vertical()
            .id_salt("mintfixed-help")
            .auto_shrink([false, false]),
        |ui| {
            let mut action = None;
            for category in Category::ALL {
                if let Some(clicked) = section(ui, category) {
                    action = Some(clicked);
                }
            }
            action
        },
    )
    .inner
}

fn system_info() -> String {
    format!(
        "{}\nOS: {}\nArchitecture: {}",
        mint_lib::built_info::version(),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

impl App {
    pub(in crate::gui) fn frame_help_page(&mut self, ctx: &egui::Context) {
        let action = Self::navigation_page_panel(ctx)
            .show(ctx, |ui| {
                if self.consolidation.is_some() {
                    ui.disable();
                }
                header(ui);
                ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
                body(ui)
            })
            .inner;
        match action {
            Some(Action::Url(url)) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Some(Action::Copy(name)) => {
                ctx.copy_text(name.to_owned());
                self.status_state.last_action =
                    Some(LastAction::success("Discord username copied".into()));
            }
            Some(Action::Logs) => {
                crate::gui::settings::windows::request_logs_diagnostics(ctx);
            }
            Some(Action::CrashReporter) => {
                self.main_tab = super::navigation::MainTab::CrashReporter
            }
            None => {}
        }
        if action.is_some() {
            ctx.request_repaint();
        }
    }

    pub(in crate::gui) fn frame_help_toolbar(&mut self, ctx: &egui::Context) {
        crate::gui::app::toolbar::show_bottom_toolbar(ctx, "mintfixed_help_toolbar", |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                if ui
                    .add(mint_text_button("Copy system info"))
                    .on_hover_text(
                        "Copy build version, OS and architecture; no local paths or usernames.",
                    )
                    .clicked()
                {
                    ctx.copy_text(system_info());
                    self.status_state.last_action =
                        Some(LastAction::success("System info copied".into()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.page_settings_button(ui);
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    let version = mint_lib::built_info::version();
                    let width = (ui.available_width() * 0.45).clamp(0.0, 240.0);
                    if width >= 24.0 {
                        ui.add_sized(
                            egui::vec2(width, ui.spacing().interact_size.y),
                            egui::Label::new(
                                RichText::new(version)
                                    .color(widget_style::secondary_text_color(ui.visuals())),
                            )
                            .truncate()
                            .halign(egui::Align::Max),
                        )
                        .on_hover_text(system_info());
                    }
                    self.frame_toolbar_status(ui, false);
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
        mut f: impl FnMut(&mut Ui),
    ) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| f(ui));
            },
        );
    }

    fn context(visuals: egui::Visuals) -> egui::Context {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.set_visuals(visuals);
        ctx
    }

    #[test]
    fn help_system_info_has_only_public_build_and_platform_fields() {
        assert_eq!(
            system_info(),
            format!(
                "{}\nOS: {}\nArchitecture: {}",
                mint_lib::built_info::version(),
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        );
    }

    #[test]
    fn help_resources_preserve_existing_actions() {
        let actions: Vec<_> = Category::ALL
            .into_iter()
            .flat_map(|category| category.resources().iter().map(|r| r.action))
            .collect();
        for action in [
            Action::Url(GUIDE),
            Action::Url(PDRG),
            Action::Url(BUG_REPORT),
            Action::Url(FEATURE_REQUEST),
            Action::Url(GITHUB),
            Action::Url(CREDITS),
            Action::Copy("Wasserkleber"),
            Action::Copy("math.h"),
            Action::Logs,
            Action::CrashReporter,
        ] {
            assert!(actions.contains(&action));
        }
        assert_eq!(
            actions
                .iter()
                .filter(|action| **action == Action::Url(GUIDE))
                .count(),
            1
        );
        assert_eq!(DOCUMENTATION.len(), 1);
        assert_eq!(DOCUMENTATION[0].title, "Installation guide");
    }

    #[test]
    fn help_resource_rows_are_single_diagnostic_rows_at_any_size() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = context(visuals);
            for width in [320.0, 650.0, 1200.0] {
                for height in [300.0, 900.0] {
                    run(&ctx, egui::vec2(width, height), vec![], |ui| {
                        widget_style::diagnostic_row_spacing(ui);
                        let expected = widget_style::diagnostic_row_height(ui);
                        for category in Category::ALL {
                            for (index, resource) in category.resources().iter().enumerate() {
                                let top = ui.cursor().top();
                                let accent = category.accent(ui.visuals());
                                resource_row(ui, index, resource, accent);
                                let row = ui.cursor().top() - top - ui.spacing().item_spacing.y;
                                assert!(
                                    (row - expected).abs() <= 0.5,
                                    "{}: row height {row}, expected {expected} at {width}x{height}",
                                    resource.title
                                );
                            }
                        }
                    });
                }
            }
        }
    }

    #[test]
    fn help_section_accents_are_distinct_in_both_themes() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let accents: Vec<_> = Category::ALL
                .into_iter()
                .map(|category| category.accent(&visuals))
                .collect();
            for (index, accent) in accents.iter().enumerate() {
                assert!(!accents[index + 1..].contains(accent));
                assert_ne!(*accent, widget_style::section_heading_color(&visuals));
            }
        }
    }

    #[test]
    fn help_sections_start_open_and_collapse_on_header_click() {
        let ctx = context(egui::Visuals::dark());
        let size = egui::vec2(900.0, 600.0);
        let mut top = 0.0;
        run(&ctx, size, vec![], |ui| {
            top = ui.cursor().top();
            assert!(body(ui).is_none());
        });
        assert!(Category::ALL.into_iter().all(|c| c.is_open(&ctx)));
        let pos = egui::pos2(200.0, top + 6.0);
        for pressed in [true, false] {
            run(
                &ctx,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                |ui| assert!(body(ui).is_none()),
            );
        }
        assert!(!Category::Documentation.is_open(&ctx));
        assert!(Category::Community.is_open(&ctx));
    }

    #[test]
    fn help_layout_draws_all_sections_in_both_themes_and_widths() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = context(visuals);
            for width in [320.0, 440.0, 900.0] {
                run(&ctx, egui::vec2(width, 420.0), vec![], |ui| {
                    header(ui);
                    assert!(body(ui).is_none());
                });
            }
        }
    }
}
