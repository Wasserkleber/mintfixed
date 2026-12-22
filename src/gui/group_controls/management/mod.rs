//! Folder management operations, popup sections and editor state.
use super::import_export::*;
use super::*;

mod controls;
#[path = "actions/creation.rs"]
mod creation;
mod editor_state;
#[path = "transfer/export.rs"]
mod export;
#[path = "transfer/import.rs"]
mod import;
#[path = "transfer/jobs.rs"]
mod jobs;
mod operations;
mod picker;

pub(in crate::gui) use controls::controls;
pub(in crate::gui) use operations::{
    copy_folder, create_folder_inside, duplicate_folder, remove_group_member, rename_group,
};

use creation::show_creation;
use editor_state::{ExportEditor, GroupExportKind, ImportEditor};
use export::show_export;
use import::show_import;
use jobs::poll_package_jobs;
use picker::{group_action_button, group_option_row, group_picker_button, group_picker_scroll};

#[cfg(test)]
#[path = "tests/rename_tests.rs"]
mod rename_tests;
