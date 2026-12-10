//! Native (DLL) mods in the GUI: the review dialog where a DLL is trusted, the red badge on its row,
//! the warning before every install, and the expert switch in Settings. See docs/native_mods.md.
//!
//! The warnings are deliberately loud and repeated: a native mod is arbitrary code with the
//! user's full rights.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use egui::{Color32, RichText};

use crate::gui::*;
use crate::native_mods::{is_native_spec, is_trusted};

const RED: Color32 = Color32::from_rgb(235, 40, 40);
const REVIEW_REQUEST: &str = "mint-native-review-request";

const RISK: &str = "A native mod is a DLL: arbitrary code that runs inside DRG with YOUR FULL USER RIGHTS. \
Nothing sandboxes it and nobody reviewed it: not MINT, not mod.io. It can read, upload or delete any file \
you can, steal saved logins and sessions, install other software, crash the game or corrupt your saves. \
MINT only checks that it implements MINT's load API; that says nothing about whether it is safe.";

#[derive(Default)]
pub(in crate::gui) struct NativeModsUi {
    review: Option<Review>,
    pending_install: Option<(Vec<crate::state::InstallEntry>, PathBuf)>,
    /// DLLs whose review already opened on its own this session.
    prompted: HashSet<String>,
    seen_revision: Option<u64>,
    /// How far into the expert switch's warnings the user has clicked (0-3).
    expert_step: u8,
}

struct Review {
    path: String,
    sha: Result<String, String>,
    ack: bool,
}

/// SHA-256 of a DLL, re-read only when its size or mtime changes (the row asks every frame).
pub(in crate::gui) fn cached_sha(path: &str) -> Option<String> {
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
    let sha = crate::native_mods::sha256_file(std::path::Path::new(path)).ok()?;
    cache.insert(path.to_string(), (stamp.0, stamp.1, sha.clone()));
    Some(sha)
}

fn trusted_now(config: &crate::state::config::VersionAnnotatedConfig, path: &str) -> bool {
    is_trusted(
        &config.native_mods_trusted,
        config.native_mods_expert,
        path,
        cached_sha(path).as_deref(),
    )
}

/// The badge on a `.dll` row: red when untrusted, amber when trusted. Click to review.
pub(in crate::gui) fn row_badge(
    ui: &mut egui::Ui,
    config: &crate::state::config::VersionAnnotatedConfig,
    spec: &ModSpecification,
) {
    if !is_native_spec(spec) {
        return;
    }
    let trusted = trusted_now(config, &spec.url);
    let (text, color, hover) = if trusted {
        (
            "⚠ NATIVE DLL",
            Color32::from_rgb(255, 160, 0),
            "Trusted native code mod: runs with your full rights. Click to review or revoke.",
        )
    } else {
        (
            "⚠ UNTRUSTED DLL",
            RED,
            "Native code mod, NOT trusted: it will not be installed. Click to review it.",
        )
    };
    if ui
        .add(egui::Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(color))
        .on_hover_text(hover)
        .clicked()
    {
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new(REVIEW_REQUEST), spec.url.clone()));
    }
}

fn big_warning(ui: &mut egui::Ui, size: f32, text: &str) {
    ui.label(RichText::new(text).size(size).strong().color(RED));
}

impl App {
    /// Called by `start_integrate_job`: hold the install for the warning when any native mod is
    /// in it. Returns true when the install may start now.
    pub(in crate::gui) fn native_mods_allow_install(
        &mut self,
        mods: &[crate::state::InstallEntry],
        fsd_pak: &std::path::Path,
        confirmed: bool,
    ) -> bool {
        if confirmed
            || self.state.config.native_mods_expert
            || !mods.iter().any(|m| is_native_spec(&m.spec))
        {
            return true;
        }
        self.native_mods.pending_install = Some((mods.to_vec(), fsd_pak.to_path_buf()));
        false
    }

    pub(in crate::gui) fn show_native_mods(&mut self, ctx: &egui::Context) {
        self.native_mods_auto_review();
        if let Some(path) = ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::new(REVIEW_REQUEST)))
        {
            self.open_native_review(path);
        }
        self.show_native_review(ctx);
        self.show_native_install_warning(ctx);
    }

    fn open_native_review(&mut self, path: String) {
        self.native_mods.prompted.insert(path.clone());
        let sha =
            crate::native_mods::sha256_file(std::path::Path::new(&path)).map_err(|e| e.to_string());
        self.native_mods.review = Some(Review {
            path,
            sha,
            ack: false,
        });
    }

    /// "Where a DLL mod is added": open the review on its own for a newly seen, enabled,
    /// untrusted DLL in the active profile.
    fn native_mods_auto_review(&mut self) {
        let revision = self.state.mod_data.revision();
        if self.native_mods.review.is_some() || self.native_mods.seen_revision == Some(revision) {
            return;
        }
        self.native_mods.seen_revision = Some(revision);
        let mut found = None;
        let active = self.state.mod_data.active_profile.clone();
        self.state.mod_data.for_each_enabled_mod(&active, |mc| {
            if found.is_none()
                && is_native_spec(&mc.spec)
                && !self.native_mods.prompted.contains(&mc.spec.url)
                && !trusted_now(&self.state.config, &mc.spec.url)
            {
                found = Some(mc.spec.url.clone());
            }
        });
        if let Some(path) = found {
            self.open_native_review(path);
        }
    }

    fn show_native_review(&mut self, ctx: &egui::Context) {
        let Some(review) = self.native_mods.review.as_mut() else {
            return;
        };
        let config = &self.state.config;
        let trusted = config.native_mods_trusted.contains_key(&review.path);
        let mut close = false;
        let mut trust = false;
        let mut revoke = false;
        egui::Modal::new(egui::Id::new("mint-native-review")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            big_warning(ui, 26.0, "⚠ NATIVE CODE MOD ⚠");
            big_warning(ui, 16.0, "This is not a pak. It is a program.");
            ui.add_space(6.0);
            ui.label(RichText::new(RISK).strong());
            ui.add_space(6.0);
            ui.label(format!("File: {}", review.path));
            match &review.sha {
                Ok(sha) => ui.monospace(format!("SHA-256: {sha}")),
                Err(e) => ui.colored_label(RED, format!("Cannot read the file: {e}")),
            };
            ui.label(if config.native_mods_expert {
                "Expert mode is on: trust is kept even if this file changes."
            } else {
                "Trust is tied to this exact file. If it changes, it is untrusted again and you will be asked again."
            });
            ui.add_space(6.0);
            ui.separator();
            if trusted {
                ui.label("You trusted this DLL before.");
            }
            ui.checkbox(
                &mut review.ack,
                RichText::new("I built this DLL myself or trust its author as much as any program I run, and I accept that it runs AT MY OWN RISK.").color(RED),
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(review.ack && review.sha.is_ok(), egui::Button::new(RichText::new("Trust and enable this DLL").color(RED)))
                    .clicked()
                {
                    trust = true;
                }
                if trusted && ui.button("Revoke trust").clicked() {
                    revoke = true;
                }
                if ui.button("Don't trust it (it will not be installed)").clicked() {
                    close = true;
                }
            });
        });
        let Some(review) = self.native_mods.review.take() else {
            return;
        };
        if trust || revoke {
            let config = &mut self.state.config;
            if trust {
                config
                    .native_mods_trusted
                    .insert(review.path.clone(), review.sha.clone().unwrap_or_default());
            } else {
                config.native_mods_trusted.remove(&review.path);
            }
            self.status_state.last_action = Some(if trust {
                save(
                    config,
                    &format!(
                        "Trusted native DLL {}: it runs with your full rights, at your own risk",
                        review.path
                    ),
                )
            } else {
                save(config, &format!("Trust revoked for {}", review.path))
            });
            self.install_state
                .installation_tracker
                .invalidate(&self.state);
        } else if !close {
            self.native_mods.review = Some(review);
        }
    }

    fn show_native_install_warning(&mut self, ctx: &egui::Context) {
        let Some((mods, _)) = self.native_mods.pending_install.as_ref() else {
            return;
        };
        let config = &self.state.config;
        let natives: Vec<(String, bool)> = mods
            .iter()
            .filter(|m| is_native_spec(&m.spec))
            .map(|m| (m.spec.url.clone(), trusted_now(config, &m.spec.url)))
            .collect();
        let mut go = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("mint-native-install-warning")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            big_warning(ui, 24.0, "⚠ THIS INSTALL RUNS NATIVE CODE ⚠");
            ui.label(RichText::new(RISK).strong());
            ui.add_space(6.0);
            for (path, trusted) in &natives {
                if *trusted {
                    ui.colored_label(Color32::from_rgb(255, 160, 0), format!("WILL RUN: {path}"));
                } else {
                    ui.label(format!("skipped (not trusted): {path}"));
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new("Install and run them at my own risk").color(RED))
                    .clicked()
                {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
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
}

type Config = crate::state::config::ConfigWrapper<crate::state::config::VersionAnnotatedConfig>;

/// Save the trust settings, then drop any installed DLL they no longer trust from the game
/// right away: a revoke must not wait for the next install to take effect.
fn save(config: &Config, done: &str) -> LastAction {
    if let Err(e) = config.save() {
        return LastAction::failure(format!("Could not save native mod settings: {e}"));
    }
    let Some(pak) = config.drg_pak_path.as_ref() else {
        return LastAction::warning(done.into());
    };
    let pruned = mint_lib::DRGInstallation::from_pak_path(pak)
        .map_err(|e| e.to_string())
        .and_then(|installation| {
            crate::native_mods::prune(
                &installation,
                &config.native_mods_trusted,
                config.native_mods_expert,
            )
            .map_err(|e| e.to_string())
        });
    match pruned {
        Ok(0) => LastAction::warning(done.into()),
        Ok(n) => LastAction::warning(format!(
            "{done}; {n} installed DLL(s) removed. A running DRG keeps running them until you restart it."
        )),
        Err(e) => LastAction::failure(format!(
            "{done}, but removing the installed DLL failed: {e}. Close DRG and run Install."
        )),
    }
}

/// Settings: what is trusted, and the expert switch under three layers of warnings. A free
/// function because the settings window already borrows the app. Returns a status to show.
pub(in crate::gui) fn settings(
    ui: &mut egui::Ui,
    native: &mut NativeModsUi,
    config: &mut Config,
) -> Option<LastAction> {
    let count = config.native_mods_trusted.len();
    ui.label(format!("{count} native DLL(s) trusted."));
    if count > 0 && ui.button("Revoke all native DLL trust").clicked() {
        config.native_mods_trusted.clear();
        return Some(save(config, "All native DLL trust revoked"));
    }
    if config.native_mods_expert {
        big_warning(
            ui,
            20.0,
            "EXPERT MODE IS ON: no install warnings, trust survives file changes.",
        );
        if ui.button("Turn expert mode off").clicked() {
            config.native_mods_expert = false;
            native.expert_step = 0;
            return Some(save(config, "Native mod expert mode off"));
        }
        return None;
    }
    let step = &mut native.expert_step;
    if *step == 0 {
        if ui.small_button("Expert options…").clicked() {
            *step = 1;
        }
        return None;
    }
    big_warning(
        ui,
        28.0,
        "⚠ STOP. NATIVE MODS CAN TAKE OVER YOUR COMPUTER. ⚠",
    );
    if *step == 1 {
        if ui.button("I understand. Show me more.").clicked() {
            *step = 2;
        }
        return None;
    }
    big_warning(
        ui,
        32.0,
        "⚠ EXPERT MODE REMOVES THE WARNING BEFORE EVERY INSTALL ⚠",
    );
    big_warning(
        ui,
        32.0,
        "⚠ AND KEEPS A DLL TRUSTED WHEN ITS FILE CHANGES ⚠",
    );
    ui.label(RichText::new("A replaced or updated DLL, from anyone who can write to that path, will run without asking you again.").strong());
    if *step == 2 {
        if ui
            .button("I still understand. Show me the switch.")
            .clicked()
        {
            *step = 3;
        }
        return None;
    }
    big_warning(ui, 36.0, "⚠ LAST WARNING: EVERYTHING IS AT YOUR OWN RISK ⚠");
    let mut enable = false;
    ui.horizontal(|ui| {
        enable = ui
            .button(RichText::new("Enable expert mode").small().color(RED))
            .clicked();
        if ui.button("Never mind").clicked() {
            *step = 0;
        }
    });
    enable.then(|| {
        config.native_mods_expert = true;
        save(config, "Native mod expert mode ON: at your own risk")
    })
}
