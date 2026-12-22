use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Category {
    #[default]
    All,
    Membership,
    Enabled,
    Updated,
    Order,
    Other,
}

impl Category {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Membership,
        Self::Enabled,
        Self::Updated,
        Self::Order,
        Self::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All changes",
            Self::Membership => "Added / removed",
            Self::Enabled => "Enabled / disabled",
            Self::Updated => "Updated",
            Self::Order => "Order / priority",
            Self::Other => "Other",
        }
    }

    fn matches(self, change: &Change) -> bool {
        let (kind, _) = change_display(change);
        self == Self::All
            || self
                == match kind {
                    "Added" | "Removed" | "Selected" | "Unselected" | "Deleted" | "Edited" => {
                        Self::Membership
                    }
                    "Enabled" | "Disabled" | "Bitfix enabled" | "Bitfix disabled" => Self::Enabled,
                    "Updated" | "Source/version" => Self::Updated,
                    "Moved" | "Reordered" | "Priority" => Self::Order,
                    _ => Self::Other,
                }
    }
}

impl HistoryWindow {
    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        crate::gui::installation_history::page::mini_toolbar(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                egui::ComboBox::from_id_salt("history-scope")
                    .selected_text(match self.scope {
                        HistoryScope::Profile => "Active profile",
                        HistoryScope::Global => "Global (Bitfix)",
                        HistoryScope::Dlls => "DLLs",
                    })
                    .show_ui(ui, |ui| {
                        crate::gui::widget_style::apply_menu_selection(ui);
                        ui.selectable_value(
                            &mut self.scope,
                            HistoryScope::Profile,
                            "Active profile",
                        );
                        ui.selectable_value(
                            &mut self.scope,
                            HistoryScope::Global,
                            "Global (Bitfix)",
                        );
                        ui.selectable_value(&mut self.scope, HistoryScope::Dlls, "DLLs");
                    });
                let width = (ui.available_width() - 280.0).clamp(100.0, 360.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search changes…")
                        .desired_width(width),
                );
                egui::ComboBox::from_id_salt("history-change-category")
                    .selected_text(self.category.label())
                    .show_ui(ui, |ui| {
                        crate::gui::widget_style::apply_menu_selection(ui);
                        for category in Category::ALL {
                            ui.selectable_value(&mut self.category, category, category.label());
                        }
                    });
                ui.checkbox(&mut self.reversible_only, "Revertible only");
                if (!self.search.is_empty()
                    || self.reversible_only
                    || self.category != Category::All)
                    && ui
                        .add(crate::gui::mint_text_button("Clear filters"))
                        .clicked()
                {
                    self.search.clear();
                    self.reversible_only = false;
                    self.category = Category::All;
                }
            });
        });
    }

    pub(super) fn matching(&self, change: &Change, query: &str) -> bool {
        self.category.matches(change) && matches_filter(change, query, self.reversible_only)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_categories_preserve_group_classification() {
        let change = Change::GroupReport {
            summary: "Added: Folder: Test".into(),
            affected_mods: vec!["logger.pak (disabled)".into()],
            affected_keys: vec![],
        };
        assert!(Category::Membership.matches(&change));
        assert!(Category::All.matches(&change));
        assert!(!Category::Enabled.matches(&change));
        assert!(matches_filter(&change, "logger.pak", false));
        assert!(!matches_filter(&change, "logger.pak", true));
    }

    #[test]
    fn history_categories_distinguish_order_and_updates() {
        let change = Change::Reordered {
            name: "a.pak".into(),
            from: 1,
            to: 2,
        };
        assert!(Category::Order.matches(&change));
        assert!(!Category::Updated.matches(&change));
        assert!(Category::Enabled.matches(&Change::BitfixChanged(false)));
    }
}
