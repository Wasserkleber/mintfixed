use super::*;
use controls::Category;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HistoryScope {
    #[default]
    Profile,
    Global,
    Dlls,
}

#[derive(Default)]
pub(in crate::gui) struct HistoryWindow {
    open: bool,
    entries: Vec<Entry>,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    refresh_queued: Option<std::path::PathBuf>,
    error: Option<String>,
    feedback: Option<String>,
    pending: Option<((usize, usize, u64), RevertAction)>,
    pending_snapshot: Option<(usize, Entry)>,
    snapshot_cache_check: Option<confirmation::SnapshotCacheCheck>,
    snapshot_restore_error: Option<String>,
    recovery: Option<std::sync::mpsc::Receiver<Result<usize, String>>>,
    recovery_notice: Option<String>,
    recovery_progress: Option<(
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
        usize,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    )>,
    search: String,
    reversible_only: bool,
    category: Category,
    scope: HistoryScope,
    active_profile_id: Option<String>,
    selected: Option<usize>,
    selection_cleared_by_user: bool,
    selection_generation: u64,
    refresh_requested: bool,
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
                let preserved =
                    selection::restore_selection(&self.entries, self.selected, &entries);
                if preserved.is_none() {
                    self.select(None);
                } else {
                    // The record moved, not the selection. Preserve its scroll/disclosure state.
                    self.selected = preserved;
                }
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

    pub(in crate::gui) fn recovery_busy(&self) -> bool {
        self.recovery.is_some()
    }

    fn start_recovery(
        &mut self,
        ctx: &egui::Context,
        state: &State,
        requests: Vec<(crate::providers::ModSpecification, String)>,
    ) {
        if self.recovery.is_some() {
            return;
        }
        let store = state.store.clone();
        let ctx = ctx.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.recovery = Some(receiver);
        self.recovery_notice = None;
        self.feedback = None;
        let progress = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let count = requests.len();
        self.recovery_progress = Some((progress.clone(), count, cancelled.clone()));
        tokio::spawn(async move {
            let result = async {
                for (spec, hash) in requests {
                    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(
                            "Recovery cancelled; already verified files remain cached".into()
                        );
                    }
                    store
                        .recover_historical_mod(&spec, &hash)
                        .await
                        .map_err(|error| format!("{}: {error}", spec.url))?;
                    progress.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    ctx.request_repaint();
                }
                Ok(count)
            }
            .await;
            let _ = sender.send(result);
            ctx.request_repaint();
        });
    }

    // Poll even after navigation away from History, so the shared operation
    // gate is always released and a completed download never alters a profile.
    pub(in crate::gui) fn poll_recovery(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.recovery else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(count)) => {
                self.recovery_notice = Some(format!(
                    "Verified {count} historical mod.io files. Select Restore or Revert to apply them."
                ));
                self.recovery = None;
            }
            Ok(Err(error)) => {
                self.feedback = Some(error);
                self.recovery = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.feedback = Some("Historical file recovery stopped unexpectedly".into());
                self.recovery = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }

    pub(in crate::gui) fn close_page(&mut self) {
        self.open = false;
        self.pending = None;
        self.pending_snapshot = None;
    }

    fn entry_visible(&self, entry: &Entry) -> bool {
        match self.scope {
            HistoryScope::Profile => {
                self.active_profile_id.is_some()
                    && entry.profile_id == self.active_profile_id
                    && !entry.global
            }
            HistoryScope::Global => entry.global && !entry.is_dll_history(),
            HistoryScope::Dlls => entry.is_dll_history(),
        }
    }

    fn entry_matches(&self, entry: &Entry, query: &str) -> bool {
        self.entry_visible(entry)
            && (entry
                .changes
                .iter()
                .any(|change| self.matching(change, query))
                || (entry.changes.is_empty()
                    && (entry.has_snapshot()
                        || entry.snapshot_note.as_deref()
                            == Some("Reverted configuration change"))
                    && self.category == Category::All
                    && !self.reversible_only
                    && (query.is_empty()
                        || entry
                            .snapshot_note
                            .as_ref()
                            .is_some_and(|note| note.to_lowercase().contains(query)))))
    }

    fn select(&mut self, selected: Option<usize>) {
        if self.selected != selected {
            self.selected = selected;
            self.selection_generation = self.selection_generation.wrapping_add(1);
        }
    }

    fn click_snapshot(&mut self, index: usize) {
        self.pending = None;
        self.pending_snapshot = None;
        let selected = selection::toggle_selection(self.selected, index);
        self.selection_cleared_by_user = selected.is_none();
        self.select(selected);
    }

    fn synchronize_selection(&mut self, query: &str) {
        if self.selection_cleared_by_user {
            return;
        }
        let selected_visible = self
            .selected
            .and_then(|index| self.entries.get(index))
            .is_some_and(|entry| self.entry_matches(entry, query));
        if !selected_visible {
            let selected = self
                .entries
                .iter()
                .rposition(|entry| self.entry_matches(entry, query));
            self.select(selected);
        }
    }

    pub(in crate::gui) fn show_page(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut State,
        busy: bool,
    ) -> bool {
        if !self.open {
            self.open(&state.dirs.data_dir);
        }
        let ctx = ui.ctx().clone();
        self.poll_refresh(&ctx);
        let profile_id = state
            .mod_data
            .try_get_active_profile()
            .map(|profile| installation_history::profile_key(&profile.id));
        if self.active_profile_id != profile_id {
            self.active_profile_id = profile_id;
            self.selection_cleared_by_user = false;
            self.pending = None;
            self.pending_snapshot = None;
            self.select(None);
        }
        let scope = self.scope;
        self.controls(ui);
        if self.scope != scope {
            self.selection_cleared_by_user = false;
            self.pending = None;
            self.pending_snapshot = None;
            self.select(None);
        }
        ui.add_space(crate::gui::App::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
        if !state.config.installation_history_enabled {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Recording is disabled in Settings.",
            );
        }
        if self.recovery_busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                if let Some((progress, total, cancelled)) = &self.recovery_progress {
                    let done = progress.load(std::sync::atomic::Ordering::Relaxed);
                    ui.label(format!("Historical files: {done}/{total}"));
                    if ui
                        .add_enabled(
                            !cancelled.load(std::sync::atomic::Ordering::Relaxed),
                            crate::gui::mint_text_button("Cancel"),
                        )
                        .on_hover_text("Stop after the current file finishes")
                        .clicked()
                    {
                        cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
        if let Some(message) = &self.recovery_notice {
            ui.label(message);
            if ui.small_button("Dismiss recovery message").clicked() {
                self.recovery_notice = None;
            }
        }
        if let Some(message) = &self.feedback {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().error_fg_color, message);
            });
            if ui.small_button("Dismiss message").clicked() {
                self.feedback = None;
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            // Old entries may be visible after an unsuccessful refresh, but never offer reversal.
        }
        let busy = busy || self.error.is_some();
        let query = self.search.trim().to_lowercase();
        self.synchronize_selection(&query);
        let current_snapshot = if self.scope == HistoryScope::Profile && self.error.is_none() {
            Entry::current_snapshot_index(&self.entries, &state.mod_data)
        } else {
            None
        };
        let height = ui.available_height().max(0.0);
        // Match Crash Reporter's wide master/detail layout and narrow stacked fallback.
        if ui.available_width() >= 700.0 {
            let width = (ui.available_width() * 0.26).clamp(180.0, 260.0);
            ui.horizontal_top(|ui| {
                let original_spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(width, ui.available_height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = original_spacing;
                        ui.set_max_width(width);
                        self.list_ui(ui, height, &query, current_snapshot);
                    },
                );
                ui.add(egui::Separator::default().spacing(1.0));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = original_spacing;
                    self.details_ui(ui, height, busy, &query);
                });
            });
        } else {
            self.list_ui(ui, (height * 0.30).max(50.0), &query, current_snapshot);
            ui.separator();
            self.details_ui(ui, ui.available_height().max(0.0), busy, &query);
        }
        if self.refresh_requested {
            self.refresh_requested = false;
            self.refresh(&state.dirs.data_dir);
            ctx.request_repaint();
        }
        self.confirm_pending(&ctx, state, busy);
        self.confirm_snapshot(&ctx, state, busy)
    }
}

mod confirmation;
mod controls;
mod details;
mod list;
mod selection;

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn deselection_survives_subsequent_frames_and_refresh() {
        let entries = [1, 2]
            .into_iter()
            .map(|timestamp| {
                serde_json::from_value(serde_json::json!({
                    "unix_seconds": timestamp,
                    "mintfixed_version": "test",
                    "changes": [{"Added": "a.pak"}],
                    "global": true
                }))
                .unwrap()
            })
            .collect();
        let mut window = HistoryWindow {
            scope: HistoryScope::Global,
            entries,
            ..Default::default()
        };
        window.synchronize_selection("");
        assert_eq!(window.selected, Some(1));
        window.click_snapshot(0);
        window.synchronize_selection("");
        assert_eq!(window.selected, Some(0));
        window.click_snapshot(0);
        let generation = window.selection_generation;
        for _ in 0..3 {
            window.synchronize_selection("");
            assert_eq!(window.selected, None);
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(Ok(window.entries.clone())).unwrap();
        window.loading = Some(receiver);
        window.poll_refresh(&egui::Context::default());
        window.synchronize_selection("");
        assert_eq!(window.selected, None);
        assert_eq!(window.selection_generation, generation);
        window.click_snapshot(1);
        window.synchronize_selection("");
        assert_eq!(window.selected, Some(1));
    }

    #[test]
    fn dll_history_is_not_mixed_into_bitfix_or_profile_history() {
        let mut window = HistoryWindow::default();
        let mut entry: Entry = serde_json::from_value(serde_json::json!({
            "unix_seconds": 1,
            "mintfixed_version": "test",
            "changes": [],
            "global": true,
            "profile_id": "dll:game"
        }))
        .unwrap();
        assert!(!window.entry_visible(&entry));
        window.scope = HistoryScope::Global;
        assert!(!window.entry_visible(&entry));
        window.scope = HistoryScope::Dlls;
        assert!(window.entry_visible(&entry));
        entry.profile_id = None;
        assert!(!window.entry_visible(&entry));
        window.scope = HistoryScope::Global;
        assert!(window.entry_visible(&entry));
    }
}
