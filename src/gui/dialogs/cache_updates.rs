//! Report changes to known latest mod.io files at the cache-refresh boundary.
//! This is independent of installation history and installed-version badges.
use super::update::{update_green, version_row};
use crate::gui::{App, mint_text_button, widget_style};
use crate::providers::{ModSpecification, ModStore, modio};
use eframe::egui;
use std::collections::BTreeMap;

#[derive(Debug)]
pub(in crate::gui) struct CachedVersion {
    file: u32,
    name: String,
    label: String,
}

pub(in crate::gui) type Snapshot = BTreeMap<u32, CachedVersion>;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::gui) struct VersionChange {
    name: String,
    before: String,
    after: String,
}

fn latest_spec(spec: &ModSpecification) -> Option<ModSpecification> {
    if !modio::is_valid_modio_url(&spec.url) || crate::bitfix::is_patch_spec(spec) {
        return None;
    }
    // A pin stays pinned; this notification compares available versions only.
    if modio::pinned_file(&spec.url).is_some() {
        let (latest, _) = spec.url.rsplit_once('/')?;
        Some(ModSpecification::new(latest.to_owned()))
    } else {
        Some(spec.clone())
    }
}

pub(in crate::gui) fn capture(specs: &[ModSpecification], store: &ModStore) -> Snapshot {
    let mut snapshot = Snapshot::new();
    for spec in specs.iter().filter_map(latest_spec) {
        if store.is_modio_unavailable(&spec) {
            continue;
        }
        let Some((id, file)) = store.cached_modio_file(&spec) else {
            // Recovering missing metadata is not evidence that a mod updated.
            continue;
        };
        snapshot.entry(id).or_insert_with(|| CachedVersion {
            file,
            name: store
                .cached_modio_name(id)
                .unwrap_or_else(|| spec.url.clone()),
            label: store
                .cached_modio_version_label(id, file)
                .unwrap_or_else(|| "Unversioned".to_owned()),
        });
    }
    snapshot
}

pub(in crate::gui) fn changes(before: Snapshot, after: Snapshot) -> Vec<VersionChange> {
    let mut result = Vec::new();
    for (id, new) in after {
        let Some(old) = before.get(&id) else {
            continue;
        };
        // Version strings are not identities. New files can reuse a label.
        if old.file != new.file {
            result.push(VersionChange {
                name: new.name,
                before: old.label.clone(),
                after: new.label,
            });
        }
    }
    result.sort_by_cached_key(|change| (change.name.to_lowercase(), change.name.clone()));
    result
}

impl App {
    pub(in crate::gui) fn show_cache_updates_window(&mut self, ctx: &egui::Context, blocked: bool) {
        let updates = &self.install_state.cache_version_updates;
        if blocked || updates.is_empty() {
            return;
        }

        let mut open = true;
        let mut close = false;
        let width = (ctx.screen_rect().width() - 40.0).clamp(200.0, 420.0);
        let max_height = (ctx.screen_rect().height() - 150.0).clamp(80.0, 320.0);
        let title = egui::RichText::new("Mod updates")
    .color(widget_style::heading_color(&ctx.style().visuals));
        egui::Window::new(title)
            .id(egui::Id::new("mintfixed_cache_version_updates_compact"))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .collapsible(false)
            .auto_sized()
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.spacing_mut().item_spacing.y = 3.0;
                let body = widget_style::body_text_color(ui.visuals());
                let secondary = widget_style::secondary_text_color(ui.visuals());
                let green = update_green(ui.visuals().dark_mode);
                ui.visuals_mut().override_text_color = Some(body);
                widget_style::apply_menu_selection(ui);

                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (index, change) in updates.iter().enumerate() {
                            version_row(ui, index, |ui| {
                                let available = (ui.available_width()
                                    - ui.spacing().item_spacing.x * 3.0)
                                    .max(0.0);
                                let name_width = available * 0.52;
                                let arrow_width = 16.0_f32.min(available * 0.1);
                                let version_width = (available - name_width - arrow_width) / 2.0;
                                let height = ui.spacing().interact_size.y;
                                ui.allocate_ui_with_layout(
                                    egui::vec2(name_width, height),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_width(name_width);
                                        ui.set_max_width(name_width);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&change.name).color(body),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                ui.add_sized(
                                    [version_width, height],
                                    egui::Label::new(
                                        egui::RichText::new(&change.before).color(secondary),
                                    )
                                    .truncate(),
                                );
                                let (arrow, _) = ui.allocate_exact_size(
                                    egui::vec2(arrow_width, height),
                                    egui::Sense::hover(),
                                );
                                let center = arrow.center();
                                let half = (arrow.width() * 0.3).min(5.0);
                                let tip = center + egui::vec2(half, 0.0);
                                let stroke = egui::Stroke::new(1.0, secondary);
                                ui.painter().line_segment(
                                    [center - egui::vec2(half, 0.0), tip],
                                    stroke,
                                );
                                ui.painter().line_segment(
                                    [tip - egui::vec2(3.0, 3.0), tip],
                                    stroke,
                                );
                                ui.painter().line_segment(
                                    [tip - egui::vec2(3.0, -3.0), tip],
                                    stroke,
                                );
                                let label = if change.before == change.after {
                                    format!("{} (new file)", change.after)
                                } else {
                                    change.after.clone()
                                };
                                ui.add_sized(
                                    [version_width, height],
                                    egui::Label::new(egui::RichText::new(&label).color(green))
                                        .truncate(),
                                );
                            });
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.add(mint_text_button("Close")).clicked();
                    });
                });
            });
        if !open || close {
            self.install_state.cache_version_updates.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(file: u32, name: &str, label: &str) -> CachedVersion {
        CachedVersion {
            file,
            name: name.into(),
            label: label.into(),
        }
    }

    #[test]
    fn only_known_changed_file_ids_are_reported_in_name_order() {
        let before = Snapshot::from([
            (1, version(11, "Zebra", "1.0")),
            (2, version(21, "alpha", "2.0")),
            (3, version(31, "Renamed", "before")),
            (4, version(41, "Removed", "1.0")),
        ]);
        let after = Snapshot::from([
            (1, version(12, "Zebra", "1.1")),
            (2, version(22, "alpha", "2.0")),
            (3, version(31, "New name", "after")),
            (5, version(51, "Newly cached", "1.0")),
        ]);
        assert_eq!(
            changes(before, after),
            vec![
                VersionChange {
                    name: "alpha".into(),
                    before: "2.0".into(),
                    after: "2.0".into(),
                },
                VersionChange {
                    name: "Zebra".into(),
                    before: "1.0".into(),
                    after: "1.1".into(),
                },
            ]
        );
    }

    #[test]
    fn unchanged_or_empty_cache_does_not_create_a_notification() {
        assert!(
            changes(
                Snapshot::from([(1, version(11, "Example", "1.0"))]),
                Snapshot::from([(1, version(11, "Example", "1.0"))]),
            )
            .is_empty()
        );
        assert!(changes(Snapshot::new(), Snapshot::new()).is_empty());
    }

    #[test]
    fn pinned_mods_compare_latest_metadata_without_changing_the_pin() {
        let pinned = ModSpecification::new("https://mod.io/g/drg/m/example#12/34".into());
        assert_eq!(
            latest_spec(&pinned).unwrap().url,
            "https://mod.io/g/drg/m/example#12"
        );
        assert_eq!(pinned.url, "https://mod.io/g/drg/m/example#12/34");
        let latest = ModSpecification::new("https://mod.io/g/drg/m/example".into());
        assert_eq!(latest_spec(&latest), Some(latest));
        let local = ModSpecification::new("C:/Mods/example.pak".into());
        assert!(latest_spec(&local).is_none());
    }
}
