//! Load and verify the installed conflict report off the UI thread.
use super::*;
use crate::integrate::conflict_report::{self, ConflictFileStamps, SavedConflicts};
use std::sync::{Arc, OnceLock};

type Outcome = Result<Option<Arc<SavedConflicts>>, String>;
type LookupResult = (Option<ConflictFileStamps>, Outcome);
const INTERVAL: Duration = Duration::from_secs(5);

pub(super) struct ConflictLookup {
    game_pak: PathBuf,
    data_dir: PathBuf,
    started: Instant,
    pending: Option<Arc<OnceLock<LookupResult>>>,
    stamps: Option<ConflictFileStamps>,
    pub(super) result: Option<Outcome>,
}

impl ConflictLookup {
    fn start(&mut self, ctx: &egui::Context) {
        self.started = Instant::now();
        let game = self.game_pak.clone();
        let data = self.data_dir.clone();
        let previous = self.stamps.clone().zip(self.result.clone());
        let result = Arc::new(OnceLock::new());
        let worker = Arc::clone(&result);
        let repaint = ctx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("mintfixed-conflict-report".into())
            .spawn(move || {
                let read = || -> Result<LookupResult, String> {
                    let install = mint_lib::DRGInstallation::from_pak_path(&game)
                        .map_err(|error| error.to_string())?;
                    let pak = install.paks_path().join("mods_P.pak");
                    let stamps = conflict_report::file_stamps(&data, &pak)?;
                    if let Some((old_stamps, value)) = previous
                        && old_stamps == stamps
                        && value.is_ok()
                    {
                        return Ok((Some(stamps), value));
                    }
                    let value =
                        conflict_report::load(&data, &pak).map(|report| report.map(Arc::new));
                    if conflict_report::file_stamps(&data, &pak)? != stamps {
                        return Err("Asset conflict report changed during lookup; retrying".into());
                    }
                    Ok((Some(stamps), value))
                };
                let _ = worker.set(read().unwrap_or_else(|error| (None, Err(error))));
                repaint.request_repaint();
            })
        {
            let _ = result.set((
                None,
                Err(format!("Could not start conflict report lookup: {error}")),
            ));
        }
        self.pending = Some(result);
    }

    pub(super) fn poll(
        slot: &mut Option<Self>,
        ctx: &egui::Context,
        game: Option<&std::path::Path>,
        data: &std::path::Path,
        installing: bool,
    ) {
        let Some(game) = game.filter(|_| !installing) else {
            *slot = None;
            return;
        };
        if slot
            .as_ref()
            .is_none_or(|old| old.game_pak.as_path() != game || old.data_dir.as_path() != data)
        {
            let mut lookup = Self {
                game_pak: game.to_owned(),
                data_dir: data.to_owned(),
                started: Instant::now(),
                pending: None,
                stamps: None,
                result: None,
            };
            lookup.start(ctx);
            *slot = Some(lookup);
        }
        let Some(lookup) = slot.as_mut() else {
            return;
        };
        if let Some((stamps, result)) = lookup.pending.as_ref().and_then(|job| job.get()).cloned() {
            lookup.stamps = stamps;
            lookup.result = Some(result);
            lookup.pending = None;
        }
        if lookup.pending.is_none() && lookup.started.elapsed() >= INTERVAL {
            lookup.start(ctx);
        }
        if lookup.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            ctx.request_repaint_after(INTERVAL.saturating_sub(lookup.started.elapsed()));
        }
    }
}

/// Display a compact scan age; the exact Unix timestamp remains in the JSON file.
pub(super) fn scan_age(seconds: u64) -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let age = now.saturating_sub(seconds);
    match age {
        0..=59 => "Scanned just now".to_owned(),
        60..=3599 => format!("Scanned {}m ago", age / 60),
        3600..=86399 => format!("Scanned {}h ago", age / 3600),
        _ => format!("Scanned {}d ago", age / 86400),
    }
}
