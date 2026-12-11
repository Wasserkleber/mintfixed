//! Compact page shell shared by all diagnostic sections.
use super::*;

fn panel_fill(ui: &Ui) -> egui::Color32 {
    crate::gui::widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10)
}

fn header(ui: &mut Ui) {
    egui::Frame::new()
        .fill(panel_fill(ui))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                // Direct vector strokes avoid enlarging a tiny rasterized SVG.
                let points = [
                    (1., 9.),
                    (4., 9.),
                    (6., 4.),
                    (9., 12.),
                    (11., 7.),
                    (15., 7.),
                ]
                .into_iter()
                .map(|(x, y)| rect.min + egui::vec2(x, y))
                .collect::<Vec<_>>();
                ui.painter().add(egui::Shape::line(
                    points,
                    egui::Stroke::new(1.2, ui.visuals().text_color()),
                ));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Max), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let color = crate::gui::widget_style::heading_color(ui.visuals());
                    let description_color =
                        crate::gui::widget_style::secondary_text_color(ui.visuals());
                    ui.heading(RichText::new("Diagnostics").color(color));
                    let description = "Inspect mod conflicts and installation issues.";
                    ui.add(
                        egui::Label::new(RichText::new(description).color(description_color))
                            .truncate(),
                    )
                    .on_hover_text(description);
                });
            });
        });
}

impl App {
    pub(in crate::gui) fn frame_diagnostics_page(&mut self, ctx: &egui::Context) {
        Self::navigation_page_panel(ctx).show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            header(ui);
            ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
            egui::Frame::new()
                .fill(panel_fill(ui))
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        for section in Section::ALL {
                            let selected = self.diagnostics.section == section;
                            let mut button = mint_text_button(section.label());
                            if selected {
                                let accent = if ui.visuals().dark_mode {
                                    Color32::from_rgb(49, 126, 89)
                                } else {
                                    Color32::from_rgb(45, 119, 82)
                                };
                                button = button.fill(crate::gui::widget_style::blend(
                                    ui.visuals().widgets.inactive.weak_bg_fill,
                                    accent,
                                    32,
                                ));
                            }
                            if ui.add(button).clicked() {
                                self.diagnostics.section = section;
                            }
                        }
                    });
                });
            ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
            if self.diagnostics.section != Section::History {
                self.installation_history.close_page();
            }
            match self.diagnostics.section {
                Section::Overview => self.show_diagnostics_overview(ui),
                Section::Lint => {
                    self.prepare_diagnostics_lint();
                    self.show_diagnostics_lint(ui);
                }
                Section::History => {
                    let busy = self.diagnostics_busy();
                    self.installation_history
                        .show_page(ui, &mut self.state, busy);
                }
                Section::Logs => logs::show(ui, &self.state),
            }
        });
    }
}
