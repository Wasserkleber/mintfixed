//! Read-only release status and coordinated startup notification.
use crate::gui::*;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::gui) struct UpdatePreferences {
    pub auto_check: bool,
    pub release_popup: bool,
    pub beta_popup: bool,
    pub ignored: std::collections::BTreeSet<String>,
}
impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            auto_check: true,
            release_popup: true,
            beta_popup: true,
            ignored: Default::default(),
        }
    }
}
impl UpdatePreferences {
    pub(in crate::gui) fn load(state: &State) -> Self {
        Self::load_from(&state.dirs.data_dir)
    }
    fn load_from(dir: &std::path::Path) -> Self {
        match std::fs::read(dir.join("mintfixed-update-preferences.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(%error, "Invalid update preferences");
                Self::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                tracing::warn!(%error, "Could not read update preferences");
                Self::default()
            }
        }
    }
    fn save(&self, state: &State) -> anyhow::Result<()> {
        self.save_to(&state.dirs.data_dir)
    }
    fn save_to(&self, dir: &std::path::Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(dir.join("mintfixed-update-preferences.json"))?;
        Ok(())
    }
    pub(in crate::gui) fn should_notify(&self, status: &message::ReleaseStatus) -> bool {
        (status.stable_new
            && self.release_popup
            && status
                .stable
                .as_ref()
                .is_some_and(|r| !self.ignored.contains(&r.tag_name)))
            || (status.beta_new
                && self.beta_popup
                && status
                    .beta
                    .as_ref()
                    .is_some_and(|r| !self.ignored.contains(&r.tag_name)))
    }
}

// Keep a queued notice when a higher-priority popup appears, including a crash
// that arrives after the Mintfixed window was already open.
fn ready_to_show(state: &mut UpdateUiState, requested: bool, blocked: bool) -> bool {
    if requested {
        state.window_open = true;
    }
    if blocked {
        return false;
    }
    if state.pending_popup {
        state.pending_popup = false;
        if state
            .status
            .as_ref()
            .is_some_and(|s| state.prefs.should_notify(s))
        {
            state.window_open = true;
        }
    }
    state.window_open
}

pub(in crate::gui) fn request(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("mintfixed_updates_requested"), true));
    ctx.request_repaint();
}

pub(in crate::gui) fn indicator(
    ui: &mut egui::Ui,
    state: &UpdateUiState,
    left: f32,
    bounds: egui::Rect,
) {
    let room = bounds.right() - left - 8.0;
    if room < 26.0 {
        return;
    }
    let dark = ui.visuals().dark_mode;
    let green = if dark {
        Color32::from_rgb(121, 189, 150)
    } else {
        Color32::from_rgb(32, 113, 70)
    };
    let development = if dark {
        Color32::from_rgb(163, 183, 207)
    } else {
        Color32::from_rgb(65, 92, 123)
    };
    let neutral = ui.visuals().text_color();
    let warning = ui.visuals().warn_fg_color;
    let check_icon = egui::include_image!("../../../assets/icons/update_check.svg");
    let error_icon = egui::include_image!("../../../assets/icons/update_error.svg");
    let release_icon = egui::include_image!("../../../assets/icons/update_release.svg");
    let beta_icon = egui::include_image!("../../../assets/icons/update_beta.svg");
    let development_icon = egui::include_image!("../../../assets/icons/update_development.svg");
    let current_icon = egui::include_image!("../../../assets/icons/update_current.svg");
    let (label, icon, color) = if state.check_updates_rid.is_some() {
        ("Checking updates".to_owned(), check_icon, neutral)
    } else if state.error.is_some() {
        ("Update check failed".to_owned(), error_icon, warning)
    } else if let Some(s) = &state.status {
        if s.stable_new {
            (
                format!("{} available", short_tag(s.stable.as_ref().unwrap())),
                release_icon,
                green,
            )
        } else if s.beta_new {
            (
                format!("{} available", short_tag(s.beta.as_ref().unwrap())),
                beta_icon,
                warning,
            )
        } else if s.uncertain {
            (
                "Release comparison unavailable".to_owned(),
                error_icon,
                warning,
            )
        } else if s.development {
            (
                "Development build".to_owned(),
                development_icon,
                development,
            )
        } else {
            ("Up to date".to_owned(), current_icon, green)
        }
    } else if !state.prefs.auto_check {
        ("Updates disabled".to_owned(), check_icon, neutral)
    } else {
        ("Check updates".to_owned(), check_icon, neutral)
    };

    const ICON: f32 = 16.0;
    const GAP: f32 = 6.0;
    const PADDING: f32 = 6.0;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(label.clone(), font, color);
    let needed = ICON + GAP + galley.size().x + PADDING * 2.0;
    let full = needed <= room;
    let width = if full { needed } else { 26.0 };
    let rect = egui::Rect::from_min_size(
        egui::pos2(bounds.right() - width - 3.0, bounds.top()),
        egui::vec2(width, bounds.height()),
    );
    let response = ui.put(rect, egui::Button::new("").frame(false));
    let x = if full {
        rect.left() + PADDING
    } else {
        rect.center().x - ICON / 2.0
    };
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(x, rect.center().y - ICON / 2.0),
        egui::Vec2::splat(ICON),
    );
    egui::Image::new(icon).tint(color).paint_at(ui, icon_rect);
    if full {
        let pos = egui::pos2(
            icon_rect.right() + GAP,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(pos, galley, color);
    }
    if response
        .on_hover_text(format!("{label}\nClick for Mintfixed release details"))
        .clicked()
    {
        request(ui.ctx());
    }
}

fn short_tag(release: &mint_lib::update::GitHubRelease) -> String {
    format!("v{}", release.tag_name.trim_start_matches("mintfixed_"))
}

// Keep build details accessible without making the installed version a long row.
fn compact_installed_version(version: &str) -> &str {
    let version = version.strip_prefix("mintfixed ").unwrap_or(version);
    version.split_once(" (").map_or(version, |(short, _)| short)
}

fn checked_age(seconds: u64) -> String {
    match seconds {
        0..=59 => "Checked just now".into(),
        60..=3599 => format!("Checked {} min ago", seconds / 60),
        3600..=86399 => format!("Checked {} h ago", seconds / 3600),
        _ => format!("Checked {} d ago", seconds / 86400),
    }
}

pub(super) fn update_green(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(121, 177, 143)
    } else {
        Color32::from_rgb(38, 108, 70)
    }
}

// A compact, font-independent external-link icon, with the normal release URL.
fn release_notes_icon(ui: &mut egui::Ui, url: String, newer: bool) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
    let green = update_green(ui.visuals().dark_mode);
    let color = if response.hovered() || response.has_focus() {
        crate::gui::widget_style::subheading_color(ui.visuals())
    } else {
        green
    };
    if ui.is_rect_visible(rect) {
        let glyph = crate::gui::widget_style::PixelIcon::new(
            ui,
            egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
            color,
        );
        glyph.line(&[
            (8.0, 3.0),
            (3.0, 3.0),
            (3.0, 13.0),
            (13.0, 13.0),
            (13.0, 8.0),
        ]);
        glyph.line(&[(8.0, 2.0), (14.0, 2.0), (14.0, 8.0)]);
        glyph.line(&[(14.0, 2.0), (7.0, 9.0)]);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                2.0,
                egui::Stroke::new(1.0, green),
                egui::StrokeKind::Inside,
            );
        }
    }
    let tooltip = if newer {
        "Download update / release notes"
    } else {
        "Release notes"
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

pub(super) fn version_row(ui: &mut egui::Ui, index: usize, draw: impl FnOnce(&mut egui::Ui)) {
    let fill = if index.is_multiple_of(2) {
        ui.visuals().faint_bg_color
    } else {
        Color32::TRANSPARENT
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(2)
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(draw);
        });
}

impl App {
    pub(in crate::gui) fn show_update_window(&mut self, ctx: &egui::Context, blocked: bool) {
        let requested = ctx.data_mut(|d| {
            let id = egui::Id::new("mintfixed_updates_requested");
            let value = d.get_temp::<bool>(id).unwrap_or(false);
            d.remove::<bool>(id);
            value
        });
        let blocked = blocked || self.pak_fix_downloading();
        if !ready_to_show(&mut self.update_state, requested, blocked) {
            return;
        }
        let state = &mut self.update_state;
        let mut open = true;
        let mut check = false;
        let previous = state.prefs.clone();
        let mut changed = false;
        let title = match &state.status {
            Some(status) if status.stable_new => "Mintfixed update available",
            Some(status) if status.beta_new => "Mintfixed beta available",
            _ => "Mintfixed updates",
        };
        egui::Window::new(title)
            .id(egui::Id::new("mintfixed_release_updates"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.set_max_width(340.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                let body = crate::gui::widget_style::body_text_color(ui.visuals());
                let secondary = crate::gui::widget_style::secondary_text_color(ui.visuals());
                let green = update_green(ui.visuals().dark_mode);
                ui.visuals_mut().override_text_color = Some(body);
                crate::gui::widget_style::apply_menu_selection(ui);
                ui.visuals_mut().selection.stroke.color = green;

                version_row(ui, 0, |ui| {
                    ui.colored_label(secondary, "Installed");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let full = mint_lib::built_info::version();
                        ui.add(egui::Label::new(egui::RichText::new(compact_installed_version(full)).color(body)).truncate())
                            .on_hover_text(full);
                    });
                });
                if let Some(status) = &state.status {
                    for (index, (name, release, newer)) in [
                        ("Stable", &status.stable, status.stable_new),
                        ("Beta", &status.beta, status.beta_new),
                    ].into_iter().enumerate() {
                        version_row(ui, index + 1, |ui| {
                            ui.colored_label(secondary, name);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let Some(release) = release {
                                    release_notes_icon(ui, release.url().to_string(), newer);
                                    let color = if newer {
                                        if release.prerelease { ui.visuals().warn_fg_color } else { green }
                                    } else { body };
                                    let version = short_tag(release);
                                    let label = if newer { format!("{version} available") } else { version };
                                    ui.add(egui::Label::new(egui::RichText::new(&label).color(color)).truncate())
                                        .on_hover_text(label);
                                } else {
                                    ui.colored_label(secondary, "Not available");
                                }
                            });
                        });
                        if let Some(release) = release && newer {
                            let mut ignored = state.prefs.ignored.contains(&release.tag_name);
                            if ui.checkbox(&mut ignored, "Don't remind me")
                                .on_hover_text(format!("Suppress notifications for {}", short_tag(release)))
                                .changed()
                            {
                                if ignored { state.prefs.ignored.insert(release.tag_name.clone()); }
                                else { state.prefs.ignored.remove(&release.tag_name); }
                                changed = true;
                            }
                        }
                    }
                    if status.uncertain {
                        ui.colored_label(ui.visuals().warn_fg_color, "Release comparison unavailable")
                            .on_hover_text("Release ancestry could not be verified for this development build; no unverified update is recommended.");
                    } else if !status.stable_new && !status.beta_new && !status.development {
                        ui.colored_label(green, "Up to date");
                    }
                    if status.beta_new {
                        ui.colored_label(secondary, "Beta builds may contain bugs.");
                    }
                } else {
                    for (index, name) in ["Stable", "Beta"].into_iter().enumerate() {
                        version_row(ui, index + 1, |ui| {
                            ui.colored_label(secondary, name);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.colored_label(secondary, "Not checked");
                            });
                        });
                    }
                }
                if let Some(error) = &state.error {
                    ui.colored_label(ui.visuals().warn_fg_color, "Update check failed");
                    ui.collapsing("Error details", |ui| { ui.label(error); });
                }
                ui.separator();
                changed |= ui.checkbox(&mut state.prefs.auto_check, "Check on startup").changed();
                changed |= ui.checkbox(&mut state.prefs.release_popup, "Stable release notifications").changed();
                changed |= ui.checkbox(&mut state.prefs.beta_popup, "Beta release notifications").changed();
                ui.separator();
                ui.horizontal(|ui| {
                    check = ui.add_enabled(state.check_updates_rid.is_none(), crate::gui::mint_text_button("Check now")).clicked();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.check_updates_rid.is_some() {
                            ui.spinner();
                            ui.colored_label(secondary, "Checking updatesâ€¦");
                        } else if let Some(checked) = state.last_checked {
                            let seconds = checked.elapsed().unwrap_or_default().as_secs();
                            ui.colored_label(secondary, checked_age(seconds))
                                .on_hover_text(format!("Last checked {seconds} seconds ago"));
                        }
                    });
                });
            });
        if changed && let Err(error) = state.prefs.save(&self.state) {
            state.prefs = previous;
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save update preferences: {error}"
            )));
        }
        state.window_open = open;
        if check {
            message::CheckUpdates::send(self, ctx);
        }
    }
}

#[cfg(test)]
mod check_updates_tests {
    use super::*;

    fn queued() -> UpdateUiState {
        UpdateUiState {
            pending_popup: true,
            status: Some(message::ReleaseStatus {
                stable: Some(mint_lib::update::GitHubRelease {
                    tag_name: "mintfixed_2.2".into(),
                    prerelease: false,
                    draft: false,
                }),
                stable_new: true,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn update_dialog_compacts_display_version_and_check_age() {
        assert_eq!(
            compact_installed_version("mintfixed v2.1.1 +41 commits (d7a6001, modified)"),
            "v2.1.1 +41 commits"
        );
        assert_eq!(compact_installed_version("mintfixed v2.1.1"), "v2.1.1");
        assert_eq!(compact_installed_version("custom"), "custom");
        assert_eq!(checked_age(59), "Checked just now");
        assert_eq!(checked_age(153), "Checked 2 min ago");
        assert_eq!(checked_age(3600), "Checked 1 h ago");
        assert_eq!(checked_age(86400), "Checked 1 d ago");
    }

    #[test]
    fn deferred_notice_survives_crash_and_resumes_once() {
        let mut state = queued();
        assert!(!ready_to_show(&mut state, false, true));
        assert!(state.pending_popup);
        assert!(!state.window_open);
        assert!(ready_to_show(&mut state, false, false));
        assert!(!state.pending_popup);
        assert!(state.window_open);
        assert!(!ready_to_show(&mut state, false, true)); // A new crash preempts it.
        assert!(ready_to_show(&mut state, false, false));
        state.window_open = false;
        assert!(!ready_to_show(&mut state, false, false));
    }

    #[test]
    fn manual_request_waits_for_higher_priority_window() {
        let mut state = UpdateUiState::default();
        assert!(!ready_to_show(&mut state, true, true));
        assert!(ready_to_show(&mut state, false, false));
    }

    #[test]
    fn ignored_notice_is_not_opened_after_deferral() {
        let mut state = queued();
        state.prefs.ignored.insert("mintfixed_2.2".into());
        assert!(!ready_to_show(&mut state, false, false));
        assert!(!state.pending_popup);
    }

    #[test]
    fn beta_notifications_default_on_and_respect_explicit_opt_out() {
        let default = UpdatePreferences::default();
        assert!(default.beta_popup);
        let missing: UpdatePreferences = serde_json::from_str("{}").unwrap();
        assert!(missing.beta_popup);
        let disabled: UpdatePreferences = serde_json::from_str(r#"{"beta_popup":false}"#).unwrap();
        assert!(!disabled.beta_popup);
        let status = message::ReleaseStatus {
            beta: Some(mint_lib::update::GitHubRelease {
                tag_name: "mintfixed_2.3-beta".into(),
                prerelease: true,
                draft: false,
            }),
            beta_new: true,
            ..Default::default()
        };
        assert!(default.should_notify(&status));
        assert!(!disabled.should_notify(&status));
    }

    #[test]
    fn preferences_persist_and_corrupt_file_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let defaults = UpdatePreferences::load_from(dir.path());
        assert!(defaults.auto_check && defaults.release_popup && defaults.beta_popup);
        let mut prefs = UpdatePreferences {
            auto_check: false,
            release_popup: false,
            beta_popup: false,
            ..Default::default()
        };
        prefs.ignored.insert("mintfixed_2.2".into());
        prefs.save_to(dir.path()).unwrap();
        let loaded = UpdatePreferences::load_from(dir.path());
        assert!(!loaded.auto_check && !loaded.release_popup && !loaded.beta_popup);
        assert!(loaded.ignored.contains("mintfixed_2.2"));
        assert!(!loaded.ignored.contains("mintfixed_2.3"));
        prefs.ignored.clear();
        prefs.save_to(dir.path()).unwrap();
        assert!(UpdatePreferences::load_from(dir.path()).ignored.is_empty());
        std::fs::write(
            dir.path().join("mintfixed-update-preferences.json"),
            b"not json",
        )
        .unwrap();
        let fallback = UpdatePreferences::load_from(dir.path());
        assert!(fallback.auto_check && fallback.release_popup && fallback.beta_popup);
    }
}
