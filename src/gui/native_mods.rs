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
    pending_install: Option<PendingInstall>,
    /// DLLs whose review already opened on its own this session.
    prompted: HashSet<String>,
    seen_revision: Option<u64>,
}

/// An install held for the confirmation, with what the dialog shows: every native DLL as hashed
/// once when Install was clicked, never re-read while it is open.
struct PendingInstall {
    mods: Vec<crate::state::InstallEntry>,
    pak: PathBuf,
    natives: Vec<(String, Trust, Option<String>)>,
}

/// The exact `path -> SHA-256` set a confirmation approves: what the worker must find.
type Approved = BTreeMap<String, String>;

struct Review {
    path: String,
    sha: Result<String, String>,
    ack: bool,
}

/// Rows hidden from the Mods list: Bitfix scripts and native DLLs have their own tabs.
pub(in crate::gui) fn not_in_mods_list(spec: &ModSpecification) -> bool {
    bitfix_menu::is_lua_spec(spec) || is_native_spec(spec)
}

/// A DLL's hash for display: `Err(())` while a worker thread computes it.
type DisplaySha = Result<Option<String>, ()>;

/// SHA-256 of a DLL for the page, never for authorization (the page asks every frame). Keyed by
/// size and mtime; a new stamp is hashed on a worker thread, so a frame never reads a file.
fn display_sha(ctx: &egui::Context, path: &str) -> DisplaySha {
    type Stamp = (SystemTime, u64);
    type Cache = HashMap<String, (Stamp, Option<Option<String>>)>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let Some(stamp) = std::fs::metadata(path)
        .ok()
        .and_then(|m| Some((m.modified().ok()?, m.len())))
    else {
        return Ok(None);
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    match cache.get(path) {
        Some((s, Some(sha))) if *s == stamp => return Ok(sha.clone()),
        Some((s, None)) if *s == stamp => return Err(()),
        _ => {}
    }
    cache.insert(path.to_owned(), (stamp, None));
    let (path, ctx) = (path.to_owned(), ctx.clone());
    std::thread::spawn(move || {
        let sha = crate::native_mods::sha256_file(Path::new(&path)).ok();
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get_or_insert_with(HashMap::new).get_mut(&path)
            && entry.0 == stamp
        {
            entry.1 = Some(sha);
        }
        ctx.request_repaint();
    });
    Err(())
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
    /// The display hash is still being computed.
    Hashing,
}

fn trust_with(trusted: &BTreeMap<String, String>, path: &str, sha: Option<&str>) -> Trust {
    match sha {
        None => Trust::Unreadable,
        Some(_) if is_trusted(trusted, path, sha) => Trust::Trusted,
        Some(_) if trusted.contains_key(path) => Trust::Changed,
        Some(_) => Trust::Untrusted,
    }
}

/// For display only: the hash may come from the size/mtime cache.
fn trust_of(
    ctx: &egui::Context,
    trusted: &BTreeMap<String, String>,
    path: &str,
) -> (Trust, Option<String>) {
    match display_sha(ctx, path) {
        Ok(sha) => (trust_with(trusted, path, sha.as_deref()), sha),
        Err(()) => (Trust::Hashing, None),
    }
}

/// The hover of a loader row: hash, detail, and whether the DLL's own code ran.
fn status_hover(r: &crate::native_mods::StatusRow) -> String {
    let ran = if r.state.code_may_have_run() {
        "Its own code (DllMain or mint_mod_load) ran or may have run."
    } else {
        "None of its code ran."
    };
    let detail = if r.detail.is_empty() {
        String::new()
    } else {
        format!("\n{}", r.detail)
    };
    format!("SHA-256 {}\n{ran}{detail}", r.sha256)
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

/// One DLL of the active profile, with each kind of state kept apart.
struct Row {
    id: String,
    path: String,
    /// Its own switch in this profile: the mod's, or for a group member this profile's override.
    enabled: bool,
    /// A shared group's member: the group's name, its entry id in this profile, and whether this
    /// profile enables the group. Effective enablement needs both switches on.
    group: Option<(String, String, bool)>,
    trust: Trust,
    sha: Option<String>,
}

impl Row {
    fn effective(&self) -> bool {
        self.enabled && self.group.as_ref().is_none_or(|g| g.2)
    }
}

impl App {
    /// Called by `start_integrate_job`. Hashes every native DLL of the install afresh (the
    /// display cache never decides authorization). With no trusted DLL among them the install
    /// may start now, approving the empty set: `Some`. Otherwise it is held for the confirmation,
    /// which approves exactly the trusted DLLs it shows: `None`.
    pub(in crate::gui) fn native_mods_allow_install(
        &mut self,
        mods: &[crate::state::InstallEntry],
        fsd_pak: &Path,
    ) -> Option<BTreeMap<String, String>> {
        let trusted = &self.state.config.native_mods_trusted;
        let natives: Vec<(String, Trust, Option<String>)> = mods
            .iter()
            .filter(|m| is_native_spec(&m.spec))
            .map(|m| {
                let sha = crate::native_mods::sha256_file(Path::new(&m.spec.url)).ok();
                (
                    m.spec.url.clone(),
                    trust_with(trusted, &m.spec.url, sha.as_deref()),
                    sha,
                )
            })
            .collect();
        if !natives.iter().any(|(_, t, _)| *t == Trust::Trusted) {
            return Some(Approved::new());
        }
        self.native_mods.pending_install = Some(PendingInstall {
            mods: mods.to_vec(),
            pak: fsd_pak.to_path_buf(),
            natives,
        });
        None
    }

    /// The dialogs, drawn over every tab.
    pub(in crate::gui) fn show_native_mods(&mut self, ctx: &egui::Context) {
        self.native_mods_auto_review(ctx);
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
    /// A DLL whose hash is still being computed is decided on a later frame.
    fn native_mods_auto_review(&mut self, ctx: &egui::Context) {
        let revision = self.state.mod_data.revision();
        if self.native_mods.seen_revision == Some(revision) {
            return;
        }
        let active = self.state.mod_data.active_profile.clone();
        let trusted = &self.state.config.native_mods_trusted;
        let ui = &mut self.native_mods;
        let mut hashing = false;
        self.state.mod_data.for_each_enabled_mod(&active, |mc| {
            let path = &mc.spec.url;
            if is_native_spec(&mc.spec)
                && !ui.prompted.contains(path)
                && !ui.queue.contains(path)
                && ui.review.as_ref().is_none_or(|r| &r.path != path)
            {
                match trust_of(ctx, trusted, path).0 {
                    Trust::Trusted => {}
                    Trust::Hashing => hashing = true,
                    _ => {
                        ui.prompted.insert(path.clone());
                        ui.queue.push_back(path.clone());
                    }
                }
            }
        });
        if !hashing {
            self.native_mods.seen_revision = Some(revision);
        }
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
        // A recorded trust can be revoked even when the file is gone or unreadable.
        let has_trust = self
            .state
            .config
            .native_mods_trusted
            .contains_key(&review.path);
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
            if review.sha.is_err() && has_trust {
                ui.label("You trusted this path before. Its trust can still be revoked.");
            }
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
                let label = if has_trust { "Don't trust it (revoke)" } else { "Don't trust it" };
                revoke = ui
                    .add_enabled(!(busy && has_trust), mint_text_button(label))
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
        let Some(pending) = self.native_mods.pending_install.as_ref() else {
            return;
        };
        let natives = &pending.natives;
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::new("mint-native-install-confirmation")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("This install runs native code");
            warning(ui, "These DLLs will run with your full rights");
            ui.add_space(6.0);
            for (path, trust, sha) in natives {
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
            ui.weak("Only these exact files are approved. If any of them changes, or another DLL becomes trusted, before the install copies them, it stops and asks again.");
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
            let pending = self.native_mods.pending_install.take().unwrap();
            let approved: Approved = pending
                .natives
                .into_iter()
                .filter(|(_, t, _)| *t == Trust::Trusted)
                .filter_map(|(path, _, sha)| Some((path, sha?)))
                .collect();
            self.start_integrate_job_confirmed(ctx, pending.mods, pending.pak, approved);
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
        let data_dir = self.state.dirs.data_dir.clone();
        let pruned = crate::native_mods::with_live_trust(|live| {
            *live = Some(config.native_mods_trusted.clone());
            let Some(pak) = config.drg_pak_path.as_ref() else {
                return Ok(Default::default());
            };
            mint_lib::DRGInstallation::from_pak_path(pak)
                .map_err(|e| e.to_string())
                .and_then(|installation| {
                    crate::native_mods::prune(&installation, &data_dir, &config.native_mods_trusted)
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

    fn native_rows(&self, ctx: &egui::Context) -> Vec<Row> {
        let data = &self.state.mod_data;
        let trusted = &self.state.config.native_mods_trusted;
        let mut rows = Vec::new();
        let mut push =
            |mc: &crate::state::ModConfig, enabled: bool, group: Option<(String, String, bool)>| {
                if is_native_spec(&mc.spec) {
                    let (trust, sha) = trust_of(ctx, trusted, &mc.spec.url);
                    rows.push(Row {
                        id: mc.id.clone(),
                        path: mc.spec.url.clone(),
                        enabled,
                        group,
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
                crate::state::ModOrGroup::Individual(mc) => push(mc, mc.enabled, None),
                crate::state::ModOrGroup::Group {
                    id,
                    group_name,
                    enabled,
                    member_overrides,
                } => {
                    for mc in data.groups.get(group_name).iter().flat_map(|g| &g.mods) {
                        let group = (group_name.clone(), id.clone(), *enabled);
                        push(mc, member_overrides.enabled(mc), Some(group));
                    }
                }
            }
        }
        rows
    }

    pub(in crate::gui) fn frame_native_mods_page(&mut self, ctx: &egui::Context) {
        let busy = self.diagnostics_busy();
        let trust_busy = self.install_operation_busy();
        let rows = self.native_rows(ctx);
        let installation = self
            .state
            .config
            .drg_pak_path
            .as_deref()
            .and_then(|pak| mint_lib::DRGInstallation::from_pak_path(pak).ok());
        let data_dir = self.state.dirs.data_dir.clone();
        let installed = installation
            .as_ref()
            .map(|i| crate::native_mods::installed(i, &data_dir))
            .unwrap_or_default();
        let status = installation
            .as_ref()
            .and_then(|i| crate::native_mods::load_status(i, &data_dir));
        let elsewhere = installation
            .as_ref()
            .is_some_and(|i| crate::native_mods::points_elsewhere(i, &data_dir));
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
            if elsewhere {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "The game's native mods were installed from another application data folder. Install from here to replace them.",
                );
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("mintfixed_native_mods_page")
                .show(ui, |ui| {
                    if rows.is_empty() {
                        ui.weak("No native DLL mods in this profile.");
                    }
                    for (index, row) in rows.iter().enumerate() {
                        let entry = installed.iter().find(|e| e.source == row.path);
                        mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let remove_hint = match &row.group {
                                    Some((group, ..)) => format!("Remove from shared group {group}: from EVERY profile that uses it (asks first)"),
                                    None => "Remove from this profile".to_owned(),
                                };
                                if ui.add_enabled_ui(!busy, |ui| icon_buttons::delete_button(ui)
                                    .on_hover_text_at_pointer(remove_hint)
                                    .clicked()).inner
                                {
                                    remove = Some((row.id.clone(), row.group.as_ref().map(|g| g.0.clone()), row.path.clone()));
                                }
                                let mut enabled = row.enabled;
                                let toggle_hint = if row.group.is_some() {
                                    "Enable or disable this group member in this profile only"
                                } else {
                                    "Enable or disable this DLL in this profile"
                                };
                                if ui.add_enabled_ui(!busy, |ui| ui.add(toggle_switch(&mut enabled))
                                    .on_hover_text(toggle_hint)
                                    .changed()).inner
                                {
                                    toggle = Some((row.id.clone(), row.group.as_ref().map(|g| g.1.clone()), enabled));
                                }
                                ui.label(RichText::new(file_name(&row.path)).strong())
                                    .on_hover_text(&row.path);
                                if let Some((group, _, group_on)) = &row.group {
                                    ui.weak(if *group_on {
                                        format!("in group {group}")
                                    } else {
                                        format!("in group {group} (group off in this profile)")
                                    });
                                }
                                let (text, color) = match row.trust {
                                    Trust::Trusted => ("Trusted", ui.visuals().warn_fg_color),
                                    Trust::Untrusted => ("Not trusted", ui.visuals().weak_text_color()),
                                    Trust::Changed => ("Changed since you trusted it", ui.visuals().error_fg_color),
                                    Trust::Unreadable => ("File missing or unreadable", ui.visuals().error_fg_color),
                                    Trust::Hashing => ("Hashing…", ui.visuals().weak_text_color()),
                                };
                                ui.label(RichText::new(text).color(color));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add_enabled(row.trust != Trust::Hashing, mint_text_button("Review…")).clicked() {
                                        review = Some(row.path.clone());
                                    }
                                });
                            });
                            ui.horizontal_wrapped(|ui| {
                                let sha = row.sha.as_deref().unwrap_or("-");
                                ui.monospace(RichText::new(format!("SHA-256 {}", &sha[..sha.len().min(16)])).small())
                                    .on_hover_text(sha);
                                ui.weak(if row.effective() { "Profile: on" } else { "Profile: off" })
                                    .on_hover_text("Whether the next Install includes it: its switch, and its group's switch in this profile.");
                                ui.weak(match entry {
                                    None => "Not authorized to load",
                                    Some(e) if row.sha.as_deref() == Some(e.sha256.as_str()) => "Authorized to load",
                                    Some(_) => "An older copy is authorized: run Install",
                                })
                                .on_hover_text("Whether the game's allowlist (written by the last Install) lets it load at the next game start.");
                                if let (Some(e), Some(installation)) = (entry, &installation) {
                                    ui.weak(if crate::native_mods::copy_present(installation, &data_dir, e) {
                                        "Copy present"
                                    } else {
                                        "Copy missing"
                                    });
                                    let outcome = status
                                        .as_ref()
                                        .and_then(|(_, rows)| crate::native_mods::status_for(rows, e));
                                    match outcome {
                                        Some(r) => {
                                            ui.weak(format!("Last game start: {}", r.state.describe()))
                                                .on_hover_text(status_hover(r));
                                        }
                                        None => {
                                            ui.weak("Not started with this copy yet");
                                        }
                                    }
                                }
                            });
                        });
                    }
                    if let Some((session, rows)) = &status {
                        ui.add_space(8.0);
                        let ago = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|now| (now.as_millis().saturating_sub(session.started_unix_ms) / 60_000) as u64)
                            .unwrap_or(0);
                        ui.label(RichText::new(format!("Loader, latest game start ({ago} min ago)")).strong());
                        if rows.is_empty() {
                            ui.weak("No native DLL was authorized.");
                        }
                        if rows.iter().any(|r| r.state.in_progress()) {
                            ui.weak("A step below did not finish: the game crashed, hung or was closed there (or is still starting).");
                        }
                        for r in rows {
                            ui.label(format!("{}: {}", r.name, r.state.describe()))
                                .on_hover_text(status_hover(r));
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
        if let Some((id, group_entry, enabled)) = toggle {
            self.native_set_enabled(&id, group_entry.as_deref(), enabled);
        }
        if let Some((id, group, path)) = remove {
            self.native_remove(id, group, &path);
        }
    }

    /// A DLL's switch in the active profile. For a shared group's member that is this profile's
    /// member override, as on the Mods tab: never the group's own entry, which every profile shares.
    fn native_set_enabled(&mut self, id: &str, group_entry: Option<&str>, enabled: bool) {
        let active = self.state.mod_data.active_profile.clone();
        let data = self.state.mod_data.deref_mut().deref_mut();
        if let Some(profile) = data.profiles.get_mut(&active) {
            for item in &mut profile.mods {
                match item {
                    crate::state::ModOrGroup::Individual(mc)
                        if group_entry.is_none() && mc.id == id =>
                    {
                        mc.enabled = enabled;
                    }
                    crate::state::ModOrGroup::Group {
                        id: entry,
                        group_name,
                        member_overrides,
                        ..
                    } if group_entry == Some(entry.as_str()) => {
                        if let Some(mc) = data
                            .groups
                            .get_mut(group_name)
                            .and_then(|g| g.mods.iter_mut().find(|mc| mc.id == id))
                        {
                            member_overrides.set(mc, enabled);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.save_native_mod_data();
    }

    /// Remove a DLL as its row's button says: from this profile, or (a shared group's member)
    /// through the Mods tab's own confirmation, which says every profile using the group loses it.
    fn native_remove(&mut self, id: String, group: Option<String>, path: &str) {
        match group {
            Some(group_name) => {
                self.pending_group_mod_removal = Some(PendingGroupModRemoval {
                    group_name,
                    mod_id: id,
                    mod_name: file_name(path).to_owned(),
                });
            }
            None => {
                let active = self.state.mod_data.active_profile.clone();
                if let Some(profile) = self.state.mod_data.profiles.get_mut(&active) {
                    profile.mods.retain(
                        |item| !matches!(item, crate::state::ModOrGroup::Individual(mc) if mc.id == id),
                    );
                }
                self.save_native_mod_data();
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ModConfig, ModGroup, ModOrGroup};

    fn app() -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = crate::Dirs::from_path(dir.path()).unwrap();
        std::fs::write(
            dirs.config_dir.join("mod_data.json"),
            serde_json::to_vec(&crate::state::VersionAnnotatedModData::default()).unwrap(),
        )
        .unwrap();
        let app = App::new(
            &eframe::CreationContext::_new_kittest(egui::Context::default()),
            dirs,
            None,
        )
        .unwrap();
        (dir, app)
    }

    fn dll(id: &str) -> ModConfig {
        ModConfig {
            id: id.into(),
            description: None,
            member_id: None,
            spec: ModSpecification::new(format!("C:/m/{id}.dll")),
            enabled: true,
            required: false,
            priority: 0,
        }
    }

    /// Profiles P and Q both use shared group G (member `g`); P also has its own `own`.
    fn shared(app: &mut App) {
        let data = app.state.mod_data.deref_mut().deref_mut();
        let group = ModGroup {
            id: "group".into(),
            description: None,
            tint_color: None,
            mods: vec![dll("g")],
        };
        data.groups.insert("G".into(), group);
        let entry = |id: &str| -> ModOrGroup {
            serde_json::from_value(
                serde_json::json!({"id": id, "group_name": "G", "enabled": true}),
            )
            .unwrap()
        };
        for (name, mods) in [
            (
                "P",
                vec![ModOrGroup::Individual(dll("own")), entry("p-entry")],
            ),
            ("Q", vec![entry("q-entry")]),
        ] {
            let profile = data.profiles.entry(name.into()).or_insert_with(|| {
                serde_json::from_value(serde_json::json!({"mods": []})).unwrap()
            });
            profile.mods = mods;
        }
        data.active_profile = "P".into();
    }

    fn enabled_in(app: &App, profile: &str) -> Vec<String> {
        let mut out = Vec::new();
        app.state
            .mod_data
            .for_each_enabled_mod(profile, |mc| out.push(mc.id.clone()));
        out
    }

    #[test]
    fn a_group_member_switch_changes_this_profile_only() {
        let (_dir, mut app) = app();
        shared(&mut app);
        app.native_set_enabled("g", Some("p-entry"), false);
        assert_eq!(enabled_in(&app, "P"), ["own"]);
        assert_eq!(
            enabled_in(&app, "Q"),
            ["g"],
            "the shared group itself is unchanged"
        );
        app.native_set_enabled("own", None, false);
        assert!(enabled_in(&app, "P").is_empty());
    }

    #[test]
    fn removal_is_what_the_button_says() {
        let (_dir, mut app) = app();
        shared(&mut app);
        app.native_remove("own".into(), None, "C:/m/own.dll");
        assert_eq!(enabled_in(&app, "P"), ["g"]);
        // A shared member is not removed silently: the shared-group confirmation opens.
        app.native_remove("g".into(), Some("G".into()), "C:/m/g.dll");
        assert_eq!(enabled_in(&app, "Q"), ["g"]);
        assert!(
            app.pending_group_mod_removal
                .as_ref()
                .is_some_and(|p| p.group_name == "G" && p.mod_id == "g")
        );
    }
}
