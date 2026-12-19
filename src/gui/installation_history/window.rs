use super::*;
use controls::Category;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HistoryScope {
    #[default]
    Profile,
    Global,
    Dlls,
}

/// Restore preview for the selected point, keyed by (entry ID, mod data
/// revision, entries generation).
type InlinePreview = (
    (u64, u64, u64),
    Result<installation_history::RestorePreview, String>,
);

#[derive(Default)]
pub(in crate::gui) struct HistoryWindow {
    open: bool,
    entries: Vec<Entry>,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    refresh_queued: Option<std::path::PathBuf>,
    error: Option<String>,
    feedback: Option<String>,
    pending: Option<(installation_history::ChangeLocation, RevertAction)>,
    pending_snapshot: Option<Entry>,
    pending_batch: Option<(usize, Entry)>,
    snapshot_preview: Option<Result<installation_history::RestorePreview, String>>,
    snapshot_versions_expanded: bool,
    snapshot_opened_at: Option<f64>,
    snapshot_version_check: Option<confirmation::SnapshotVersionCheck>,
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
    inline_preview: Option<InlinePreview>,
    // Bumped whenever `entries` is replaced or edited, to invalidate caches.
    entries_generation: u64,
    // Which point matches the profile: (revision, generation) -> index.
    current_cache: Option<((u64, u64), Option<usize>)>,
    // The filtered timeline, rebuilt only when entries, search or filters change.
    timeline: Option<list::TimelineCache>,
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
                self.entries_changed();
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
        self.pending_batch = None;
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

    fn entry_matches(&self, index: usize, query: &str, current_snapshot: Option<usize>) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        if !self.entry_visible(entry) {
            return false;
        }
        let query = list::snapshot_query(entry, query, current_snapshot == Some(index));
        entry
            .changes
            .iter()
            .any(|change| self.matching(change, query))
            || (entry.changes.is_empty()
                && (entry.has_snapshot()
                    || entry.snapshot_note.as_deref() == Some("Reverted configuration change"))
                && self.category == Category::All
                && !self.reversible_only
                && query.is_empty())
    }

    fn select(&mut self, selected: Option<usize>) {
        if self.selected != selected {
            self.selected = selected;
            self.selection_generation = self.selection_generation.wrapping_add(1);
        }
    }

    // A single stored record can produce two independently selectable rows.
    // Snapshot rows always describe the state AFTER the associated event.
    fn timeline_row_visible(
        &self,
        index: usize,
        snapshot: bool,
        query: &str,
        current_snapshot: Option<usize>,
    ) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        if !self.entry_visible(entry) {
            return false;
        }
        if snapshot {
            entry.has_snapshot()
                && !self.reversible_only
                && self.category == Category::All
                && (self.entry_matches(index, query, current_snapshot)
                    || list::timeline_snapshot_title(entry, current_snapshot == Some(index))
                        .0
                        .to_lowercase()
                        .contains(query))
        } else {
            (!entry.changes.is_empty() || !entry.has_snapshot())
                && self.entry_matches(index, query, None)
        }
    }

    /// A timeline point is shown when either its changes or its saved state match.
    fn timeline_entry_visible(
        &self,
        index: usize,
        query: &str,
        current_snapshot: Option<usize>,
    ) -> bool {
        self.timeline_row_visible(index, false, query, current_snapshot)
            || self.timeline_row_visible(index, true, query, current_snapshot)
    }

    fn click_timeline_row(&mut self, index: usize) {
        self.pending = None;
        self.pending_snapshot = None;
        self.pending_batch = None;
        let selected = selection::toggle_selection(self.selected, index);
        self.selection_cleared_by_user = selected.is_none();
        self.select(selected);
    }

    /// Call after replacing or editing `entries` so cached views rebuild.
    pub(super) fn entries_changed(&mut self) {
        self.entries_generation = self.entries_generation.wrapping_add(1);
    }

    /// The point the profile currently matches. Capturing the profile hashes
    /// every group, so this runs once per configuration change, not per frame.
    fn current_point(&mut self, state: &State) -> Option<usize> {
        let key = (state.mod_data.revision(), self.entries_generation);
        if let Some((cached, index)) = self.current_cache
            && cached == key
        {
            return index;
        }
        let index = Entry::current_snapshot_index(&self.entries, &state.mod_data);
        self.current_cache = Some((key, index));
        index
    }

    /// Compute the selected point's restore preview once per selection and
    /// configuration revision, not on every frame.
    fn update_inline_preview(&mut self, state: &State, current_snapshot: Option<usize>) {
        let Some(entry) = self.selected.and_then(|index| self.entries.get(index)) else {
            self.inline_preview = None;
            return;
        };
        if !entry.has_snapshot() || entry.global || current_snapshot == self.selected {
            self.inline_preview = None;
            return;
        }
        let key = (entry.id, state.mod_data.revision(), self.entries_generation);
        if self
            .inline_preview
            .as_ref()
            .is_none_or(|(cached, _)| *cached != key)
        {
            self.inline_preview = Some((key, entry.restore_preview(state)));
        }
    }

    fn synchronize_selection(&mut self, query: &str, current_snapshot: Option<usize>) {
        // Builds the timeline used here and by the list; cached until its inputs change.
        self.update_timeline(query, current_snapshot);
        if self.selection_cleared_by_user {
            return;
        }
        let selected_visible = self
            .selected
            .is_some_and(|index| self.timeline_entry_visible(index, query, current_snapshot));
        if !selected_visible {
            // The newest visible point, from the cached timeline.
            let selected = self
                .timeline
                .as_ref()
                .and_then(|timeline| timeline.rows.first())
                .map(|row| row.index);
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
            self.pending_batch = None;
            self.select(None);
        }
        let scope = self.scope;
        self.controls(ui);
        if self.scope != scope {
            self.selection_cleared_by_user = false;
            self.pending = None;
            self.pending_snapshot = None;
            self.pending_batch = None;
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
        let current_snapshot = if self.scope == HistoryScope::Profile && self.error.is_none() {
            self.current_point(state)
        } else {
            None
        };
        self.synchronize_selection(&query, current_snapshot);
        self.update_inline_preview(state, current_snapshot);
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
                        self.list_ui(ui, height, current_snapshot);
                    },
                );
                ui.add(egui::Separator::default().spacing(1.0));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = original_spacing;
                    self.details_ui(ui, height, busy, &query, current_snapshot);
                });
            });
        } else {
            self.list_ui(ui, (height * 0.30).max(50.0), current_snapshot);
            ui.separator();
            self.details_ui(
                ui,
                ui.available_height().max(0.0),
                busy,
                &query,
                current_snapshot,
            );
        }
        if self.refresh_requested {
            self.refresh_requested = false;
            self.refresh(&state.dirs.data_dir);
            ctx.request_repaint();
        }
        self.confirm_pending(&ctx, state, busy);
        self.confirm_batch(&ctx, state, busy);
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
        window.synchronize_selection("", None);
        assert_eq!(window.selected, Some(1));
        window.click_timeline_row(0);
        window.synchronize_selection("", None);
        assert_eq!(window.selected, Some(0));
        window.click_timeline_row(0);
        let generation = window.selection_generation;
        for _ in 0..3 {
            window.synchronize_selection("", None);
            assert_eq!(window.selected, None);
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(Ok(window.entries.clone())).unwrap();
        window.loading = Some(receiver);
        window.poll_refresh(&egui::Context::default());
        window.synchronize_selection("", None);
        assert_eq!(window.selected, None);
        assert_eq!(window.selection_generation, generation);
        window.click_timeline_row(1);
        window.synchronize_selection("", None);
        assert_eq!(window.selected, Some(1));
    }

    fn search_entry(note: Option<&str>, changes: serde_json::Value) -> Entry {
        serde_json::from_value(serde_json::json!({
            "unix_seconds": 1,
            "mintfixed_version": "test",
            "changes": changes,
            "profile_id": "profile",
            "snapshot_note": note,
            "snapshot": {
                "profile": "profile",
                "rows": [],
                "lua": [],
                "members": []
            }
        }))
        .unwrap()
    }

    #[test]
    fn snapshot_search_matches_displayed_titles_and_original_notes() {
        let mut window = HistoryWindow {
            active_profile_id: Some("profile".into()),
            entries: vec![
                search_entry(Some("Backup before restore"), serde_json::json!([])),
                search_entry(
                    Some("Restored configuration (recorded versions)"),
                    serde_json::json!([{"RemovedFromList": "https://mod.io/g/drg/m/preset-framework"}]),
                ),
            ],
            ..Default::default()
        };
        assert!(window.entry_matches(0, "pre-restore snapshot", Some(1)));
        assert!(window.entry_matches(0, "backup before restore", Some(1)));
        assert!(window.entry_matches(1, "snapshot restored", Some(1)));
        assert!(window.entry_matches(1, "current configuration", Some(1)));
        assert!(!window.entry_matches(0, "current configuration", Some(1)));
        assert!(!window.entry_matches(1, "current configuration", None));
        assert!(window.entry_matches(1, "removed preset framework", Some(1)));
        assert!(!window.entry_matches(0, "preset framework", Some(1)));
        window.synchronize_selection("pre-restore snapshot", Some(1));
        assert_eq!(window.selected, Some(0));
        window.synchronize_selection("current configuration", Some(1));
        assert_eq!(window.selected, Some(1));

        window.category = Category::Membership;
        assert!(window.entry_matches(1, "snapshot restored", Some(1)));
        assert!(!window.entry_matches(0, "pre-restore snapshot", Some(1)));
        window.category = Category::Updated;
        assert!(!window.entry_matches(1, "snapshot restored", Some(1)));
        window.category = Category::All;
        window.reversible_only = true;
        assert!(!window.entry_matches(1, "current configuration", Some(1)));
        assert!(!window.entry_matches(0, "pre-restore snapshot", Some(1)));
    }

    #[test]
    fn event_and_its_saved_state_are_one_timeline_point() {
        let mut window = HistoryWindow {
            active_profile_id: Some("profile".into()),
            entries: vec![
                search_entry(None, serde_json::json!([{"AddedToList": "a.pak"}])),
                search_entry(Some("Initial configuration"), serde_json::json!([])),
            ],
            ..Default::default()
        };
        assert!(window.timeline_entry_visible(0, "", Some(0)));
        // A point without changes is still shown for its saved state.
        assert!(window.timeline_entry_visible(1, "", Some(0)));
        window.synchronize_selection("", Some(0));
        assert_eq!(window.selected, Some(1));
        window.click_timeline_row(0);
        assert_eq!(window.selected, Some(0));
        window.click_timeline_row(0);
        assert!(window.selected.is_none());
        // Category filters keep a point visible through its matching changes.
        window.category = Category::Membership;
        assert!(window.timeline_entry_visible(0, "", Some(0)));
        assert!(!window.timeline_entry_visible(1, "", Some(0)));
        // The search matches the badge text of the current point.
        window.category = Category::All;
        assert!(window.timeline_entry_visible(0, "current configuration", Some(0)));
        assert!(!window.timeline_entry_visible(1, "current configuration", Some(0)));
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
