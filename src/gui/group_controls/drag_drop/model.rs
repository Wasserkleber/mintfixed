use super::*;

#[derive(Clone)]
pub(in crate::gui) struct Drag {
    pub(super) profile: String,
    pub(super) group: Option<String>,
    pub(super) index: usize,
    pub(super) key: String,
    pub(in crate::gui) is_group: bool,
}

/// Where a drag lands. For a mod, `slot` is a position in `group`, or in the profile list.
/// For a folder, `group` is the folder it goes into and `slot` is always a profile-list position.
pub(in crate::gui) struct Target {
    pub group: Option<String>,
    pub slot: usize,
}

// The dragged row is still laid out inside the scrolling list. Keep its first
// painted position so the preview can cancel any later scroll displacement.
#[derive(Clone, Copy)]
pub(super) struct DragPaintAnchor {
    pub(super) press_origin: egui::Pos2,
    pub(super) row_origin: egui::Pos2,
}

pub(super) const DRAG_PAINT_ANCHOR_ID: &str = "mintfixed-drag-paint-anchor";

pub(super) fn drag_paint_translation(
    pointer: egui::Pos2,
    press_origin: egui::Pos2,
    initial_row: egui::Pos2,
    current_row: egui::Pos2,
) -> egui::Vec2 {
    // Pointer movement moves the preview; scrolling must not move it twice.
    (pointer - press_origin) + (initial_row - current_row)
}

impl Drag {
    /// Whether this drag is the folder row at `index` or a folder around it: such a row moves
    /// along with the drag, so it can't be its destination.
    pub(in crate::gui) fn carries_row(&self, rows: &[ModOrGroup], index: usize) -> bool {
        self.is_group
            && (rows[index].id() == self.key
                || crate::state::folders::ancestors(rows, index)
                    .iter()
                    .any(|around| rows[*around].id() == self.key))
    }

    /// Move a folder from its menu.
    pub(in crate::gui) fn for_folder_move(profile: &str, index: usize, id: &str) -> Self {
        Self {
            is_group: true,
            ..Self::for_sorted_move(profile, None, index, id)
        }
    }

    // Explicit context-menu moves use the same validated path as manual dragging.
    pub(in crate::gui) fn for_sorted_move(
        profile: &str,
        group: Option<&str>,
        index: usize,
        key: &str,
    ) -> Self {
        Self {
            profile: profile.to_owned(),
            group: group.map(str::to_owned),
            index,
            key: key.to_owned(),
            is_group: false,
        }
    }
}
