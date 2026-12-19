//! Drag-to-reorder for the compact Bitfix and DLL lists. Same grip, moving-row preview,
//! insertion marker and edge auto-scroll as the Mods list. `K` is a marker type that keeps
//! each list's drag payload separate, so a row dragged in one list never drops in another.

use egui::Ui;

/// The payload of a row being dragged in the list marked by `K`.
pub(in crate::gui) struct RowDrag<K> {
    pub(in crate::gui) id: String,
    press_origin: egui::Pos2,
    row_origin: egui::Pos2,
    kind: std::marker::PhantomData<fn() -> K>,
}

impl<K> Clone for RowDrag<K> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            press_origin: self.press_origin,
            row_origin: self.row_origin,
            kind: std::marker::PhantomData,
        }
    }
}

/// The drag grip at the start of a row. `disabled_hint` explains why it cannot be used.
pub(in crate::gui) fn drag_handle<K: 'static>(
    ui: &mut Ui,
    id: &str,
    row_origin: egui::Pos2,
    enabled: bool,
    disabled_hint: &str,
) {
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
            response.dnd_set_drag_payload(RowDrag::<K> {
                id: id.to_owned(),
                press_origin,
                row_origin,
                kind: std::marker::PhantomData,
            });
            ui.ctx().request_repaint();
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    } else {
        response.on_hover_text(disabled_hint);
    }
}

/// Draw a row; while it is the one being dragged, paint it under the pointer above the list
/// and leave its original hitbox in place, as the Mods list does.
pub(in crate::gui) fn paint_row<K: 'static>(
    ui: &mut Ui,
    id: &str,
    draw: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let Some(drag) =
        egui::DragAndDrop::payload::<RowDrag<K>>(ui.ctx()).filter(|drag| drag.id == id)
    else {
        return draw(ui);
    };
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return draw(ui);
    };
    let layer = egui::LayerId::new(
        egui::Order::Tooltip,
        ui.id().with(("moving-row", std::any::type_name::<K>())),
    );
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

/// The insertion slot under the pointer for the row at `index`, and its marker.
pub(in crate::gui) fn drop_slot(
    ui: &Ui,
    rect: egui::Rect,
    index: usize,
) -> Option<(usize, egui::Rect)> {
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

/// Scroll when a row of this list is dragged near the top or bottom edge.
pub(in crate::gui) fn auto_scroll<K: 'static>(ui: &Ui) {
    if egui::DragAndDrop::payload::<RowDrag<K>>(ui.ctx()).is_none() {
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
