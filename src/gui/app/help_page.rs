//! Help tab: native navigation, compact resource rows and explicit actions.
use crate::gui::{App, LastAction, WindowSettings, mint_text_button, mod_list_style, widget_style};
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
const SPLIT_WIDTH: f32 = 700.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Category {
    #[default]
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

    fn icon(self) -> Icon {
        match self {
            Self::Documentation => Icon::Book,
            Self::Community => Icon::Messages,
            Self::Troubleshooting => Icon::Diagnostics,
            Self::Project => Icon::Github,
        }
    }

    fn color(self, ui: &Ui) -> egui::Color32 {
        let key = match self {
            Self::Documentation => "blue",
            Self::Community => "purple",
            Self::Troubleshooting => "orange",
            Self::Project => "green",
        };
        widget_style::blend(
            mod_list_style::group_header_text_color(ui, Some(key))
                .unwrap_or_else(|| ui.visuals().text_color()),
            widget_style::heading_color(ui.visuals()),
            20,
        )
    }

    fn resources(self) -> &'static [Resource] {
        match self {
            Self::Documentation => &DOCUMENTATION,
            Self::Community => &COMMUNITY,
            Self::Troubleshooting => &TROUBLESHOOTING,
            Self::Project => &PROJECT,
        }
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Book,
    Rocket,
    Messages,
    Users,
    Diagnostics,
    Bug,
    Github,
    Bulb,
    External,
    Copy,
    Chevron,
}

impl Icon {
    fn show(self, ui: &mut Ui, color: egui::Color32, size: f32) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        self.paint(ui, color, rect);
    }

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
            Self::Rocket => {
                glyph.line(&[
                    (5., 10.),
                    (4., 7.),
                    (8., 3.),
                    (13., 2.),
                    (12., 7.),
                    (8., 11.),
                    (5., 10.),
                ]);
                glyph.line(&[(4., 7.), (2., 8.), (2., 11.), (5., 10.)]);
                glyph.line(&[(8., 11.), (7., 14.), (10., 13.), (11., 9.)]);
                glyph.line(&[(4., 12.), (2., 14.)]);
                glyph.circle(9., 6., 1.3);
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
            Self::Users => {
                glyph.circle(6., 4.5, 2.2);
                glyph.line(&[
                    (2., 13.),
                    (2., 11.),
                    (3., 9.),
                    (5., 8.),
                    (7., 8.),
                    (9., 9.),
                    (10., 11.),
                    (10., 13.),
                ]);
                glyph.line(&[(10., 2.5), (12., 3.), (13., 5.), (12., 7.), (10.5, 7.5)]);
                glyph.line(&[(12., 9.), (14., 11.), (14., 13.)]);
            }
            Self::Diagnostics => {
                glyph.line(&[(4., 2.), (12., 2.), (12., 14.), (4., 14.), (4., 2.)]);
                glyph.line(&[(6., 5.), (10., 5.)]);
                glyph.line(&[(6., 8.), (10., 8.)]);
                glyph.line(&[(6., 11.), (9., 11.)]);
            }
            Self::Bug => {
                glyph.line(&[
                    (5., 5.),
                    (6., 3.),
                    (10., 3.),
                    (11., 5.),
                    (12., 7.),
                    (12., 11.),
                    (10., 14.),
                    (6., 14.),
                    (4., 11.),
                    (4., 7.),
                    (5., 5.),
                ]);
                glyph.line(&[(6., 3.), (4., 1.5)]);
                glyph.line(&[(10., 3.), (12., 1.5)]);
                glyph.line(&[(4., 7.), (1.5, 5.)]);
                glyph.line(&[(12., 7.), (14.5, 5.)]);
                glyph.line(&[(4., 9.), (1.5, 9.)]);
                glyph.line(&[(12., 9.), (14.5, 9.)]);
                glyph.line(&[(4., 11.), (2., 13.)]);
                glyph.line(&[(12., 11.), (14., 13.)]);
                glyph.line(&[(8., 6.), (8., 14.)]);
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
            Self::Bulb => {
                glyph.line(&[
                    (6., 11.),
                    (6., 10.),
                    (4., 8.),
                    (3.5, 6.),
                    (4.5, 3.),
                    (7., 2.),
                    (9., 2.),
                    (11.5, 3.),
                    (12.5, 6.),
                    (12., 8.),
                    (10., 10.),
                    (10., 11.),
                    (6., 11.),
                ]);
                glyph.line(&[(6., 13.), (10., 13.)]);
                glyph.line(&[(7., 15.), (9., 15.)]);
            }
            Self::External => {
                glyph.line(&[(9., 2.), (14., 2.), (14., 7.)]);
                glyph.line(&[(14., 2.), (7., 9.)]);
                glyph.line(&[(7., 3.), (2., 3.), (2., 14.), (13., 14.), (13., 9.)]);
            }
            Self::Copy => {
                glyph.line(&[(5., 5.), (14., 5.), (14., 14.), (5., 14.), (5., 5.)]);
                glyph.line(&[(11., 5.), (11., 2.), (2., 2.), (2., 11.), (5., 11.)]);
            }
            Self::Chevron => glyph.line(&[(6., 3.), (11., 8.), (6., 13.)]),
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

impl Action {
    fn icon(self) -> Icon {
        match self {
            Self::Url(_) => Icon::External,
            Self::Copy(_) => Icon::Copy,
            Self::Logs | Self::CrashReporter => Icon::Chevron,
        }
    }
}

struct Resource {
    icon: Icon,
    title: &'static str,
    description: &'static str,
    button: &'static str,
    action: Action,
}

const DOCUMENTATION: [Resource; 1] = [Resource {
    icon: Icon::Book,
    title: "Installation guide",
    description: "Download, install and configure Mintfixed.",
    button: "Open guide",
    action: Action::Url(GUIDE),
}];
const COMMUNITY: [Resource; 3] = [
    Resource {
        icon: Icon::Messages,
        title: "PDRG Discord community",
        description: "Community discussions and support.",
        button: "Open Discord",
        action: Action::Url(PDRG),
    },
    Resource {
        icon: Icon::Users,
        title: "Wasserkleber",
        description: "Direct Discord contact.",
        button: "Copy username",
        action: Action::Copy("Wasserkleber"),
    },
    Resource {
        icon: Icon::Users,
        title: "math.h",
        description: "Direct Discord contact.",
        button: "Copy username",
        action: Action::Copy("math.h"),
    },
];
const TROUBLESHOOTING: [Resource; 3] = [
    Resource {
        icon: Icon::Diagnostics,
        title: "Logs & diagnostics",
        description: "Open or copy paths to logs and diagnostic files.",
        button: "Open tab",
        action: Action::Logs,
    },
    Resource {
        icon: Icon::Bug,
        title: "Crash Reporter",
        description: "Inspect crash reports and mod attribution.",
        button: "Open tab",
        action: Action::CrashReporter,
    },
    Resource {
        icon: Icon::Bug,
        title: "Report a bug / issue",
        description: "Report unexpected behaviour on GitHub.",
        button: "Report issue",
        action: Action::Url(BUG_REPORT),
    },
];
const PROJECT: [Resource; 5] = [
    Resource {
        icon: Icon::Github,
        title: "GitHub repository",
        description: "Browse the source code and follow development.",
        button: "Open GitHub",
        action: Action::Url(GITHUB),
    },
    Resource {
        icon: Icon::Rocket,
        title: "Release notes",
        description: "View releases and changes to Mintfixed.",
        button: "Open releases",
        action: Action::Url(RELEASES),
    },
    Resource {
        icon: Icon::Bulb,
        title: "Request a feature",
        description: "Suggest new features and improvements.",
        button: "Open GitHub",
        action: Action::Url(FEATURE_REQUEST),
    },
    Resource {
        icon: Icon::Users,
        title: "Credits & contributors",
        description: "Projects and contributors behind Mintfixed.",
        button: "View credits",
        action: Action::Url(CREDITS),
    },
    Resource {
        icon: Icon::Book,
        title: "Licensing",
        description: "Read the Mintfixed license and scope notice.",
        button: "View license",
        action: Action::Url(LICENSE),
    },
];

fn panel_fill(ui: &Ui) -> egui::Color32 {
    widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10)
}

fn mini_toolbar(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(panel_fill(ui))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(6, 1))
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

// Both split panes use the same height, even when one has no icon.
fn section_header(ui: &mut Ui, title: &str, category: Option<Category>) {
    mini_toolbar(ui).show(ui, |ui| {
        let width = ui.available_width().max(0.0);
        let height = ui
            .text_style_height(&egui::TextStyle::Body)
            .max(ui.spacing().interact_size.y)
            .max(14.0);
        ui.set_min_width(width);
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if let Some(category) = category {
                    let color = category.color(ui);
                    category.icon().show(ui, color, 14.0);
                }
                let color = widget_style::section_heading_color(ui.visuals());
                ui.add(egui::Label::new(RichText::new(title).color(color)).truncate());
            },
        );
    });
}

// Help sidebar rows: one focusable, clickable surface for icon and text.
fn category_row(ui: &mut Ui, index: usize, category: Category, active: bool) -> egui::Response {
    let width = ui.available_width().max(0.0);
    let height = 26.0_f32.max(ui.text_style_height(&egui::TextStyle::Body) + 6.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            active,
            category.label(),
        )
    });
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let stripe = mod_list_style::row_frame(ui, index, false, None, false, false).fill;
        let base = if active {
            widget_style::selection_button_fill(visuals)
        } else if stripe == egui::Color32::TRANSPARENT {
            visuals.panel_fill
        } else {
            stripe
        };
        let fill = if enabled && response.hovered() {
            widget_style::blend(base, visuals.text_color(), 8)
        } else {
            base
        };
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.rect_filled(rect, 4_u8, fill);
        if enabled && response.has_focus() {
            painter.rect_stroke(
                rect.shrink(1.0),
                3_u8,
                visuals.selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            egui::Vec2::splat(16.0),
        );
        category.icon().paint(ui, category.color(ui), icon_rect);
        let text_color = if active {
            widget_style::heading_color(visuals)
        } else {
            widget_style::body_text_color(visuals)
        };
        painter.text(
            egui::pos2(rect.left() + 28.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            category.label(),
            egui::TextStyle::Body.resolve(ui.style()),
            text_color,
        );
    }
    response
}

fn category_list(ui: &mut Ui, selected: &mut Category) {
    section_header(ui, "Resources", None);
    ui.add_space(2.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, category) in Category::ALL.into_iter().enumerate() {
            if category_row(ui, index, category, *selected == category).clicked() {
                *selected = category;
            }
        }
    });
}

fn resource_button(ui: &mut Ui, resource: &Resource) -> bool {
    // Use the ordinary Mintfixed text button for the action; the trailing glyph
    // is an adjacent indicator, not a second click target.
    let color = widget_style::body_text_color(ui.visuals());
    resource.action.icon().show(ui, color, 12.0);
    ui.add(mint_text_button(resource.button))
        .on_hover_text(resource.title)
        .clicked()
}

fn resource_text(ui: &mut Ui, resource: &Resource, color: egui::Color32) {
    ui.horizontal(|ui| {
        resource.icon.show(ui, color, 16.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    RichText::new(resource.title)
                        .color(widget_style::subheading_color(ui.visuals())),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(resource.description)
                        .color(widget_style::secondary_text_color(ui.visuals())),
                )
                .wrap(),
            );
        });
    });
}

fn resource_row(ui: &mut Ui, index: usize, category: Category, resource: &Resource) -> bool {
    let color = category.color(ui);
    let frame = mod_list_style::row_frame(ui, index, false, None, false, false);
    frame
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add_space(2.0);
            let clicked = if ui.available_width() >= 360.0 {
                // A plain horizontal with_layout inside a vertical ScrollArea can
                // inherit its remaining height. Reserve only the text's natural
                // two-line height before laying out the right-aligned action.
                let height = (2.0 * ui.text_style_height(&egui::TextStyle::Body) + 1.0)
                    .max(ui.spacing().interact_size.y);
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let clicked = resource_button(ui, resource);
                        ui.add_space(4.0);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            resource_text(ui, resource, color);
                        });
                        clicked
                    },
                )
                .inner
            } else {
                resource_text(ui, resource, color);
                ui.horizontal(|ui| resource_button(ui, resource)).inner
            };
            ui.add_space(2.0);
            clicked
        })
        .inner
}

fn details(ui: &mut Ui, category: Category) -> Option<Action> {
    section_header(ui, category.label(), Some(category));
    ui.add_space(2.0);
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt(("mintfixed-help-details", category))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, resource) in category.resources().iter().enumerate() {
                if resource_row(ui, index, category, resource) {
                    action = Some(resource.action);
                }
            }
        });
    action
}

fn body(ui: &mut Ui, selected: &mut Category) -> Option<Action> {
    if ui.available_width() >= SPLIT_WIDTH {
        let width = (ui.available_width() * 0.26).clamp(180.0, 260.0);
        ui.horizontal_top(|ui| {
            let spacing = ui.spacing().item_spacing.x;
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.allocate_ui_with_layout(
                egui::vec2(width, ui.available_height().max(0.0)),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    ui.set_max_width(width);
                    // A short viewport must not make categories unreachable.
                    egui::ScrollArea::vertical()
                        .id_salt("mintfixed-help-categories")
                        .auto_shrink([false, false])
                        .show(ui, |ui| category_list(ui, selected));
                },
            );
            ui.add(egui::Separator::default().spacing(1.0));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                details(ui, *selected)
            })
            .inner
        })
        .inner
    } else {
        // Same breakpoint as Crash Reporter, with a compact wrapped selector
        // to leave more room for help content on short/narrow windows.
        mini_toolbar(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for category in Category::ALL {
                    let button =
                        widget_style::selection_button(ui, *selected == category, category.label());
                    if ui.add(button).clicked() {
                        *selected = category;
                    }
                }
            });
        });
        ui.add_space(App::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
        details(ui, *selected)
    }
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
        let key = egui::Id::new("mintfixed_help_category");
        let mut selected = ctx
            .data(|data| data.get_temp::<Category>(key))
            .unwrap_or_default();
        let action = Self::navigation_page_panel(ctx)
            .show(ctx, |ui| {
                if self.consolidation.is_some() {
                    ui.disable();
                }
                header(ui);
                ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
                body(ui, &mut selected)
            })
            .inner;
        ctx.data_mut(|data| data.insert_temp(key, selected));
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
        egui::TopBottomPanel::bottom("mintfixed_help_toolbar").show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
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
                    let settings = egui::Image::new(egui::include_image!(
                        "../../../assets/icons/settings.svg"
                    ))
                    .fit_to_exact_size(egui::vec2(14.0, 14.0))
                    .tint(ui.visuals().text_color());
                    if ui
                        .add(egui::Button::image(settings))
                        .on_hover_text("Open settings")
                        .clicked()
                    {
                        self.settings_window = Some(WindowSettings::new(&self.state));
                    }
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
    fn help_resource_rows_do_not_expand_with_viewport_height() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            ctx.set_visuals(visuals);
            for width in [440.0, 650.0] {
                for category in Category::ALL {
                    let mut baseline = Vec::new();
                    for height in [300.0, 900.0] {
                        let mut heights = Vec::new();
                        let _ = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width, height),
                                )),
                                ..Default::default()
                            },
                            |ctx| {
                                egui::CentralPanel::default().show(ctx, |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt(("help-row-height-test", category))
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            for (index, resource) in
                                                category.resources().iter().enumerate()
                                            {
                                                let top = ui.cursor().top();
                                                resource_row(ui, index, category, resource);
                                                let row_height = ui.cursor().top() - top;
                                                assert!(
                                                    row_height > 0.0 && row_height < 100.0,
                                                    "{}: row height {row_height} at width {width}",
                                                    resource.title
                                                );
                                                heights.push(row_height);
                                            }
                                        });
                                });
                            },
                        );
                        if baseline.is_empty() {
                            baseline = heights;
                        } else {
                            assert_eq!(baseline.len(), heights.len());
                            for (before, after) in baseline.iter().zip(&heights) {
                                assert!(
                                    (before - after).abs() <= 1.0,
                                    "row height changed from {before} to {after}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn help_section_headers_have_equal_height() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            ctx.set_visuals(visuals);
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 420.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let top = ui.cursor().top();
                        section_header(ui, "Resources", None);
                        let expected = ui.cursor().top() - top;
                        assert!(expected > 0.0 && expected < 40.0);
                        for category in Category::ALL {
                            let top = ui.cursor().top();
                            section_header(ui, category.label(), Some(category));
                            let actual = ui.cursor().top() - top;
                            assert!(
                                (actual - expected).abs() <= 0.5,
                                "{category:?}: header height {actual} differs from {expected}"
                            );
                        }
                    });
                },
            );
        }
    }

    #[test]
    fn help_sidebar_rows_are_compact_and_clickable_across_their_width() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            ctx.set_visuals(visuals);
            let mut selected = Category::Documentation;
            let mut rects = Vec::new();
            let mut draw = |events: Vec<egui::Event>| {
                rects.clear();
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(240.0, 480.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            for (index, category) in Category::ALL.into_iter().enumerate() {
                                let response =
                                    category_row(ui, index, category, selected == category);
                                rects.push(response.rect);
                                if response.clicked() {
                                    selected = category;
                                }
                            }
                        });
                    },
                );
                (rects.clone(), selected)
            };
            let (initial, _) = draw(vec![]);
            assert_eq!(initial.len(), 4);
            assert!(
                initial
                    .iter()
                    .all(|rect| rect.height() >= 26.0 && rect.height() < 36.0)
            );
            // Clicking the icon side and the empty right side must both select.
            for (index, x) in [(1, initial[1].left() + 14.0), (3, initial[3].right() - 3.0)] {
                let pos = egui::pos2(x, initial[index].center().y);
                for pressed in [true, false] {
                    let (current, actual) = draw(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    assert_eq!(current, initial);
                    if !pressed {
                        assert_eq!(actual, Category::ALL[index]);
                    }
                }
            }
        }
    }

    #[test]
    fn help_layout_draws_all_categories_in_both_themes_and_widths() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            ctx.set_visuals(visuals);
            for width in [440.0, 900.0] {
                for mut category in Category::ALL {
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 420.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                header(ui);
                                assert!(body(ui, &mut category).is_none());
                            });
                        },
                    );
                }
            }
        }
    }
}
