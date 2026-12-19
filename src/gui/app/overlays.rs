use crate::gui::*;

// A higher-priority window retains its state even if it is hidden for a frame.
fn update_popup_blocked(recovery: bool, crash: bool, reporter: bool, install_busy: bool) -> bool {
    recovery || crash || reporter || install_busy
}

impl App {
    /// Update Cache hands off to integration in frame_begin before the UI is drawn.
    pub(in crate::gui) fn install_operation_busy(&self) -> bool {
        self.install_state.operation_busy() || self.installation_history.recovery_busy()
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
            self.show_provider_parameters(ctx);
        }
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
            self.status_state.last_action = Some(match self.state.mod_data.save() {
                Ok(()) => LastAction::success("Relinked missing local mod file(s)".into()),
                Err(error) => {
                    tracing::warn!(%error, "Could not save relinked local mod files");
                    LastAction::failure(format!(
                        "Relinked missing local mod file(s), but could not save the mod list: {error}"
                    ))
                }
            });
            self.edit_history
                .reset(&self.state.mod_data, self.state.mod_data.revision());
        }
        // Pause local import jobs and previews until the path migration is done.
        if self.consolidation.is_none() {
            folder_import::tick(self, ctx);
            if !self.pak_fix_downloading() {
                folder_import::show_preview(self, ctx);
            }
        }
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
        // Preserve pending notifications while a higher-priority window is active.
        let recovery_open = self.consolidation.is_some() || settings::compatibility::is_open(ctx);
        let crash_open = self.recent_crash.is_some();
        if !recovery_open && let Some(path) = crash_notice::show(ctx, &mut self.recent_crash, true)
        {
            self.main_tab = MainTab::CrashReporter;
            self.crash_history.select(&self.state, path);
        }
        #[cfg(all(feature = "hook", target_os = "windows"))]
        let reporter_open = self
            .startup_crash_reporter_update
            .show(ctx, !(recovery_open || crash_open));
        #[cfg(not(all(feature = "hook", target_os = "windows")))]
        let reporter_open = false;
        let blocked = update_popup_blocked(
            recovery_open,
            crash_open,
            reporter_open,
            self.install_operation_busy(),
        );
        // Cache updates describe refreshed metadata, not installation results.
        // Show them while the automatic installation runs, but yield to recovery
        // and crash/provider prompts. Release notifications wait their turn.
        let cache_popup_blocked = recovery_open
            || crash_open
            || reporter_open
            || self.window_provider_parameters.is_some()
            || self.pak_fix_downloading();
        self.show_cache_updates_window(ctx, cache_popup_blocked);
        self.show_update_window(
            ctx,
            blocked || !self.install_state.cache_version_updates.is_empty(),
        );
        if self.consolidation.is_none() {
            self.show_bitfix_conflict(ctx);
            self.show_native_mods(ctx);
            self.show_replacement_prompt(ctx);
        }
        self.poll_pak_fix_download(ctx);
    }
}

#[cfg(test)]
mod check_updates_tests {
    use super::*;
    #[test]
    fn popup_priority_blocks_updates_for_each_higher_priority_operation() {
        for flags in 0..16 {
            assert_eq!(
                update_popup_blocked(
                    flags & 1 != 0,
                    flags & 2 != 0,
                    flags & 4 != 0,
                    flags & 8 != 0
                ),
                flags != 0
            );
        }
    }
}
