use super::*;

type VersionCheck = Result<crate::state::installation_history::SnapshotVersionNotice, String>;

pub(super) enum SnapshotVersionCheck {
    Checking(std::sync::mpsc::Receiver<VersionCheck>),
    Finished(VersionCheck),
}

// Start installation only after a successful configuration restore.
fn apply_snapshot_choice(
    confirm: bool,
    restore: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    if !confirm {
        return Ok(false);
    }
    restore()?;
    Ok(true)
}

/// One change in a confirmation dialog: the kind in its colour, then the mod
/// name as the History rows show it (versions on hover).
fn summary_row(ui: &mut egui::Ui, summary: &str) {
    let (kind, detail) = summary_display(summary);
    let (shown, versions) = super::details::split_versions(&detail);
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(change_color(ui, kind), kind);
        let response = ui.label(compact_history_detail(&shown));
        if let Some(versions) = versions {
            super::details::version_tooltip(response, &versions);
        }
    });
}

/// One "View changes" row, worded like the inline preview: an instruction
/// ("Disable", "Lock") in the change colour, then the mod name, with any
/// version change in a hover tooltip.
fn preview_change_row(ui: &mut egui::Ui, kind: &str, detail: &str) {
    // Rows sit under their group heading, so the group needs no suffix here.
    let plain = if detail == "Group attachment" {
        "whole group".to_owned()
    } else {
        super::details::preview_detail(detail, None)
    };
    let (shown, versions) = super::details::split_versions(&plain);
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(
            change_color(ui, kind),
            super::details::preview_label(kind, detail),
        );
        let response = ui.label(compact_history_detail(&shown));
        if let Some(versions) = versions {
            super::details::version_tooltip(response, &versions);
        }
    });
}

fn preview_changes(ui: &mut egui::Ui, preview: &installation_history::RestorePreview) {
    let mut groups = std::collections::BTreeMap::<Option<&str>, Vec<_>>::new();
    for change in &preview.changes {
        groups
            .entry(change.group.as_deref())
            .or_default()
            .push(change);
    }
    for (group, changes) in groups {
        if let Some(group) = group {
            let tint = preview.group_tints.get(group).map(String::as_str);
            let color = crate::gui::mod_list_style::group_header_text_color(ui, tint)
                .unwrap_or_else(|| ui.visuals().text_color());
            ui.label(
                egui::RichText::new(format!("(group) {group}"))
                    .strong()
                    .color(color),
            );
            ui.indent(("restore-preview-group", group), |ui| {
                for change in changes {
                    preview_change_row(ui, change.kind, &change.detail);
                }
            });
        } else {
            for change in changes {
                preview_change_row(ui, change.kind, &change.detail);
            }
        }
    }
}

impl HistoryWindow {
    fn snapshot_opened_this_frame(&self, time: f64) -> bool {
        self.snapshot_opened_at == Some(time)
    }

    fn check_snapshot_versions(&mut self, ctx: &egui::Context, state: &State, entry: &Entry) {
        if !entry.has_recorded_files() {
            return;
        }
        if self.snapshot_version_check.is_none() {
            let store = state.store.clone();
            let mut data = (**state.mod_data).clone();
            let entry = entry.clone();
            let repaint = ctx.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            self.snapshot_version_check = Some(
                match std::thread::Builder::new()
                    .name("mintfixed-history-version-check".into())
                    .spawn(move || {
                        let _ = sender.send(entry.snapshot_version_notice(&store, &mut data));
                        repaint.request_repaint();
                    }) {
                    Ok(_) => SnapshotVersionCheck::Checking(receiver),
                    Err(error) => SnapshotVersionCheck::Finished(Err(error.to_string())),
                },
            );
        }
        if let Some(SnapshotVersionCheck::Checking(receiver)) = &self.snapshot_version_check {
            match receiver.try_recv() {
                Ok(result) => {
                    self.snapshot_version_check = Some(SnapshotVersionCheck::Finished(result));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.snapshot_version_check = Some(SnapshotVersionCheck::Finished(Err(
                        "Version comparison stopped unexpectedly".into(),
                    )));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    pub(super) fn confirm_snapshot(
        &mut self,
        ctx: &egui::Context,
        state: &mut State,
        busy: bool,
    ) -> bool {
        let Some(entry) = self.pending_snapshot.clone() else {
            self.snapshot_preview = None;
            self.snapshot_versions_expanded = false;
            self.snapshot_opened_at = None;
            self.snapshot_version_check = None;
            self.snapshot_restore_error = None;
            return false;
        };
        // Do not render interactive modal controls on the frame that opened it.
        // This also covers repeated layout passes with the same input time.
        if self.snapshot_opened_this_frame(ctx.input(|input| input.time)) {
            ctx.request_repaint();
            return false;
        }
        self.check_snapshot_versions(ctx, state, &entry);
        let preview = self
            .snapshot_preview
            .get_or_insert_with(|| entry.restore_preview(state));
        let cache = match &self.snapshot_version_check {
            Some(SnapshotVersionCheck::Finished(result)) => Some(result),
            _ => None,
        };
        let can_restore = !busy && self.loading.is_none() && preview.is_ok();
        let can_install = can_restore
            && state.config.drg_pak_path.is_some()
            && (!entry.has_recorded_files() || cache.is_some());
        let modal = egui::Modal::new(egui::Id::new("mintfixed-history-snapshot-confirm"))
            .show(ctx, |ui| {
                let width = (ctx.screen_rect().width() - 48.0).clamp(120.0, 440.0);
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.heading(
                    egui::RichText::new("Restore saved state?")
                        .color(crate::gui::widget_style::heading_color(ui.visuals())),
                );
                ui.add_space(4.0);
                match &preview {
                    Ok(preview) => {
                        // The changes are always listed; no summary box or disclosure.
                        if preview.changes.is_empty() {
                            ui.weak("No mod changes compared with your current configuration.");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("restore-config-preview")
                                .max_height(280.0)
                                .show(ui, |ui| preview_changes(ui, preview));
                        }
                        if entry.has_recorded_files() {
                            match cache {
                                Some(Ok(notice)) => {
                                    if !notice.changed.is_empty() {
                                        ui.colored_label(
                                            ui.visuals().warn_fg_color,
                                            format!("{} mods differ from the snapshot", notice.changed.len()),
                                        );
                                        if ui.push_id("snapshot-version-disclosure", |ui| {
                                            group_disclosure_with_style(
                                                ui,
                                                "View version changes".into(),
                                                self.snapshot_versions_expanded,
                                                egui::TextStyle::Body,
                                            )
                                        }).inner.clicked() {
                                            self.snapshot_versions_expanded = !self.snapshot_versions_expanded;
                                        }
                                        if self.snapshot_versions_expanded {
                                            egui::ScrollArea::vertical().id_salt("restore-version-preview").max_height(140.0).show(ui, |ui| {
                                                for change in &notice.changed {
                                                    ui.label(change);
                                                }
                                            });
                                        }
                                    }
                                    if notice.unknown > 0 {
                                        ui.weak(format!(
                                            "Could not compare {} mod versions.",
                                            notice.unknown
                                        ));
                                    }
                                }
                                Some(Err(error)) => {
                                    ui.colored_label(ui.visuals().warn_fg_color, error);
                                }
                                None => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.weak("Checking mod versions…");
                                    });
                                }
                            }
                        }
                    }
                    Err(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
                if let Some(error) = &self.snapshot_restore_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                    let action = |ui: &mut egui::Ui| {
                        let label = "Restore & install";
                        ui.add_enabled(
                            can_install,
                            crate::gui::widget_style::selection_button(ui, can_install, label),
                        )
                        .on_disabled_hover_text("Requires a configured DRG installation and a completed version comparison.")
                        .clicked()
                    };
                    let confirm = if width >= 380.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), action).inner
                    } else {
                        action(ui)
                    };
                    (cancel, confirm)
                }).inner
            });
        let (cancel, confirm) = modal.inner;
        match apply_snapshot_choice(confirm, || {
            installation_history::restore_snapshot(state, &entry)
        }) {
            Ok(true) => {
                self.feedback = None;
                self.pending_snapshot = None;
                self.refresh(&state.dirs.data_dir);
                ctx.request_repaint();
                return true;
            }
            Ok(false) => {
                if cancel || modal.should_close() {
                    self.pending_snapshot = None;
                }
            }
            Err(error) => {
                self.snapshot_restore_error = Some(error);
                self.snapshot_preview = None;
                self.snapshot_version_check = None;
                ctx.request_repaint();
            }
        }
        false
    }

    pub(super) fn confirm_batch(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        let Some((index, entry)) = self.pending_batch.clone() else {
            return;
        };
        if self.snapshot_opened_this_frame(ctx.input(|input| input.time)) {
            ctx.request_repaint();
            return;
        }
        let actions: Vec<_> = entry
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::Reversible(action) if action.reverted_at.is_none() => Some(action),
                _ => None,
            })
            .collect();
        let read_only = entry
            .changes
            .iter()
            .filter(|change| !matches!(change, Change::Reversible(_)))
            .count();
        let modal = egui::Modal::new(egui::Id::new("history-batch-undo")).show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.heading("Revert these changes?");
            if read_only > 0 {
                ui.weak(format!("{read_only} read-only changes can't be reverted."));
            }
            if actions.iter().any(|action| action.edits_shared_group()) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Shared group changes also affect other profiles.",
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("batch-undo-changes")
                .max_height(240.0)
                .show(ui, |ui| {
                    for action in &actions {
                        summary_row(ui, &action.summary);
                    }
                });
            ui.horizontal(|ui| {
                let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                let confirm = ui
                    .add_enabled(
                        !busy && self.loading.is_none() && !actions.is_empty(),
                        crate::gui::mint_text_button("Revert changes"),
                    )
                    .clicked();
                (cancel, confirm)
            })
            .inner
        });
        let (cancel, confirm) = modal.inner;
        if confirm {
            self.feedback = match installation_history::revert_event(state, &entry) {
                Ok(warning) => {
                    self.entries_changed();
                    if let Some(current) = self.entries.get_mut(index) {
                        for change in &mut current.changes {
                            if let Change::Reversible(action) = change
                                && action.reverted_at.is_none()
                            {
                                action.reverted_at = Some(
                                    SystemTime::now()
                                        .duration_since(SystemTime::UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs(),
                                );
                            }
                        }
                    }
                    if warning.is_none() {
                        self.refresh(&state.dirs.data_dir);
                        ctx.request_repaint();
                    }
                    warning
                }
                Err(error) => Some(format!("Could not revert these changes: {error}")),
            };
            self.pending_batch = None;
        } else if cancel || modal.should_close() {
            self.pending_batch = None;
        }
    }

    pub(super) fn confirm_pending(&mut self, ctx: &egui::Context, state: &mut State, busy: bool) {
        if let Some((location, action)) = self.pending.clone() {
            let modal = egui::Modal::new(egui::Id::new("mintfixed-history-revert-confirm")).show(
                ctx,
                |ui| {
                    ui.set_max_width(380.0);
                    ui.heading("Revert this change?");
                    summary_row(ui, &action.summary);
                    if action.edits_shared_group() {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "This also updates other profiles using the shared group.",
                        );
                    }
                    // All actions on one line.
                    let (cancel, confirm, recover) = ui
                        .horizontal(|ui| {
                            let cancel = ui.add(crate::gui::mint_text_button("Cancel")).clicked();
                            let confirm = ui
                                .add_enabled(
                                    !busy && self.loading.is_none(),
                                    crate::gui::mint_text_button("Revert change"),
                                )
                                .clicked();
                            let recover = action.recovery_request().is_some()
                                && ui
                                    .add_enabled(
                                        !busy && self.loading.is_none(),
                                        crate::gui::mint_text_button("Recover file"),
                                    )
                                    .on_hover_text(
                                        "Download and verify the exact historical file if missing.",
                                    )
                                    .clicked();
                            (cancel, confirm, recover)
                        })
                        .inner;
                    ((cancel, confirm), recover)
                },
            );
            let ((cancel, confirm), recover) = modal.inner;
            if recover {
                if let Some(request) = action.recovery_request() {
                    self.start_recovery(ctx, state, vec![request]);
                }
                self.pending = None;
            } else if confirm {
                self.feedback = match installation_history::revert_change(state, location, &action)
                {
                    Ok(warning) => {
                        // Mark the current row immediately, even when disk persistence fails.
                        self.entries_changed();
                        let (entry_id, change_index, member) = location;
                        let now = SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        if let Some(entry) =
                            self.entries.iter_mut().find(|entry| entry.id == entry_id)
                            && let Some(Change::Reversible(current)) =
                                entry.changes.get_mut(change_index)
                        {
                            match member {
                                None if current.as_ref() == &action => {
                                    current.reverted_at = Some(now);
                                    for member in &mut current.member_actions {
                                        member.reverted_at = Some(now);
                                    }
                                }
                                Some(member) => {
                                    if let Some(target) = current.member_actions.get_mut(member)
                                        && target == &action
                                    {
                                        target.reverted_at = Some(now);
                                    }
                                    if current
                                        .member_actions
                                        .iter()
                                        .all(|m| m.reverted_at.is_some())
                                    {
                                        current.reverted_at = Some(now);
                                    }
                                }
                                None => {}
                            }
                        }
                        if warning.is_none() {
                            self.refresh(&state.dirs.data_dir);
                            ctx.request_repaint();
                        }
                        warning
                    }
                    Err(error) => Some(format!("Could not revert: {error}")),
                };
                self.pending = None;
            } else if cancel || modal.should_close() {
                self.pending = None;
            }
        }
    }
}

#[cfg(test)]
mod snapshot_dialog_tests {
    use super::*;

    #[test]
    fn snapshot_restore_requests_install_only_after_success() {
        assert_eq!(apply_snapshot_choice(true, || Ok(())), Ok(true));
        assert_eq!(
            apply_snapshot_choice(true, || Err("restore failed".into())),
            Err("restore failed".into())
        );
        assert_eq!(
            apply_snapshot_choice(false, || panic!("cancel must not restore")),
            Ok(false)
        );
    }

    #[test]
    fn snapshot_disclosures_are_closed_by_default() {
        let window = HistoryWindow::default();
        assert!(!window.snapshot_versions_expanded);
    }

    #[test]
    fn opening_click_cannot_reach_snapshot_modal() {
        let window = HistoryWindow {
            snapshot_opened_at: Some(12.0),
            ..Default::default()
        };
        assert!(window.snapshot_opened_this_frame(12.0));
        assert!(!window.snapshot_opened_this_frame(12.1));
        assert!(!HistoryWindow::default().snapshot_opened_this_frame(12.0));
    }
}
