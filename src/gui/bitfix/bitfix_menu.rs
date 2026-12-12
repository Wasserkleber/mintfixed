//! Global bitfix Lua management UI, independent of ordinary mod profiles.
use crate::gui::*;

pub(in crate::gui) const REDIRECT_HINT: &str =
    "Bitfix Lua scripts cannot be added here. Open the Bitfix tab in the navigation header.";

#[derive(Default)]
pub(in crate::gui) struct BitfixMenu {
    pub(in crate::gui) input: String,
    search: String,
    discovery_done: bool,
    // Keep a snapshot so the confirmation cannot delete a DLL silently changed in the meantime.
    pub(in crate::gui) pending_conflict: Option<(PathBuf, Vec<u8>)>,
}

pub(in crate::gui) fn is_lua_spec(spec: &ModSpecification) -> bool {
    crate::bitfix::is_patch_spec(spec)
}

/// Display the original script filename, regardless of source storage or URL.
fn script_display_name(source: &str) -> &str {
    let path = if source.contains("://") {
        source.split(['?', '#']).next().unwrap_or(source)
    } else {
        source
    };
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(source)
}

fn conflict_for_active(state: &State) -> Result<Option<PathBuf>, String> {
    if !state.config.bitfix_enabled {
        return Ok(None);
    }
    let profile = &state.mod_data.active_profile;
    if !state
        .mod_data
        .ordered_install_entries(profile)
        .iter()
        .any(|entry| is_lua_spec(&entry.spec))
    {
        return Ok(None);
    }
    let pak = state
        .config
        .drg_pak_path
        .as_ref()
        .ok_or("DRG installation is not configured")?;
    let installation = mint_lib::DRGInstallation::from_pak_path(pak)
        .map_err(|e| format!("Failed to locate DRG for Bitfix: {e}"))?;
    crate::bitfix::conflicting_proxy(&installation)
        .map_err(|e| format!("Unable to inspect existing d3d9.dll: {e}"))
}

/// Validate an entire OS drop before importing any scripts.
/// Mixed file types and non-local drops must not result in partial additions.
fn dropped_lua_paths(files: &[egui::DroppedFile]) -> Result<Vec<PathBuf>, &'static str> {
    files
        .iter()
        .map(|file| {
            let path = file.path.as_ref().ok_or(
                "Only local .lua files can be dropped here. Paste a URL into the field instead.",
            )?;
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lua"))
            {
                return Err("Only .lua files are accepted in the Bitfix tab. No files were added.");
            }
            Ok(path.clone())
        })
        .collect()
}

// Dedicated payload: a global Lua script must never be treated as a profile mod.
#[derive(Clone)]
struct BitfixScriptDrag {
    id: String,
    press_origin: egui::Pos2,
    row_origin: egui::Pos2,
}

fn bitfix_drag_handle(ui: &mut Ui, id: &str, row_origin: egui::Pos2, enabled: bool) {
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
            response.dnd_set_drag_payload(BitfixScriptDrag {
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
            .on_hover_text("Clear the search and wait for any active operation to reorder scripts");
    }
}

fn paint_bitfix_drag_row(
    ui: &mut Ui,
    id: &str,
    draw: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let Some(drag) =
        egui::DragAndDrop::payload::<BitfixScriptDrag>(ui.ctx()).filter(|drag| drag.id == id)
    else {
        return draw(ui);
    };
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return draw(ui);
    };
    // Match Mods: paint the moving row above the list, but leave its original hitbox in place.
    let layer = egui::LayerId::new(egui::Order::Tooltip, ui.id().with("moving-bitfix-row"));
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

fn bitfix_drop_slot(ui: &Ui, rect: egui::Rect, index: usize) -> Option<(usize, egui::Rect)> {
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

fn bitfix_drag_auto_scroll(ui: &Ui) {
    if egui::DragAndDrop::payload::<BitfixScriptDrag>(ui.ctx()).is_none() {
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

// Slots are boundaries in the original list, including the slot after its last row.
fn move_bitfix_script<T>(scripts: &mut Vec<T>, from: usize, slot: usize) -> bool {
    if from >= scripts.len() || slot > scripts.len() {
        return false;
    }
    let destination = slot - usize::from(slot > from);
    if from == destination {
        return false;
    }
    let script = scripts.remove(from);
    scripts.insert(destination, script);
    true
}

impl App {
    pub(in crate::gui) fn preflight_bitfix_proxy(&mut self) -> bool {
        match conflict_for_active(&self.state) {
            Ok(None) => true,
            Ok(Some(path)) => match std::fs::read(&path) {
                Ok(bytes) => {
                    self.bitfix_menu.pending_conflict = Some((path, bytes));
                    self.status_state.last_action = Some(LastAction::failure(
                        "Conflicting d3d9.dll detected. Confirm or cancel in the warning window."
                            .into(),
                    ));
                    false
                }
                Err(error) => {
                    self.status_state.last_action = Some(LastAction::failure(format!(
                        "Could not inspect d3d9.dll: {error}"
                    )));
                    false
                }
            },
            Err(message) => {
                self.status_state.last_action = Some(LastAction::failure(message));
                false
            }
        }
    }

    pub(in crate::gui) fn start_integrate_job(
        &mut self,
        ctx: &egui::Context,
        mods: Vec<crate::state::InstallEntry>,
        fsd_pak: PathBuf,
    ) {
        // Every install with a trusted native (DLL) mod waits for the confirmation first.
        if let Some(approved) = self.native_mods_allow_install(&mods, &fsd_pak) {
            self.start_integrate_job_confirmed(ctx, mods, fsd_pak, approved);
        }
    }

    /// `start_integrate_job` after the native mod confirmation (if any) was answered.
    /// `approved_native` is the exact native DLL set (path -> SHA-256) the user approved; the
    /// worker installs it or nothing.
    pub(in crate::gui) fn start_integrate_job_confirmed(
        &mut self,
        ctx: &egui::Context,
        mods: Vec<crate::state::InstallEntry>,
        fsd_pak: PathBuf,
        approved_native: std::collections::BTreeMap<String, String>,
    ) {
        let mut config: mint_lib::mod_info::MetaConfig = self.state.config.deref().into();
        config.native_mods_approved = Some(approved_native);
        config.native_data_dir = Some(self.state.dirs.data_dir.clone());
        self.install_state
            .installation_tracker
            .invalidate(&self.state);
        let gate = std::sync::Arc::new(crate::state::installation_state::InstallGate::default());
        self.install_state.install_gate = gate.clone();
        self.diagnostics.invalidate_conflict_report();
        let conflict_request = (
            self.state.dirs.data_dir.clone(),
            self.diagnostics.take_force_conflict_scan(),
        );
        self.install_state.integrate_rid = Some(message::Integrate::send(
            &mut self.request_counter,
            self.state.store.clone(),
            mods,
            fsd_pak,
            config,
            self.tx.clone(),
            ctx.clone(),
            gate,
            conflict_request,
        ));
    }

    pub(in crate::gui) fn start_install_for_active(&mut self, ctx: &egui::Context) {
        if self.bitfix_busy() {
            return;
        }
        if !self.preflight_unavailable_mods(false) || !self.preflight_bitfix_proxy() {
            return;
        }
        let data = &self.state.mod_data;
        let mods = match data.try_ordered_install_entries(&data.active_profile) {
            Ok(mods) => mods,
            Err(error) => {
                self.status_state.last_action = Some(LastAction::failure(error.to_string()));
                return;
            }
        };
        let Some(fsd_pak) = self.state.config.drg_pak_path.clone() else {
            self.status_state.last_action =
                Some(LastAction::failure("DRG install not configured".into()));
            return;
        };
        self.status_state.last_action = None;
        self.install_state.cache_install_rid = None;
        self.install_state.cache_install_notice = None;
        self.install_state.cache_install_details = None;
        self.install_state.cache_install_locations.clear();
        self.install_state.history_capture =
            crate::state::installation_state::HistoryCapture::capture(&self.state);
        self.install_state.install_phase = message::InstallPhase::Resolving;
        self.start_integrate_job(ctx, mods, fsd_pak);
        self.status_state.problematic_mod_id = None;
    }

    // Bitfix tab migration: shared status and installation controls.
    fn bitfix_busy(&self) -> bool {
        self.diagnostics_busy()
    }

    pub(in crate::gui) fn reset_bitfix_page(&mut self) {
        self.bitfix_menu.discovery_done = false;
    }

    fn discover_bitfix_scripts(&mut self) {
        if self.bitfix_busy() || !self.state.config.bitfix_enabled {
            return;
        }
        self.bitfix_menu.discovery_done = true;
        match crate::bitfix::import_existing(&mut self.state) {
            Ok(result) if !result.conflicts.is_empty() => {
                self.status_state.last_action = Some(LastAction::warning(format!(
                    "Imported {} Bitfix script(s). Conflicting script names: {}",
                    result.added,
                    result.conflicts.join(", "),
                )));
            }
            Ok(result) if result.added > 0 => {
                self.status_state.last_action = Some(LastAction::success(format!(
                    "Discovered and imported {} Bitfix script(s)",
                    result.added
                )));
            }
            Ok(_) => (),
            Err(error) => {
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Unable to discover existing Bitfix scripts: {error}"
                )));
            }
        }
    }

    fn bitfix_header_foreground(ui: &Ui, enabled: bool) -> egui::Color32 {
        if enabled {
            if ui.visuals().dark_mode {
                egui::Color32::from_rgb(145, 200, 173)
            } else {
                egui::Color32::from_rgb(36, 100, 66)
            }
        } else {
            ui.visuals().text_color()
        }
    }

    fn bitfix_enable_control(&mut self, ui: &mut Ui) {
        let busy = self.bitfix_busy();
        let config = &mut self.state.config;
        let previous = config.bitfix_enabled;
        let changed = ui.add_enabled_ui(!busy, |ui| {
            ui.add(toggle_switch(&mut config.bitfix_enabled))
                .on_hover_text("Allow native Lua binary patches. Off by default. Close DRG before changing this setting. Enabling applies on the next Install; disabling parks the DLL immediately.")
                .changed()
        }).inner;
        if changed {
            self.bitfix_menu.discovery_done = false;
            if let Err(error) = config.save() {
                config.bitfix_enabled = previous;
                self.status_state.last_action = Some(LastAction::failure(format!(
                    "Could not save Bitfix setting: {error}"
                )));
            } else if !config.bitfix_enabled
                && let Some(pak) = config.drg_pak_path.as_ref()
            {
                let result = mint_lib::DRGInstallation::from_pak_path(pak)
                    .map_err(|error| error.to_string())
                    .and_then(|installation| {
                        crate::bitfix::disable(&installation).map_err(|error| error.to_string())
                    });
                self.status_state.last_action = Some(match result {
                    Ok(()) => LastAction::success("Bitfix disabled".into()),
                    Err(error) => LastAction::failure(format!(
                        "Bitfix setting is off, but disabling the installed DLL failed: {error}. Close DRG and retry Install or Uninstall."
                    )),
                });
            } else {
                self.status_state.last_action =
                    Some(LastAction::success(if config.bitfix_enabled {
                        "Bitfix enabled — applies on next installation".into()
                    } else {
                        "Bitfix disabled".into()
                    }));
            }
        }
        // The toolbar lays out from right to left: draw the switch first, then its label.
        let enabled = self.state.config.bitfix_enabled;
        let color = Self::bitfix_header_foreground(ui, enabled);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let label_width = ["Enabled", "Disabled"]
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
            egui::vec2(label_width, ui.spacing().interact_size.y),
            egui::Label::new(
                RichText::new(if enabled { "Enabled" } else { "Disabled" }).color(color),
            )
            .halign(Align::Max),
        );
    }

    pub(in crate::gui) fn frame_bitfix_toolbar(&mut self, ctx: &egui::Context, pending: bool) {
        let mut install = false;
        let mut uninstall_requested = false;
        egui::TopBottomPanel::bottom("mintfixed_bitfix_toolbar").show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui.add_enabled(
                    self.state.config.drg_pak_path.is_some(),
                    mint_text_button("Open Bitfix folder"),
                ).on_hover_text("Open the game-side Lua patch directory").clicked() {
                    let result = self.state.config.drg_pak_path.as_ref()
                        .ok_or_else(|| "DRG installation not configured".to_owned())
                        .and_then(|pak| mint_lib::DRGInstallation::from_pak_path(pak)
                            .map_err(|error| error.to_string()))
                        .and_then(|installation| {
                            let path = installation.binaries_directory().join("bitfix");
                            match std::fs::metadata(&path) {
                                Ok(metadata) if metadata.is_dir() => {
                                    opener::open(path).map(|_| true).map_err(|error| error.to_string())
                                }
                                Ok(_) => Err("The Bitfix path is not a directory.".to_owned()),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                                Err(error) => Err(format!("Could not inspect the Bitfix folder: {error}")),
                            }
                        });
                    self.status_state.last_action = Some(match result {
                        Ok(true) => LastAction::info("Opened Bitfix folder".into()),
                        Ok(false) if !self.state.config.bitfix_enabled => LastAction::info(
                            "Bitfix is disabled. Enable it and install scripts to create the folder.".into(),
                        ),
                        Ok(false) => LastAction::info(
                            "The Bitfix folder does not exist yet. Install scripts to create it.".into(),
                        ),
                        Err(error) => LastAction::failure(error),
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let install_label = if self.state.config.bitfix_enabled {
                        "Install mods and Bitfix"
                    } else {
                        "Install mods"
                    };
                    let button = if pending {
                        mint_text_button(RichText::new(install_label).color(ui.visuals().warn_fg_color))
                            .stroke(egui::Stroke::new(1.0, ui.visuals().warn_fg_color))
                    } else {
                        mint_text_button(install_label)
                    };
                    let tooltip = if pending {
                        self.install_state.installation_tracker.tooltip()
                    } else {
                        "Install the active mod profile and apply the current global Bitfix configuration".to_owned()
                    };
                    install = ui.add_enabled(
                        !self.bitfix_busy() && self.state.config.drg_pak_path.is_some(), button,
                    ).on_hover_text(tooltip).clicked();
                    // Match the Mods toolbar: the triangle sits immediately left of Install.
                    if pending && self.install_state.integrate_rid.is_none() {
                        ui.add(
                            egui::Image::new(egui::include_image!("../../../assets/icons/warning.svg"))
                                .fit_to_exact_size(egui::vec2(14.0, 14.0))
                                .tint(ui.visuals().warn_fg_color)
                                .sense(egui::Sense::hover()),
                        )
                        .on_hover_text(self.install_state.installation_tracker.tooltip());
                    }
                    let uninstall_label = if self.state.config.bitfix_enabled {
                        "Uninstall mods and Bitfix"
                    } else {
                        "Uninstall mods"
                    };
                    uninstall_requested = ui.add_enabled(
                        !self.bitfix_busy() && self.state.config.drg_pak_path.is_some(),
                        mint_text_button(uninstall_label),
                    ).on_hover_text("Remove installed mods and deactivate Bitfix; keep all saved profiles and scripts").clicked();
                    self.show_pak_fix_download_progress(ui);
                    self.frame_install_cancel_controls(ui);
                    let settings_icon = egui::Image::new(egui::include_image!("../../../assets/icons/settings.svg"))
                        .fit_to_exact_size(egui::vec2(14.0, 14.0))
                        .tint(ui.visuals().text_color());
                    if ui
                        .add(egui::Button::image(settings_icon))
                        .on_hover_text("Open settings")
                        .clicked()
                    {
                        self.settings_window = Some(WindowSettings::new(&self.state));
                    }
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

    pub(in crate::gui) fn frame_bitfix_page(&mut self, ctx: &egui::Context) {
        if !self.bitfix_menu.discovery_done
            && !self.bitfix_busy()
            && self.state.config.bitfix_enabled
        {
            self.discover_bitfix_scripts();
        }
        let mut add = false;
        let mut rediscover = false;
        let mut changed = false;
        let mut removed_scripts = Vec::new();
        // Save/rollback semantics are unchanged, but snapshot only when edits can occur.
        let mut before = None;
        Self::navigation_page_panel(ctx).show(ctx, |ui| {
            if self.consolidation.is_some() {
                ui.disable();
            }
            // Match the rounded controls panel used on the Mods and Bitfix pages.
            let header_fill = crate::gui::widget_style::blend(
                ui.visuals().panel_fill,
                ui.visuals().text_color(),
                10,
            );
            egui::Frame::new()
                .fill(header_fill)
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
                            self.bitfix_enable_control(ui);
                            ui.add_space(8.0);
                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                let icon_color = ui.visuals().text_color();
                                // Draw the small Bitfix glyph directly as vector strokes. Snap
                                // stroke centers to the physical pixel grid at the current DPI.
                                let (icon_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(16.0, 16.0), egui::Sense::hover(),
                                );
                                if ui.is_rect_visible(icon_rect) {
                                    let scale = ui.ctx().pixels_per_point();
                                    let physical_width = (1.25 * scale).round().max(1.0);
                                    let offset = (physical_width % 2.0) * 0.5;
                                    let snap = |value: f32| ((value * scale - offset).round() + offset) / scale;
                                    let point = |x: f32, y: f32| egui::pos2(
                                        snap(icon_rect.left() + x),
                                        snap(icon_rect.top() + y),
                                    );
                                    let stroke = egui::Stroke::new(physical_width / scale, icon_color);
                                    let painter = ui.painter();
                                    // Folded document outline and code chevrons, simplified at 16 px.
                                    painter.add(egui::Shape::line(vec![
                                        point(3.0, 1.5), point(9.0, 1.5), point(13.0, 5.5),
                                        point(13.0, 14.5), point(3.0, 14.5), point(3.0, 1.5),
                                    ], stroke));
                                    painter.add(egui::Shape::line(vec![
                                        point(9.0, 1.5), point(9.0, 5.5), point(13.0, 5.5),
                                    ], stroke));
                                    painter.add(egui::Shape::line(vec![
                                        point(6.5, 7.5), point(4.5, 9.5), point(6.5, 11.5),
                                    ], stroke));
                                    painter.add(egui::Shape::line(vec![
                                        point(9.5, 7.5), point(11.5, 9.5), point(9.5, 11.5),
                                    ], stroke));
                                    painter.line_segment([point(8.5, 7.0), point(7.5, 12.0)], stroke);
                                }
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), height),
                                    egui::Layout::left_to_right(Align::Max),
                                    |ui| {
                                        // Tighten only the title-to-description gap, not the icon or toggle spacing.
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let title_color = crate::gui::widget_style::heading_color(ui.visuals());
                                        ui.heading(RichText::new("Bitfix").color(title_color));
                                        let description = "Global Lua patches shared across all profiles.";
                                        let description_color = crate::gui::widget_style::secondary_text_color(ui.visuals());
                                        ui.add(egui::Label::new(RichText::new(description).color(description_color)).truncate())
                                            .on_hover_text(description);
                                    },
                                );
                            });
                        },
                    );
                });
            // Hide the entire script-management area while Bitfix is disabled.
            // The heading, enable control and bottom toolbar remain available.
            if !self.state.config.bitfix_enabled {
                return;
            }
            ui.add_space(Self::PAGE_HEADER_GAP - ui.spacing().item_spacing.y);
            let can_edit = !self.bitfix_busy();
            if can_edit {
                before = Some(self.state.mod_data.deref().deref().clone());
            }
            // Match the Mods toolbar: a 10% text tint over the panel and 4 px corners.
            let toolbar_fill = crate::gui::widget_style::blend(
                ui.visuals().panel_fill,
                ui.visuals().text_color(),
                10,
            );
            egui::Frame::new()
                .fill(toolbar_fill)
                .corner_radius(4_u8)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    // Reserve the action buttons before the flexible multiline input,
                    // using the same right-to-left layout as the Mods import toolbar.
                    ui.add_enabled_ui(can_edit, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.add(mint_text_button("Browse .lua files")).clicked()
                                    && let Some(files) = rfd::FileDialog::new()
                                        .add_filter("Bitfix Lua scripts", &["lua"]).pick_files()
                                {
                                    self.bitfix_menu.input = files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
                                    add = true;
                                }
                                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                    let input_id = ui.make_persistent_id("bitfix_import_input");
                                    // Consume plain Enter before the multiline editor handles it. Keep
                                    // multiline paste and Shift+Enter available for batch imports.
                                    let submit = ui.is_enabled()
                                        && ui.memory(|memory| memory.has_focus(input_id))
                                        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                                    ui.add(egui::TextEdit::multiline(&mut self.bitfix_menu.input)
                                        .id(input_id)
                                        .hint_text("Add .lua paths or URLs...")
                                        .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
                                        .desired_rows(1)
                                        .desired_width(ui.available_width()))
                                        .on_hover_text("Enter to add scripts; Shift+Enter for another line. Paste multiple paths or URLs, one per line.");
                                    if submit {
                                        ui.memory_mut(|memory| memory.surrender_focus(input_id));
                                        add |= !self.bitfix_menu.input.trim().is_empty();
                                    }
                                });
                            });
                        });
                    });
                    ui.horizontal(|ui| {
                        rediscover = ui.add_enabled(can_edit, mint_text_button("Discover installed scripts"))
                            .on_hover_text("Import existing game-side Lua scripts without overwriting conflicting sources")
                            .clicked();
                        if ui
                            .add(mint_text_button("Browse Elytras' scripts"))
                            .on_hover_text("Open Elytras' Bitfix script repository on GitHub")
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab("https://github.com/Elytras/drg-bitfixes"));
                        }
                        ui.add_space(16.0);
                        let search = &mut self.bitfix_menu.search;
                        let show_clear = !search.is_empty();
                        let filter = search.to_lowercase();
                        let any_matches = filter.is_empty() || self.state.mod_data.bitfix_scripts.iter().any(|script| {
                            script_display_name(&script.spec.url).to_lowercase().contains(&filter)
                                || script.spec.url.to_lowercase().contains(&filter)
                        });
                        let (response, clear_clicked) = crate::gui::search_field::show(ui, search, any_matches, show_clear);
                        if clear_clicked {
                            search.clear();
                            response.request_focus();
                        }
                    });
                    if can_edit && ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                        ui.colored_label(ui.visuals().selection.stroke.color, "Release to import .lua scripts");
                    }
                });
            ui.add_space(6.0);
            let filter = self.bitfix_menu.search.to_lowercase();
            let can_reorder = can_edit && filter.is_empty();
            if !can_reorder && egui::DragAndDrop::payload::<BitfixScriptDrag>(ctx).is_some() {
                egui::DragAndDrop::clear_payload(ctx);
            }
            let mut removed = Vec::new();
            let mut visible = 0;
            let mut move_request = None;
            egui::ScrollArea::vertical()
                .id_salt("mintfixed_bitfix_scripts_page")
                .show(ui, |ui| {
                    let mut target = None;
                    for (index, mc) in self.state.mod_data.bitfix_scripts.iter_mut().enumerate() {
                        let name = script_display_name(&mc.spec.url).to_owned();
                        if !filter.is_empty()
                            && !name.to_lowercase().contains(&filter)
                            && !mc.spec.url.to_lowercase().contains(&filter)
                        {
                            continue;
                        }
                        // Match standalone Mods rows; filtering must not skip stripe indices.
                        let frame = mod_list_style::row_frame(ui, visible, false, None, false, false);
                        visible += 1;
                        let id = mc.id.clone();
                        let row = ui.push_id(&id, |ui| {
                            paint_bitfix_drag_row(ui, &id, |ui| {
                                let row_origin = ui.next_widget_position();
                                frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        bitfix_drag_handle(ui, &id, row_origin, can_reorder);
                                        if ui.add_enabled_ui(can_edit, |ui| {
                                            icon_buttons::delete_button(ui)
                                                .on_hover_text_at_pointer("Remove Bitfix script")
                                                .clicked()
                                        }).inner {
                                            removed.push(index);
                                        }
                                        if ui.add_enabled_ui(can_edit, |ui| {
                                            ui.add(toggle_switch(&mut mc.enabled))
                                                .on_hover_text("Enable or disable this global script")
                                                .changed()
                                        }).inner {
                                            changed = true;
                                        }
                                        // Match the Mods row: copy control, source glyph, then clickable name.
                                        let local = !mc.spec.url.contains("://");
                                        if icon_buttons::copy_url_button(ui, None)
                                            .on_hover_text_at_pointer(if local { "Copy file path" } else { "Copy URL" })
                                            .clicked()
                                        {
                                            ui.ctx().copy_text(mc.spec.url.clone());
                                            LastAction::queue_success(ui.ctx(), if local {
                                                "File path copied to clipboard".into()
                                            } else {
                                                "Script URL copied to clipboard".into()
                                            });
                                        }
                                        // Draw the same folded-document glyph as the Bitfix header at list-icon size.
                                        // Direct vector strokes avoid reusing a scaled SVG texture from the header.
                                        let (rect, badge) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                                        if ui.is_rect_visible(rect) {
                                            let color = if mc.enabled {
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
                                            painter.add(egui::Shape::line(vec![
                                                point(3.0, 1.5), point(9.0, 1.5), point(13.0, 5.5),
                                                point(13.0, 14.5), point(3.0, 14.5), point(3.0, 1.5),
                                            ], stroke));
                                            painter.add(egui::Shape::line(vec![
                                                point(9.0, 1.5), point(9.0, 5.5), point(13.0, 5.5),
                                            ], stroke));
                                            painter.add(egui::Shape::line(vec![
                                                point(6.5, 7.5), point(4.5, 9.5), point(6.5, 11.5),
                                            ], stroke));
                                            painter.add(egui::Shape::line(vec![
                                                point(9.5, 7.5), point(11.5, 9.5), point(9.5, 11.5),
                                            ], stroke));
                                            painter.line_segment([point(8.5, 7.0), point(7.5, 12.0)], stroke);
                                        }
                                        badge.on_hover_text(if local { "Local Bitfix Lua script" } else { "Remote Bitfix Lua script" });
                                        // Reuse Mods' clickable names, without profile selection behavior.
                                        ui.scope(|ui| {
                                            if !mc.enabled {
                                                let visuals = ui.visuals_mut();
                                                visuals.hyperlink_color = visuals.text_color();
                                            }
                                            let mut job = searchable_text(&name, "", TextFormat {
                                                color: ui.visuals().hyperlink_color,
                                                ..Default::default()
                                            }).job;
                                            job.wrap.max_rows = 1;
                                            let _ = Drag::select_name(ui, "", &mc.id, job, &mc.spec.url, false);
                                        });
                                    });
                                }).response
                            })
                        }).inner;
                        if can_reorder && target.is_none()
                            && egui::DragAndDrop::payload::<BitfixScriptDrag>(ui.ctx()).is_some()
                        {
                            target = bitfix_drop_slot(ui, row.rect, index);
                        }
                    }
                    if let Some((slot, marker)) = target
                        && let Some(drag) = egui::DragAndDrop::payload::<BitfixScriptDrag>(ui.ctx())
                    {
                        ui.painter().rect_filled(marker, egui::CornerRadius::same(2), ui.visuals().selection.stroke.color);
                        if ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
                            move_request = Some((drag.id.clone(), slot));
                            egui::DragAndDrop::clear_payload(ui.ctx());
                        }
                    }
                    if can_reorder { bitfix_drag_auto_scroll(ui); }
                    if visible == 0 {
                        ui.weak(if filter.is_empty() {
                            "No Bitfix scripts added yet."
                        } else {
                            "No matching scripts."
                        });
                    }
                });
            // Commit only after traversal. Resolve the stable ID against the live list.
            // Never combine a reorder with a removal using stale row indices.
            if can_reorder && removed.is_empty()
                && let Some((id, slot)) = move_request
                && let Some(from) = self.state.mod_data.bitfix_scripts.iter().position(|script| script.id == id)
                && move_bitfix_script(&mut self.state.mod_data.bitfix_scripts, from, slot)
            {
                changed = true;
                ctx.request_repaint();
            }
            for index in removed.into_iter().rev() {
                let script = self.state.mod_data.bitfix_scripts.remove(index);
                removed_scripts.push(script_display_name(&script.spec.url).to_string());
                changed = true;
            }
        });
        if changed {
            match self.state.mod_data.save() {
                Ok(()) if !removed_scripts.is_empty() => {
                    self.status_state.last_action = Some(LastAction::success(format!(
                        "Removed Bitfix script(s): {} — applies on next installation",
                        removed_scripts.join(", ")
                    )));
                }
                Ok(()) => {
                    self.status_state.last_action = Some(LastAction::info(
                        "Bitfix script changes saved — applies on next installation".into(),
                    ));
                }
                Err(error) => {
                    if let Some(before) = before {
                        *self.state.mod_data.deref_mut().deref_mut() = before;
                    }
                    self.status_state.last_action = Some(LastAction::failure(format!(
                        "Unable to save Bitfix script changes: {error}"
                    )));
                }
            }
        }
        if rediscover {
            self.discover_bitfix_scripts();
            ctx.request_repaint();
        }
        // The Bitfix page owns native drops only while selected. Reject mixed
        // batches atomically through the existing Lua validation routine.
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !dropped.is_empty() {
            add = false;
            if self.bitfix_busy() || !self.state.config.bitfix_enabled {
                self.status_state.last_action = Some(LastAction::failure(
                    "Enable Bitfix and wait for the current operation before dropping scripts."
                        .into(),
                ));
            } else {
                match dropped_lua_paths(&dropped) {
                    Ok(paths) if !paths.is_empty() => {
                        self.bitfix_menu.input = paths
                            .iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("\n");
                        add = true;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.status_state.last_action = Some(LastAction::failure(error.into()))
                    }
                }
            }
        }
        if add && !self.bitfix_busy() && self.state.config.bitfix_enabled {
            let specs = self
                .bitfix_menu
                .input
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| ModSpecification::new(line.to_owned()))
                .collect();
            message::ResolveMods::send_bitfix(self, ctx, specs);
        }
    }

    pub(in crate::gui) fn show_bitfix_conflict(&mut self, ctx: &egui::Context) {
        let operation_busy = self.install_operation_busy() || self.provider_check_busy();
        if !self.state.config.bitfix_enabled {
            self.bitfix_menu.pending_conflict = None;
            return;
        }
        let Some((path, original_bytes)) = self.bitfix_menu.pending_conflict.as_ref() else {
            return;
        };
        let mut cancel = false;
        let mut delete = false;
        egui::Window::new("Conflicting Bitfix DLL")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "A different d3d9.dll is already installed. It could belong to another mod or graphics tool.",
                );
                ui.label(path.display().to_string());
                ui.label("Deleting it may disable that tool. This cannot be undone by Mintfixed.");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { cancel = true; }
                    if ui.add_enabled(!operation_busy, egui::Button::new("Delete old DLL and install"))
                        .on_disabled_hover_text("Wait for the current operation to finish.").clicked() { delete = true; }
                });
            });
        if cancel {
            self.bitfix_menu.pending_conflict = None;
        } else if delete && !operation_busy {
            let result = match std::fs::read(path) {
                Ok(now) if now == *original_bytes => std::fs::remove_file(path)
                    .map_err(|e| format!("Failed to delete conflicting d3d9.dll: {e}")),
                Ok(_) => Err("d3d9.dll changed since the warning opened. Nothing was deleted. Retry installation.".into()),
                Err(e) => Err(format!("Cannot recheck d3d9.dll: {e}")),
            };
            self.bitfix_menu.pending_conflict = None;
            match result {
                Ok(()) => self.start_install_for_active(ctx),
                Err(e) => self.status_state.last_action = Some(LastAction::failure(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitfix_reorder_uses_original_list_boundaries() {
        let mut scripts = vec!["a", "b", "c", "d"];
        assert!(move_bitfix_script(&mut scripts, 0, 4));
        assert_eq!(scripts, ["b", "c", "d", "a"]);
        assert!(move_bitfix_script(&mut scripts, 3, 0));
        assert_eq!(scripts, ["a", "b", "c", "d"]);
        assert!(move_bitfix_script(&mut scripts, 1, 3));
        assert_eq!(scripts, ["a", "c", "b", "d"]);
        assert!(move_bitfix_script(&mut scripts, 2, 1));
        assert_eq!(scripts, ["a", "b", "c", "d"]);
    }

    #[test]
    fn bitfix_reorder_rejects_noop_and_invalid_slots() {
        let mut scripts = vec!["a", "b", "c"];
        assert!(!move_bitfix_script(&mut scripts, 1, 1));
        assert!(!move_bitfix_script(&mut scripts, 1, 2));
        assert!(!move_bitfix_script(&mut scripts, 3, 0));
        assert!(!move_bitfix_script(&mut scripts, 0, 4));
        assert_eq!(scripts, ["a", "b", "c"]);
        assert!(!move_bitfix_script(&mut Vec::<u8>::new(), 0, 0));
    }

    #[test]
    fn bitfix_display_names_keep_only_original_filename() {
        for (source, expected) in [
            (
                r"\\?\C:\mint\data\bitfix-scripts\abc\test_discovery.lua",
                "test_discovery.lua",
            ),
            (r"C:\mods\fix.lua", "fix.lua"),
            (r"\\server\share\fix.lua", "fix.lua"),
            ("/home/user/mint/data/bitfix-scripts/abc/fix.LUA", "fix.LUA"),
            ("https://example.com/fix.lua?download=1#fragment", "fix.lua"),
            ("fix.lua", "fix.lua"),
        ] {
            assert_eq!(script_display_name(source), expected);
        }
    }

    #[test]
    fn dropped_lua_files_validate_as_one_batch() {
        let lua = egui::DroppedFile {
            path: Some(PathBuf::from("C:/mods/fix.LUA")),
            ..Default::default()
        };
        let pak = egui::DroppedFile {
            path: Some(PathBuf::from("C:/mods/other.pak")),
            ..Default::default()
        };
        let unsupported = egui::DroppedFile::default();
        assert_eq!(
            dropped_lua_paths(std::slice::from_ref(&lua)).unwrap().len(),
            1
        );
        assert!(dropped_lua_paths(&[lua, pak]).is_err());
        assert!(dropped_lua_paths(&[unsupported]).is_err());
    }

    #[test]
    fn recognizes_bitfix_script_paths_and_urls() {
        for value in [
            "C:\\mods\\fix.lua",
            "/tmp/fix.LUA",
            "https://site.example/fix.lua?download=1",
        ] {
            assert!(is_lua_spec(&ModSpecification::new(value.into())));
        }
        for value in ["C:\\mods\\mod.pak", "https://site.example/fix.lua.zip"] {
            assert!(!is_lua_spec(&ModSpecification::new(value.into())));
        }
    }
}
