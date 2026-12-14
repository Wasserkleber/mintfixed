// settings and provider configuration windows; methods moved intact from gui/mod.rs.
use crate::gui::*;

use super::appdata::appdata_location_settings;

const EXPIRED_MODIO_TOKEN_MESSAGE: &str = "Your mod.io access token has expired or been revoked. Please generate a new token and enter it above.";

impl App {
    /// Report account-level failures without highlighting a particular mod.
    pub(in crate::gui) fn report_expired_modio_token(&mut self, error: &ProviderError) -> bool {
        if error.is_rejected_modio_token() {
            self.modio_token_rejected = true;
        }
        if !error.is_expired_modio_token() {
            return false;
        }
        let mut action = LastAction::failure("mod.io access token expired or revoked".into());
        action.details = Some(format!(
            "Your mod.io access token has expired or been revoked. Please generate a new token and update it in the token configuration window.\n\nTechnical details (mod.io error 11005): {error}"
        ));
        self.status_state.last_action = Some(action);

        if self.window_provider_parameters.is_none()
            && let Some(factory) =
                ModStore::get_provider_factories().find(|factory| factory.id == "modio")
        {
            let mut window = WindowProviderParameters::new(factory, &self.state);
            window.check_error = Some(EXPIRED_MODIO_TOKEN_MESSAGE.into());
            self.window_provider_parameters = Some(window);
        }
        true
    }

    pub(in crate::gui) fn show_provider_parameters(&mut self, ctx: &egui::Context) {
        let operation_busy = self.install_operation_busy();
        let Some(window) = &mut self.window_provider_parameters else {
            return;
        };

        while let Ok((rid, res)) = window.rx.try_recv() {
            if window.check_rid.as_ref().is_some_and(|r| rid == r.0) {
                match res {
                    Ok(()) => {
                        let window = self.window_provider_parameters.take().unwrap();
                        if window.factory.id == "modio" {
                            self.modio_token_rejected = false;
                        }
                        self.state
                            .config
                            .provider_parameters
                            .insert(window.factory.id.to_string(), window.parameters);
                        self.state.config.save().unwrap();
                        self.status_state.last_action = Some(LastAction::success(format!(
                            "{} access credentials verified and saved",
                            window.factory.id
                        )));
                        return;
                    }
                    Err(e) => {
                        if window.factory.id == "modio"
                            && e.is_rejected_modio_token()
                            && self.state.config.provider_parameters.get("modio")
                                == Some(&window.parameters)
                        {
                            self.modio_token_rejected = true;
                        }
                        tracing::warn!("mod.io credential validation failed: {e}");
                        window.check_error = Some(if e.is_expired_modio_token() {
                            EXPIRED_MODIO_TOKEN_MESSAGE.into()
                        } else {
                            e.to_string()
                        });
                    }
                }
                window.check_rid = None;
            }
        }

        let mut open = true;
        let mut check = false;
        egui::Window::new(format!("Configure {} provider", window.factory.id))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                if operation_busy {
                    ui.weak("Wait for the current operation to finish.");
                }
                ui.add_enabled_ui(!operation_busy && window.check_rid.is_none(), |ui| {
                    egui::Grid::new("grid").num_columns(2).show(ui, |ui| {
                        for p in window.factory.parameters {
                            if let Some(link) = p.link {
                                ui.hyperlink_to(p.name, link).on_hover_text(p.description);
                            } else {
                                ui.label(p.name).on_hover_text(p.description);
                            }
                            let res = ui.add(
                                egui::TextEdit::singleline(
                                    window.parameters.entry(p.id.to_string()).or_default(),
                                )
                                .password(true)
                                .desired_width(200.0),
                            );
                            // Validate and save when the user finishes editing (Enter, Tab,
                            // or clicking elsewhere); never persist an unchecked token.
                            if res.lost_focus()
                                && !window.parameters.values().all(|value| value.is_empty())
                                && self.state.config.provider_parameters.get(window.factory.id)
                                    != Some(&window.parameters)
                            {
                                check = true;
                            }
                            ui.end_row();
                        }
                    });

                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width().max(0.0), ui.spacing().interact_size.y),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if ui.add(crate::gui::mint_text_button("Save")).clicked() {
                                check = true;
                            }
                            if window.check_rid.is_some() {
                                ui.spinner();
                            }
                        },
                    );
                    if let Some(error) = &window.check_error {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(error).color(ui.visuals().error_fg_color),
                            )
                            .wrap(),
                        );
                        if error == EXPIRED_MODIO_TOKEN_MESSAGE {
                            ui.hyperlink_to(
                                "Generate a new mod.io token",
                                "https://mod.io/me/access#token",
                            );
                        }
                    }
                });
            });
        if check && !operation_busy && window.check_rid.is_none() {
            window.check_error = None;
            let tx = window.tx.clone();
            let ctx = ctx.clone();
            let rid = self.request_counter.next();
            let store = self.state.store.clone();
            let params = window.parameters.clone();
            let factory = window.factory;
            let handle = tokio::task::spawn(async move {
                let res = store.add_provider_checked(factory, &params).await;
                tx.send((rid, res)).await.unwrap();
                ctx.request_repaint();
            });
            window.check_rid = Some((rid, handle));
        } else if !open && window.check_rid.is_none() {
            self.window_provider_parameters = None;
        }
    }

    pub(in crate::gui) fn page_settings_button(&mut self, ui: &mut Ui) {
        let scope = self.main_tab;
        let icon = egui::Image::new(egui::include_image!("../../../assets/icons/settings.svg"))
            .fit_to_exact_size(egui::vec2(14.0, 14.0))
            .tint(ui.visuals().text_color());
        if ui
            .add(egui::Button::image(icon))
            .on_hover_text(settings_title(scope))
            .clicked()
        {
            if self
                .settings_window
                .as_ref()
                .is_some_and(|window| window.scope == scope)
            {
                self.settings_window = None;
            } else {
                self.settings_window = Some(WindowSettings::new(&self.state, scope));
            }
        }
    }

    pub(in crate::gui) fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.settings_window.take() else {
            return;
        };
        if window.scope != self.main_tab || self.main_tab == MainTab::Settings {
            return;
        }
        if self.pak_fix_downloading() || self.render_settings(ctx, &mut window) {
            self.settings_window = Some(window);
        }
    }

    pub(in crate::gui) fn frame_settings_page(&mut self, ctx: &egui::Context) {
        let mut window = self
            .settings_page
            .take()
            .unwrap_or_else(|| WindowSettings::new(&self.state, MainTab::Settings));
        self.render_settings(ctx, &mut window);
        self.settings_page = Some(window);
    }

    fn render_settings(&mut self, ctx: &egui::Context, window: &mut WindowSettings) -> bool {
        let mut auto_save_local_folder: Option<(String, bool)> = None;
        let mut rescan_folder = false;
        let mut consolidate = false;
        let can_consolidate = super::consolidation::can_start(self);
        let moving = self.consolidation.is_some();
        let operation_busy = self.install_operation_busy();
        let diagnostics_busy = self.diagnostics_busy();
        let provider_busy = self.provider_check_busy();
        let scope = window.scope;
        let page = scope == MainTab::Settings;
        let compact = scope == MainTab::Mods;
        let mut open = true;
        let mut try_save = false;
        let draw = |ui: &mut Ui| {
            if moving || self.pak_fix_downloading() {
                ui.disable();
            }
            let wide = page && ui.available_width() >= 820.0;
            let mut draw_section = |ui: &mut Ui, section: SettingsSection| {
                settings_section(ui, section, compact, |ui, rows| match section {
                    SettingsSection::Paths => {
                        let path_width = ui.spacing().text_edit_width;
                        if includes_settings(scope, MainTab::Mods) {
                            ui.label(if compact { "DRG pak" } else { "DRG pak:" }).on_hover_cursor(egui::CursorIcon::Help).on_hover_text("Path to FSD-WindowsNoEditor.pak (FSD-WinGDK.pak for Microsoft Store version)\nLocated inside the \"Deep Rock Galactic\" installation directory under FSD/Content/Paks.");
                            ui.horizontal(|ui| {
                                let res = ui
                                    .add_enabled(
                                        !operation_busy,
                                        egui::TextEdit::singleline(&mut window.drg_pak_path)
                                            .desired_width(path_width),
                                    )
                                    .on_disabled_hover_text(
                                        "Wait for the current operation to finish.",
                                    )
                                    .on_hover_text(&window.drg_pak_path);
                                if res.changed() {
                                    window.drg_pak_path_err = None;
                                }
                                if !operation_busy && res.lost_focus() {
                                    try_save = true;
                                }
                                let mut browse = |ui: &mut Ui| {
                                    if ui
                                        .add_enabled(
                                            !operation_busy,
                                            crate::gui::mint_text_button("Browse"),
                                        )
                                        .on_disabled_hover_text(
                                            "Wait for the current operation to finish.",
                                        )
                                        .clicked()
                                        && let Some(fsd_pak) = rfd::FileDialog::new()
                                            .add_filter("DRG Pak", &["pak"])
                                            .pick_file()
                                    {
                                        window.drg_pak_path = fsd_pak.to_string_lossy().to_string();
                                        window.drg_pak_path_err = None;
                                        try_save = true;
                                    }
                                };
                                if compact {
                                    ui.with_layout(Layout::right_to_left(Align::Center), browse);
                                } else {
                                    browse(ui);
                                }
                            });
                            rows.end_row(ui);

                            ui.label(if compact { "Local mods folder" } else { "Local mods folder:" })
                                .on_hover_text("Choose a local mods folder. Use Import .pak/.zip beside Add mod to scan it; only explicit exclusions stay hidden.");
                            ui.horizontal(|ui| {
                                let res = ui
                                    .add_enabled(
                                        !operation_busy,
                                        egui::TextEdit::singleline(&mut window.local_mod_folder)
                                            .desired_width(path_width)
                                            .hint_text("Choose a mods folder..."),
                                    )
                                    .on_disabled_hover_text(
                                        "Wait for the current operation to finish.",
                                    )
                                    .on_hover_text(&window.local_mod_folder);
                                if res.changed() {
                                    window.local_mod_folder_err = None;
                                    auto_save_local_folder =
                                        Some((window.local_mod_folder.clone(), false));
                                }
                                if !operation_busy && is_committed(&res) {
                                    auto_save_local_folder =
                                        Some((window.local_mod_folder.clone(), true));
                                }
                                let mut browse = |ui: &mut Ui| {
                                    if ui
                                        .add_enabled(
                                            !operation_busy,
                                            crate::gui::mint_text_button("Browse"),
                                        )
                                        .on_disabled_hover_text(
                                            "Wait for the current operation to finish.",
                                        )
                                        .clicked()
                                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                                    {
                                        window.local_mod_folder = folder.display().to_string();
                                        window.local_mod_folder_err = None;
                                        auto_save_local_folder =
                                            Some((window.local_mod_folder.clone(), true));
                                    }
                                };
                                if compact {
                                    ui.with_layout(Layout::right_to_left(Align::Center), browse);
                                } else {
                                    browse(ui);
                                }
                            });
                            rows.end_row(ui);
                            for error in [&window.drg_pak_path_err, &window.local_mod_folder_err]
                                .into_iter()
                                .flatten()
                            {
                                if !compact {
                                    ui.label("");
                                }
                                ui.add_sized(
                                    egui::vec2(
                                        if compact {
                                            ui.available_width()
                                        } else {
                                            path_width
                                        },
                                        0.0,
                                    ),
                                    egui::Label::new(
                                        RichText::new(error).color(ui.visuals().error_fg_color),
                                    )
                                    .wrap(),
                                );
                                rows.end_row(ui);
                            }
                        }
                        if compact {
                            settings_action_row(
                                ui,
                                rows,
                                true,
                                |ui| {
                                    ui.label("Move local mods");
                                },
                                |ui| {
                                    consolidate |=
                                        move_local_mods_button(ui, window, can_consolidate, true);
                                },
                            );
                        }
                        if page {
                            ui.label("App data folder:");
                            let restart_available = !moving
                                && self.install_state.integrate_rid.is_none()
                                && self.install_state.update_rid.is_none()
                                && self.lint_state.lint_rid.is_none()
                                && self.resolve_state.resolve_mod_rid.is_none()
                                && self.pending_group_files == 0
                                && self
                                    .window_provider_parameters
                                    .as_ref()
                                    .is_none_or(|window| window.check_rid.is_none());
                            ui.add_enabled_ui(!operation_busy, |ui| {
                                appdata_location_settings(
                                    ui,
                                    &self.state.dirs,
                                    restart_available,
                                    None,
                                );
                            })
                            .response
                            .on_disabled_hover_text("Wait for the current operation to finish.");
                            rows.end_row(ui);
                        }
                    }
                    SettingsSection::Files => {
                        if page {
                            ui.label("Shared MINT config:");
                            if ui.add(crate::gui::mint_text_button("Manage…"))
                                .on_hover_text("Native Mintfixed files automatically overwrite the shared files with exact copies. View synchronization status and backups.")
                                .clicked()
                            {
                                super::compatibility::request(ui.ctx());
                            }
                            rows.end_row(ui);
                        }
                        if page {
                            ui.label("Move local mods:");
                            consolidate |=
                                move_local_mods_button(ui, window, can_consolidate, false);
                            rows.end_row(ui);
                        }
                        if page {
                            let config_dir = &self.state.dirs.config_dir;
                            let cache_dir = &self.state.dirs.cache_dir;
                            let data_dir = &self.state.dirs.data_dir;
                            // Determine Steam/WinGDK paths from the configured game pak.
                            let installation =
                                self.state.config.drg_pak_path.as_deref().and_then(|pak| {
                                    mint_lib::DRGInstallation::from_pak_path(pak).ok()
                                });

                            ui.label("Directories:");
                            let directories_button =
                                ui.add(crate::gui::mint_text_button("Open directories"));
                            let directories_popup_id =
                                ui.make_persistent_id("settings_directories_popup");
                            if directories_button.clicked() {
                                ui.memory_mut(|memory| memory.toggle_popup(directories_popup_id));
                            }
                            egui::popup::popup_below_widget(
                                ui,
                                directories_popup_id,
                                &directories_button,
                                egui::popup::PopupCloseBehavior::CloseOnClickOutside,
                                |ui| {
                                    egui::Grid::new("settings_directory_shortcuts_grid")
                                        .num_columns(2)
                                        .show(ui, |ui| {
                                            path_menu_entry(ui, "Config", config_dir, true);
                                            path_menu_entry(ui, "Cache", cache_dir, true);
                                            path_menu_entry(ui, "Data", data_dir, true);
                                            path_menu_entry(
                                                ui,
                                                "Lint reports",
                                                &data_dir.join("lint-reports"),
                                                true,
                                            );
                                            // Group/profile exports are saved next to the running executable.
                                            if let Some(exports_dir) = std::env::current_exe()
                                                .ok()
                                                .and_then(|exe| {
                                                    exe.parent().map(|parent| {
                                                        parent.join("mintfixed exports")
                                                    })
                                                })
                                                .filter(|directory| directory.is_dir())
                                            {
                                                path_menu_entry(ui, "Exports", &exports_dir, true);
                                            }

                                            if let Some(installation) = &installation {
                                                let reporter = installation
                                                    .binaries_directory()
                                                    .join("mintfixed-bpcrash");
                                                let logs =
                                                    installation.root.join("Saved").join("Logs");
                                                path_menu_entry(ui, "DRG logs", &logs, true);
                                                path_menu_entry(
                                                    ui,
                                                    "Crash reports",
                                                    &reporter,
                                                    true,
                                                );
                                            }
                                        });
                                },
                            );
                            rows.end_row(ui);
                        }
                    }
                    SettingsSection::Account => {
                        let issue = modio_token_issue(
                            self.state.config.provider_parameters.get("modio"),
                            self.modio_token_rejected,
                        );
                        let color = ui.visuals().error_fg_color;
                        settings_action_row(
                            ui,
                            rows,
                            compact,
                            |ui| {
                                if let Some(message) = issue {
                                    ui.colored_label(
                                        color,
                                        if compact {
                                            "Access token"
                                        } else {
                                            "Access token:"
                                        },
                                    )
                                    .on_hover_text(message);
                                } else {
                                    ui.label(if compact {
                                        "Access token"
                                    } else {
                                        "Access token:"
                                    });
                                }
                            },
                            |ui| {
                                if let Some(provider_factory) = ModStore::get_provider_factories()
                                    .find(|factory| factory.id == "modio")
                                {
                                    let button = if issue.is_some() {
                                        mint_text_button(RichText::new("Configure").color(color))
                                            .stroke(egui::Stroke::new(1.0, color))
                                    } else {
                                        mint_text_button("Configure")
                                    };
                                    if ui
                                        .add_enabled(
                                            !operation_busy
                                                && !provider_busy
                                                && !provider_factory.parameters.is_empty(),
                                            button,
                                        )
                                        .on_hover_text(
                                            issue.unwrap_or("Configure mod.io access token"),
                                        )
                                        .on_disabled_hover_text(
                                            "Wait for the current operation to finish.",
                                        )
                                        .clicked()
                                    {
                                        self.window_provider_parameters =
                                            Some(WindowProviderParameters::new(
                                                provider_factory,
                                                &self.state,
                                            ));
                                    }
                                } else {
                                    ui.label("mod.io provider unavailable");
                                }
                            },
                        );
                    }
                    SettingsSection::Interface => {
                        if page {
                            ui.label("Theme:");
                            ui.horizontal(|ui| {
                                let config = &mut self.state.config;
                                let old_theme = GuiTheme::into_egui_theme(config.gui_theme);
                                let mut theme = old_theme;
                                for (choice, label) in [
                                    (egui::ThemePreference::Light, "Light"),
                                    (egui::ThemePreference::Dark, "Dark"),
                                    (egui::ThemePreference::System, "System"),
                                ] {
                                    let button =
                                        widget_style::selection_button(ui, theme == choice, label);
                                    if ui.add(button).clicked() {
                                        theme = choice;
                                    }
                                }
                                if theme != old_theme {
                                    ui.memory_mut(|m| m.options.theme_preference = theme);
                                    config.gui_theme = GuiTheme::from_egui_theme(theme);
                                    config.save().unwrap();
                                }
                            });
                            rows.end_row(ui);

                            ui.label("Window size:");
                            if ui.add(crate::gui::mint_text_button("Reset window size"))
                                .on_hover_text("Restore the default window size without changing mod groups or other settings.")
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(DEFAULT_WINDOW_SIZE.into()));
                            }
                            rows.end_row(ui);
                        }
                        #[cfg(windows)]
                        if includes_settings(scope, MainTab::Diagnostics) {
                            ui.label("Startup console:");
                            let config = &mut self.state.config;
                            if ui
                                .add(toggle_switch(&mut config.show_startup_console))
                                .on_hover_text("Show a separate console window with live diagnostic output when Mintfixed starts. Applies after restarting Mintfixed. Logs are saved even when this is disabled.")
                                .changed()
                                && let Err(error) = config.save() {
                                    config.show_startup_console = !config.show_startup_console;
                                    self.status_state.last_action = Some(LastAction::failure(format!("Could not save startup console setting: {error}")));
                                }
                            rows.end_row(ui);
                        }
                    }
                    SettingsSection::Cache => {
                        settings_action_row(
                            ui,
                            rows,
                            compact,
                            |ui| {
                                ui.label(if compact {
                                    "Metadata cache"
                                } else {
                                    "Metadata cache:"
                                });
                            },
                            |ui| {
                                let cache_root = &self.state.dirs.cache_dir;
                                let mut enabled =
                                    crate::integrate::metadata_cache::configured(cache_root);
                                ui.add_enabled_ui(!operation_busy, |ui| {
                                ui.with_layout(
                                    if compact { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) },
                                    |ui| {
                                    if ui.add(toggle_switch(&mut enabled))
                                        .on_disabled_hover_text("Wait for the current operation to finish.")
                                        .on_hover_text("Reuse parsed Blueprint and package metadata when rebuilding an installation with unchanged mod archives. On by default. Uses up to 32 MiB of disposable cache; no downloaded mods are duplicated. Cache misses use normal parsing. Clear removes only this metadata.")
                                        .changed()
                                    {
                                        self.status_state.last_action = Some(match crate::integrate::metadata_cache::set_enabled(cache_root, enabled) {
                                            Ok(()) => LastAction::success(if enabled { "Integration metadata cache enabled".into() } else { "Integration metadata cache disabled".into() }),
                                            Err(error) => LastAction::failure(format!("Could not change integration metadata cache: {error}")),
                                        });
                                    }
                                    if ui.add(crate::gui::mint_text_button("Clear"))
                                        .on_disabled_hover_text("Wait for the current operation to finish.")
                                        .on_hover_text("Delete only disposable integration metadata, not downloaded mods or settings.")
                                        .clicked()
                                    {
                                        self.status_state.last_action = Some(match crate::integrate::metadata_cache::clear(cache_root) {
                                            Ok(()) => LastAction::success("Integration metadata cache cleared".into()),
                                            Err(error) => LastAction::failure(format!("Could not clear integration metadata cache: {error}")),
                                        });
                                    }
                                });
                            });
                            },
                        );

                        settings_action_row(
                            ui,
                            rows,
                            compact,
                            |ui| {
                                ui.label(if compact {
                                    "Stop on update errors"
                                } else {
                                    "Stop on update errors:"
                                });
                            },
                            |ui| {
                                let config = &mut self.state.config;
                                if ui
                                .add_enabled(!operation_busy, toggle_switch(&mut config.strict_cache_update))
                                .on_disabled_hover_text("Wait for the current operation to finish.")
                                .on_hover_text("When a mod can't be refreshed (network, rate limit, auth), stop Update cache with an error. Off: warn and keep using the cached version. Mods removed from mod.io never stop it.")
                                .changed()
                            {
                                config.save().unwrap();
                            }
                            },
                        );
                        if includes_settings(scope, MainTab::Mods) {
                            settings_action_row(
                                ui,
                                rows,
                                compact,
                                |ui| {
                                    ui.label(if compact {
                                        "Archive unused mods"
                                    } else {
                                        "Archive unused mods:"
                                    });
                                },
                                |ui| {
                                    let config = &mut self.state.config;
                                    if ui
                                    .add_enabled(!operation_busy, toggle_switch(&mut config.archive_unused_on_update))
                                    .on_disabled_hover_text("Wait for the current operation to finish.")
                                    .on_hover_text("Before updating, move the cached entries of mods no profile or group uses into deprecated_mods.json. Their downloads stay on disk, but adding such a mod back downloads it again. Off: every cached mod is kept and refreshed.")
                                    .changed()
                                {
                                    config.save().unwrap();
                                }
                                },
                            );
                        }
                    }
                    SettingsSection::Updates => {
                        ui.label("Release settings:");
                        if ui.add(mint_text_button("Manage updates")).clicked() {
                            crate::gui::dialogs::update::request(ui.ctx());
                        }
                        rows.end_row(ui);
                    }
                    SettingsSection::History => {
                        ui.label("Record history:");
                        let config = &mut self.state.config;
                        let previous = config.installation_history_enabled;
                        if ui
                            .add_enabled(!operation_busy, toggle_switch(&mut config.installation_history_enabled))
                            .on_disabled_hover_text("Wait for the current operation to finish.")
                            .on_hover_text("Record profile-specific installation snapshots and cache version changes, plus global Bitfix history. Retention settings below control saved snapshots. Historical data can include local paths; review before sharing. Off stops recording; existing history remains available.")
                            .changed()
                            && let Err(error) = config.save()
                        {
                            config.installation_history_enabled = previous;
                            self.status_state.last_action = Some(LastAction::failure(format!("Could not save installation history setting: {error}")));
                        }
                        rows.end_row(ui);
                        let config = &mut self.state.config;
                        let previous = config.installation_history_retention;
                        let mut retention = previous.normalized();
                        ui.label("Records per scope:");
                        let mut changed = ui.add_enabled(
                            !operation_busy,
                            egui::DragValue::new(&mut retention.records_per_scope).range(1..=1000),
                        ).on_hover_text("Maximum records per profile or global scope. Applied on the next recorded change.").changed();
                        rows.end_row(ui);
                        ui.label("Retention (days):");
                        changed |= ui.add_enabled(
                            !operation_busy,
                            egui::DragValue::new(&mut retention.days).range(0..=3650),
                        ).on_hover_text("0 disables age-based expiration. Applied on the next recorded change.").changed();
                        rows.end_row(ui);
                        ui.label("Storage limit (MiB):");
                        changed |= ui.add_enabled(
                            !operation_busy,
                            egui::DragValue::new(&mut retention.history_mib).range(4..=128),
                        ).on_hover_text("History metadata only, not cached mod downloads. Old records are removed first; the current write must fit.").changed();
                        if changed {
                            config.installation_history_retention = retention;
                            if let Err(error) = config.save() {
                                config.installation_history_retention = previous;
                                self.status_state.last_action = Some(LastAction::failure(format!(
                                    "Could not save history retention: {error}"
                                )));
                            }
                        }
                        rows.end_row(ui);
                    }
                    SettingsSection::Storage => {
                        ui.horizontal(|ui| {
                            ui.colored_label(
                                widget_style::section_heading_color(ui.visuals()),
                                section_title(section),
                            );
                            if ui
                                .add_enabled(!operation_busy, mint_text_button("Measure"))
                                .on_hover_text("Measure shared downloaded mod blobs and history metadata; does not delete anything.")
                                .clicked()
                            {
                                window.history_storage_notice = Some(match self.state.store.cache_disk_usage() {
                                    Ok((count, bytes)) => {
                                        let history_bytes = std::fs::metadata(
                                            self.state.dirs.data_dir.join("installation_history.json"),
                                        )
                                        .map_or(0, |metadata| metadata.len());
                                        format!(
                                            "Cache: {:.2} GiB ({count} files)\nHistory: {:.2} MiB",
                                            bytes as f64 / 1073741824.0,
                                            history_bytes as f64 / 1048576.0
                                        )
                                    }
                                    Err(error) => format!("Could not measure cache storage: {error}"),
                                });
                            }
                        });
                        if let Some(notice) = &window.history_storage_notice {
                            ui.add_space(2.0);
                            ui.add(egui::Label::new(notice).wrap());
                        }
                    }
                    SettingsSection::Bitfix => {
                        ui.label("Bitfix:");
                        ui.horizontal(|ui| self.bitfix_enable_control(ui));
                        rows.end_row(ui);
                    }
                    SettingsSection::NativeMods => {
                        ui.label("DLL mods:");
                        ui.horizontal(|ui| self.native_mods_enable_control(ui));
                        rows.end_row(ui);
                    }
                    SettingsSection::CrashReporter => {
                        ui.label("Bundled Crash Reporter:");
                        self.crash_reporter_enable_control(ui, diagnostics_busy);
                        rows.end_row(ui);
                        ui.label("Static Blueprint analysis:");
                        self.crash_reporter_static_analysis_control(ui, diagnostics_busy, false);
                        rows.end_row(ui);
                    }
                });
            };
            if page {
                draw_section(ui, SettingsSection::Paths);
                if wide {
                    ui.columns(2, |columns| {
                        for section in SETTINGS_LEFT {
                            draw_section(&mut columns[0], section);
                        }
                        for section in SETTINGS_RIGHT {
                            draw_section(&mut columns[1], section);
                        }
                    });
                } else {
                    for section in SETTINGS_LEFT.into_iter().chain(SETTINGS_RIGHT) {
                        draw_section(ui, section);
                    }
                }
            } else if scope == MainTab::History && ui.available_width() >= 640.0 {
                ui.columns(2, |columns| {
                    draw_section(&mut columns[0], SettingsSection::Storage);
                    draw_section(&mut columns[1], SettingsSection::History);
                });
            } else {
                for &section in contextual_sections(scope) {
                    draw_section(ui, section);
                }
            }
        };
        if page {
            Self::navigation_page_panel(ctx).show(ctx, |ui| {
                egui::Frame::new()
                    .fill(widget_style::blend(
                        ui.visuals().panel_fill,
                        ui.visuals().text_color(),
                        10,
                    ))
                    .corner_radius(4_u8)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let height = ui
                            .text_style_height(&egui::TextStyle::Heading)
                            .max(ui.spacing().interact_size.y)
                            .max(22.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), height),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(16.0, 16.0),
                                    egui::Sense::hover(),
                                );
                                let rect = widget_style::pixel_icon_rect(
                                    rect,
                                    ui.ctx().pixels_per_point(),
                                );
                                egui::Image::new(egui::include_image!(
                                    "../../../assets/icons/settings.svg"
                                ))
                                .fit_to_exact_size(rect.size())
                                .tint(ui.visuals().text_color())
                                .paint_at(ui, rect);
                                ui.with_layout(egui::Layout::left_to_right(Align::Max), |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.heading(
                                        RichText::new("Settings")
                                            .color(widget_style::heading_color(ui.visuals())),
                                    );
                                    let description =
                                        "Configure Mintfixed and manage application preferences.";
                                    ui.add(
                                        egui::Label::new(RichText::new(description).color(
                                            widget_style::secondary_text_color(ui.visuals()),
                                        ))
                                        .truncate(),
                                    )
                                    .on_hover_text(description);
                                });
                            },
                        );
                    });
                ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
                egui::ScrollArea::vertical().show(ui, draw);
            });
        } else {
            egui::Window::new(settings_title(scope))
                .open(&mut open)
                .resizable(false)
                .collapsible(scope != MainTab::Mods)
                .default_width(match scope {
                    MainTab::History => 720.0,
                    MainTab::Mods => 520.0,
                    _ => 420.0,
                })
                .show(ctx, |ui| {
                    let max_height = (ctx.screen_rect().height() - 96.0).max(100.0);
                    egui::ScrollArea::vertical()
                        .max_height(max_height)
                        .show(ui, draw);
                });
        }
        if try_save && !moving && !operation_busy {
            let folder_text = window.local_mod_folder.trim();
            let folder_result: std::io::Result<Option<PathBuf>> = if folder_text.is_empty() {
                Ok(None)
            } else {
                std::fs::canonicalize(folder_text).and_then(|path| {
                    if path.is_dir() {
                        Ok(Some(path))
                    } else {
                        Err(std::io::Error::other("Local mods path is not a folder"))
                    }
                })
            };
            if let Err(error) = &folder_result {
                window.local_mod_folder_err = Some(error.to_string());
            } else {
                if let Err(e) = is_drg_pak(&window.drg_pak_path) {
                    window.drg_pak_path_err = Some(e.to_string());
                } else {
                    self.state.config.drg_pak_path =
                        Some(PathBuf::from(window.drg_pak_path.clone()));
                    self.state.config.local_mod_folder = folder_result.ok().flatten();
                    rescan_folder = true;
                    self.state.config.save().unwrap();
                    self.status_state.last_action =
                        Some(LastAction::success("DRG and local mod paths saved".into()));
                }
            }
        }
        // Folder selection is independent of the DRG pak Save button.
        // Save immediately for valid paths (or clearing the field), and on Browse.
        if !moving
            && !operation_busy
            && let Some((folder, committed)) = auto_save_local_folder
        {
            if folder.trim().is_empty() || PathBuf::from(folder.trim()).is_dir() {
                match folder_import::save_folder_setting(&mut self.state, &folder) {
                    Ok(changed) => {
                        if changed {
                            folder_import::reset_schedule(self);
                            self.status_state.last_action =
                                Some(LastAction::success("Local mods folder updated".into()));
                        }
                    }
                    Err(error) => {
                        window.local_mod_folder_err = Some(error.clone());
                        self.status_state.last_action = Some(LastAction::failure(error));
                    }
                }
            } else if committed {
                window.local_mod_folder_err = Some(format!("Not a folder: {}", folder.trim()));
            }
        }
        if rescan_folder {
            folder_import::reset_schedule(self);
        }
        if consolidate && window.local_mod_folder_err.is_none() {
            super::consolidation::start(self, ctx);
        }
        open || moving
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SettingsSection {
    Paths,
    Files,
    Account,
    Cache,
    Interface,
    History,
    Storage,
    Updates,
    Bitfix,
    CrashReporter,
    NativeMods,
}

const SETTINGS_LEFT: [SettingsSection; 4] = [
    SettingsSection::Files,
    SettingsSection::Cache,
    SettingsSection::Storage,
    SettingsSection::Account,
];
const SETTINGS_RIGHT: [SettingsSection; 3] = [
    SettingsSection::Interface,
    SettingsSection::History,
    SettingsSection::Updates,
];

fn contextual_sections(scope: MainTab) -> &'static [SettingsSection] {
    use SettingsSection::*;
    match scope {
        MainTab::Mods => &[Paths, Cache, Account],
        MainTab::Diagnostics if cfg!(windows) => &[Interface, Cache],
        MainTab::Diagnostics => &[Cache],
        MainTab::History => &[Storage, History],
        MainTab::Bitfix => &[Bitfix],
        MainTab::CrashReporter => &[CrashReporter],
        MainTab::NativeMods => &[NativeMods],
        MainTab::Help => &[Updates],
        MainTab::Settings => &[],
    }
}

fn section_title(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::Paths => "Paths",
        SettingsSection::Files => "Files & directories",
        SettingsSection::Account => "mod.io",
        SettingsSection::Cache => "Cache",
        SettingsSection::Interface => "Interface",
        SettingsSection::History => "History",
        SettingsSection::Storage => "Storage usage",
        SettingsSection::Updates => "Updates",
        SettingsSection::Bitfix => "Bitfix",
        SettingsSection::CrashReporter => "Crash Reporter",
        SettingsSection::NativeMods => "DLLs",
    }
}

fn settings_path_width(width: f32) -> f32 {
    (width - 264.0).clamp(100.0, 640.0)
}

// egui's native grid stripes stop at its measured content width. Paint our
// own backgrounds using the actual row heights and the full panel width,
// without stretching widgets or changing their column alignment.
struct SettingsRows {
    grid: bool,
    left: f32,
    width: f32,
    top: f32,
    index: usize,
    backgrounds: Vec<egui::Shape>,
}

impl SettingsRows {
    fn new(ui: &Ui, width: f32) -> Self {
        Self {
            grid: true,
            left: ui.cursor().min.x,
            width,
            top: ui.cursor().min.y,
            index: 0,
            backgrounds: Vec::new(),
        }
    }

    fn end_row(&mut self, ui: &mut Ui) {
        if !self.grid {
            return;
        }
        ui.end_row();
        let next_top = ui.cursor().min.y;
        if self.index % 2 == 1 && next_top > self.top {
            self.backgrounds.push(egui::Shape::rect_filled(
                settings_stripe_rect(self.left, self.width, self.top, next_top),
                2.0,
                ui.visuals().faint_bg_color,
            ));
        }
        self.top = next_top;
        self.index += 1;
    }
}

fn settings_stripe_rect(left: f32, width: f32, top: f32, next_top: f32) -> egui::Rect {
    // Match half of the grid's 4-point vertical spacing on each side.
    egui::Rect::from_min_max(
        egui::pos2(left, top - 2.0),
        egui::pos2(left + width, next_top - 2.0),
    )
}

fn move_local_mods_button(
    ui: &mut Ui,
    window: &WindowSettings,
    can_consolidate: bool,
    compact: bool,
) -> bool {
    ui.add_enabled(
        can_consolidate && !window.local_mod_folder.trim().is_empty(),
        crate::gui::mint_text_button(if compact { "Move files" } else { "Move files…" }),
    )
    .on_hover_text("Move local PAK and ZIP files from all profiles and groups into the configured local mods folder, and update their file references.")
    .on_disabled_hover_text("Configure a local mods folder and wait for active operations to finish.")
    .clicked()
}

fn settings_action_row(
    ui: &mut Ui,
    rows: &mut SettingsRows,
    compact: bool,
    label: impl FnOnce(&mut Ui),
    controls: impl FnOnce(&mut Ui),
) {
    if compact {
        ui.horizontal(|ui| {
            label(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), controls);
        });
    } else {
        label(ui);
        controls(ui);
        rows.end_row(ui);
    }
}

fn mods_path_width(width: f32, browse_width: f32, gap: f32) -> f32 {
    // Leave room for TextEdit's frame margin as well as the Browse button.
    (width - browse_width - gap - 8.0).max(0.0)
}

fn settings_section(
    ui: &mut Ui,
    section: SettingsSection,
    compact: bool,
    add_contents: impl FnOnce(&mut Ui, &mut SettingsRows),
) {
    if compact {
        if section != SettingsSection::Paths {
            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);
        }
        ui.label(
            RichText::new(section_title(section))
                .strong()
                .color(widget_style::heading_color(ui.visuals())),
        );
        ui.add_space(2.0);
        ui.push_id(section, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let width = ui.available_width();
            let browse_width = ui
                .painter()
                .layout_no_wrap(
                    "Browse".into(),
                    egui::TextStyle::Button.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x;
            let browse_width = (browse_width + 2.0 * ui.spacing().button_padding.x)
                .max(ui.spacing().interact_size.x);
            ui.spacing_mut().text_edit_width =
                mods_path_width(width, browse_width, ui.spacing().item_spacing.x);
            let mut rows = SettingsRows::new(ui, width);
            rows.grid = false;
            add_contents(ui, &mut rows);
        });
        return;
    }
    egui::Frame::new()
        .fill(widget_style::blend(
            ui.visuals().panel_fill,
            ui.visuals().text_color(),
            4,
        ))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            // Storage has a header action and independent result text, not a settings grid.
            if section == SettingsSection::Storage {
                let mut rows = SettingsRows::new(ui, ui.available_width());
                add_contents(ui, &mut rows);
                return;
            }
            ui.colored_label(
                widget_style::section_heading_color(ui.visuals()),
                section_title(section),
            );
            ui.add_space(2.0);
            let width = ui.available_width();
            ui.spacing_mut().text_edit_width = settings_path_width(width);
            egui::Grid::new(("settings-section", section))
                .num_columns(2)
                .min_col_width(140.0)
                .spacing(egui::vec2(12.0, 4.0))
                .striped(false)
                .show(ui, |ui| {
                    let background = ui.painter().add(egui::Shape::Noop);
                    let mut rows = SettingsRows::new(ui, width);
                    add_contents(ui, &mut rows);
                    ui.painter()
                        .set(background, egui::Shape::Vec(rows.backgrounds));
                });
        });
    ui.add_space(2.0);
}

fn modio_token_issue(
    parameters: Option<&HashMap<String, String>>,
    rejected: bool,
) -> Option<&'static str> {
    if parameters
        .and_then(|params| params.get("oauth"))
        .is_none_or(|token| token.trim().is_empty())
    {
        Some("No mod.io access token configured")
    } else if rejected {
        Some("The saved mod.io access token was rejected. Configure a new token.")
    } else {
        None
    }
}

fn settings_title(scope: MainTab) -> &'static str {
    match scope {
        MainTab::Mods => "Mods settings",
        MainTab::Settings => "Settings",
        MainTab::History => "History settings",
        MainTab::Diagnostics => "Diagnostics settings",
        MainTab::Bitfix => "Bitfix settings",
        MainTab::CrashReporter => "Crash Reporter settings",
        MainTab::NativeMods => "DLL settings",
        MainTab::Help => "Help settings",
    }
}

fn includes_settings(scope: MainTab, section: MainTab) -> bool {
    scope == MainTab::Settings || scope == section
}

#[cfg(test)]
mod settings_scope_tests {
    use super::*;

    #[test]
    fn missing_blank_and_rejected_modio_tokens_show_error() {
        assert!(modio_token_issue(None, false).is_some());
        let mut params = HashMap::new();
        assert!(modio_token_issue(Some(&params), false).is_some());
        params.insert("oauth".into(), " ".into());
        assert!(modio_token_issue(Some(&params), false).is_some());
        params.insert("oauth".into(), "test-token".into());
        assert!(modio_token_issue(Some(&params), false).is_none());
        assert!(modio_token_issue(Some(&params), true).is_some());
    }

    #[test]
    fn settings_stripes_span_the_entire_panel_at_every_width() {
        for width in [180.0, 320.0, 440.0, 860.0] {
            let stripe = settings_stripe_rect(12.0, width, 30.0, 54.0);
            assert_eq!(stripe.left(), 12.0);
            assert_eq!(stripe.right(), 12.0 + width);
            assert_eq!(stripe.height(), 24.0);
        }
    }

    #[test]
    fn settings_layout_grows_path_fields_without_unbounded_width() {
        assert_eq!(settings_path_width(300.0), 100.0);
        assert!(settings_path_width(880.0) > settings_path_width(620.0));
        assert_eq!(settings_path_width(2000.0), 640.0);
    }

    #[test]
    fn mods_path_fields_reserve_space_for_browse() {
        assert_eq!(mods_path_width(520.0, 60.0, 8.0), 444.0);
        assert_eq!(mods_path_width(40.0, 60.0, 8.0), 0.0);
    }

    #[test]
    fn contextual_sections_match_the_active_page() {
        assert_eq!(
            contextual_sections(MainTab::History),
            &[SettingsSection::Storage, SettingsSection::History]
        );
        assert_eq!(
            contextual_sections(MainTab::Bitfix),
            &[SettingsSection::Bitfix]
        );
        assert_eq!(
            contextual_sections(MainTab::Mods),
            &[
                SettingsSection::Paths,
                SettingsSection::Cache,
                SettingsSection::Account
            ]
        );
        assert!(contextual_sections(MainTab::Settings).is_empty());
    }

    #[test]
    fn settings_page_includes_all_existing_setting_sections() {
        for section in [
            MainTab::Mods,
            MainTab::Diagnostics,
            MainTab::History,
            MainTab::Help,
        ] {
            assert!(includes_settings(MainTab::Settings, section));
        }
    }

    #[test]
    fn contextual_settings_do_not_include_unrelated_sections() {
        for scope in [
            MainTab::Mods,
            MainTab::History,
            MainTab::Diagnostics,
            MainTab::Bitfix,
            MainTab::CrashReporter,
            MainTab::NativeMods,
            MainTab::Help,
        ] {
            assert!(includes_settings(scope, scope));
            assert!(!includes_settings(scope, MainTab::Settings));
            assert_ne!(settings_title(scope), "Settings");
            if scope != MainTab::History {
                assert!(!includes_settings(scope, MainTab::History));
            }
        }
    }
}

fn logs_diagnostics_id() -> egui::Id {
    egui::Id::new("mintfixed_logs_diagnostics_open")
}

pub(in crate::gui) fn request_logs_diagnostics(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(logs_diagnostics_id(), true));
    ctx.request_repaint();
}

impl App {
    pub(in crate::gui) fn route_logs_diagnostics(&mut self, ctx: &egui::Context) {
        let requested = ctx.data_mut(|data| {
            let open = data
                .get_temp::<bool>(logs_diagnostics_id())
                .unwrap_or(false);
            data.remove::<bool>(logs_diagnostics_id());
            open
        });
        if requested && self.consolidation.is_none() {
            self.open_diagnostics(crate::gui::diagnostics::Section::Logs);
        }
    }
}

pub(in crate::gui) type LatestDiagnosticsResult = Result<crash_history::LatestReports, String>;

#[derive(Clone)]
struct DiagnosticsReportLookup {
    directory: PathBuf,
    started: Instant,
    result: std::sync::Arc<std::sync::OnceLock<LatestDiagnosticsResult>>,
    previous: Option<LatestDiagnosticsResult>,
}

// Both diagnostics entry points share this cache. Never scan report headers on
// the GUI thread or start another worker while the current lookup is pending.
pub(in crate::gui) fn diagnostics_latest_reports(
    ctx: &egui::Context,
    directory: &std::path::Path,
) -> Option<LatestDiagnosticsResult> {
    const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
    let id = egui::Id::new("mintfixed_diagnostics_latest_reports");
    let cached = ctx
        .data(|data| data.get_temp::<DiagnosticsReportLookup>(id))
        .filter(|lookup| lookup.directory.as_path() == directory);
    let refresh = cached.as_ref().is_none_or(|lookup| {
        lookup.result.get().is_some() && lookup.started.elapsed() >= REFRESH_INTERVAL
    });
    let lookup = if refresh {
        let previous = cached.and_then(|lookup| lookup.result.get().cloned());
        let lookup = DiagnosticsReportLookup {
            directory: directory.to_owned(),
            started: Instant::now(),
            result: Default::default(),
            previous,
        };
        ctx.data_mut(|data| data.insert_temp(id, lookup.clone()));
        let worker_result = lookup.result.clone();
        let worker_directory = lookup.directory.clone();
        let repaint = ctx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("mintfixed-diagnostics-reports".to_owned())
            .spawn(move || {
                let result = crash_history::latest_reports(&worker_directory)
                    .map_err(|error| format!("Could not read crash reports: {error}"));
                let _ = worker_result.set(result);
                repaint.request_repaint();
            })
        {
            let _ = lookup
                .result
                .set(Err(format!("Could not start report lookup: {error}")));
        }
        lookup
    } else {
        cached.expect("refresh is required when no lookup is cached")
    };
    ctx.request_repaint_after(REFRESH_INTERVAL);
    lookup.result.get().cloned().or(lookup.previous)
}

// Open only existing log files. Paths can be copied even for absent files.
fn path_menu_entry(ui: &mut egui::Ui, label: &str, path: &std::path::Path, directory: bool) {
    let available = if directory {
        path.is_dir()
    } else {
        path.is_file()
    };
    let path_text = path.display().to_string();
    let response = ui
        .add_enabled(available, egui::Button::new(label))
        .on_hover_text(path_text.as_str())
        .on_disabled_hover_text(format!("Not available: {path_text}"));

    if response.clicked()
        && let Err(error) = opener::open(path)
    {
        tracing::warn!("Could not open {}: {error}", path.display());
        LastAction::queue_failure(ui.ctx(), format!("Could not open {label}: {error}"));
    }

    if ui
        .add(crate::gui::mint_text_button("Copy path"))
        .on_hover_text(path_text.as_str())
        .clicked()
    {
        ui.ctx().copy_text(path_text);
        LastAction::queue_success(ui.ctx(), format!("Copied {label} path to clipboard"));
    }
    ui.end_row();
}

// Find the most recently *created* lint report, regardless of profile name.
// Filenames are lint_<profile>_<unix_milliseconds>_<counter>.txt.
pub(in crate::gui) fn latest_lint_report(
    directory: &std::path::Path,
) -> Option<std::path::PathBuf> {
    std::fs::read_dir(directory)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let path = entry.path();
            let filename = path.file_name()?.to_str()?;
            let trimmed = filename.strip_prefix("lint_")?.strip_suffix(".txt")?;
            let (prefix, index) = trimmed.rsplit_once('_')?;
            let (_, timestamp) = prefix.rsplit_once('_')?;
            Some((
                (
                    timestamp.parse::<u128>().ok()?,
                    index.parse::<usize>().ok()?,
                ),
                path,
            ))
        })
        .max_by_key(|(sort_key, _)| *sort_key)
        .map(|(_, path)| path)
}
