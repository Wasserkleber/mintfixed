//! The UE4SS library section of the DLLs tab and its review dialog. See docs/ue4ss_library.md.
//!
//! UE4SS is installed once into Mintfixed's own data folder and trusted as a whole, by one tree
//! hash over its files, under `LIBRARY_TRUST_KEY` in the DLL trust map. That way the existing
//! trust machinery (`change_native_trust`: save, live trust, prune) covers it unchanged. The UE4SS
//! mods themselves stay ordinary rows of the tab, with their own per-file review.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mint_lib::ue4ss_manifest::{self as manifest, LIBRARY_TRUST_KEY, LibraryMode, Manifest};

use super::{BUSY_HINT, native_warning_icon};
use crate::gui::*;
use crate::native_mods::ue4ss_download::{self, Channel, Downloaded};
use crate::native_mods::{StatusRow, is_trusted, ue4ss};

/// A download running in the background; the task fills the slot, the page takes it.
type DownloadSlot = Arc<Mutex<Option<Result<Downloaded, String>>>>;

#[derive(Default)]
pub(super) struct LibraryUi {
    /// The library as last scanned. `None`: scan again before showing it. Reset by every action
    /// on the library, so the page never hashes it per frame.
    view: Option<LibraryView>,
    /// A scan running on a worker thread; hashing the library can take a while.
    scan: Option<std::sync::mpsc::Receiver<LibraryView>>,
    review: Option<LibraryReview>,
    /// Which release the Download button fetches. Kept for the session only.
    channel: Channel,
    download: Option<DownloadSlot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LibraryView {
    /// Being hashed on a worker thread.
    Checking,
    Missing,
    Present {
        tree: String,
        files: usize,
        bytes: u64,
    },
    Unreadable(String),
}

struct LibraryReview {
    /// Hashed when the dialog opened; the value a Trust click records.
    tree: Result<String, String>,
    files: Vec<(String, String)>,
    ack: bool,
}

pub(super) enum LibraryAction {
    Install,
    Download(Channel),
    Review,
    Remove,
    Mode(LibraryMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryTrust {
    Trusted,
    Untrusted,
    /// Trusted once, but the files are not the ones reviewed.
    Changed,
}

fn library_trust(tree: &str, trusted: &BTreeMap<String, String>) -> LibraryTrust {
    if is_trusted(trusted, LIBRARY_TRUST_KEY, Some(tree)) {
        LibraryTrust::Trusted
    } else if trusted.contains_key(LIBRARY_TRUST_KEY) {
        LibraryTrust::Changed
    } else {
        LibraryTrust::Untrusted
    }
}

fn mode_label(mode: LibraryMode) -> &'static str {
    match mode {
        LibraryMode::Auto => "Auto",
        LibraryMode::Always => "Always on",
        LibraryMode::Off => "Off",
    }
}

fn mode_hint(mode: LibraryMode) -> &'static str {
    match mode {
        LibraryMode::Auto => "Start UE4SS only while an enabled, trusted UE4SS mod needs it.",
        LibraryMode::Always => {
            "Start UE4SS with every Install, even with no UE4SS mod (for mods that need it otherwise)."
        }
        LibraryMode::Off => {
            "Never start UE4SS. UE4SS mods are skipped. Takes effect for the next game launch at once."
        }
    }
}

/// Why a UE4SS mod will not run with this library and mode, or `None` if it can.
pub(super) fn mod_hint(
    library: &LibraryView,
    trusted: &BTreeMap<String, String>,
    mode: LibraryMode,
) -> Option<&'static str> {
    if mode == LibraryMode::Off {
        return Some("the UE4SS library is turned off");
    }
    match library {
        LibraryView::Checking => Some("the UE4SS library is still being checked"),
        LibraryView::Missing => Some("the UE4SS library is not installed"),
        LibraryView::Unreadable(_) => Some("the UE4SS library cannot be read"),
        LibraryView::Present { tree, .. } => match library_trust(tree, trusted) {
            LibraryTrust::Trusted => None,
            LibraryTrust::Untrusted => Some("the UE4SS library is not trusted"),
            LibraryTrust::Changed => Some("the UE4SS library changed since it was trusted"),
        },
    }
}

/// The load hint of a row whose DLL the published UE4SS generation lists.
pub(super) fn installed_hint(
    row_sha: Option<&str>,
    file: &manifest::FileEntry,
    published: Option<&Manifest>,
    status: Option<&[StatusRow]>,
) -> String {
    if row_sha != Some(file.sha256.as_str()) {
        return "Older version installed on UE4SS".to_owned();
    }
    // UE4SS loads its mods itself: only the runtime's own outcome is known.
    let runtime = published
        .and_then(|m| m.files.iter().find(|f| f.path == manifest::RUNTIME_DLL))
        .map(|f| f.sha256.as_str());
    status
        .and_then(|rows| {
            rows.iter().find(|r| {
                r.name == "UE4SS" && runtime.is_some_and(|sha| r.sha256.eq_ignore_ascii_case(sha))
            })
        })
        .map(|r| {
            format!(
                "Installed on UE4SS. Last game start: UE4SS {}",
                r.state.describe()
            )
        })
        .unwrap_or_else(|| "Installed on UE4SS".to_owned())
}

fn scan_view(data_dir: &std::path::Path) -> LibraryView {
    let dir = ue4ss::library_dir(data_dir);
    if !dir.join(manifest::RUNTIME_DLL).is_file() {
        return LibraryView::Missing;
    }
    match ue4ss::scan(&dir) {
        Ok(files) => LibraryView::Present {
            tree: ue4ss::tree_sha256(&files),
            files: files.len(),
            bytes: files
                .iter()
                .filter_map(|(rel, _)| std::fs::metadata(dir.join(rel)).ok())
                .map(|m| m.len())
                .sum(),
        },
        Err(e) => LibraryView::Unreadable(e.to_string()),
    }
}

impl App {
    /// The library, scanned at most once until an action on it resets the cache. The scan
    /// hashes every file, so it runs on a worker and the page shows `Checking` meanwhile.
    pub(super) fn ue4ss_library_view(&mut self, ctx: &egui::Context) -> LibraryView {
        let library = &mut self.native_mods.library;
        if let Some(view) = &library.view {
            return view.clone();
        }
        if let Some(scan) = &library.scan {
            match scan.try_recv() {
                Ok(view) => {
                    library.scan = None;
                    library.view = Some(view.clone());
                    return view;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return LibraryView::Checking,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => library.scan = None,
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (data_dir, ctx) = (self.state.dirs.data_dir.clone(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("ue4ss-library-scan".into())
            .spawn(move || {
                let _ = tx.send(scan_view(&data_dir));
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => {
                library.scan = Some(rx);
                LibraryView::Checking
            }
            Err(e) => {
                let view =
                    LibraryView::Unreadable(format!("Could not start the library scan: {e}"));
                library.view = Some(view.clone());
                view
            }
        }
    }

    /// Forget the scanned library, and any scan still running, after an action changed it.
    fn invalidate_ue4ss_library_view(&mut self) {
        self.native_mods.library.view = None;
        self.native_mods.library.scan = None;
    }

    /// The section between the import panel and the DLL list. Returns what was clicked; the
    /// caller applies it after the page is drawn.
    pub(super) fn ue4ss_library_section(
        &mut self,
        ui: &mut Ui,
        library: &LibraryView,
        ue4ss_mods: usize,
        fill: egui::Color32,
    ) -> Option<LibraryAction> {
        let busy = self.install_operation_busy() || self.native_mods.library.download.is_some();
        let trusted = &self.state.config.native_mods_trusted;
        let mode = self.state.config.ue4ss_library_mode;
        let present = matches!(library, LibraryView::Present { .. });
        let checking = matches!(library, LibraryView::Checking);
        let trust = match library {
            LibraryView::Present { tree, .. } => Some(library_trust(tree, trusted)),
            _ => None,
        };
        let mut action = None;
        egui::Frame::new()
            .fill(fill)
            .corner_radius(4_u8)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if ui
                                .add_enabled(present, mint_text_button("Remove"))
                                .on_hover_text("Delete Mintfixed's copy of UE4SS and revoke its trust. UE4SS mods stay in the profile.")
                                .clicked()
                            {
                                action = Some(LibraryAction::Remove);
                            }
                            if ui
                                .add_enabled(
                                    !matches!(library, LibraryView::Missing | LibraryView::Checking),
                                    mint_text_button("Review"),
                                )
                                .on_hover_text("Review the library's files and tree hash and manage its trust")
                                .clicked()
                            {
                                action = Some(LibraryAction::Review);
                            }
                            let downloading = self.native_mods.library.download.is_some();
                            ui.add_enabled_ui(!downloading, |ui| {
                                let mut channel = self.native_mods.library.channel;
                                egui::ComboBox::from_id_salt("mintfixed_ue4ss_library_channel")
                                    .selected_text(channel.label())
                                    .show_ui(ui, |ui| {
                                        for c in Channel::ALL {
                                            ui.selectable_value(&mut channel, c, c.label())
                                                .on_hover_text(c.hint());
                                        }
                                    })
                                    .response
                                    .on_hover_text(channel.hint());
                                self.native_mods.library.channel = channel;
                                let label = match (downloading, present || checking) {
                                    (true, _) => "Downloading...",
                                    (false, true) => "Update",
                                    (false, false) => "Download",
                                };
                                if ui
                                    .add(mint_text_button(label))
                                    .on_hover_text("Download UE4SS from its GitHub releases (UE4SS-RE/RE-UE4SS), copy it into Mintfixed's data folder and open the review. Nothing runs until you trust the files.")
                                    .clicked()
                                {
                                    action = Some(LibraryAction::Download(channel));
                                }
                            });
                            let label = if present || checking { "Replace..." } else { "Install UE4SS..." };
                            if ui
                                .add(mint_text_button(label))
                                .on_hover_text("Or select a UE4SS release folder you already have: the one with UE4SS.dll, or its parent with the ue4ss folder. Mintfixed copies it into its own data folder and keeps only this newest copy. It must then be reviewed and trusted.")
                                .clicked()
                            {
                                action = Some(LibraryAction::Install);
                            }
                            let mut selected = mode;
                            egui::ComboBox::from_id_salt("mintfixed_ue4ss_library_mode")
                                .selected_text(mode_label(mode))
                                .show_ui(ui, |ui| {
                                    for m in [LibraryMode::Auto, LibraryMode::Always, LibraryMode::Off] {
                                        ui.selectable_value(&mut selected, m, mode_label(m))
                                            .on_hover_text(mode_hint(m));
                                    }
                                })
                                .response
                                .on_hover_text(mode_hint(mode));
                            if selected != mode {
                                action = Some(LibraryAction::Mode(selected));
                            }
                        })
                        .response
                        .on_disabled_hover_text(BUSY_HINT);
                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                            ui.label(
                                RichText::new("UE4SS library")
                                    .strong()
                                    .color(widget_style::heading_color(ui.visuals())),
                            );
                            let weak = ui.visuals().weak_text_color();
                            let (text, color, hover) = match (library, trust) {
                                (LibraryView::Checking, _) => (
                                    "Checking...".to_owned(),
                                    weak,
                                    "Hashing the library's files.".to_owned(),
                                ),
                                (LibraryView::Missing, _) => (
                                    "Not installed".to_owned(),
                                    weak,
                                    "Mintfixed has no copy of UE4SS.".to_owned(),
                                ),
                                (LibraryView::Unreadable(e), _) => (
                                    "Unreadable".to_owned(),
                                    ui.visuals().error_fg_color,
                                    e.clone(),
                                ),
                                (LibraryView::Present { tree, files, bytes }, Some(t)) => {
                                    let detail = format!(
                                        "Tree hash {tree}\n{files} files, {:.1} MB",
                                        *bytes as f64 / 1_048_576.0
                                    );
                                    match t {
                                        LibraryTrust::Trusted => (
                                            format!("Trusted {}", &tree[..12]),
                                            ui.visuals().warn_fg_color,
                                            detail,
                                        ),
                                        LibraryTrust::Untrusted => ("Not trusted".to_owned(), weak, detail),
                                        LibraryTrust::Changed => (
                                            "Changed since trusted".to_owned(),
                                            ui.visuals().error_fg_color,
                                            detail,
                                        ),
                                    }
                                }
                                (LibraryView::Present { .. }, None) => unreachable!(),
                            };
                            ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
                                .on_hover_text(hover);
                        });
                    });
                });
                let mods = match ue4ss_mods {
                    1 => "1 enabled UE4SS mod".to_owned(),
                    n => format!("{n} enabled UE4SS mods"),
                };
                let line = match (mode, library, trust) {
                    (LibraryMode::Off, ..) => "Off: UE4SS does not start and UE4SS mods are skipped.".to_owned(),
                    (_, LibraryView::Missing, _) if ue4ss_mods > 0 => {
                        format!("Install UE4SS once: {mods} in this profile need it.")
                    }
                    (_, LibraryView::Missing, _) => String::new(),
                    (_, LibraryView::Unreadable(_), _) => "Install UE4SS again.".to_owned(),
                    (_, _, Some(LibraryTrust::Untrusted | LibraryTrust::Changed)) => String::new(),
                    _ => String::new(),
                };
                if !line.is_empty() {
                    ui.weak(line);
                }
            });
        action
    }

    pub(super) fn apply_ue4ss_library_action(&mut self, action: LibraryAction) {
        if self.install_operation_busy() {
            self.status_state.last_action = Some(LastAction::failure(BUSY_HINT.into()));
            return;
        }
        // The download imports into the library folder in the background: nothing else touches it.
        if self.native_mods.library.download.is_some() {
            return;
        }
        match action {
            LibraryAction::Install => self.install_ue4ss_library(),
            LibraryAction::Download(channel) => self.start_ue4ss_download(channel),
            LibraryAction::Review => self.open_ue4ss_library_review(),
            LibraryAction::Remove => self.remove_ue4ss_library(),
            LibraryAction::Mode(mode) => self.set_ue4ss_library_mode(mode),
        }
    }

    fn install_ue4ss_library(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Select a UE4SS release folder")
            .pick_folder()
        else {
            return;
        };
        let data_dir = self.state.dirs.data_dir.clone();
        // Importing authorizes nothing: the copy has a new tree hash, which must be trusted.
        let result = ue4ss::import_library(&folder, &data_dir);
        self.finish_ue4ss_import(result.map(|imported| (imported, String::new())));
    }

    /// Download the channel's release in the background. The result is taken by
    /// `poll_ue4ss_download`, which runs every frame while the dialogs are drawn.
    fn start_ue4ss_download(&mut self, channel: Channel) {
        if self.native_mods.library.download.is_some() {
            return;
        }
        let slot: DownloadSlot = Arc::new(Mutex::new(None));
        let task = Arc::clone(&slot);
        let data_dir = self.state.dirs.data_dir.clone();
        tokio::spawn(async move {
            let result = ue4ss_download::download_and_import(channel, data_dir).await;
            if let Ok(mut guard) = task.lock() {
                *guard = Some(result);
            }
        });
        self.native_mods.library.download = Some(slot);
        self.status_state.last_action = Some(LastAction::info(format!(
            "Downloading UE4SS ({})...",
            channel.label().to_lowercase()
        )));
    }

    pub(super) fn poll_ue4ss_download(&mut self, ctx: &egui::Context) {
        let Some(slot) = self.native_mods.library.download.clone() else {
            return;
        };
        let done = slot.lock().ok().and_then(|mut guard| guard.take());
        let Some(result) = done else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        };
        self.native_mods.library.download = None;
        self.finish_ue4ss_import(result.map(|d| {
            let what = format!(" ({}, {})", d.tag, d.asset);
            (d.imported, what)
        }));
    }

    /// An import from a folder or a download: show the review of exactly what was copied.
    fn finish_ue4ss_import(&mut self, result: Result<(ue4ss::Imported, String), String>) {
        self.invalidate_ue4ss_library_view();
        match result {
            Ok((imported, what)) => {
                let files = imported.files.len();
                self.native_mods.library.review = Some(LibraryReview {
                    tree: Ok(imported.tree_sha256),
                    files: imported.files,
                    ack: false,
                });
                self.status_state.last_action = Some(LastAction::info(format!(
                    "Copied UE4SS{what} ({files} files). Review and trust it to let UE4SS mods run."
                )));
            }
            Err(e) => {
                self.status_state.last_action =
                    Some(LastAction::failure(format!("Could not install UE4SS: {e}")));
            }
        }
    }

    /// Hash the library afresh: the dialog shows, and Trust records, what is on disk now.
    fn open_ue4ss_library_review(&mut self) {
        let dir = ue4ss::library_dir(&self.state.dirs.data_dir);
        self.invalidate_ue4ss_library_view();
        let (tree, files) = match ue4ss::scan(&dir) {
            Ok(files) if files.iter().any(|(p, _)| p == manifest::RUNTIME_DLL) => {
                (Ok(ue4ss::tree_sha256(&files)), files)
            }
            Ok(_) => (
                Err(format!("no {} in the library", manifest::RUNTIME_DLL)),
                Vec::new(),
            ),
            Err(e) => (Err(e.to_string()), Vec::new()),
        };
        self.native_mods.library.review = Some(LibraryReview {
            tree,
            files,
            ack: false,
        });
    }

    fn remove_ue4ss_library(&mut self) {
        let removed = ue4ss::remove_library(&self.state.dirs.data_dir);
        self.invalidate_ue4ss_library_view();
        self.native_mods.library.review = None;
        // Revoke even if the delete failed: the trust is what lets an install stage it.
        if self
            .state
            .config
            .native_mods_trusted
            .contains_key(LIBRARY_TRUST_KEY)
        {
            self.change_native_trust(
                |t| {
                    t.remove(LIBRARY_TRUST_KEY);
                },
                false,
                "Removed the UE4SS library and revoked its trust".into(),
            );
        } else if removed.is_ok() {
            self.status_state.last_action =
                Some(LastAction::success("Removed the UE4SS library".into()));
        }
        if let Err(e) = removed {
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not delete the UE4SS library: {e}. Its trust was revoked."
            )));
        }
    }

    fn set_ue4ss_library_mode(&mut self, mode: LibraryMode) {
        let before = self.state.config.ue4ss_library_mode;
        if before == mode {
            return;
        }
        // Off acts at once, like the DLL master switch: withdraw before saving.
        if mode == LibraryMode::Off {
            let data_dir = self.state.dirs.data_dir.clone();
            let pak = self.state.config.drg_pak_path.clone();
            let result = crate::native_mods::with_live_trust(|_| -> Result<(), String> {
                if let Some(pak) = pak {
                    let installation =
                        mint_lib::DRGInstallation::from_pak_path(pak).map_err(|e| e.to_string())?;
                    ue4ss::withdraw_installation(&installation, &data_dir)
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            });
            if let Err(e) = result {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not stop UE4SS: {e}. Close DRG and retry."
                )));
                return;
            }
        }
        self.state.config.ue4ss_library_mode = mode;
        if let Err(e) = self.state.config.save() {
            self.state.config.ue4ss_library_mode = before;
            let note = if mode == LibraryMode::Off {
                " UE4SS was still withdrawn from the next game launch."
            } else {
                ""
            };
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save the UE4SS setting: {e}.{note}"
            )));
            return;
        }
        self.status_state.last_action = Some(if mode == LibraryMode::Off {
            LastAction::success(
                "UE4SS library off: it will not start at the next game launch".into(),
            )
        } else {
            LastAction::info(format!(
                "UE4SS library: {}. Run Install to apply.",
                mode_label(mode)
            ))
        });
        self.install_state
            .installation_tracker
            .recheck_preserving_record();
    }

    pub(super) fn show_ue4ss_library_review(&mut self, ctx: &egui::Context) {
        let busy = self.install_operation_busy();
        let trusted_map = &self.state.config.native_mods_trusted;
        let Some(review) = self.native_mods.library.review.as_mut() else {
            return;
        };
        let trusted = review
            .tree
            .as_ref()
            .is_ok_and(|t| is_trusted(trusted_map, LIBRARY_TRUST_KEY, Some(t)));
        let has_trust = trusted_map.contains_key(LIBRARY_TRUST_KEY);
        let (mut close, mut trust, mut revoke) = (false, false, false);
        egui::Modal::new(egui::Id::new("mint-ue4ss-library-review")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading("Review UE4SS library");
            ui.horizontal(|ui| {
                let color = ui.visuals().warn_fg_color;
                native_warning_icon(ui, color);
                ui.label(RichText::new("UE4SS runs with your full user rights").strong().color(color));
            });
            ui.label("UE4SS and every UE4SS mod run as native code inside the game. Mintfixed does not vet them. Only trust a UE4SS release from a source you trust.");
            match &review.tree {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, "Library missing or unreadable")
                        .on_hover_text(e);
                }
                Ok(_) if has_trust && !trusted => {
                    ui.colored_label(ui.visuals().warn_fg_color, "The library changed since it was trusted.");
                }
                Ok(_) => {}
            }
            ui.collapsing(format!("{} files", review.files.len()), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("mintfixed_ue4ss_library_files")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for (path, sha) in &review.files {
                            ui.label(path).on_hover_text(format!("SHA-256: {sha}"));
                        }
                    });
            });
            if let Ok(tree) = &review.tree {
                ui.add(egui::Label::new(RichText::new(format!("Tree hash: {tree}")).monospace()).wrap());
            }
            ui.separator();
            if trusted {
                ui.label(RichText::new("Trusted").color(ui.visuals().warn_fg_color));
            } else {
                ui.checkbox(&mut review.ack, "I trust this UE4SS release and accept the risks.");
            }
            ui.horizontal(|ui| {
                if trusted {
                    close = ui.add(mint_text_button("Close")).clicked();
                } else {
                    trust = ui
                        .add_enabled(
                            review.ack && review.tree.is_ok() && !busy,
                            mint_text_button(RichText::new("Trust UE4SS").color(ui.visuals().warn_fg_color)),
                        )
                        .on_disabled_hover_text(if busy { BUSY_HINT } else { "A readable library and explicit consent are required." })
                        .clicked();
                }
                let label = if has_trust { "Revoke trust" } else { "Cancel" };
                revoke = ui
                    .add_enabled(!(busy && has_trust), mint_text_button(label))
                    .on_hover_text(if has_trust { "Withdraw permission for UE4SS to start again." } else { "Leave the library untrusted." })
                    .on_disabled_hover_text(BUSY_HINT)
                    .clicked();
            });
        });
        if !(close || trust || revoke) {
            return;
        }
        let review = self.native_mods.library.review.take().unwrap();
        self.invalidate_ue4ss_library_view();
        if trust && let Ok(tree) = review.tree {
            self.change_native_trust(
                move |t| {
                    t.insert(LIBRARY_TRUST_KEY.to_owned(), tree);
                },
                true,
                "Trusted the UE4SS library".into(),
            );
        } else if revoke && has_trust {
            self.change_native_trust(
                |t| {
                    t.remove(LIBRARY_TRUST_KEY);
                },
                false,
                "Revoked trust for the UE4SS library".into(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_lib::native_manifest::{LoadState, StatusRow};

    const T: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    fn present() -> LibraryView {
        LibraryView::Present {
            tree: T.into(),
            files: 3,
            bytes: 10,
        }
    }

    #[test]
    fn a_ue4ss_mod_is_told_why_it_will_not_run() {
        let none = BTreeMap::new();
        let ok = BTreeMap::from([(LIBRARY_TRUST_KEY.to_owned(), T.to_owned())]);
        let old = BTreeMap::from([(LIBRARY_TRUST_KEY.to_owned(), "2".repeat(64))]);
        assert_eq!(mod_hint(&present(), &ok, LibraryMode::Auto), None);
        assert_eq!(mod_hint(&present(), &ok, LibraryMode::Always), None);
        assert!(
            mod_hint(&present(), &ok, LibraryMode::Off)
                .unwrap()
                .contains("off")
        );
        assert!(
            mod_hint(&LibraryView::Missing, &ok, LibraryMode::Auto)
                .unwrap()
                .contains("not installed")
        );
        assert!(
            mod_hint(&present(), &none, LibraryMode::Auto)
                .unwrap()
                .contains("not trusted")
        );
        assert!(
            mod_hint(&present(), &old, LibraryMode::Auto)
                .unwrap()
                .contains("changed")
        );
        assert!(
            mod_hint(&LibraryView::Unreadable("x".into()), &ok, LibraryMode::Auto)
                .unwrap()
                .contains("cannot be read")
        );
    }

    #[test]
    fn an_installed_ue4ss_mod_shows_the_runtimes_outcome() {
        let sha = "a".repeat(64);
        let runtime = "b".repeat(64);
        let file = manifest::FileEntry {
            kind: manifest::Kind::Mod,
            sha256: sha.clone(),
            path: "Mods/Cool/dlls/main.dll".into(),
            source: "C:/m/Cool.dll".into(),
        };
        let published = Manifest {
            root: "ue4ss-1".into(),
            files: vec![
                manifest::FileEntry {
                    kind: manifest::Kind::Runtime,
                    sha256: runtime.clone(),
                    path: manifest::RUNTIME_DLL.into(),
                    source: "-".into(),
                },
                file.clone(),
            ],
        };
        let row = |sha: &str| StatusRow {
            name: "UE4SS".into(),
            sha256: sha.into(),
            state: LoadState::Loaded,
            detail: String::new(),
        };
        assert_eq!(
            installed_hint(Some(&sha), &file, Some(&published), None),
            "Installed on UE4SS"
        );
        assert!(
            installed_hint(Some(&sha), &file, Some(&published), Some(&[row(&runtime)]))
                .starts_with("Installed on UE4SS. Last game start: UE4SS ")
        );
        // A result for another runtime build is not shown for this one.
        assert_eq!(
            installed_hint(
                Some(&sha),
                &file,
                Some(&published),
                Some(&[row(&"c".repeat(64))])
            ),
            "Installed on UE4SS"
        );
        assert_eq!(
            installed_hint(Some(&"d".repeat(64)), &file, Some(&published), None),
            "Older version installed on UE4SS"
        );
    }

    #[test]
    fn the_library_trust_follows_the_reviewed_tree_hash() {
        let ok = BTreeMap::from([(LIBRARY_TRUST_KEY.to_owned(), T.to_owned())]);
        assert_eq!(library_trust(T, &ok), LibraryTrust::Trusted);
        assert_eq!(library_trust(&"2".repeat(64), &ok), LibraryTrust::Changed);
        assert_eq!(library_trust(T, &BTreeMap::new()), LibraryTrust::Untrusted);
    }
}
