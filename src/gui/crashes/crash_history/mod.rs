//! Crash Reporter page, history scanning and report retention.
//! Independent of report installation and the one-time startup notification.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui;
use mint_lib::DRGInstallation;

use super::crash_notice::{HistorySummary, RecentCrash, read_history_summary};
use crate::state::State;

mod page;

const HEADER_BYTES: u64 = 2048;
const MAX_RETAINED_CRASHES: usize = 50;
const MAX_RETAINED_SELF_TESTS: usize = 2;
// An old filename can still belong to a report being appended by the reporter.
const MIN_CLEANUP_AGE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(in crate::gui) struct CrashHistory {
    search: String,
    selected: Option<PathBuf>,
    detail: Option<(ReportKey, LoadedReport)>,
    detail_pending: Option<(ReportKey, mpsc::Receiver<Result<LoadedReport, String>>)>,
    detail_error: Option<String>,
    delete_confirmation: Option<ReportKey>,
    last_scan: Option<Instant>,
    scan_failed: bool,
    reporter_status: Option<ReporterStatus>,
    reports: Vec<CrashReport>,
    error: Option<String>,
    directory: Option<PathBuf>,
    cache: ReportCache,
    pending: Option<mpsc::Receiver<Result<ScanResult, String>>>,
    refresh_requested: bool,
    /// Mod name from a report's "Disable mod" button, handled by the App.
    pub(in crate::gui) disable_request: Option<String>,
}

/// Disable every entry matching `matches` in every profile: individual entries
/// directly, shared-group members at the group level, and any per-profile
/// override that would turn a member back on. Returns how many profile entries
/// were enabled before and are disabled now.
pub(in crate::gui) fn disable_mod_everywhere(
    data: &mut crate::state::ModData,
    matches: impl Fn(&crate::state::ModConfig) -> bool,
) -> usize {
    use crate::state::ModOrGroup;
    let crate::state::ModData {
        profiles, groups, ..
    } = data;
    let mut changed = 0;
    for profile in profiles.values_mut() {
        for item in &mut profile.mods {
            if let ModOrGroup::Individual(mc) = item
                && mc.enabled
                && matches(mc)
            {
                mc.enabled = false;
                changed += 1;
            }
        }
    }
    for (group_name, group) in groups.iter_mut() {
        for member in group.mods.iter_mut().filter(|member| matches(member)) {
            for profile in profiles.values_mut() {
                for item in &mut profile.mods {
                    if let ModOrGroup::Group {
                        group_name: name,
                        enabled,
                        member_overrides,
                        ..
                    } = item
                        && name == group_name
                    {
                        if *enabled && member_overrides.enabled(member) {
                            changed += 1;
                        }
                        // Forget an enabling override; the group default is set below.
                        if let Some(id) = &member.member_id {
                            member_overrides.forget(id);
                        }
                    }
                }
            }
            member.enabled = false;
        }
    }
    changed
}

#[derive(Debug, Clone)]
struct CrashReport {
    name: String,
    timestamp: String,
    path: PathBuf,
    reason: String,
    summary: Option<HistorySummary>,
}

#[derive(Clone, PartialEq, Eq)]
struct ReportKey {
    path: PathBuf,
    stamp: Option<FileStamp>,
}

struct LoadedReport {
    report: RecentCrash,
}

struct ReporterStatus {
    static_analysis: Result<bool, String>,
    selftest_logs: Result<bool, String>,
}

impl ReporterStatus {
    fn read(directory: &Path) -> Self {
        let setting = |enabled: fn(&Path) -> anyhow::Result<bool>| {
            directory
                .parent()
                .ok_or_else(|| "Missing binaries directory".to_owned())
                .and_then(|bin| enabled(bin).map_err(|error| format!("{error:#}")))
        };
        Self {
            static_analysis: setting(crate::crash_reporter::static_analysis_enabled),
            selftest_logs: setting(crate::crash_reporter::selftest_logs_enabled),
        }
    }
}

type ReportCache = HashMap<PathBuf, CachedReport>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
}

#[derive(Clone)]
struct CachedReport {
    stamp: FileStamp,
    kind: ReportKind,
    reason: String,
    summary: Option<HistorySummary>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReportKind {
    Crash,
    SelfTest,
}

#[derive(Default)]
struct ScanResult {
    reports: Vec<CrashReport>,
    cache: ReportCache,
    cleanup_warning: Option<String>,
    reporter_status: Option<ReporterStatus>,
}

// Same size, padding and tinting as the Settings cogwheel in the footer.

impl CrashHistory {
    pub(in crate::gui) fn select(&mut self, state: &State, path: PathBuf) {
        self.sync_directory(state);
        if self.directory.as_deref() == path.parent() && self.directory.is_some() {
            self.search.clear();
            self.set_selection(Some(path));
            self.refresh_requested = true;
        }
    }

    fn set_selection(&mut self, path: Option<PathBuf>) {
        if self.selected != path {
            self.selected = path;
            self.detail = None;
            // Let an existing worker finish; poll_detail ignores its result if the
            // selection changed. Rapid clicks must not spawn unbounded readers.
            self.detail_error = None;
            self.delete_confirmation = None;
        }
    }

    fn clear_directory_state(&mut self) {
        self.set_selection(None);
        self.search.clear();
        self.reporter_status = None;
        self.last_scan = None;
        self.scan_failed = false;
    }

    fn sync_directory(&mut self, state: &State) {
        match report_dir(state) {
            Ok(directory) => {
                if self.directory.as_ref() != Some(&directory) {
                    self.clear_directory_state();
                    self.directory = Some(directory);
                    self.reports.clear();
                    self.cache.clear();
                    self.error = None;
                    // Dropping the receiver prevents results for an old installation
                    // from being displayed. The worker never joins on the GUI thread.
                    self.pending = None;
                    self.refresh_requested = true;
                }
            }
            Err(message) => {
                self.clear_directory_state();
                self.directory = None;
                self.reports.clear();
                self.cache.clear();
                self.pending = None;
                self.refresh_requested = false;
                self.error = Some(message);
            }
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.pending.is_some() {
            return;
        }
        self.refresh_requested = false;
        let Some(directory) = self.directory.clone() else {
            return;
        };
        let cache = self.cache.clone();
        self.last_scan = Some(Instant::now());
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("mintfixed-crash-history".to_owned())
            .spawn(move || {
                let result = scan_reports(&directory, &cache).map(|mut result| {
                    result.reporter_status = Some(ReporterStatus::read(&directory));
                    result
                });
                if sender.send(result).is_ok() {
                    repaint.request_repaint();
                }
            }) {
            Ok(_) => self.pending = Some(receiver),
            Err(error) => {
                self.scan_failed = true;
                self.error = Some(format!("Could not start crash history scan: {error}"));
            }
        }
    }

    fn poll_refresh(&mut self) {
        let Some(receiver) = &self.pending else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(result)) => {
                self.pending = None;
                self.reports = result.reports;
                if let Some(path) = self.selected.as_ref() {
                    let old_stamp = self.cache.get(path).map(|entry| entry.stamp);
                    let new_stamp = result.cache.get(path).map(|entry| entry.stamp);
                    if old_stamp != new_stamp {
                        self.detail_error = None;
                        self.delete_confirmation = None;
                    }
                }
                self.cache = result.cache;
                self.reporter_status = result.reporter_status;
                self.scan_failed = false;
                self.error = result.cleanup_warning;
                // A popup can request a report while an earlier scan is pending.
                // Keep that selection until the requested follow-up scan finishes.
                if !self.refresh_requested
                    && self
                        .selected
                        .as_ref()
                        .is_none_or(|path| !self.reports.iter().any(|report| &report.path == path))
                {
                    self.set_selection(self.reports.first().map(|report| report.path.clone()));
                }
            }
            Ok(Err(message)) => {
                self.pending = None;
                self.scan_failed = true;
                self.error = Some(message);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.scan_failed = true;
                self.error = Some("Crash history scan stopped unexpectedly.".to_owned());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

fn report_dir(state: &State) -> Result<PathBuf, String> {
    let pak = state
        .config
        .drg_pak_path
        .as_deref()
        .ok_or_else(|| "DRG installation is not configured.".to_owned())?;
    let installation = DRGInstallation::from_pak_path(pak)
        .map_err(|error| format!("Could not resolve DRG installation: {error}"))?;
    Ok(installation.binaries_directory().join("mintfixed-bpcrash"))
}

#[derive(Clone, Default)]
pub(in crate::gui) struct LatestReports {
    pub(in crate::gui) crash: Option<PathBuf>,
    pub(in crate::gui) self_test: Option<PathBuf>,
}

// Read-only lookup: diagnostics must not trigger crash-history retention cleanup.
pub(in crate::gui) fn latest_reports(dir: &Path) -> std::io::Result<LatestReports> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LatestReports::default());
        }
        Err(error) => return Err(error),
    };
    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with("bpcrash_")
            && name.ends_with(".txt")
            && report_timestamp(name).is_some()
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            candidates.push(path);
        }
    }
    // Same ordering as crash history; triage can change modification times.
    candidates.sort_unstable_by(|a, b| b.file_name().cmp(&a.file_name()));
    let mut latest = LatestReports::default();
    for path in candidates {
        match classify_report(&path) {
            Some(ReportKind::Crash) if latest.crash.is_none() => latest.crash = Some(path),
            Some(ReportKind::SelfTest) if latest.self_test.is_none() => {
                latest.self_test = Some(path);
            }
            _ => {}
        }
        if latest.crash.is_some() && latest.self_test.is_some() {
            break;
        }
    }
    Ok(latest)
}

fn scan_reports(dir: &Path, previous: &ReportCache) -> Result<ScanResult, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScanResult::default());
        }
        Err(error) => return Err(format!("Could not read {}: {error}", dir.display())),
    };
    let mut candidates = Vec::new();
    // Finish enumeration before deleting anything. A partial directory listing
    // cannot reliably establish which files are the newest.
    for entry in entries {
        let entry = entry.map_err(|error| format!("Could not list {}: {error}", dir.display()))?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("bpcrash_") || !name.ends_with(".txt") {
            continue;
        }
        let Some(timestamp) = report_timestamp(name) else {
            continue;
        };
        // Never follow a symlink when deciding what can be permanently deleted.
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let stamp = file_stamp(&metadata);
        let cached = previous
            .get(&path)
            .filter(|cached| stamp == Some(cached.stamp));
        let Some((kind, reason)) = cached
            .map(|cached| (cached.kind, cached.reason.clone()))
            .or_else(|| classify_report_header(&path))
        else {
            // Never delete unrelated, incomplete or unreadable files.
            continue;
        };
        candidates.push((
            CrashReport {
                name: name.to_owned(),
                timestamp,
                path,
                reason,
                summary: None,
            },
            stamp,
            kind,
        ));
    }
    // Use the reporter's timestamp, not mtime (post-crash triage can append).
    candidates.sort_unstable_by(|a, b| b.0.name.cmp(&a.0.name));
    let mut result = ScanResult::default();
    let mut deleted = 0;
    let mut deferred = 0;
    let mut failed = 0;
    let mut first_error = None;
    let mut crashes = 0;
    let mut self_tests = 0;
    for (mut report, stamp, kind) in candidates {
        // Each class has its own newest-first retention budget. Clean game
        // launches must never consume slots reserved for actual crashes.
        let (count, limit) = match kind {
            ReportKind::Crash => (&mut crashes, MAX_RETAINED_CRASHES),
            ReportKind::SelfTest => (&mut self_tests, MAX_RETAINED_SELF_TESTS),
        };
        *count += 1;
        if *count > limit {
            match prune_report(&report.path, stamp) {
                Ok(true) => {
                    deleted += 1;
                    continue;
                }
                Ok(false) => deferred += 1,
                Err(error) => {
                    failed += 1;
                    if first_error.is_none() {
                        first_error = Some(format!("{}: {error}", report.name));
                    }
                }
            }
        }
        // Preserve reports that could not safely be deleted; retry on refresh.
        if kind == ReportKind::Crash {
            report.summary = Some(
                previous
                    .get(&report.path)
                    .filter(|cached| stamp == Some(cached.stamp))
                    .and_then(|cached| cached.summary.clone())
                    .unwrap_or_else(|| read_history_summary(&report.path, &report.reason)),
            );
        }
        if let Some(stamp) = stamp {
            result.cache.insert(
                report.path.clone(),
                CachedReport {
                    stamp,
                    kind,
                    reason: report.reason.clone(),
                    summary: report.summary.clone(),
                },
            );
        }
        if kind == ReportKind::Crash {
            result.reports.push(report);
        }
    }
    if deleted > 0 {
        tracing::info!(deleted, "Removed old BP-Crash-Reporter files");
    }
    if deferred > 0 || failed > 0 {
        let detail = first_error.map_or_else(String::new, |error| format!(" ({error})"));
        let warning = format!(
            "Crash report cleanup: {deferred} deferred, {failed} failed{detail}. Refresh to retry."
        );
        tracing::warn!("{warning}");
        result.cleanup_warning = Some(warning);
    }
    Ok(result)
}

fn file_stamp(metadata: &fs::Metadata) -> Option<FileStamp> {
    Some(FileStamp {
        modified: metadata.modified().ok()?,
        len: metadata.len(),
    })
}

fn prune_report(path: &Path, scanned_stamp: Option<FileStamp>) -> std::io::Result<bool> {
    let Some(stamp) = scanned_stamp else {
        return Ok(false);
    };
    if !stamp
        .modified
        .elapsed()
        .is_ok_and(|age| age >= MIN_CLEANUP_AGE)
    {
        return Ok(false);
    }
    // Recheck before removing: a report may have been changed, replaced or
    // removed by another process since the directory was scanned.
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || file_stamp(&metadata) != Some(stamp) {
        return Ok(false);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn report_timestamp(name: &str) -> Option<String> {
    let date = name.get(8..16)?;
    let time = name.get(17..23)?;
    if name.as_bytes().get(16) != Some(&b'_')
        || name.as_bytes().get(23) != Some(&b'_')
        || !date
            .bytes()
            .chain(time.bytes())
            .all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    Some(format!(
        "{}-{}-{} {}:{}:{}",
        &date[..4],
        &date[4..6],
        &date[6..8],
        &time[..2],
        &time[2..4],
        &time[4..6]
    ))
}

fn classify_report(path: &Path) -> Option<ReportKind> {
    classify_report_header(path).map(|(kind, _)| kind)
}

fn classify_report_header(path: &Path) -> Option<(ReportKind, String)> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(HEADER_BYTES).read_to_end(&mut bytes).ok()?;
    let header = String::from_utf8_lossy(&bytes);
    if header.lines().next().map(str::trim) != Some("=== BPCrashHandler report ===") {
        return None;
    }
    let reason = header
        .lines()
        .take(8)
        .find_map(|line| line.trim().strip_prefix("reason  :"))?
        .trim();
    let normalized = reason.to_ascii_lowercase();
    if normalized.contains("self test") || normalized.contains("self-test") {
        Some((ReportKind::SelfTest, reason.to_owned()))
    } else if normalized.contains("exception")
        || normalized.contains("fatal")
        || normalized.contains("crash")
    {
        Some((ReportKind::Crash, reason.to_owned()))
    } else {
        // Unknown report types are not eligible for permanent deletion.
        None
    }
}

#[cfg(test)]
mod tests;
