//! Native History page: use the same compact page shell as Bitfix and Crash Reporter.
use crate::gui::*;

pub(super) fn mini_toolbar(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(crate::gui::widget_style::blend(
            ui.visuals().panel_fill,
            ui.visuals().text_color(),
            10,
        ))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 4))
}

fn history_heading(ui: &mut Ui) {
    mini_toolbar(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let height = ui
            .text_style_height(&egui::TextStyle::Heading)
            .max(ui.spacing().interact_size.y)
            .max(22.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::right_to_left(Align::Center),
            |ui| {
                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                    // Paint the shared glyph directly without changing layout.
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    crate::gui::widget_style::paint_history_mark(
                        ui,
                        rect,
                        ui.visuals().text_color(),
                    );
                    ui.with_layout(egui::Layout::left_to_right(Align::Max), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let title = crate::gui::widget_style::heading_color(ui.visuals());
                        let secondary =
                            crate::gui::widget_style::secondary_text_color(ui.visuals());
                        ui.heading(RichText::new("Installation History").color(title));
                        let description = "Review and revert changes between installations.";
                        ui.add(
                            egui::Label::new(RichText::new(description).color(secondary))
                                .truncate(),
                        )
                        .on_hover_text(description);
                    });
                });
            },
        );
    });
}

impl App {
    pub(in crate::gui) fn frame_history_page(&mut self, ctx: &egui::Context) {
        let busy = self.diagnostics_busy() || self.consolidation.is_some();
        let install = Self::navigation_page_panel(ctx)
            .show(ctx, |ui| {
                if self.consolidation.is_some() {
                    ui.disable();
                }
                history_heading(ui);
                ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
                self.installation_history
                    .show_page(ui, &mut self.state, busy)
            })
            .inner;
        if install {
            self.start_install_for_active(ctx);
        }
    }
}
