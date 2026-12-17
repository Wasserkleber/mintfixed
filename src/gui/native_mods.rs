//! The Native Mods tab: native (DLL) mods of the active profile, kept apart from PAK mods and
//! Bitfix. Adding, enabling, removing, trusting and revoking DLLs, their hashes and what the
//! loader did with them at the last game start all live here, under a session-dismissible risk
//! warning. See docs/native_mods.md.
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

mod ue4ss_library;

pub(in crate::gui) const REDIRECT_HINT: &str =
    "Native DLL mods cannot be added here. Open the DLLs tab in the navigation header.";

const BUSY_HINT: &str = "Wait for the running installation or cache update to finish.";

#[derive(Default)]
pub(in crate::gui) struct NativeModsUi {
    // UI session state only: reset by Default on every application launch.
    warning_dismissed: bool,
    review: Option<Review>,
    /// Newly added untrusted DLLs whose review opens next, one after another.
    queue: VecDeque<String>,
    pending_install: Option<PendingInstall>,
    /// DLLs whose review already opened on its own this session.
    prompted: HashSet<String>,
    seen_revision: Option<u64>,
    input: String,
    search: String,
    library: ue4ss_library::LibraryUi,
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

/// Receipt for exactly the ordered DLL rows shown in the confirmation. Ordinary
/// PAK mods and Bitfix scripts are intentionally excluded. Hash fresh file
/// contents, not the page's display cache; this receipt is not a trust grant.
fn native_confirmation_key(
    pak: &Path,
    natives: &[(String, Trust, Option<String>)],
) -> Option<String> {
    use sha2::{Digest, Sha256};
    let rows: Vec<_> = natives
        .iter()
        .map(|(path, trust, sha)| {
            let state = match trust {
                Trust::Trusted => "trusted",
                Trust::Untrusted => "untrusted",
                Trust::Changed => "changed",
                Trust::Unreadable => "unreadable",
                Trust::Hashing => "hashing",
            };
            (path, state, sha)
        })
        .collect();
    let encoded = serde_json::to_vec(&("mintfixed-dll-confirmation-v1", pak, rows)).ok()?;
    Some(hex::encode(Sha256::digest(encoded)))
}

fn confirmed_native_files(natives: &[(String, Trust, Option<String>)]) -> Approved {
    natives
        .iter()
        .filter(|(_, trust, _)| *trust == Trust::Trusted)
        .filter_map(|(path, _, sha)| Some((path.clone(), sha.as_ref()?.clone())))
        .collect()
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

/// A DLL's hash for display and whether it is a UE4SS mod (by its exports).
#[derive(Clone)]
struct Hashed {
    sha: String,
    ue4ss: bool,
}

/// `Err(())` while a worker thread computes it; `Ok(None)` for a missing or unreadable file.
type DisplaySha = Result<Option<Hashed>, ()>;

/// SHA-256 of a DLL for the page, never for authorization (the page asks every frame). Keyed by
/// size and mtime; a new stamp is hashed on a worker thread, so a frame never reads a file.
fn display_sha(ctx: &egui::Context, path: &str) -> DisplaySha {
    type Stamp = (SystemTime, u64);
    type Cache = HashMap<String, (Stamp, Option<Option<Hashed>>)>;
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
        // Native DLLs are small: one read gives the hash and the export check. Display only.
        let sha = std::fs::read(&path).ok().map(|bytes| {
            use sha2::{Digest, Sha256};
            Hashed {
                sha: hex::encode(Sha256::digest(&bytes)),
                ue4ss: crate::native_mods::ue4ss::is_ue4ss_mod(&bytes),
            }
        });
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

/// For display only: the hash may come from the size/mtime cache. The flag: a UE4SS mod.
fn trust_of(
    ctx: &egui::Context,
    trusted: &BTreeMap<String, String>,
    path: &str,
) -> (Trust, Option<String>, bool) {
    match display_sha(ctx, path) {
        Ok(h) => {
            let sha = h.as_ref().map(|h| h.sha.clone());
            let ue4ss = h.is_some_and(|h| h.ue4ss);
            (trust_with(trusted, path, sha.as_deref()), sha, ue4ss)
        }
        Err(()) => (Trust::Hashing, None, false),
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
// Draw at the final physical pixel size, like the Bitfix list glyphs.
fn native_warning_icon(ui: &mut Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let scale = ui.ctx().pixels_per_point();
    let physical_width = (1.25 * scale).round().max(1.0);
    // Odd-width strokes are centered on half-pixels, even-width strokes on whole pixels.
    let offset = (physical_width % 2.0) * 0.5;
    let snap = |value: f32| ((value * scale - offset).round() + offset) / scale;
    let point = |x: f32, y: f32| egui::pos2(snap(rect.left() + x), snap(rect.top() + y));
    let stroke = egui::Stroke::new(physical_width / scale, color);
    let painter = ui.painter();
    painter.add(egui::Shape::line(
        vec![
            point(7.0, 2.5),
            point(9.0, 2.5),
            point(14.5, 12.5),
            point(13.5, 14.0),
            point(2.5, 14.0),
            point(1.5, 12.5),
            point(7.0, 2.5),
        ],
        stroke,
    ));
    painter.line_segment([point(8.0, 6.0), point(8.0, 9.0)], stroke);
    painter.circle_filled(point(8.0, 11.5), physical_width * 0.55 / scale, color);
}

fn warning(ui: &mut Ui, title: &str) {
    ui.colored_label(ui.visuals().warn_fg_color, title);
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
    /// Exports `start_mod` and `uninstall_mod`: runs on the UE4SS library.
    ue4ss: bool,
}

impl Row {
    fn effective(&self) -> bool {
        self.enabled && self.group.as_ref().is_none_or(|g| g.2)
    }
}

fn native_row_matches(row: &Row, filter: &str) -> bool {
    filter.is_empty()
        || row.path.to_lowercase().contains(filter)
        || row
            .group
            .as_ref()
            .is_some_and(|g| g.0.to_lowercase().contains(filter))
}

fn native_input_specs(input: &str) -> Result<Vec<ModSpecification>, &'static str> {
    input
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let path = line
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(line);
            let spec = ModSpecification::new(path.to_owned());
            if path.contains("://") || !is_native_spec(&spec) || !Path::new(path).is_absolute() {
                return Err(
                    "Enter absolute local .dll file paths, one per line. URLs are not supported.",
                );
            }
            Ok(spec)
        })
        .collect()
}

// Draw the DLL chip at list-icon size using Bitfix's pixel-aligned vector style.
#[derive(Clone)]
struct NativeDllDrag {
    id: String,
    press_origin: egui::Pos2,
    row_origin: egui::Pos2,
}

fn native_dll_drag_handle(ui: &mut Ui, id: &str, row_origin: egui::Pos2, enabled: bool) {
    // Same grip geometry as Drag::handle in the Mods list.
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(18.0, ui.spacing().interact_size.y),
        if enabled {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        },
    );
    let center = rect.center();
    let color = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    for offset in [-4.0, 0.0, 4.0] {
        ui.painter().hline(
            center.x - 5.0..=center.x + 5.0,
            center.y + offset,
            (1.5, color),
        );
    }
    if enabled {
        let response = response
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text("Drag to move");
        if response.drag_started()
            && let Some(press_origin) = ui.input(|i| i.pointer.press_origin())
        {
            response.dnd_set_drag_payload(NativeDllDrag {
                id: id.to_owned(),
                press_origin,
                row_origin,
            });
            ui.ctx().request_repaint();
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    } else {
        response
            .on_hover_text("Clear search and finish active operations to reorder standalone DLLs. Shared-group members retain their group order.");
    }
}

fn paint_native_dll_drag_row(
    ui: &mut Ui,
    id: &str,
    draw: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let Some(drag) =
        egui::DragAndDrop::payload::<NativeDllDrag>(ui.ctx()).filter(|drag| drag.id == id)
    else {
        return draw(ui);
    };
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return draw(ui);
    };
    // Match Mods: paint the moving row above the list, but leave its original hitbox in place.
    let layer = egui::LayerId::new(egui::Order::Tooltip, ui.id().with("moving-native-dll-row"));
    let painted = ui.scope_builder(egui::UiBuilder::new().layer_id(layer), |preview_ui| {
        preview_ui.set_clip_rect(egui::Rect::EVERYTHING);
        draw(preview_ui)
    });
    let current = painted.inner.rect.min;
    let delta = (pointer - drag.press_origin) + (drag.row_origin - current);
    ui.ctx()
        .transform_layer_shapes(layer, egui::emath::TSTransform::from_translation(delta));
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    painted.inner
}

fn native_dll_drop_slot(ui: &Ui, rect: egui::Rect, index: usize) -> Option<(usize, egui::Rect)> {
    let half_gap = ui.spacing().item_spacing.y * 0.5;
    let mut hit = rect;
    hit.min.y -= half_gap;
    hit.max.y += half_gap;
    if !ui.rect_contains_pointer(hit) {
        return None;
    }
    let pointer = ui.ctx().pointer_interact_pos()?;
    let after = pointer.y > rect.center().y;
    let y = if after { rect.bottom() } else { rect.top() };
    // Same rounded, inset insertion marker as the Mods list.
    let marker = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, y),
        egui::vec2((rect.width() - 16.0).max(0.0), 3.0),
    );
    Some((index + usize::from(after), marker))
}

fn native_dll_drag_auto_scroll(ui: &Ui) {
    if egui::DragAndDrop::payload::<NativeDllDrag>(ui.ctx()).is_none() {
        return;
    }
    let (pointer, down, dt) =
        ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down(), i.stable_dt));
    let view = ui.clip_rect();
    let Some(pointer) = pointer.filter(|p| view.contains(*p) && down) else {
        return;
    };
    if view.height() <= 0.0 {
        return;
    }
    // Same speed and edge band as the Mods list.
    let band = 80.0_f32.min(view.height() * 0.45);
    let top = ((view.top() + band - pointer.y) / band).clamp(0.0, 1.0);
    let bottom = ((pointer.y - (view.bottom() - band)) / band).clamp(0.0, 1.0);
    let delta = (top * top - bottom * bottom) * 2_400.0 * dt.clamp(0.0, 0.05);
    if delta != 0.0 {
        ui.scroll_with_delta(egui::vec2(0.0, delta));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}

// Reorder only the standalone DLL slots. PAKs and shared-group entries retain
// their exact positions; never mutate a shared group from this tab.
fn move_native_dll_slots<T>(items: &mut [T], slots: &[usize], from: usize, slot: usize) -> bool {
    if from >= slots.len()
        || slot > slots.len()
        || slots.iter().any(|&i| i >= items.len())
        || slots.windows(2).any(|p| p[0] >= p[1])
    {
        return false;
    }
    let destination = slot - usize::from(slot > from);
    if destination == from {
        return false;
    }
    if from < destination {
        for i in from..destination {
            items.swap(slots[i], slots[i + 1]);
        }
    } else {
        for i in (destination..from).rev() {
            items.swap(slots[i], slots[i + 1]);
        }
    }
    true
}

fn native_row_glyph(ui: &mut Ui, enabled: bool) {
    let (rect, badge) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let color = if enabled {
            if ui.visuals().dark_mode {
                egui::Color32::from_rgb(178, 155, 203)
            } else {
                egui::Color32::from_rgb(121, 89, 156)
            }
        } else {
            ui.visuals().weak_text_color()
        };
        let scale = ui.ctx().pixels_per_point();
        let physical_width = (1.25 * scale).round().max(1.0);
        let offset = (physical_width % 2.0) * 0.5;
        let snap = |value: f32| ((value * scale - offset).round() + offset) / scale;
        let point = |x: f32, y: f32| egui::pos2(snap(rect.left() + x), snap(rect.top() + y));
        let stroke = egui::Stroke::new(physical_width / scale, color);
        let painter = ui.painter();
        painter.rect_stroke(
            egui::Rect::from_min_max(point(4.0, 4.0), point(12.0, 12.0)),
            egui::CornerRadius::same(1),
            stroke,
            egui::StrokeKind::Middle,
        );
        for p in [6.25, 9.75] {
            painter.line_segment([point(p, 1.5), point(p, 4.0)], stroke);
            painter.line_segment([point(p, 12.0), point(p, 14.5)], stroke);
            painter.line_segment([point(1.5, p), point(4.0, p)], stroke);
            painter.line_segment([point(12.0, p), point(14.5, p)], stroke);
        }
    }
    badge.on_hover_text("Local native DLL");
}

fn native_status_color(ui: &Ui, state: mint_lib::native_manifest::LoadState) -> egui::Color32 {
    use mint_lib::native_manifest::LoadState;
    match state {
        LoadState::Loaded => ui.visuals().text_color(),
        LoadState::Pending => ui.visuals().weak_text_color(),
        LoadState::Mapping | LoadState::Initializing => ui.visuals().warn_fg_color,
        _ => ui.visuals().error_fg_color,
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
        if !self.state.config.native_mods_enabled {
            self.remember_native_confirmation(None);
            return Some(Approved::new());
        }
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
        let approved = confirmed_native_files(&natives);
        if approved.is_empty() {
            self.remember_native_confirmation(None);
            return Some(approved);
        }
        let key = native_confirmation_key(fsd_pak, &natives);
        if key.is_some() && key == self.state.config.native_mods_last_confirmation {
            // Still pass freshly verified path/hash pairs to the worker. Its exact-set
            // check and final live-trust validation remain mandatory.
            return Some(approved);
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
        if !self.state.config.native_mods_enabled {
            return;
        }
        self.native_mods_auto_review(ctx);
        if self.native_mods.review.is_none()
            && let Some(path) = self.native_mods.queue.pop_front()
        {
            self.open_native_review(path);
        }
        self.show_native_review(ctx);
        self.poll_ue4ss_download(ctx);
        self.show_ue4ss_library_review(ctx);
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
            // Compact DLL review; the exact file identity is still available in Details.
            ui.set_max_width(440.0);
            ui.heading("Review DLL");
            ui.label(RichText::new(file_name(&review.path)).color(widget_style::heading_color(ui.visuals())))
                .on_hover_text(&review.path);
            ui.horizontal(|ui| {
                let color = ui.visuals().warn_fg_color;
                native_warning_icon(ui, color);
                ui.label(RichText::new("DLLs run with your full user rights").strong().color(color));
            });
            ui.label("DLLs can steal credentials, delete files or install malware. Mintfixed does not vet them.");
            if let Err(e) = &review.sha {
                ui.colored_label(ui.visuals().error_fg_color, "File missing or unreadable")
                    .on_hover_text(e);
            } else if has_trust && !trusted {
                ui.colored_label(ui.visuals().warn_fg_color, "File changed since it was trusted.");
            }
            ui.collapsing("File details", |ui| {
                ui.label(&review.path);
                if let Ok(sha) = &review.sha {
                    ui.monospace(format!("SHA-256: {sha}"));
                }
                ui.weak("Changing the file requires a new review.");
            });
            if queued > 0 {
                ui.weak(format!("{queued} more DLL(s) to review"));
            }
            ui.separator();
            if trusted {
                ui.label(RichText::new("Trusted").color(ui.visuals().warn_fg_color));
            } else {
                ui.checkbox(&mut review.ack, "I trust this DLL and accept the risks.");
            }
            ui.horizontal(|ui| {
                if trusted {
                    close = ui.add(mint_text_button("Close")).clicked();
                } else {
                    trust = ui.add_enabled(
                        review.ack && review.sha.is_ok() && !busy,
                        mint_text_button(RichText::new("Trust DLL").color(ui.visuals().warn_fg_color)),
                    )
                    .on_disabled_hover_text(if busy { BUSY_HINT } else { "A readable DLL and explicit consent are required." })
                    .clicked();
                }
                let label = if has_trust { "Revoke trust" } else { "Cancel" };
                revoke = ui.add_enabled(!(busy && has_trust), mint_text_button(label))
                    .on_hover_text(if has_trust { "Withdraw permission for this DLL to load again." } else { "Leave this DLL untrusted." })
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
                format!("Trusted {name}"),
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
                format!("Revoked trust for {name}"),
            );
        }
    }

    /// Save a receipt only for a selection the user explicitly confirmed.
    /// A failed save must not create a durable or in-memory remembered approval.
    fn remember_native_confirmation(&mut self, key: Option<String>) {
        if self.state.config.native_mods_last_confirmation == key {
            return;
        }
        let previous = std::mem::replace(&mut self.state.config.native_mods_last_confirmation, key);
        if let Err(error) = self.state.config.save() {
            self.state.config.native_mods_last_confirmation = previous;
            tracing::warn!("Could not save DLL confirmation receipt: {error}");
        }
    }

    fn show_native_install_confirmation(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.native_mods.pending_install.as_ref() else {
            return;
        };
        let natives = &pending.natives;
        let (mut go, mut cancel) = (false, false);
        // Keep the approval actions outside the scrolling content, even with many DLLs.
        // Tight bottom margin for the DLL confirmation only.
        let mut confirmation_frame = egui::Frame::popup(&ctx.style());
        confirmation_frame.inner_margin.top = 4;
        confirmation_frame.inner_margin.bottom = 2;
        egui::Modal::new(egui::Id::new("mint-native-install-confirmation"))
            .frame(confirmation_frame)
            .show(ctx, |ui| {
                let screen = ctx.screen_rect();
                let width = (screen.width() - 48.0).clamp(120.0, 500.0);
                ui.set_width(width);
                ui.set_max_width(width);
                // Compact inline confirmation heading.
                let count = natives
                    .iter()
                    .filter(|(_, trust, _)| *trust == Trust::Trusted)
                    .count();
                let height = ui.text_style_height(&egui::TextStyle::Heading);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), height),
                    egui::Layout::left_to_right(Align::Max),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.heading("Install DLL mods");
                        ui.weak(format!(
                            "{count} trusted | {} skipped",
                            natives.len() - count
                        ));
                    },
                );
                ui.add(egui::Separator::default().spacing(2.0));
                // Confirmation uses the short warning heading only.
                warning(
                    ui,
                    "Only trusted DLLs will run with your full user rights after installation",
                );
                ui.add_space(4.0);

                // Budget for the header, warning, explanatory text and fixed footer.
                let body_height = (screen.height() - 195.0).clamp(28.0, 300.0);
                egui::ScrollArea::vertical()
                    .id_salt("mintfixed_dll_confirmation_compact_v2")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (index, (path, trust, sha)) in natives.iter().enumerate() {
                            let approved = *trust == Trust::Trusted;
                            let detail = format!(
                                "{}\nSHA-256: {}",
                                path,
                                sha.as_deref().unwrap_or("Unavailable")
                            );
                            mod_list_style::row_frame(ui, index, false, None, false, false).show(
                                ui,
                                |ui| {
                                    // A bare with_layout can consume the scroll viewport's remaining height.
                                    // Bound the row before using the right-to-left layout.
                                    let height = ui.spacing().interact_size.y;
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(ui.available_width(), height),
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let status_color = if approved {
                                                ui.visuals().warn_fg_color
                                            } else {
                                                ui.visuals().weak_text_color()
                                            };
                                            ui.label(
                                                RichText::new(if approved {
                                                    "Trusted"
                                                } else {
                                                    "Skipped"
                                                })
                                                .color(status_color)
                                                .small(),
                                            )
                                            .on_hover_text(&detail);
                                            let color = if approved {
                                                widget_style::heading_color(ui.visuals())
                                            } else {
                                                ui.visuals().weak_text_color()
                                            };
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(ui.available_width().max(0.0), height),
                                                egui::Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(file_name(path))
                                                                .color(color),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(&detail);
                                                },
                                            );
                                        },
                                    );
                                },
                            );
                        }
                    });
                // Compact confirmation footer.
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Separator::default().spacing(2.0));
                let height = ui.spacing().interact_size.y;
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), height),
                    egui::Layout::right_to_left(Align::Center),
                    |ui| {
                        go = ui
                            .add(mint_text_button(
                                RichText::new("Install mods and DLLs")
                                    .color(ui.visuals().warn_fg_color),
                            ))
                            .clicked();
                        cancel = ui.add(mint_text_button("Cancel")).clicked();
                    },
                );
            });
        if go {
            let pending = self.native_mods.pending_install.take().unwrap();
            let approved = confirmed_native_files(&pending.natives);
            self.remember_native_confirmation(native_confirmation_key(
                &pending.pak,
                &pending.natives,
            ));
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
                "Could not save DLL trust: {e}"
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
        let change_succeeded = pruned.is_ok() && not_saved.is_none();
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
            (Ok(_), None) => LastAction::success(done),
        });
        if change_succeeded {
            if let Some(pak) = self.state.config.drg_pak_path.as_deref() {
                crate::state::installation_history::record_dll_history(
                    &self.state,
                    pak,
                    self.state.config.native_mods_enabled,
                );
                self.installation_history
                    .refresh_if_open(&self.state.dirs.data_dir);
            }
            self.install_state
                .installation_tracker
                .recheck_preserving_record();
        } else {
            self.install_state
                .installation_tracker
                .invalidate(&self.state);
        }
    }

    fn native_rows(&self, ctx: &egui::Context) -> Vec<Row> {
        let data = &self.state.mod_data;
        let trusted = &self.state.config.native_mods_trusted;
        let mut rows = Vec::new();
        let mut push =
            |mc: &crate::state::ModConfig, enabled: bool, group: Option<(String, String, bool)>| {
                if is_native_spec(&mc.spec) {
                    let (trust, sha, ue4ss) = trust_of(ctx, trusted, &mc.spec.url);
                    rows.push(Row {
                        id: mc.id.clone(),
                        path: mc.spec.url.clone(),
                        enabled,
                        group,
                        trust,
                        sha,
                        ue4ss,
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

    /// Global switch; profile entries and per-file trust survive disabling.
    pub(in crate::gui) fn native_mods_enable_control(&mut self, ui: &mut Ui) {
        let mut enabled = self.state.config.native_mods_enabled;
        let busy = self.install_operation_busy() || self.diagnostics_busy();
        let changed = ui.add_enabled_ui(!busy, |ui| {
            ui.add(toggle_switch(&mut enabled))
                .on_hover_text("Enable native DLL mods globally. Enabling applies on the next Install. Disabling withdraws loader authorization immediately for future game launches. Close DRG first: already running native code cannot be stopped.")
                .changed()
        }).inner;
        if changed {
            self.set_native_mods_enabled(enabled);
        }
        let enabled = self.state.config.native_mods_enabled;
        let color = if enabled {
            ui.visuals().text_color()
        } else {
            widget_style::secondary_text_color(ui.visuals())
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ["Enabled", "Disabled"]
            .into_iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(label.to_owned(), font.clone(), color)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
            .ceil();
        ui.add_sized(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Label::new(
                RichText::new(if enabled { "Enabled" } else { "Disabled" }).color(color),
            )
            .halign(Align::Max),
        );
    }

    fn set_native_mods_enabled(&mut self, enabled: bool) {
        if self.install_operation_busy() || self.diagnostics_busy() {
            return;
        }
        let previous = self.state.config.native_mods_enabled;
        if previous == enabled {
            return;
        }
        // Withdraw before saving off: a failed withdrawal must not be reported as disabled.
        // Do not remove trust, profile entries, or persistent DLL data.
        if !enabled {
            let result = crate::native_mods::with_live_trust(|_| -> Result<(), String> {
                if let Some(pak) = self.state.config.drg_pak_path.as_ref() {
                    let installation =
                        mint_lib::DRGInstallation::from_pak_path(pak).map_err(|e| e.to_string())?;
                    crate::native_mods::disable(&installation).map_err(|e| e.to_string())?;
                }
                crate::native_mods::withdraw_all(&self.state.dirs.data_dir)
                    .map_err(|e| e.to_string())?;
                Ok(())
            });
            if let Err(error) = result {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not fully disable DLL Mods: {error}. Close DRG and retry. Some authorization may already have been withdrawn."
                )));
                self.install_state
                    .installation_tracker
                    .invalidate(&self.state);
                return;
            }
        }
        let previous_confirmation = self.state.config.native_mods_last_confirmation.clone();
        self.state.config.native_mods_enabled = enabled;
        if !enabled {
            self.state.config.native_mods_last_confirmation = None;
        }
        if let Err(error) = self.state.config.save() {
            self.state.config.native_mods_enabled = previous;
            self.state.config.native_mods_last_confirmation = previous_confirmation;
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save DLL Mods setting: {error}. Previously withdrawn authorization is not restored; run Install again if needed."
            )));
            self.install_state
                .installation_tracker
                .invalidate(&self.state);
            return;
        }
        if let Some(pak) = self.state.config.drg_pak_path.as_deref() {
            crate::state::installation_history::record_dll_history(&self.state, pak, enabled);
            self.installation_history
                .refresh_if_open(&self.state.dirs.data_dir);
        }
        self.native_mods.review = None;
        self.native_mods.pending_install = None;
        self.native_mods.queue.clear();
        self.native_mods.prompted.clear();
        self.native_mods.seen_revision = None;
        self.install_state
            .installation_tracker
            .recheck_preserving_record();
        self.status_state.last_action = Some(LastAction::success(if enabled {
            "DLL Mods enabled. Reinstall to apply.".into()
        } else {
            "DLL Mods disabled for future launches".into()
        }));
    }

    pub(in crate::gui) fn frame_native_mods_page(&mut self, ctx: &egui::Context) {
        let busy = self.diagnostics_busy();
        let trust_busy = self.install_operation_busy();
        let rows = if self.state.config.native_mods_enabled {
            self.native_rows(ctx)
        } else {
            Vec::new()
        };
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
        let ue4ss_published = installation
            .as_ref()
            .and_then(|i| crate::native_mods::published_ue4ss(i, &data_dir));
        let library = self.ue4ss_library_view();
        let library_hint = ue4ss_library::mod_hint(
            &library,
            &self.state.config.native_mods_trusted,
            self.state.config.ue4ss_library_mode,
        );
        let ue4ss_mods = rows.iter().filter(|r| r.ue4ss && r.effective()).count();
        let mut library_action = None;
        let elsewhere = installation
            .as_ref()
            .is_some_and(|i| crate::native_mods::points_elsewhere(i, &data_dir));
        let mut browse = false;
        let mut submit = false;
        let mut revoke_all = false;
        let mut review = None;
        let mut toggle = None;
        let mut remove = None;
        let mut move_request = None;
        let drag_profile = self
            .state
            .mod_data
            .profiles
            .get(&self.state.mod_data.active_profile)
            .map(|p| p.id.clone())
            .unwrap_or_default();
        let standalone: Vec<&Row> = rows.iter().filter(|row| row.group.is_none()).collect();
        let drag_key = |id: &str| format!("{:?}/{:?}", drag_profile, id);
        Self::navigation_page_panel(ctx).show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            // Same header proportions and tint as Bitfix and Crash Reporter.
            let fill = widget_style::blend(ui.visuals().panel_fill, ui.visuals().text_color(), 10);
            egui::Frame::new()
                .fill(fill)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let height = ui.text_style_height(&egui::TextStyle::Heading)
                        .max(ui.spacing().interact_size.y)
                        .max(22.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), height),
                        egui::Layout::right_to_left(Align::Center),
                        |ui| {
                            self.native_mods_enable_control(ui);
                            ui.add_space(8.0);
                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                let color = widget_style::heading_color(ui.visuals());
                                ui.add(egui::Image::new(egui::include_image!("../../assets/icons/native_mods.svg"))
                                    .fit_to_exact_size(egui::vec2(18.0, 18.0)).tint(color));
                                // Align title and description at their lower edge, as on Bitfix.
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), height),
                                    egui::Layout::left_to_right(Align::Max),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.heading(RichText::new("DLL Mods").color(color));
                                        let description = format!("Native code extensions for {}.", self.state.mod_data.active_profile);
                                        ui.add(egui::Label::new(RichText::new(&description)
                                            .color(widget_style::secondary_text_color(ui.visuals()))).truncate())
                                            .on_hover_text(description);
                                    },
                                );
                            });
                        },
                    );
                });
            ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
            // Session-only dismissal; trust and installation dialogs still show the full risk.
            if !self.native_mods.warning_dismissed {
                let warn_color = ui.visuals().warn_fg_color;
                egui::Frame::new()
                    .fill(widget_style::blend(ui.visuals().panel_fill, warn_color, 7))
                    .stroke(egui::Stroke::new(
                        1.0,
                        widget_style::blend(ui.visuals().panel_fill, warn_color, 65),
                    ))
                    .corner_radius(4_u8)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.scope(|ui| {
                                    // Dismiss uses the warning palette instead of the default grey button.
                                    let panel = ui.visuals().panel_fill;
                                    let widgets = &mut ui.visuals_mut().widgets;
                                    widgets.inactive.weak_bg_fill = widget_style::blend(panel, warn_color, 7);
                                    widgets.inactive.bg_stroke = egui::Stroke::new(1.0, widget_style::blend(panel, warn_color, 45));
                                    widgets.hovered.weak_bg_fill = widget_style::blend(panel, warn_color, 18);
                                    widgets.hovered.bg_stroke = egui::Stroke::new(1.0, warn_color);
                                    widgets.active.weak_bg_fill = widget_style::blend(panel, warn_color, 28);
                                    widgets.active.bg_stroke = egui::Stroke::new(1.0, warn_color);
                                    ui.add(egui::Button::new(RichText::new("Dismiss").color(warn_color)))
                                }).inner
                                    .on_hover_text("Hide this warning until Mintfixed restarts")
                                    .clicked()
                                {
                                    self.native_mods.warning_dismissed = true;
                                    ui.ctx().request_repaint();
                                }
                                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                    native_warning_icon(ui, warn_color);
                                    ui.add(egui::Label::new(RichText::new("DLL mods run with your full user rights")
                                        .strong().color(warn_color)).truncate());
                                });
                            });
                        });
                        ui.label("DLLs can steal credentials, delete files or install malware. Only load DLLs you trust.");
                    });
            }
            if !self.state.config.native_mods_enabled {
                return;
            }
            // Match the Mods/Bitfix import panel: flexible text input, browse and search.
            egui::Frame::new()
                .fill(fill)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            browse = ui.add(mint_text_button("Browse .dll files"))
                                .on_hover_text("Select local DLLs. Each must still be reviewed and trusted individually.")
                                .clicked();
                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                let input_id = ui.make_persistent_id("native_dll_import_input");
                                let enter = ui.is_enabled()
                                    && ui.memory(|memory| memory.has_focus(input_id))
                                    && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                                ui.add(egui::TextEdit::multiline(&mut self.native_mods.input)
                                    .id(input_id)
                                    .hint_text("Add local .dll paths...")
                                    .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
                                    .desired_rows(1)
                                    .desired_width(ui.available_width()))
                                    .on_hover_text("Enter to add; Shift+Enter for another line. One local DLL path per line. URLs are not supported.");
                                if enter && !self.native_mods.input.trim().is_empty() {
                                    ui.memory_mut(|memory| memory.surrender_focus(input_id));
                                    submit = true;
                                }
                            });
                        });
                        });
                    }).response.on_disabled_hover_text(BUSY_HINT);
                    ui.horizontal(|ui| {
                        revoke_all = ui.add_enabled(
                            !trust_busy && !self.state.config.native_mods_trusted.is_empty(),
                            mint_text_button("Revoke all trust"),
                        )
                        .on_hover_text("Revoke trust for every DLL in every profile, and for the UE4SS library, and withdraw their installation authorization.")
                        .on_disabled_hover_text(if trust_busy { BUSY_HINT } else { "No trusted DLLs" })
                        .clicked();
                        ui.add_space(12.0);
                        let search = &mut self.native_mods.search;
                        let filter = search.to_lowercase();
                        let show_clear = !search.is_empty();
                        let any_matches = filter.is_empty() || rows.iter().any(|row| native_row_matches(row, &filter));
                        let (response, clear_clicked) = crate::gui::search_field::show(ui, search, any_matches, show_clear);
                        if clear_clicked {
                            search.clear();
                            response.request_focus();
                        }
                    });
                });
            library_action = self.ue4ss_library_section(ui, &library, ue4ss_mods, fill);
            if elsewhere {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "The game's native mods were installed from another application data folder. Install from here to replace them.",
                );
            }
            let filter = self.native_mods.search.to_lowercase();
            let can_reorder = !busy && ui.is_enabled() && filter.is_empty() && standalone.len() > 1;
            if let Some(drag) = egui::DragAndDrop::payload::<NativeDllDrag>(ctx)
                && (!can_reorder || !standalone.iter().any(|row| drag_key(&row.id) == drag.id))
            {
                egui::DragAndDrop::clear_payload(ctx);
            }
            mod_list_style::show_mod_list_scroll(
                ui,
                egui::ScrollArea::vertical().id_salt("mintfixed_native_mods_page"),
                |ui| {
                    let mut visible = 0;
                    let mut target = None;
                    for row in &rows {
                        if !native_row_matches(row, &filter) {
                            continue;
                        }
                        let entry = installed.iter().find(|e| e.source == row.path);
                        let ue4ss_entry = ue4ss_published.as_ref().and_then(|m| {
                            m.files.iter().find(|f| {
                                f.kind == mint_lib::ue4ss_manifest::Kind::Mod && f.source == row.path
                            })
                        });
                        let frame = mod_list_style::row_frame(ui, visible, false, None, false, false);
                        visible += 1;
                        let key = drag_key(&row.id);
                        let row_response = ui.push_id((&row.id, row.group.as_ref().map(|g| &g.1)), |ui| {
                            paint_native_dll_drag_row(ui, &key, |ui| {
                                let row_origin = ui.next_widget_position();
                                mod_list_style::show_removal_hover_row(ui, frame, |ui, removal_hover| {
                                ui.set_min_width(ui.available_width());
                                // Bitfix-style compact DLL row: remove, enable, copy, glyph, name.
                                let (trust_text, trust_color, trust_hint) = match row.trust {
                                    Trust::Trusted => ("Trusted", ui.visuals().warn_fg_color, "You have approved this DLL. This does not guarantee its safety."),
                                    Trust::Untrusted => ("Not trusted", ui.visuals().weak_text_color(), "This DLL cannot be installed until you trust it."),
                                    Trust::Changed => ("Changed", ui.visuals().error_fg_color, "The DLL changed since you trusted it. Review it again."),
                                    Trust::Unreadable => ("Unreadable", ui.visuals().error_fg_color, "The original file is missing or unreadable."),
                                    Trust::Hashing => ("Hashing...", ui.visuals().weak_text_color(), "Calculating the source file hash."),
                                };
                                let outcome = entry.and_then(|e| {
                                    status.as_ref().and_then(|(_, rows)| crate::native_mods::status_for(rows, e))
                                });
                                // Compact trust tooltip; hashes remain in the Review dialog.
                                let load_hint = match (entry, ue4ss_entry) {
                                    (None, Some(f)) => ue4ss_library::installed_hint(
                                        row.sha.as_deref(),
                                        f,
                                        ue4ss_published.as_ref(),
                                        status.as_ref().map(|(_, rows)| rows.as_slice()),
                                    ),
                                    (None, None) if row.ue4ss => match library_hint {
                                        Some(why) => format!("Not installed: {why}"),
                                        None => "Not installed: runs on the UE4SS library after the next Install".to_owned(),
                                    },
                                    (None, None) => "Not installed".to_owned(),
                                    (Some(e), _) => {
                                        let current = row.sha.as_deref() == Some(e.sha256.as_str());
                                        let present = installation.as_ref().is_some_and(|i| crate::native_mods::copy_present(i, &data_dir, e));
                                        if !present {
                                            "Installed copy missing".to_owned()
                                        } else if !current {
                                            "Older version installed".to_owned()
                                        } else {
                                            outcome.map(|r| format!("Last game start: {}", r.state.describe()))
                                                .unwrap_or_else(|| "Installed".to_owned())
                                        }
                                    }
                                };
                                let detail = format!("{trust_hint}\n{load_hint}");
                                ui.horizontal(|ui| {
                                    // Reserve the security actions before allocating the filename.
                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        if ui.add_enabled(row.trust != Trust::Hashing, mint_text_button("Review"))
                                            .on_hover_text("Review the DLL's exact hash and manage its trust")
                                            .clicked() {
                                            review = Some(row.path.clone());
                                        }
                                        ui.label(RichText::new(trust_text).color(trust_color))
                                            .on_hover_text(&detail);
                                        if row.ue4ss {
                                            ui.label(RichText::new("UE4SS").small().color(widget_style::secondary_text_color(ui.visuals())))
                                                .on_hover_text("A UE4SS mod: it runs on the UE4SS library, which Mintfixed starts for it.");
                                        }
                                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                            native_dll_drag_handle(ui, &key, row_origin, can_reorder && row.group.is_none());
                                            let remove_hint = match &row.group {
                                                Some((group, ..)) => format!("Remove from shared group {group}: from EVERY profile that uses it (asks first)"),
                                                None => "Remove from this profile".to_owned(),
                                            };
                                            let response = ui.add_enabled_ui(!busy, |ui| {
                                                icon_buttons::delete_button(ui).on_hover_text_at_pointer(remove_hint)
                                            }).inner;
                                            removal_hover.record(&response);
                                            if response.clicked() {
                                                remove = Some((row.id.clone(), row.group.as_ref().map(|g| g.0.clone()), row.path.clone()));
                                            }
                                            let mut enabled = row.enabled;
                                            let toggle_hint = if row.group.is_some() {
                                                "Enable or disable this group member in this profile only"
                                            } else {
                                                "Enable or disable this DLL in this profile"
                                            };
                                            if ui.add_enabled_ui(!busy, |ui| {
                                                ui.add(toggle_switch(&mut enabled)).on_hover_text(toggle_hint).changed()
                                            }).inner {
                                                toggle = Some((row.id.clone(), row.group.as_ref().map(|g| g.1.clone()), enabled));
                                            }
                                            if icon_buttons::copy_url_button(ui, None)
                                                .on_hover_text_at_pointer("Copy file path").clicked() {
                                                ui.ctx().copy_text(row.path.clone());
                                                LastAction::queue_success(ui.ctx(), "File path copied to clipboard".into());
                                            }
                                            native_row_glyph(ui, row.effective());
                                            ui.scope(|ui| {
                                                if !row.effective() {
                                                    let visuals = ui.visuals_mut();
                                                    visuals.hyperlink_color = visuals.text_color();
                                                }
                                                let name = file_name(&row.path);
                                                // The existing shared highlighter uses byte offsets;
                                                // only feed it ASCII matches, never unsafe Unicode slices.
                                                let needle = if name.is_ascii() && filter.is_ascii() { filter.as_str() } else { "" };
                                                let mut job = searchable_text(name, needle, TextFormat {
                                                    color: ui.visuals().hyperlink_color,
                                                    ..Default::default()
                                                }).job;
                                                if let Some((group, _, group_on)) = &row.group {
                                                    let group_color = if *group_on {
                                                        let tint = self.state.mod_data.groups.get(group).and_then(|g| g.tint_color.as_deref());
                                                        mod_list_style::group_header_text_color(ui, tint).unwrap_or_else(|| ui.visuals().weak_text_color())
                                                    } else {
                                                        ui.visuals().weak_text_color()
                                                    };
                                                    let label = if *group_on { format!("  [{group}]") } else { format!("  [{group} off]") };
                                                    job.append(&label, 0.0, TextFormat { color: group_color, ..Default::default() });
                                                }
                                                job.wrap.max_rows = 1;
                                                job.wrap.max_width = ui.available_width().max(0.0);
                                                // Same safe file-location action as Bitfix, never execute a DLL.
                                                let _ = Drag::select_name(ui, "", &row.id, job, &row.path, false);
                                            });
                                        });
                                    });
                                });
                            }).response
                            })
                        }).inner;
                        if can_reorder && target.is_none() && row.group.is_none()
                            && egui::DragAndDrop::payload::<NativeDllDrag>(ui.ctx()).is_some()
                            && let Some(index) = standalone.iter().position(|r| r.id == row.id)
                        {
                            target = native_dll_drop_slot(ui, row_response.rect, index);
                        }
                    }
                    if let Some((slot, marker)) = target
                        && let Some(drag) = egui::DragAndDrop::payload::<NativeDllDrag>(ui.ctx())
                    {
                        ui.painter().rect_filled(marker, egui::CornerRadius::same(2), ui.visuals().selection.stroke.color);
                        if ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
                            if let Some(row) = standalone.iter().find(|r| drag_key(&r.id) == drag.id) {
                                move_request = Some((row.id.clone(), slot));
                            }
                            egui::DragAndDrop::clear_payload(ui.ctx());
                        }
                    }
                    if can_reorder { native_dll_drag_auto_scroll(ui); }
                    if visible == 0 {
                        ui.weak(if filter.is_empty() { "No native DLL mods in this profile." } else { "No matching native mods." });
                    }
                    if let Some((session, rows)) = &status {
                        ui.add_space(8.0);
                        let ago = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|now| (now.as_millis().saturating_sub(session.started_unix_ms) / 60_000) as u64)
                            .unwrap_or(0);
                        let incomplete = rows.iter().any(|r| r.state.in_progress());
                        let heading = format!("Last game start ({ago} min ago) - {} DLLs", rows.len());
                        egui::CollapsingHeader::new(RichText::new(heading).color(if incomplete { ui.visuals().warn_fg_color } else { widget_style::heading_color(ui.visuals()) }))
                            .id_salt("native_loader_history")
                            .default_open(incomplete)
                            .show(ui, |ui| {
                                if rows.is_empty() {
                                    ui.weak("No native DLL was authorized.");
                                }
                                if incomplete {
                                    ui.colored_label(ui.visuals().warn_fg_color, "A loader step did not finish: the game may still be starting, or it crashed, hung or was closed.");
                                }
                                for (index, r) in rows.iter().enumerate() {
                                    mod_list_style::row_frame(ui, index, false, None, false, false).show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(RichText::new(r.state.describe()).color(native_status_color(ui, r.state)))
                                                .on_hover_text(status_hover(r));
                                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                                ui.add(egui::Label::new(r.name.as_str()).truncate()).on_hover_text(status_hover(r));
                                            });
                                        });
                                        });
                                    });
                                }
                            });
                    }
                },
            );
        });
        if browse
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
        if submit {
            match native_input_specs(&self.native_mods.input) {
                Ok(specs) if !specs.is_empty() => {
                    // The resolver and the existing per-DLL review queue remain authoritative.
                    if self.resolve_state.resolve_mod_rid.is_none() {
                        message::ResolveMods::send_native(self, ctx, specs);
                        if self.resolve_state.resolve_mod_rid.is_some() {
                            self.native_mods.input.clear();
                        }
                    } else {
                        self.status_state.last_action = Some(LastAction::failure(
                            "An addition is already running.".into(),
                        ));
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    self.status_state.last_action = Some(LastAction::failure(error.into()))
                }
            }
        }
        if revoke_all {
            let count = self
                .state
                .config
                .native_mods_trusted
                .keys()
                .filter(|k| k.as_str() != mint_lib::ue4ss_manifest::LIBRARY_TRUST_KEY)
                .count();
            let label = if count == 1 { "DLL" } else { "DLLs" };
            self.change_native_trust(
                BTreeMap::clear,
                false,
                format!("Revoked trust for {count} {label}"),
            );
        }
        if let Some(path) = review {
            self.open_native_review(path);
        }
        if let Some(action) = library_action {
            self.apply_ue4ss_library_action(action);
        }
        // Resolve against live profile IDs only after rendering; do not combine with removal.
        if remove.is_none()
            && toggle.is_none()
            && let Some((id, slot)) = move_request
        {
            self.native_move_individual(&id, slot);
        }
        if let Some((id, group_entry, enabled)) = toggle {
            self.native_set_enabled(&id, group_entry.as_deref(), enabled);
        }
        if let Some((id, group, path)) = remove {
            self.native_remove(id, group, &path);
        }
    }

    fn native_move_individual(&mut self, id: &str, slot: usize) {
        let active = self.state.mod_data.active_profile.clone();
        let moved = {
            let data = self.state.mod_data.deref_mut().deref_mut();
            let Some(profile) = data.profiles.get_mut(&active) else {
                return;
            };
            let slots: Vec<usize> = profile
                .mods
                .iter()
                .enumerate()
                .filter_map(|(i, item)| match item {
                    crate::state::ModOrGroup::Individual(mc) if is_native_spec(&mc.spec) => Some(i),
                    _ => None,
                })
                .collect();
            let Some(from) = slots.iter().position(|&i| {
                matches!(&profile.mods[i], crate::state::ModOrGroup::Individual(mc) if mc.id == id)
            }) else {
                return;
            };
            move_native_dll_slots(&mut profile.mods, &slots, from, slot)
        };
        if moved {
            self.save_native_mod_data();
        }
    }

    /// A DLL's switch in the active profile. For a shared group's member that is this profile's
    /// member override, as on the Mods tab: never the group's own entry, which every profile shares.
    fn native_set_enabled(&mut self, id: &str, group_entry: Option<&str>, enabled: bool) {
        let mut changed_name = None;
        let active = self.state.mod_data.active_profile.clone();
        let data = self.state.mod_data.deref_mut().deref_mut();
        if let Some(profile) = data.profiles.get_mut(&active) {
            for item in &mut profile.mods {
                match item {
                    crate::state::ModOrGroup::Individual(mc)
                        if group_entry.is_none() && mc.id == id =>
                    {
                        if mc.enabled != enabled {
                            mc.enabled = enabled;
                            changed_name = Some(file_name(&mc.spec.url).to_owned());
                        }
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
                            && member_overrides.enabled(mc) != enabled
                        {
                            member_overrides.set(mc, enabled);
                            changed_name = Some(file_name(&mc.spec.url).to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(name) = changed_name
            && self.save_native_mod_data()
        {
            let action = if enabled { "Enabled" } else { "Disabled" };
            self.status_state.last_action = Some(LastAction::success(format!("{action} {name}")));
        }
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
                let mut removed = false;
                if let Some(profile) = self.state.mod_data.profiles.get_mut(&active) {
                    let before = profile.mods.len();
                    profile.mods.retain(
                        |item| !matches!(item, crate::state::ModOrGroup::Individual(mc) if mc.id == id),
                    );
                    removed = profile.mods.len() != before;
                }
                if removed && self.save_native_mod_data() {
                    self.status_state.last_action =
                        Some(LastAction::success(format!("Removed {}", file_name(path))));
                }
            }
        }
    }

    fn save_native_mod_data(&mut self) -> bool {
        if let Err(e) = self.state.mod_data.save() {
            self.status_state.last_action = Some(LastAction::failure(format!(
                "Could not save the profile: {e}"
            )));
            false
        } else {
            self.install_state
                .installation_tracker
                .recheck_preserving_record();
            true
        }
    }

    pub(in crate::gui) fn frame_native_mods_toolbar(&mut self, ctx: &egui::Context, pending: bool) {
        let mut install = false;
        let mut uninstall_requested = false;
        crate::gui::app::toolbar::show_bottom_toolbar(ctx, "mintfixed_native_mods_toolbar", |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let dlls_enabled = self.state.config.native_mods_enabled;
                    let can_install = !self.diagnostics_busy()
                        && !self.install_operation_busy()
                        && self.state.config.drg_pak_path.is_some();
                    let install_label = if dlls_enabled {
                        "Install mods and DLLs"
                    } else {
                        "Install mods"
                    };
                    let install_label = self.install_toolbar_label(pending, install_label);
                    let button = if pending {
                        mint_text_button(RichText::new(install_label).color(ui.visuals().warn_fg_color))
                            .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button(install_label)
                    };
                    let tooltip = if pending {
                        self.install_state.installation_tracker.tooltip()
                    } else if dlls_enabled {
                        "Install the active profile, including enabled, explicitly trusted DLL mods".to_owned()
                    } else {
                        "Install the active profile without DLL mods".to_owned()
                    };
                    install = ui.add_enabled(can_install, button).on_hover_text(tooltip).clicked();
                    let uninstall_label = if dlls_enabled {
                        "Uninstall mods and DLLs"
                    } else {
                        "Uninstall mods"
                    };
                    uninstall_requested = ui
                        .add_enabled(can_install, mint_text_button(uninstall_label))
                        .on_hover_text("Remove installed mods and deactivate native DLLs; keep saved profiles, DLL entries and trust records")
                        .clicked();
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    self.page_settings_button(ui);
                    self.frame_toolbar_status(ui, false);
                });
            });
        });
        if uninstall_requested {
            self.uninstall_active_mods();
        } else if install {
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
    fn native_import_accepts_only_absolute_local_dll_paths() {
        let root = std::env::temp_dir();
        let a = root.join("a.dll");
        let b = root.join("with spaces.DLL");
        let input = format!("{}\n\"{}\"\n", a.display(), b.display());
        let specs = native_input_specs(&input).unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(Path::new(&specs[0].url), a.as_path());
        assert_eq!(Path::new(&specs[1].url), b.as_path());
        assert!(native_input_specs("https://example.com/a.dll").is_err());
        assert!(native_input_specs("relative.dll").is_err());
        assert!(
            native_input_specs(&format!(
                "{}\n{}",
                a.display(),
                root.join("bad.pak").display()
            ))
            .is_err()
        );
        assert!(native_input_specs(" \n").unwrap().is_empty());
    }

    #[test]
    fn native_search_matches_paths_and_shared_groups() {
        let row = Row {
            id: "test".into(),
            path: "Example/SomeMod.dll".into(),
            enabled: true,
            group: Some(("Shared Utilities".into(), "group".into(), true)),
            trust: Trust::Untrusted,
            sha: None,
            ue4ss: false,
        };
        assert!(native_row_matches(&row, "somemod"));
        assert!(native_row_matches(&row, "shared utilities"));
        assert!(native_row_matches(&row, ""));
        assert!(!native_row_matches(&row, "missing"));
    }

    #[test]
    fn master_switch_preserves_profile_and_trust() {
        let (_dir, mut app) = app();
        shared(&mut app);
        app.state.config.drg_pak_path = None;
        app.state.config.native_mods_enabled = true;
        app.state
            .config
            .native_mods_trusted
            .insert("C:/m/own.dll".into(), "hash".into());
        let before = enabled_in(&app, "P");
        let trust = app.state.config.native_mods_trusted.clone();
        app.set_native_mods_enabled(false);
        assert!(!app.state.config.native_mods_enabled);
        assert_eq!(enabled_in(&app, "P"), before);
        assert_eq!(app.state.config.native_mods_trusted, trust);
        assert_eq!(
            app.native_mods_allow_install(&[], Path::new("unused")),
            Some(Approved::new())
        );
        app.set_native_mods_enabled(true);
        assert!(app.state.config.native_mods_enabled);
        assert_eq!(app.state.config.native_mods_trusted, trust);
    }

    #[test]
    fn dll_drag_reorders_only_eligible_slots() {
        let mut items = ["a.dll", "ordinary.pak", "b.dll", "shared group", "c.dll"];
        let slots = [0, 2, 4];
        assert!(move_native_dll_slots(&mut items, &slots, 0, 3));
        assert_eq!(
            items,
            ["b.dll", "ordinary.pak", "c.dll", "shared group", "a.dll"]
        );
        assert!(move_native_dll_slots(&mut items, &slots, 2, 0));
        assert_eq!(
            items,
            ["a.dll", "ordinary.pak", "b.dll", "shared group", "c.dll"]
        );
        assert!(!move_native_dll_slots(&mut items, &slots, 1, 2));
        assert!(!move_native_dll_slots(&mut items, &slots, 3, 0));
        assert!(!move_native_dll_slots(&mut items, &slots, 0, 4));
    }

    #[test]
    fn dll_drag_leaves_shared_groups_and_other_profiles_unchanged() {
        let (_dir, mut app) = app();
        shared(&mut app);
        app.state
            .mod_data
            .profiles
            .get_mut("P")
            .unwrap()
            .mods
            .push(ModOrGroup::Individual(dll("second")));
        app.native_move_individual("own", 2);
        let mods = &app.state.mod_data.profiles["P"].mods;
        assert!(matches!(&mods[0], ModOrGroup::Individual(mc) if mc.id == "second"));
        assert!(matches!(&mods[1], ModOrGroup::Group { group_name, .. } if group_name == "G"));
        assert!(matches!(&mods[2], ModOrGroup::Individual(mc) if mc.id == "own"));
        assert_eq!(enabled_in(&app, "Q"), vec!["g".to_owned()]);
        app.native_move_individual("g", 0);
        assert_eq!(enabled_in(&app, "Q"), vec!["g".to_owned()]);
    }

    #[test]
    fn native_confirmation_receipt_matches_exact_order_hash_trust_and_game() {
        let pak = Path::new("game.pak");
        let mut rows = vec![
            ("a.dll".to_owned(), Trust::Trusted, Some("a".to_owned())),
            ("b.dll".to_owned(), Trust::Trusted, Some("b".to_owned())),
        ];
        let key = native_confirmation_key(pak, &rows).unwrap();
        assert_eq!(
            native_confirmation_key(pak, &rows).as_deref(),
            Some(key.as_str())
        );
        assert_ne!(
            native_confirmation_key(Path::new("other.pak"), &rows).as_deref(),
            Some(key.as_str())
        );
        rows.swap(0, 1);
        assert_ne!(
            native_confirmation_key(pak, &rows).as_deref(),
            Some(key.as_str())
        );
        rows.swap(0, 1);
        rows[0].2 = Some("changed hash".to_owned());
        assert_ne!(
            native_confirmation_key(pak, &rows).as_deref(),
            Some(key.as_str())
        );
        rows[0].2 = Some("a".to_owned());
        rows[0].1 = Trust::Untrusted;
        assert_ne!(
            native_confirmation_key(pak, &rows).as_deref(),
            Some(key.as_str())
        );
        assert!(!confirmed_native_files(&rows).contains_key("a.dll"));
        rows[0].1 = Trust::Trusted;
        rows.pop();
        assert_ne!(
            native_confirmation_key(pak, &rows).as_deref(),
            Some(key.as_str())
        );
    }

    #[test]
    fn native_confirmation_reuses_only_an_explicit_matching_receipt() {
        let (dir, mut app) = app();
        app.state.config.native_mods_enabled = true;
        app.state.config.native_mods_last_confirmation = None;
        let dll = dir.path().join("test.dll");
        std::fs::write(&dll, b"test bytes").unwrap();
        let path = dll.to_string_lossy().into_owned();
        let sha = crate::native_mods::sha256_file(&dll).unwrap();
        app.state
            .config
            .native_mods_trusted
            .insert(path.clone(), sha.clone());
        let entry = crate::state::InstallEntry {
            spec: ModSpecification::new(path.clone()),
            location: "test".into(),
        };
        let pak = dir.path().join("game.pak");
        let entries = vec![entry];
        assert!(app.native_mods_allow_install(&entries, &pak).is_none());
        // Merely opening (or cancelling) a dialog never records consent.
        app.native_mods.pending_install = None;
        assert!(app.native_mods_allow_install(&entries, &pak).is_none());
        let pending = app.native_mods.pending_install.take().unwrap();
        app.remember_native_confirmation(native_confirmation_key(&pending.pak, &pending.natives));
        let expected = Approved::from([(path.clone(), sha)]);
        assert_eq!(
            app.native_mods_allow_install(&entries, &pak),
            Some(expected.clone())
        );
        let mut changed = entries;
        changed.push(crate::state::InstallEntry {
            spec: ModSpecification::new("ordinary.pak".into()),
            location: "test".into(),
        });
        assert_eq!(
            app.native_mods_allow_install(&changed, &pak),
            Some(expected)
        );
        assert!(app.native_mods.pending_install.is_none());
        std::fs::write(&dll, b"different bytes").unwrap();
        let new_sha = crate::native_mods::sha256_file(&dll).unwrap();
        app.state.config.native_mods_trusted.insert(path, new_sha);
        assert!(app.native_mods_allow_install(&changed, &pak).is_none());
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
