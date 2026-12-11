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
        let mut close = false;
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
            .collapsible(false).resizable(false).open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.label(egui::RichText::new(format!("Installed: {}", mint_lib::built_info::version())).strong());
                ui.separator();
                if state.check_updates_rid.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label("Checking GitHub releases..."); }); }
                if let Some(error) = &state.error { ui.colored_label(ui.visuals().warn_fg_color, "Could not check for updates."); ui.collapsing("Error details", |ui| { ui.label(error); }); }
                if let Some(status) = &state.status {
                    for (name, release, newer) in [("Stable release", &status.stable, status.stable_new), ("Beta release", &status.beta, status.beta_new)] {
                        if let Some(release) = release {
                            ui.horizontal(|ui| {
                                ui.label(name);
                                let text = egui::RichText::new(short_tag(release)).strong();
                                if newer { ui.label(text.color(if release.prerelease { ui.visuals().warn_fg_color } else { ui.visuals().hyperlink_color })); } else { ui.label(text); }
                            });
                            ui.horizontal(|ui| {
                                ui.hyperlink_to(if newer { "Download update / release notes" } else { "Release notes" }, release.url());
                                let mut ignored = state.prefs.ignored.contains(&release.tag_name);
                                if newer && ui.checkbox(&mut ignored, "Don't remind me").changed() {
                                    if ignored { state.prefs.ignored.insert(release.tag_name.clone()); } else { state.prefs.ignored.remove(&release.tag_name); }
                                    changed = true;
                                }
                            });
                        } else { ui.label(format!("{name}: none published")); }
                    }
                    if status.uncertain { ui.label("Release ancestry could not be verified for this development build; no unverified update is recommended."); }
                    else if !status.stable_new && !status.beta_new && !status.development { ui.label("You are up to date."); }
                    if status.beta_new { ui.weak("Beta builds may contain bugs."); }
                }
                if let Some(checked) = state.last_checked { ui.weak(format!("Last checked {} seconds ago", checked.elapsed().unwrap_or_default().as_secs())); }
                ui.separator();
                changed |= ui.checkbox(&mut state.prefs.auto_check, "Automatically check on startup").changed();
                changed |= ui.checkbox(&mut state.prefs.release_popup, "Show stable release notifications").changed();
                changed |= ui.checkbox(&mut state.prefs.beta_popup, "Show beta release notifications").changed();
                ui.separator();
                ui.horizontal(|ui| {
                    check = ui.add_enabled(state.check_updates_rid.is_none(), crate::gui::mint_text_button("Check now")).clicked();
                    if ui.button("Close").clicked() { close = true; }
                });
            });
        if changed && let Err(error) = state.prefs.save(&self.state) {
            state.prefs = previous;
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save update preferences: {error}"
            )));
        }
        state.window_open = open && !close;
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
