//! Installation history window with checked, individual reversions.
use std::{path::Path, time::SystemTime};

use eframe::egui;

use crate::state::{
    State,
    installation_history::{self, Change, Entry, RevertAction},
};

mod filter;
mod render;
mod window;

use filter::*;
use render::*;
pub(super) use window::HistoryWindow;

#[cfg(test)]
mod tests;
