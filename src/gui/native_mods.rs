//! The Native Mods tab: native (DLL) mods of the active profile, kept apart from PAK mods and
//! Bitfix. Adding, enabling, removing, trusting and revoking DLLs, their hashes and what the
//! loader did with them at the last game start all live here, under a warning that never goes
//! away. See docs/native_mods.md.
//!
//! Trust is per exact file (path + SHA-256), off by default, and given one DLL at a time in the
//! review dialog. Nothing that changes trust runs while an install or cache update does: the
//! install works from a copy of the config. `native_mods::publish` checks the live trust again
//! before it lets the hook run anything.
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::gui::*;
use crate::native_mods::{is_native_spec, is_trusted};

pub(in crate::gui) const REDIRECT_HINT: &str =
    "Native DLL mods cannot be added here. Open the Native Mods tab in the navigation header.";

const RISK: &str = "A native mod is a program, not a game asset. It runs inside DRG with your full \
user rights: it can read or upload any file you can, steal saved logins and sessions, change or \
delete your data and saves, and install other software. Nothing sandboxes it. Neither Mintfixed nor \
mod.io has reviewed it, and a matching hash or a supported API version says nothing about whether \
it is safe. Only trust a DLL you built yourself or whose author you trust as much as any program \
you run.";

const BUSY_HINT: &str = "Wait for the running installation or cache update to finish.";

#[derive(Default)]
pub(in crate::gui) struct NativeModsUi {
    review: Option<Review>,
    /// Newly added untrusted DLLs whose review opens next, one after another.
    queue: VecDeque<String>,
    pending_install: Option<(Vec<crate::state::InstallEntry>, PathBuf)>,
    /// DLLs whose review already opened on its own this session.
    prompted: HashSet<String>,
    seen_revision: Option<u64>,
}

struct Review {
    path: String,
    sha: Result<String, String>,
    ack: bool,
}

/// Rows hidden from the Mods list: Bitfix scripts and native DLLs have their own tabs.
pub(in crate::gui) fn not_in_mods_list(spec: &ModSpecification) -> bool {
    bitfix_menu::is_lua_spec(spec) || is_native_spec(spec)
}

/// SHA-256 of a DLL, re-read only when its size or mtime changes (the page asks every frame).
fn cached_sha(path: &str) -> Option<String> {
    type Stamped = HashMap<String, (SystemTime, u64, String)>;
    static CACHE: Mutex<Option<Stamped>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok()?, meta.len());
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((t, l, sha)) = cache.get(path)
        && (*t, *l) == stamp
    {
        return Some(sha.clone());
    }
    let sha = crate::native_mods::sha256_file(Path::new(path)).ok()?;
    cache.insert(path.to_string(), (stamp.0, stamp.1, sha.clone()));
    Some(sha)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    Trusted,
    Untrusted,
    Changed,
    Unreadable,
}

fn trust_of(trusted: &BTreeMap<String, String>, path: &str) -> (Trust, Option<String>) {
    let sha = cached_sha(path);
    let state = match &sha {
        None => Trust::Unreadable,
        Some(_) if is_trusted(trusted, path, sha.as_deref()) => Trust::Trusted,
        Some(_) if trusted.contains_key(path) => Trust::Changed,
        Some(_) => Trust::Untrusted,
    };
    (state, sha)
}

/// The warning on the page and in both dialogs, in the app's own icon and colours.
fn warning(ui: &mut Ui, title: &str) {
    let color = ui.visuals().warn_fg_color;
    ui.horizontal(|ui| {
        ui.add(
            egui::Image::new(egui::include_image!("../../assets/icons/warning.svg"))
                .fit_to_exact_size(egui::vec2(16.0, 16.0))
                .tint(color),
        );
        ui.label(RichText::new(title).strong().color(color));
    });
    ui.label(RISK);
}

struct Row {
    id: String,
    path: String,
    enabled: bool,
    group: Option<String>,
    trust: Trust,
    sha: Option<String>,
}

impl App {
    /// Called by `start_integrate_job`: hold the install for the confirmation when it would run
    /// any trusted DLL. Returns true when the install may start now.
    pub(in crate::gui) fn native_mods_allow_install(
        &mut self,
        mods: &[crate::state::InstallEntry],
        fsd_pak: &Path,
        confirmed: bool,
    ) -> bool {
        let trusted = &self.state.config.native_mods_trusted;
        if confirmed
            || !mods.iter().any(|m| {
                is_native_spec(&m.spec) && trust_of(trusted, &m.spec.url).0 == Trust::Trusted
            })
        {
            return true;
        }
        self.native_mods.pending_install = Some((mods.to_vec(), fsd_pak.to_path_buf()));
        false
    }

    /// The dialogs, drawn over every tab.
    pub(in crate::gui) fn show_native_mods(&mut self, ctx: &egui::Context) {
        self.native_mods_auto_review();
        if self.native_mods.review.is_none()
            && let Some(path) = self.native_mods.queue.pop_front()
        {
            self.open_native_review(path);
        }
        self.show_native_review(ctx);
        self.show_native_install_confirmation(ctx);
    }

    fn open_native_review(&mut self, path: String) {
        self.native_mods.prompted.insert(path.clone());
        let sha = crate::native_mods::sha256_file(Path::new(&path)).map_err(|e| e.to_string());
        self.native_mods.review = Some(Review {
            path,
            sha,
            ack: false,
        });
    }

    /// Queue a review for every newly seen, enabled, untrusted DLL in the active profile, so
    /// adding several (or importing a profile with several) asks about each.
    fn native_mods_auto_review(&mut self) {
        let revision = self.state.mod_data.revision();
        if self.native_mods.seen_revision == Some(revision) {
            return;
        }
        self.native_mods.seen_revision = Some(revision);
        let active = self.state.mod_data.active_profile.clone();
        let trusted = &self.state.config.native_mods_trusted;
        let ui = &mut self.native_mods;
        self.state.mod_data.for_each_enabled_mod(&active, |mc| {
            let path = &mc.spec.url;
            if is_native_spec(&mc.spec)
                && !ui.prompted.contains(path)
                && !ui.queue.contains(path)
                && ui.review.as_ref().is_none_or(|r| &r.path != path)
                && trust_of(trusted, path).0 != Trust::Trusted
            {
                ui.prompted.insert(path.clone());
                ui.queue.push_back(path.clone());
            }
        });
    }

    fn show_native_review(&mut self, ctx: &egui::Context) {
        let busy = self.install_operation_busy();
        let Some(review) = self.native_mods.review.as_mut() else {
            return;
        };
        let trusted = review.sha.as_ref().is_ok_and(|sha| {
            is_trusted(
                &self.state.config.native_mods_trusted,
                &review.path,
                Some(sha),
            )
        });
        let queued = self.native_mods.queue.len();
        let (mut close, mut trust, mut revoke) = (false, false, false);
        egui::Modal::new(egui::Id::new("mint-native-review")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("Review native DLL");
            warning(ui, "This file is a program, not a PAK mod");
            ui.add_space(6.0);
            ui.label(format!("File: {}", review.path));
            match &review.sha {
                Ok(sha) => ui.monospace(format!("SHA-256: {sha}")),
                Err(e) => ui.colored_label(ui.visuals().error_fg_color, format!("Cannot read the file: {e}")),
            };
            ui.label("Trust is tied to this exact file. If it changes, it is untrusted again and not installed until you review it again.");
            if queued > 0 {
                ui.weak(format!("{queued} more DLL(s) wait for review after this one."));
            }
            ui.separator();
            if trusted {
                ui.label("You trust this exact file.");
            } else {
                ui.checkbox(
                    &mut review.ack,
                    "I built this DLL myself or trust its author as much as any program I run, and I accept that it runs at my own risk.",
                );
            }
            ui.horizontal(|ui| {
                if trusted {
                    close = ui.add(mint_text_button("Keep trusting it")).clicked();
                } else {
                    trust = ui
                        .add_enabled(
                            review.ack && review.sha.is_ok() && !busy,
                            mint_text_button(RichText::new("Trust this DLL").color(ui.visuals().warn_fg_color)),
                        )
                        .on_disabled_hover_text(if busy { BUSY_HINT } else { "Tick the box first." })
                        .clicked();
                }
                let label = if trusted { "Don't trust it (revoke)" } else { "Don't trust it" };
                revoke = ui
                    .add_enabled(!busy || !trusted, mint_text_button(label))
                    .on_hover_text("It will not be installed, and an installed copy is removed from the game.")
                    .on_disabled_hover_text(BUSY_HINT)
                    .clicked();
            });
        });
        if !(close || trust || revoke) {
            return;
        }
        let review = self.native_mods.review.take().unwrap();
        let name = file_name(&review.path).to_owned();
        if trust && let Ok(sha) = review.sha {
            let path = review.path.clone();
            self.change_native_trust(
                move |t| {
                    t.insert(path, sha);
                },
                true,
                format!("Trusted {name}: it runs with your full rights after the next Install"),
            );
        } else if revoke
            && self
                .state
                .config
                .native_mods_trusted
                .contains_key(&review.path)
        {
            let path = review.path.clone();
            self.change_native_trust(
                move |t| {
                    t.remove(&path);
                },
                false,
                format!("Trust revoked for {name}"),
            );
        }
    }

    fn show_native_install_confirmation(&mut self, ctx: &egui::Context) {
        let Some((mods, _)) = self.native_mods.pending_install.as_ref() else {
            return;
        };
        let trusted = &self.state.config.native_mods_trusted;
        let natives: Vec<(String, Trust, Option<String>)> = mods
            .iter()
            .filter(|m| is_native_spec(&m.spec))
            .map(|m| {
                let (trust, sha) = trust_of(trusted, &m.spec.url);
                (m.spec.url.clone(), trust, sha)
            })
            .collect();
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::new("mint-native-install-confirmation")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("This install runs native code");
            warning(ui, "These DLLs will run with your full rights");
            ui.add_space(6.0);
            for (path, trust, sha) in &natives {
                if *trust == Trust::Trusted {
                    ui.label(RichText::new(format!("Will run: {}", file_name(path))).strong())
                        .on_hover_text(path);
                    ui.monospace(format!("    SHA-256 {}", sha.as_deref().unwrap_or("")));
                } else {
                    ui.weak(format!("Skipped, not trusted: {}", file_name(path)))
                        .on_hover_text(path);
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                go = ui
                    .add(mint_text_button(
                        RichText::new("Install and run them").color(ui.visuals().warn_fg_color),
                    ))
                    .clicked();
                cancel = ui.add(mint_text_button("Cancel")).clicked();
            });
        });
        if go {
            let (mods, pak) = self.native_mods.pending_install.take().unwrap();
            self.start_integrate_job_confirmed(ctx, mods, pak);
        } else if cancel {
            self.native_mods.pending_install = None;
            self.status_state.last_action = Some(LastAction::info("Install cancelled".into()));
        }
    }

    /// Change trust, save it, and take what is no longer trusted off the game's allowlist at
    /// once. Runs under the lock an install's final publish takes, so the two cannot interleave.
    /// A grant that cannot be saved is undone; a revoke always applies for this session and is
    /// reported as failed if it could not be saved or written to the game.
    fn change_native_trust(
        &mut self,
        change: impl FnOnce(&mut BTreeMap<String, String>),
        granting: bool,
        done: String,
    ) {
        if self.install_operation_busy() {
            self.status_state.last_action = Some(LastAction::failure(BUSY_HINT.into()));
            return;
        }
        let config = &mut self.state.config;
        let before = config.native_mods_trusted.clone();
        change(&mut config.native_mods_trusted);
        let saved = config.save().map_err(|e| e.to_string());
        if granting && let Err(e) = saved {
            config.native_mods_trusted = before;
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save native mod trust: {e}"
            )));
            return;
        }
        let pruned = crate::native_mods::with_live_trust(|live| {
            *live = Some(config.native_mods_trusted.clone());
            let Some(pak) = config.drg_pak_path.as_ref() else {
                return Ok(Default::default());
            };
            mint_lib::DRGInstallation::from_pak_path(pak)
                .map_err(|e| e.to_string())
                .and_then(|installation| {
                    crate::native_mods::prune(&installation, &config.native_mods_trusted)
                        .map_err(|e| e.to_string())
                })
        });
        let not_saved = saved
            .err()
            .map(|e| format!(" It could not be saved ({e}): it applies until Mintfixed restarts."));
        self.status_state.last_action = Some(match (pruned, not_saved) {
            (Err(e), _) => LastAction::failure(format!(
                "{done} in Mintfixed, but the game's native mod list could not be rewritten: {e}. The DLL may still load: close DRG and run Install or Uninstall."
            )),
            (Ok(_), Some(note)) => LastAction::failure(format!("{done}.{note}")),
            (Ok(p), None) if p.locked > 0 => LastAction::warning(format!(
                "{done}; {} DLL(s) will not load again. The running game still holds them until it exits; the next Install deletes them.",
                p.dropped
            )),
            (Ok(p), None) if p.dropped > 0 => LastAction::warning(format!(
                "{done}; {} DLL(s) removed from the game.",
                p.dropped
            )),
            (Ok(_), None) => LastAction::warning(done),
        });
        self.install_state
            .installation_tracker
            .invalidate(&self.state);
    }

    fn native_rows(&self) -> Vec<Row> {
        let data = &self.state.mod_data;
        let trusted = &self.state.config.native_mods_trusted;
        let mut rows = Vec::new();
        let mut push = |mc: &crate::state::ModConfig, group: Option<&str>| {
            if is_native_spec(&mc.spec) {
                let (trust, sha) = trust_of(trusted, &mc.spec.url);
                rows.push(Row {
                    id: mc.id.clone(),
                    path: mc.spec.url.clone(),
                    enabled: mc.enabled,
                    group: group.map(str::to_owned),
                    trust,
                    sha,
                });
            }
        };
        let Some(profile) = data.profiles.get(&data.active_profile) else {
            return rows;
        };
        for item in &profile.mods {
            match item {
                crate::state::ModOrGroup::Individual(mc) => push(mc, None),
                crate::state::ModOrGroup::Group { group_name, .. } => {
                    for mc in data.groups.get(group_name).iter().flat_map(|g| &g.mods) {
                        push(mc, Some(group_name));
                    }
                }
            }
        }
        rows
    }

    pub(in crate::gui) fn frame_native_mods_page(&mut self, ctx: &egui::Context) {
        let busy = self.diagnostics_busy();
        let trust_busy = self.install_operation_busy();
        let rows = self.native_rows();
        let installation = self
            .state
            .config
            .drg_pak_path
            .as_deref()
            .and_then(|pak| mint_lib::DRGInstallation::from_pak_path(pak).ok());
        let installed = installation
            .as_ref()
            .map(crate::native_mods::installed)
            .unwrap_or_default();
        let status = installation
            .as_ref()
            .and_then(crate::native_mods::load_status);
        let (mut add, mut revoke_all) = (false, false);
        let mut review = None;
        let mut toggle = None;
        let mut remove = None;
        Self::navigation_page_panel(ctx).show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            let fill = widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10);
            egui::Frame::new()
                .fill(fill)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.heading(
                            RichText::new("Native Mods")
                                .color(widget_style::heading_color(ui.visuals())),
                        );
                        ui.label(
                            RichText::new(format!(
                                "DLL mods of profile {}. PAK mods stay on the Mods tab.",
                                self.state.mod_data.active_profile
                            ))
                            .color(widget_style::secondary_text_color(ui.visuals())),
                        );
                    });
                });
            ui.add_space(Self::PAGE_HEADER_GAP);
            // Never collapsible, never dismissable.
            egui::Frame::new()
                .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    warning(ui, "Native mods are programs with your full rights");
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                add = ui
                    .add_enabled(!busy, mint_text_button("Add .dll files…"))
                    .on_hover_text("Add DLLs to the active profile. Each one stays untrusted until you review it.")
                    .on_disabled_hover_text(BUSY_HINT)
                    .clicked();
                if !self.state.config.native_mods_trusted.is_empty() {
                    revoke_all = ui
                        .add_enabled(!trust_busy, mint_text_button("Revoke all trust"))
                        .on_hover_text("Untrust every DLL in every profile and remove installed copies from the game.")
                        .on_disabled_hover_text(BUSY_HINT)
                        .clicked();
                }
                if trust_busy {
                    ui.weak("Trust cannot change while an installation or cache update runs.");
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("mintfixed_native_mods_page")
                .show(ui, |ui| {
                    if rows.is_empty() {
                        ui.weak("No native DLL mods in this profile.");
                    }
                    for (index, row) in rows.iter().enumerate() {
                        let installed_name = format!(
                            "{}{}",
                            mint_lib::native_manifest::PREFIX,
                            file_name(&row.path)
                        );
                        let is_installed = installed.iter().any(|e| e.source == row.path);
                        let outcome = status.as_ref().and_then(|(_, rows)| {
                            rows.iter().find(|(n, ..)| *n == installed_name).map(|(.., o)| o.as_str())
                        });
                        mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if ui.add_enabled_ui(!busy, |ui| icon_buttons::delete_button(ui)
                                    .on_hover_text_at_pointer("Remove from this profile")
                                    .clicked()).inner
                                {
                                    remove = Some(row.id.clone());
                                }
                                let mut enabled = row.enabled;
                                if ui.add_enabled_ui(!busy, |ui| ui.add(toggle_switch(&mut enabled))
                                    .on_hover_text("Enable or disable this DLL in the profile")
                                    .changed()).inner
                                {
                                    toggle = Some((row.id.clone(), enabled));
                                }
                                ui.label(RichText::new(file_name(&row.path)).strong())
                                    .on_hover_text(&row.path);
                                if let Some(group) = &row.group {
                                    ui.weak(format!("in group {group}"));
                                }
                                let (text, color) = match row.trust {
                                    Trust::Trusted => ("Trusted", ui.visuals().warn_fg_color),
                                    Trust::Untrusted => ("Not trusted", ui.visuals().weak_text_color()),
                                    Trust::Changed => ("Changed since you trusted it", ui.visuals().error_fg_color),
                                    Trust::Unreadable => ("File missing or unreadable", ui.visuals().error_fg_color),
                                };
                                ui.label(RichText::new(text).color(color));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add_enabled(row.trust != Trust::Unreadable, mint_text_button("Review…")).clicked() {
                                        review = Some(row.path.clone());
                                    }
                                });
                            });
                            ui.horizontal_wrapped(|ui| {
                                let sha = row.sha.as_deref().unwrap_or("-");
                                ui.monospace(RichText::new(format!("SHA-256 {}", &sha[..sha.len().min(16)])).small())
                                    .on_hover_text(sha);
                                ui.weak(if is_installed { "Installed" } else { "Not installed" });
                                if let Some(outcome) = outcome {
                                    ui.weak(format!("Last game start: {outcome}"));
                                }
                            });
                        });
                    }
                    if let Some((when, rows)) = &status {
                        ui.add_space(8.0);
                        let ago = when.elapsed().map(|d| d.as_secs() / 60).unwrap_or(0);
                        ui.label(RichText::new(format!("Loader at the last game start ({ago} min ago)")).strong());
                        if rows.is_empty() {
                            ui.weak("No native DLL was loaded.");
                        }
                        for (name, sha, outcome) in rows {
                            ui.label(format!("{name}: {outcome}")).on_hover_text(format!("SHA-256 {sha}"));
                        }
                    }
                });
        });
        if add
            && let Some(files) = rfd::FileDialog::new()
                .add_filter("Native DLL mods", &["dll"])
                .pick_files()
        {
            let specs = files
                .into_iter()
                .filter_map(|f| f.into_os_string().into_string().ok())
                .map(ModSpecification::new)
                .collect();
            message::ResolveMods::send_native(self, ctx, specs);
        }
        if revoke_all {
            self.change_native_trust(
                BTreeMap::clear,
                false,
                "All native DLL trust revoked".into(),
            );
        }
        if let Some(path) = review {
            self.open_native_review(path);
        }
        let active = self.state.mod_data.active_profile.clone();
        if let Some((id, enabled)) = toggle {
            self.state.mod_data.for_each_mod_mut(&active, |mc| {
                if mc.id == id {
                    mc.enabled = enabled;
                }
            });
            self.save_native_mod_data();
        }
        if let Some(id) = remove {
            let data = &mut self.state.mod_data;
            if let Some(profile) = data.profiles.get_mut(&active) {
                profile.mods.retain(
                    |item| !matches!(item, crate::state::ModOrGroup::Individual(mc) if mc.id == id),
                );
            }
            for group in data.groups.values_mut() {
                group.mods.retain(|mc| mc.id != id);
            }
            self.save_native_mod_data();
        }
    }

    fn save_native_mod_data(&mut self) {
        if let Err(e) = self.state.mod_data.save() {
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save the profile: {e}"
            )));
        }
    }

    pub(in crate::gui) fn frame_native_mods_toolbar(&mut self, ctx: &egui::Context, pending: bool) {
        let mut install = false;
        egui::TopBottomPanel::bottom("mintfixed_native_mods_toolbar").show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let button = if pending {
                        mint_text_button(
                            RichText::new("Install mods").color(ui.visuals().warn_fg_color),
                        )
                        .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button("Install mods")
                    };
                    install = ui
                        .add_enabled(
                            !self.diagnostics_busy() && self.state.config.drg_pak_path.is_some(),
                            button,
                        )
                        .on_hover_text("Install the active profile, its trusted DLLs included")
                        .clicked();
                    self.frame_install_cancel_controls(ui);
                    self.frame_toolbar_status(ui, false);
                });
            });
        });
        if install {
            self.start_install_for_active(ctx);
        }
    }
}
