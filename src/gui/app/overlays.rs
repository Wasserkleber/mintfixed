// Main frame concern extracted from app/frame.rs; original statements and ordering preserved.
use crate::gui::*;

impl App {
    /// Update Cache hands off to integration in frame_begin before the UI is drawn.
    pub(in crate::gui) fn install_operation_busy(&self) -> bool {
        self.install_state.operation_busy()
    }

    /// Credential validation replaces a provider in the shared ModStore on success.
    pub(in crate::gui) fn provider_check_busy(&self) -> bool {
        self.window_provider_parameters
            .as_ref()
            .is_some_and(|window| window.check_rid.is_some())
    }

    pub(in crate::gui) fn frame_overlays(&mut self, ctx: &egui::Context) {
        // begin draw

        if self.consolidation.is_none() {
            self.show_update_window(ctx);
            self.show_provider_parameters(ctx);
        }
        #[cfg(all(feature = "hook", target_os = "windows"))]
        self.startup_crash_reporter_update.show(ctx);
        if !self.pak_fix_downloading() {
            self.show_profile_windows(ctx);
        }
        let local_mod_folder = self.state.config.local_mod_folder.clone();
        // Missing-file scans can relink paths automatically, without a click.
        if self.consolidation.is_none()
            && !self.pak_fix_downloading()
            && !self.install_operation_busy()
            && missing_local_files::show(
                ctx,
                self.state.mod_data.deref_mut().deref_mut(),
                local_mod_folder.as_deref(),
            )
        {
            self.state.mod_data.save().unwrap();
            self.status_state.last_action = Some(LastAction::success(
                "Relinked missing local mod file(s)".into(),
            ));
            self.edit_history
                .reset(&self.state.mod_data, self.state.mod_data.revision());
        }
        self.show_settings(ctx);
        // Pause local import jobs and previews until the path migration is done.
        if self.consolidation.is_none() {
            folder_import::tick(self, ctx);
            if !self.pak_fix_downloading() {
                folder_import::show_preview(self, ctx);
            }
        }
        if self.consolidation.is_none() {
            self.show_lints_toggle(ctx);
        }
        self.show_lint_report(ctx);
        // Check the configured installation without accessing the disk every frame.
        if self
            .crash_monitor
            .as_ref()
            .is_none_or(|monitor| !monitor.matches_installation(&self.state))
        {
            self.crash_monitor = Some(crash_notice::CrashMonitor::start(&self.state, ctx));
        }
        if let Some(monitor) = &mut self.crash_monitor {
            monitor.poll(&mut self.recent_crash);
        }
        if let Some(path) =
            crash_notice::show(ctx, &mut self.recent_crash, self.consolidation.is_none())
        {
            self.main_tab = MainTab::CrashReporter;
            self.crash_history.select(&self.state, path);
        }
        if self.consolidation.is_none() {
            self.show_bitfix_conflict(ctx);
            self.show_native_mods(ctx);
            self.show_replacement_prompt(ctx);
        }
        self.poll_pak_fix_download(ctx);
    }
}
