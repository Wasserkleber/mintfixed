// Main eframe UI frame and event handling; extracted without changing behavior.
use crate::gui::*;

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        self.title_bar_icon.update(frame);
        if self.consolidation.is_none() {
            group_controls::update_external_file_drag(ctx, frame);
        }
        self.prepare_diagnostics_lint();
        self.frame_begin(ctx);
        self.poll_mod_updates(ctx);
        self.installation_history.poll_recovery(ctx);
        self.prepare_diagnostics_lint();
        self.sync_profile_status(ctx);
        self.refresh_unavailable_overview();
        self.poll_diagnostics_missing(ctx);
        self.frame_overlays(ctx);
        self.prepare_diagnostics_lint();
        self.sync_profile_status(ctx);
        self.route_logs_diagnostics(ctx);
        self.frame_navigation(ctx);
        if self.main_tab != MainTab::Settings {
            self.settings_page = None;
        }
        if self.main_tab != MainTab::History {
            self.installation_history.close_page();
        }
        if self.main_tab != MainTab::Bitfix {
            self.reset_bitfix_page();
        }
        self.frame_toolbar(ctx);
        self.frame_status_details(ctx);
        match self.main_tab {
            MainTab::Mods => self.frame_main_panel(ctx),
            MainTab::Settings => self.frame_settings_page(ctx),
            MainTab::History => self.frame_history_page(ctx),
            MainTab::Diagnostics => self.frame_diagnostics_page(ctx),
            MainTab::Bitfix => self.frame_bitfix_page(ctx),
            MainTab::CrashReporter => self.frame_crash_reporter_page(ctx),
            MainTab::NativeMods => self.frame_native_mods_page(ctx),
            MainTab::Help => self.frame_help_page(ctx),
        }
        self.show_settings(ctx);
        if !self.pak_fix_downloading() && self.consolidation.is_none() {
            self.show_folder_removal_confirmation(ctx);
            self.show_folder_rename(ctx);
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.edit_history
                .sync(&self.state.mod_data, self.state.mod_data.revision());
        }
        // Paint one foreground modal after the normal UI, including Settings.
        settings::consolidation::show(self, ctx);
        if self.consolidation.is_none() {
            settings::compatibility::show(self, ctx);
        }
        self.status_state
            .maintain_archive_errors(&self.state.dirs.data_dir, ctx);
        if let Some(action) = LastAction::take_queued(ctx) {
            self.status_state.last_action = Some(action);
        }
    }
}
