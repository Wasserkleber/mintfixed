//! Live configuration findings and explicitly labelled installation/scan snapshots.
use super::*;
use std::sync::{Arc, OnceLock};

pub(super) struct MissingScan {
    profile: String,
    revision: u64,
    result: Arc<OnceLock<Result<Vec<String>, String>>>,
}

impl MissingScan {
    fn current(&self, profile: &str, revision: u64) -> bool {
        self.profile == profile && self.revision == revision
    }
}

pub(super) fn missing_paths(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .filter(|path| missing_local_files::is_missing_local_path(path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn conflict_label(count: Option<usize>) -> String {
    match count {
        Some(0) => "No conflicts recorded".to_owned(),
        Some(1) => "1 conflict resolved".to_owned(),
        Some(count) => format!("{count} conflicts resolved"),
        None => "Not rescanned (PAK reused)".to_owned(),
    }
}

impl App {
    fn poll_diagnostics_missing(&mut self, ctx: &egui::Context) {
        let profile = self.state.mod_data.active_profile.clone();
        let revision = self.state.mod_data.revision();
        // Never start concurrent filesystem scans or inspect archives during a write.
        if self
            .diagnostics
            .missing
            .as_ref()
            .is_some_and(|scan| scan.result.get().is_none())
            || self.diagnostics_busy()
        {
            return;
        }
        let needs_scan = self.diagnostics.refresh_requested
            || self
                .diagnostics
                .missing
                .as_ref()
                .is_none_or(|scan| !scan.current(&profile, revision));
        if !needs_scan {
            return;
        }
        self.diagnostics.refresh_requested = false;
        let paths = self
            .enabled_lint_specs()
            .into_iter()
            .map(|spec| spec.url)
            .collect::<Vec<_>>();
        let result = Arc::new(OnceLock::new());
        let worker_result = Arc::clone(&result);
        let repaint = ctx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("mintfixed-diagnostics-missing".into())
            .spawn(move || {
                let _ = worker_result.set(Ok(missing_paths(paths)));
                repaint.request_repaint();
            })
        {
            let _ = result.set(Err(format!("Could not start missing-file scan: {error}")));
        }
        self.diagnostics.missing = Some(MissingScan {
            profile,
            revision,
            result,
        });
    }

    pub(super) fn show_diagnostics_overview(&mut self, ui: &mut Ui) {
        self.poll_diagnostics_missing(ui.ctx());
        let busy = self.diagnostics_busy();
        let profile = self.state.mod_data.active_profile.clone();
        let revision = self.state.mod_data.revision();
        let mut show_target = None;
        let mut show_lint = false;
        egui::ScrollArea::vertical().id_salt("diagnostics-overview").show(ui, |ui| {
            ui.label(RichText::new(format!("Active profile: {profile}")).small());
            let count = self.status_state.unavailable_overview.entries.len();
            let title = format!("Unavailable mods · {count} saved {}", if count == 1 { "entry" } else { "entries" });
            let title = if count == 0 { RichText::new(title) } else { RichText::new(title).color(ui.visuals().warn_fg_color) };
            let mut section = egui::CollapsingHeader::new(title).id_salt("diagnostics-unavailable").default_open(count != 0);
            if std::mem::take(&mut self.diagnostics.focus_unavailable) {
                section = section.open(Some(true));
            }
            section.show(ui, |ui| {
                if count == 0 {
                    ui.weak("No unavailable entries in the current mod.io metadata.");
                    return;
                }
                ui.weak("All saved occurrences, including disabled entries. A cached version may still be installable.");
                let refresh = ui.add_enabled(!busy, mint_text_button("Refresh cache status")).clicked();
                let store = &self.state.store;
                unavailable_mods::check_downloads(&mut self.status_state.unavailable_overview.entries, refresh,
                    |spec| store.has_cached_modio_download(spec));
                for (index, location) in self.status_state.unavailable_overview.entries.iter().enumerate() {
                    mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let target = location.target.as_ref().and_then(|target| target.resolve(&self.state.mod_data));
                            if ui.add_enabled(!busy && target.is_some(), mint_text_button("Show in Mods"))
                                .on_disabled_hover_text("Entry is not in a current profile, or an operation is active.").clicked()
                            {
                                show_target = target;
                            }
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(&location.label).wrap());
                                let color = if location.is_cached() { ui.visuals().text_color() } else { ui.visuals().warn_fg_color };
                                ui.colored_label(color, location.cache_status());
                            });
                        });
                    });
                }
            });
            let missing = self.diagnostics.missing.as_ref().filter(|scan| scan.current(&profile, revision));
            let result = missing.and_then(|scan| scan.result.get());
            let title = match result {
                Some(Ok(paths)) => format!("Missing local files · {}", paths.len()),
                Some(Err(_)) => "Missing local files · Scan failed".to_owned(),
                None if missing.is_some() => "Missing local files · Checking…".to_owned(),
                None => "Missing local files · Not checked".to_owned(),
            };
            let title = if matches!(result, Some(Ok(paths)) if !paths.is_empty()) || matches!(result, Some(Err(_))) {
                RichText::new(title).color(ui.visuals().error_fg_color)
            } else { RichText::new(title) };
            egui::CollapsingHeader::new(title).id_salt("diagnostics-missing").show(ui, |ui| {
                ui.weak("Enabled mod archives in the active profile; a filesystem snapshot, not continuous monitoring.");
                match result {
                    Some(Ok(paths)) if paths.is_empty() => { ui.weak("No missing local files in the last scan."); }
                    Some(Ok(paths)) => {
                        for (index, path) in paths.iter().enumerate() {
                            mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if icon_buttons::copy_url_button(ui, None).on_hover_text("Copy file path").clicked() {
                                        ui.ctx().copy_text(path.clone());
                                        LastAction::queue_success(ui.ctx(), "File path copied to clipboard".into());
                                    }
                                    ui.add(egui::Label::new(path).wrap());
                                });
                            });
                        }
                    }
                    Some(Err(error)) => { ui.colored_label(ui.visuals().error_fg_color, error); }
                    None => { ui.weak(if busy { "Waiting for the current operation." } else { "Checking local files…" }); }
                }
            });
            self.show_diagnostics_dependencies(ui, &profile);
            let snapshot = self.diagnostics.last_install.as_ref();
            let label = snapshot.map_or_else(|| "Asset conflicts · No installation report this session".to_owned(),
                |snapshot| format!("Asset conflicts · {}", conflict_label(snapshot.conflicts)));
            egui::CollapsingHeader::new(label).id_salt("diagnostics-conflicts").show(ui, |ui| {
                if let Some(snapshot) = snapshot {
                    ui.weak(if snapshot.verified { "Last completed installation in this session (not a live scan; may predate profile changes or uninstall)." }
                        else { "Last completed integration; installation verification was incomplete." });
                    ui.add(egui::Label::new(&snapshot.details).wrap());
                    for (index, group) in snapshot.groups.iter().enumerate() {
                        mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let label = format!("{} (#{}) wins over {} (#{}) · {} packages/files",
                                group.winner, group.winner_order, group.skipped, group.skipped_order, group.items.len());
                            egui::CollapsingHeader::new(label)
                                .id_salt(("conflict-pair", group.winner_order, group.skipped_order))
                                .show(ui, |ui| {
                                    for (item_index, item) in group.items.iter().enumerate() {
                                        egui::CollapsingHeader::new(&item.label).id_salt(item_index).show(ui, |ui| {
                                            for path in &item.paths { ui.add(egui::Label::new(path).wrap()); }
                                        });
                                    }
                                });
                        });
                    }
                } else {
                    ui.weak("Install mods to produce a new integration report. Previous grouped conflict details may still be in mint.log.");
                }
                ui.horizontal(|ui| {
                    if ui.add(mint_text_button("Open mint.log")).clicked() {
                        super::logs::open_path(ui.ctx(), &self.state.dirs.data_dir.join("mint.log"), "mint.log");
                    }
                    if ui.add(mint_text_button("Lint current profile")).clicked() { show_lint = true; }
                });
                ui.weak("Grouped conflicts use actual integration precedence, not content comparison or proof of a fault. Lint findings are a separate scan.");
            });
            egui::CollapsingHeader::new("PAK fix recommendations").id_salt("diagnostics-pak-fixes").default_open(true).show(ui, |ui| {
                if self.state.config.elytras_pak_fix_recommendations {
                    self.show_pak_fix_recommendations(ui, &profile);
                    ui.weak("Recommendations use the active profile; fixes require your approval.");
                } else {
                    ui.weak("Recommendations are disabled in Settings.");
                }
            });
            egui::CollapsingHeader::new("Installation state").id_salt("diagnostics-install-state").default_open(true).show(ui, |ui| {
                let message = if self.install_state.integrate_rid.is_some() {
                    "Installation in progress; verification resumes after completion.".to_owned()
                } else {
                    self.install_state.installation_tracker.tooltip()
                };
                if self.diagnostics.pending_installation {
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                } else {
                    ui.add(egui::Label::new(message).wrap());
                }
            });
        });
        if let Some(target) = show_target {
            self.navigate_to_diagnostic_mod(ui.ctx(), target);
        } else if show_lint {
            self.diagnostics.section = Section::Lint;
        }
    }

    fn show_diagnostics_dependencies(&mut self, ui: &mut Ui, profile: &str) {
        let revision = (
            self.state.mod_data.revision(),
            self.state.store.metadata_revision(),
        );
        let Some(data) = self.state.mod_data.profiles.get(profile) else {
            return;
        };
        if self.profile_issues.get(profile).map(|entry| entry.0) != Some(revision) {
            let issues = crate::mod_identity::ProfileIssues::collect(
                &self.state.mod_data,
                profile,
                &self.state.store,
            );
            self.profile_issues
                .insert(profile.to_owned(), (revision, issues));
        }
        let issues = &self.profile_issues[profile].1;
        egui::CollapsingHeader::new("Dependency and version warnings")
            .id_salt("diagnostics-dependencies")
            .show(ui, |ui| {
                let mut count = 0;
                let mut show_member =
                    |ui: &mut Ui, group: Option<&str>, member: &crate::state::ModConfig| {
                        let missing = issues.missing_dependencies(group, &member.id);
                        if !missing.is_empty() {
                            let name = self
                                .state
                                .store
                                .get_mod_info(&member.spec)
                                .map(|info| info.name)
                                .unwrap_or_else(|| member.spec.url.clone());
                            mod_list_style::row_frame(ui, count, false, None, false, false).show(
                                ui,
                                |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.colored_label(ui.visuals().warn_fg_color, name);
                                    for dep in missing {
                                        ui.label(&dep.url);
                                    }
                                },
                            );
                            count += 1;
                        }
                    };
                for entry in &data.mods {
                    match entry {
                        ModOrGroup::Individual(member) => show_member(ui, None, member),
                        ModOrGroup::Group { id, group_name, .. } => {
                            if let Some(group) = self.state.mod_data.groups.get(group_name) {
                                for member in &group.mods {
                                    show_member(ui, Some(id), member);
                                }
                            }
                        }
                    }
                }
                if count == 0 {
                    ui.weak("No missing suggested dependencies in the cached metadata.");
                }
                for warning in &issues.versions {
                    ui.colored_label(ui.visuals().warn_fg_color, warning);
                }
                if !issues.pending.is_empty() {
                    ui.weak(format!(
                        "{} entries have unresolved version metadata; findings may be incomplete.",
                        issues.pending.len()
                    ));
                }
            });
    }
}
