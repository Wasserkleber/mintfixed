use super::*;

#[derive(Default)]
pub(in crate::gui) struct HistoryWindow {
    open: bool,
    entries: Vec<Entry>,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    refresh_queued: Option<std::path::PathBuf>,
    error: Option<String>,
    feedback: Option<String>,
    pending: Option<((usize, usize, u64), RevertAction)>,
    search: String,
    reversible_only: bool,
}

impl HistoryWindow {
    pub(in crate::gui) fn open(&mut self, data_dir: &Path) {
        self.open = true;
        self.refresh(data_dir);
    }

    /// Reload after a completed install, but only while the window is visible.
    pub(in crate::gui) fn refresh_if_open(&mut self, data_dir: &Path) {
        if self.open {
            self.refresh(data_dir);
        }
    }

    fn refresh(&mut self, data_dir: &Path) {
        if self.loading.is_some() {
            self.refresh_queued = Some(data_dir.to_owned());
            return;
        }
        let data_dir = data_dir.to_owned();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.error = None;
        self.loading = None;
        match std::thread::Builder::new()
            .name("mintfixed-history-read".into())
            .spawn(move || {
                let _ = sender.send(installation_history::load(&data_dir));
            }) {
            Ok(_) => self.loading = Some(receiver),
            Err(error) => self.error = Some(format!("Could not start history refresh: {error}")),
        }
    }

    fn poll_refresh(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.loading else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(entries)) => {
                self.entries = entries;
                self.error = None;
                self.loading = None;
            }
            Ok(Err(error)) => {
                self.error = Some(error);
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("History refresh stopped unexpectedly".into());
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        if self.loading.is_none()
            && let Some(data_dir) = self.refresh_queued.take()
        {
            self.refresh(&data_dir);
            ctx.request_repaint();
        }
    }

    pub(in crate::gui) fn show(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if !self.open {
            self.pending = None;
            return;
        }
        self.poll_refresh(ctx);
        let mut open = self.open;
        let mut requested = None;
        // A new ID resets the undersized window saved by earlier versions.
        // Keep the content within the current viewport, including small displays.
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).max(120.0);
        let height = (screen.height() - 64.0).max(100.0);
        let list_height = (height - 150.0).clamp(64.0, 620.0);
        egui::Window::new("Installation history")
            .id(egui::Id::new("mintfixed-installation-history-layout-v3"))
            .open(&mut open)
            .default_size(egui::vec2(width.min(640.0), height.min(380.0)))
            .min_size(egui::vec2(width.min(400.0), height.min(200.0)))
            .max_size(egui::vec2(width, height))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Leave room for the filters and actions; wrap only on narrow windows.
                    let reserved_toolbar_width = if !self.search.is_empty() || self.reversible_only {
                        335.0
                    } else {
                        260.0
                    };
                    let search_width = (ui.available_width() - reserved_toolbar_width).clamp(90.0, 360.0);
                    ui.add_sized([search_width, ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(&mut self.search).hint_text("Search changes…"));
                    ui.checkbox(&mut self.reversible_only, "Revertible only");
                    if (!self.search.is_empty() || self.reversible_only)
                        && ui.small_button("Clear filters").clicked()
                    {
                        self.search.clear();
                        self.reversible_only = false;
                    }
                    if self.loading.is_some() {
                        ui.spinner();
                        ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    }
                    if ui.add_enabled(self.loading.is_none(), crate::gui::mint_text_button("Refresh")).clicked() {
                        self.refresh(&state.dirs.data_dir);
                    }
                    ui.menu_button("Help", |ui| {
                        ui.set_max_width(320.0);
                        ui.label("Only changes between verified installations are recorded.");
                        ui.label("Revert changes the configuration only. Install mods to apply it to DRG.");
                        ui.label("Open the original profile for profile-specific reversions. Later conflicting edits are checked before saving.");
                        ui.label("Older records and changes without safe restoration data are read-only. Use Settings for the global Bitfix switch.");
                        ui.label("Group attachments can be reversed if the shared group is unchanged. Shared-group deletions and membership changes are read-only. Expand group entries to inspect their recorded members.");
                        ui.label("Previous local file contents are not backed up.");
                    });
                });
                if !state.config.installation_history_enabled {
                    ui.colored_label(ui.visuals().warn_fg_color, "Recording is disabled in Settings.");
                }
                if let Some(message) = &self.feedback {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                }
                if self.feedback.is_some() && ui.small_button("Dismiss message").clicked() {
                    self.feedback = None;
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return;
                }
                ui.weak("Install mods to apply reverted changes.");
                ui.separator();
                if self.entries.is_empty() {
                    if self.loading.is_some() {
                        ui.weak("Loading installation history…");
                        return;
                    }
                    ui.weak("No recorded changes yet. The first verified installation establishes the baseline.");
                    return;
                }
                let query = self.search.trim().to_lowercase();
                let filtered = !query.is_empty() || self.reversible_only;
                let mut visible = 0;
                let mut first_visible = true;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(ui.available_height().min(list_height).max(64.0))
                    .show(ui, |ui| {
                        for (index, entry) in self.entries.iter().enumerate().rev() {
                            let count = entry.changes.iter()
                                .filter(|change| matches_filter(change, &query, self.reversible_only))
                                .count();
                            if count == 0 {
                                continue;
                            }
                            visible += count;
                            let title = if count == entry.changes.len() {
                                format!("{} · {}", age_label(entry.unix_seconds), change_count(count))
                            } else {
                                format!("{} · {count} of {} changes", age_label(entry.unix_seconds), entry.changes.len())
                            };
                            ui.push_id((entry.unix_seconds, index), |ui| {
                                let header = egui::CollapsingHeader::new(title)
                                    .id_salt("entry")
                                    .default_open(first_visible);
                                // Search results should not remain hidden in collapsed records.
                                let header = if filtered { header.open(Some(true)) } else { header };
                                header.show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for (change_index, change) in entry.changes.iter().enumerate() {
                                        if !matches_filter(change, &query, self.reversible_only) {
                                            continue;
                                        }
                                        ui.push_id(change_index, |ui| {
                                            let (kind, detail) = change_display(change);
                                            let affected = group_affected_mods(change);
                                            let affected_id = ui.make_persistent_id("group-affected-mods");
                                            let search_expands = !query.is_empty() && affected.is_some_and(|mods| affected_matches(mods, &query));
                                            let mut expanded = search_expands || ui.data(|data| data.get_temp::<bool>(affected_id).unwrap_or(false));
                                            // Keep the action beside its description instead of
                                            // reserving the entire row width for an action column.
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.label(egui::RichText::new(if detail.is_empty() {
                                                    kind.to_owned()
                                                } else {
                                                    format!("{kind}:")
                                                }).strong().color(change_color(ui, kind)));
                                                if !detail.is_empty() {
                                                    ui.add(egui::Label::new(detail).wrap());
                                                }
                                                if let Some(mods) = affected {
                                                    let (singular, plural) = match kind {
                                                        "Deleted" => ("former member", "former members"),
                                                        "Updated" => ("membership change", "membership changes"),
                                                        "Added" | "Removed" => ("recorded member", "recorded members"),
                                                        _ => ("affected mod", "affected mods"),
                                                    };
                                                    if mods.is_empty() {
                                                        ui.weak(format!("0 {plural}")).on_hover_text("No affected members were recorded. Older entries may have incomplete details.");
                                                    } else {
                                                        let count = format!("{} {}", mods.len(), if mods.len() == 1 { singular } else { plural });
                                                        if group_disclosure(ui, count, expanded)
                                                            .on_hover_text("Show members recorded for this group change. Independent or ambiguous installation changes may also appear separately.")
                                                            .clicked() && !search_expands
                                                        {
                                                            expanded = !expanded;
                                                            ui.data_mut(|data| data.insert_temp(affected_id, expanded));
                                                        }
                                                    }
                                                }
                                                if matches!(change, Change::Reversible(action) if action.reverted_at.is_some()) {
                                                    ui.label(egui::RichText::new("Reverted").small().strong())
                                                        .on_hover_text("This change was already reverted in the configuration");
                                                } else if let Change::Reversible(action) = change {
                                                    if ui.add_enabled(!busy && self.pending.is_none() && self.loading.is_none(), egui::Button::new("Revert").small())
                                                        .on_hover_text("Reverse this change only")
                                                        .on_disabled_hover_text("Finish the active operation first")
                                                        .clicked()
                                                    {
                                                        requested = Some(((index, change_index, entry.unix_seconds), (**action).clone()));
                                                    }
                                                } else {
                                                    ui.label(egui::RichText::new("Read-only").small().weak())
                                                        .on_hover_text("No safe reversal data is available for this change");
                                                }
                                            });
                                            if expanded && let Some(mods) = affected {
                                                ui.indent("affected-mod-list", |ui| {
                                                    for name in mods {
                                                        ui.add(egui::Label::new(egui::RichText::new(name).small()).wrap());
                                                    }
                                                });
                                            }
                                        });
                                    }
                                }).header_response.on_hover_text(&entry.mintfixed_version);
                            });
                            first_visible = false;
                            ui.add_space(1.0);
                        }
                        if visible == 0 {
                            ui.weak("No changes match your filters.");
                        }
                    });
            });
        self.open = open;
        if !open {
            self.pending = None;
            return;
        }
        if let Some(action) = requested {
            self.pending = Some(action);
        }
        self.confirm_pending(ctx, state, busy);
    }
}

mod confirmation;
